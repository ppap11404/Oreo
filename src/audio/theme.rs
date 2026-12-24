//! Device-independent ThemeClass state and track preparation.
//!
//! Active Yuri's Revenge keeps Theme data and the logical active/retained/
//! pending slots alive even when its optional stream player is absent.  This
//! module mirrors that ownership: rodio remains in `music`, while the catalog,
//! playlist selection, sentinels, scenario queueing, and lifecycle transitions
//! remain testable without an audio device.
//!
//! gamemd-derived: singleton `g_Theme @ 0x00A83D10`; ctor `0x00720960`,
//! catalog load `0x00720590` (THEMEMD.INI only, string `0x00825D94`), entry
//! reader `0x00720480`, availability scan `0x007207F0`, `From_Name`
//! `0x00721210`, `Is_Allowed` `0x00721140`, `Next_Song` `0x00720A80`,
//! `Queue_Song` `0x00720B20`, `Play_Song` `0x00720BB0`, `Stop` `0x00720EA0`,
//! `AI` `0x007209D0` (audio pump `0x00406F70`, every screen, > 33 ms).
//!
//! VERA presentation extension: append available, normal RA2 `THEME.INI`
//! entries after the unchanged YR catalog. Native YR never merges that file.
//! YR keeps every existing index and wins case-insensitive key collisions;
//! both catalogs use the same native readers, scan, playlist and player.
//! A larger playlist intentionally changes shuffle ranges and rejection draws
//! on the existing shared Main RNG; it does not introduce another RNG owner.
//! User-requested YR parity exception: preserve this expanded gameplay playlist
//! during future parity work unless the user explicitly asks to change it.

use std::collections::BTreeSet;
use std::ops::Range;
use std::sync::Arc;

use crate::assets::asset_manager::AssetManager;
use crate::assets::aud_file;
use crate::assets::mix_archive::SharedBytes;
use crate::assets::opus_file::{self, OpusStream};
use crate::assets::wav_file::{WavFile, WavPcmCursor};
use crate::audio::custom_music::CustomMusicLibrary;
use crate::audio::sfx::upmix_i16_to_f32_stereo;
#[cfg(test)]
use crate::rules::ini_parser::IniFile;
#[cfg(test)]
use crate::rules::theme_ini::catalog_from_ini;
pub(crate) use crate::rules::theme_ini::missing_install_music;
use crate::rules::theme_ini::{ThemeCatalog, ThemeEntry};
use crate::util::native_x87::X87Chop53;

const MENU_THEME_SECTION: &str = "INTRO";
/// `Next_Song` shuffle rejection budget (`CMP EDI,0x3E8` @ `0x00720AC6`).
const SHUFFLE_TRIES: u32 = 1_000;

/// Native slot sentinels (`g_Theme+0x0/+0x4/+0x8`).
pub(crate) const THEME_NONE: i32 = -1;
pub(crate) const THEME_AUTO: i32 = -2;
pub(crate) const THEME_HOLD: i32 = -3;

/// The physical stream observation supplied to Theme's AI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MusicOutputState {
    /// No music stream object exists (`g_Theme+0x2C == NULL`).
    Unavailable,
    /// A stream object exists but no source is active.
    Idle,
    /// The current source is still playing.
    Playing,
    /// The current source is still playing and the stream's own volume
    /// interp is moving (`Audio__IsStreamPlayerVolumeInterpolating`, read by
    /// `Still_Playing` at `0x00720FE1`).
    Ramping,
    /// The current source reached its physical end.
    Finished,
    /// A movie holds the stream (`Audio__HoldAllStreamPlayersAgainstStop @
    /// 0x00408200`, `Audio__PauseAllStreamPlayers @ 0x00408270`): the pause
    /// moves the playing bit to the paused bit, so `IsPlaying` reads 0, and
    /// `Stop @ 0x00407F40` and `PlayFile @ 0x00407B60` do nothing.
    Held,
}

impl MusicOutputState {
    fn stream_exists(self) -> bool {
        self != Self::Unavailable
    }

    pub(crate) fn playing(self) -> bool {
        matches!(self, Self::Playing | Self::Ramping)
    }

    /// The stream as the next step of the same native call chain reads it
    /// again, once this step's Stop, PlayFile and SetTarget have run.
    fn after(self, action: &ThemeAction) -> Self {
        if !self.stream_exists() || self == Self::Held {
            return self;
        }
        let state = if action.start.is_some() {
            Self::Playing
        } else if action.stop_output {
            Self::Idle
        } else {
            self
        };
        if action.fade_out && state.playing() {
            Self::Ramping
        } else {
            state
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ThemeSlots {
    /// +0x00 currently playing index.
    pub(crate) active: i32,
    /// +0x04 last requested index (`Next_Song`'s "previous").
    pub(crate) retained: i32,
    /// +0x08 pending index or sentinel.
    pub(crate) pending: i32,
}

impl Default for ThemeSlots {
    fn default() -> Self {
        Self {
            active: THEME_NONE,
            retained: THEME_NONE,
            pending: THEME_NONE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ThemeGates {
    pub(crate) launcher_audio_available: bool,
    pub(crate) startup_suppressed: bool,
}

/// A song ready for optional physical submission, pulled as interleaved
/// stereo samples.
///
/// gamemd-derived: `ThemeClass::Play_Song @ 0x00720BB0` hands the file to
/// `StreamPlayer__PlayFile @ 0x00407B60`, which streams it through the one
/// block decoder `IMA_ADPCM__DecodeBlock @ 0x0040AA70` rather than decoding it
/// whole. Preparation reads the WAV header and decodes the first piece, whose
/// failure is the whole decode's empty result; the rest decodes as the output
/// pulls, on the device thread. The VERA-only AUD fallback arrives whole; a
/// VERA `.opus` override streams one packet at a time like a WAV.
pub(crate) struct PreparedTrack {
    pub(crate) stem: String,
    pub(crate) sample_rate: u32,
    /// Decoded samples; those from `pulled` on are still to play.
    pcm: Vec<f32>,
    pulled: usize,
    /// The payload left to decode; `None` once decoded through, or for a
    /// track decoded whole.
    stream: Option<TrackStream>,
}

/// What a streamed song decodes from.
enum TrackStream {
    Wav(WavStream),
    /// VERA: an Ogg Opus file (`assets::opus_file`) with its decoded piece.
    Opus {
        stream: Box<OpusStream<SharedBytes>>,
        piece: Vec<i16>,
    },
}

/// A WAV song's payload, read from a share of its archive storage so neither
/// thread copies it.
struct WavStream {
    file: SharedBytes,
    payload: Range<usize>,
    channels: u16,
    cursor: WavPcmCursor,
    piece: Vec<i16>,
}

impl PreparedTrack {
    /// A track decoded whole up front.
    pub(crate) fn decoded(stem: String, samples: Vec<f32>, sample_rate: u32) -> Self {
        Self {
            stem,
            sample_rate,
            pcm: samples,
            pulled: 0,
            stream: None,
        }
    }

    /// A WAV song decoding as it is pulled; `None` wherever the whole-file
    /// `decode_wav` fails or yields no samples, or the rate is zero.
    pub(super) fn streamed(stem: &str, file: &SharedBytes) -> Option<Self> {
        let wav = WavFile::parse(file)?;
        let cursor = WavPcmCursor::new(&wav)?;
        if wav.sample_rate == 0 {
            return None;
        }
        let mut track = Self {
            stem: stem.to_string(),
            sample_rate: wav.sample_rate,
            pcm: Vec::new(),
            pulled: 0,
            stream: Some(TrackStream::Wav(WavStream {
                payload: wav.data_range(),
                channels: wav.channels,
                file: file.clone(),
                cursor,
                piece: Vec::new(),
            })),
        };
        track.decode_next();
        if track.exhausted() {
            return None;
        }
        file.read_ahead();
        Some(track)
    }

    /// VERA: an Ogg Opus song at 48 kHz decoding as it is pulled; `None`
    /// when the file is not mono or stereo Ogg Opus or holds no audio.
    pub(super) fn opus(stem: &str, file: &SharedBytes) -> Option<Self> {
        let stream = OpusStream::open(file.clone())?;
        let mut track = Self {
            stem: stem.to_string(),
            sample_rate: opus_file::OPUS_SAMPLE_RATE,
            pcm: Vec::new(),
            pulled: 0,
            stream: Some(TrackStream::Opus {
                stream: Box::new(stream),
                piece: Vec::new(),
            }),
        };
        track.decode_next();
        if track.exhausted() {
            return None;
        }
        file.read_ahead();
        Some(track)
    }

    /// Every sample has been pulled.
    pub(crate) fn exhausted(&self) -> bool {
        self.pulled >= self.pcm.len()
    }

    /// Replace the pulled samples with the next decoded piece, leaving the
    /// track exhausted when the payload has none.
    fn decode_next(&mut self) {
        let Some(stream) = self.stream.as_mut() else {
            return;
        };
        self.pcm.clear();
        self.pulled = 0;
        match stream {
            TrackStream::Wav(stream) => {
                stream.piece.clear();
                let payload = &stream.file[stream.payload.clone()];
                if stream.cursor.decode_next(payload, &mut stream.piece) {
                    upmix_i16_to_f32_stereo(&mut self.pcm, &stream.piece, stream.channels);
                    return;
                }
            }
            TrackStream::Opus { stream, piece } => {
                piece.clear();
                if stream.decode_next(piece) {
                    upmix_i16_to_f32_stereo(&mut self.pcm, &piece[..], stream.channels());
                    return;
                }
            }
        }
        self.stream = None;
    }
}

impl Iterator for PreparedTrack {
    type Item = f32;

    /// Decodes the next piece as soon as the last decoded sample is pulled,
    /// so [`PreparedTrack::exhausted`] holds only at the true end.
    fn next(&mut self) -> Option<f32> {
        let sample = *self.pcm.get(self.pulled)?;
        self.pulled += 1;
        if self.exhausted() {
            self.decode_next();
        }
        Some(sample)
    }
}

impl std::fmt::Debug for PreparedTrack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedTrack")
            .field("stem", &self.stem)
            .field("sample_rate", &self.sample_rate)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Default)]
pub(crate) struct ThemeAction {
    pub(crate) stop_output: bool,
    pub(crate) start: Option<PreparedTrack>,
    /// `Audio__SetStreamPlayerVolumeTargetZero @ 0x004080C0`: glide the
    /// stream's own interp to zero.
    pub(crate) fade_out: bool,
}

impl ThemeAction {
    fn then(mut self, next: Self) -> Self {
        self.stop_output |= next.stop_output;
        if next.start.is_some() {
            self.start = next.start;
        }
        self.fade_out |= next.fade_out;
        self
    }
}

/// `Is_Allowed` player/scenario context (`g_PlayerPtr->HouseType->+0xBC`,
/// `g_GameMode`, `Scen+0x1254`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct ThemeAllowContext {
    /// Local player's side index; `None` when no player exists (shell).
    pub(crate) local_side: Option<i32>,
    /// `Some(scenario number)` only in campaign (`g_GameMode == 0`); skirmish
    /// (`g_GameMode != 0`) skips the `Scenario=` gate.
    pub(crate) campaign_scenario: Option<i32>,
}

/// Process-lifetime logical Theme owner.
/// Constructor720960 defaults: ThemeSlots keeps its -1 sentinels; repeat,
/// fading and shuffle start false.
#[derive(Debug)]
pub(crate) struct ThemeRuntime {
    catalog: Option<ThemeCatalog>,
    /// Player-supplied in-match BGM, indexed once from `musics/` at startup.
    /// `None` keeps the retail playlist exactly as gamemd drives it.
    custom_music: Option<Arc<CustomMusicLibrary>>,
    /// Set by the in-match frame tick, cleared on WOL-lobby entry. It gates
    /// the custom playlist to actual gameplay: the WOL lobby shares the same
    /// AUTO selection outlet and must stay on the retail playlist.
    custom_music_in_match: bool,
    /// Derived Side indices for the immutable catalog, rebuilt on every scenario
    /// bind. Unbound entries use -1; unknown explicit names cannot match a player.
    resolved_sides: Vec<i32>,
    slots: ThemeSlots,
    /// Signed +0x0C gate; derived from Options' stored f32, independent of
    /// the physical stream's separate gain. Ctor72096F initializes 255.
    score_volume: i32,
    /// +0x10 `IsScoreRepeat`.
    global_repeat: bool,
    /// +0x11 fading flag; the ramp itself is the stream's own interp.
    fading: bool,
    /// +0x12 `IsScoreShuffle`.
    shuffle: bool,
    /// Whether Start_Scenario owns the pending slot (scenario reset cancel).
    scenario_owns_pending: bool,
    allow_context: ThemeAllowContext,
}

impl Default for ThemeRuntime {
    fn default() -> Self {
        Self {
            catalog: None,
            custom_music: None,
            custom_music_in_match: false,
            resolved_sides: Vec::new(),
            slots: ThemeSlots::default(),
            score_volume: 255,
            global_repeat: false,
            fading: false,
            shuffle: false,
            scenario_owns_pending: false,
            allow_context: ThemeAllowContext::default(),
        }
    }
}

impl ThemeRuntime {
    /// Bind the player's indexed music once, before the first catalog load.
    /// `None` is the retail-default path; callers pass it when `music.ini` is
    /// absent, disabled, or the folder holds no loadable file.
    pub(crate) fn set_custom_music(&mut self, library: Option<Arc<CustomMusicLibrary>>) {
        self.custom_music = library;
    }

    /// Options5FA4A0/ReadFromINI5FAAE6/apply5FB251 derive this gate from
    /// the already stored, upper-clamped Options f32 times double255.0.
    /// The product is exact in f64 (at most 32 significand bits); reuse
    /// Math::ftol's signed64/low32 and masked-invalid conversion owner.
    /// Executed controls: tools/storage_oracle/sound_theme_metadata.
    pub(crate) fn set_score_volume(&mut self, stored_volume: f32) {
        self.set_volume(X87Chop53::ftol_f64_low_masked(
            f64::from(stored_volume) * 255.0,
        ));
    }

    /// ThemeSetVolume721290 clamps only the signed upper side.
    fn set_volume(&mut self, volume: i32) {
        self.score_volume = volume.min(255);
    }

    /// Catalog load `0x00720590` + scan `0x007207F0`, once per process, with
    /// the requested RA2 gameplay playlist extension appended afterwards.
    /// ReadINI, then Scan `0x007207F0` behind the gate every Theme entry
    /// point shares (an output device and no `-X…Q`).
    pub(crate) fn initialize_catalog(&mut self, assets: &AssetManager, gates: ThemeGates) {
        if self.catalog.is_none() {
            let catalog = ThemeCatalog::select(assets);
            let catalog = if gates.launcher_audio_available && !gates.startup_suppressed {
                catalog
            } else {
                catalog.without_scan()
            };
            self.resolved_sides = vec![-1; catalog.entries().len()];
            self.catalog = Some(catalog);
        }
    }

    pub(crate) fn catalog(&self) -> Option<&ThemeCatalog> {
        self.catalog.as_ref()
    }

    /// The catalog's `.opus` song stems ([`ThemeCatalog::opus_sounds`]), held
    /// apart from `self` by the song preparers.
    fn opus_sounds(&self) -> Arc<BTreeSet<String>> {
        self.catalog
            .as_ref()
            .map(|catalog| Arc::clone(catalog.opus_sounds()))
            .unwrap_or_default()
    }

    #[cfg(test)]
    fn with_entries(entries: Vec<ThemeEntry>) -> Self {
        Self {
            resolved_sides: vec![-1; entries.len()],
            catalog: Some(ThemeCatalog::from_entries_for_test(entries)),
            ..Default::default()
        }
    }

    pub(crate) fn entries(&self) -> &[ThemeEntry] {
        self.catalog.as_ref().map_or(&[], ThemeCatalog::entries)
    }

    #[cfg(test)]
    pub(crate) fn slots(&self) -> ThemeSlots {
        self.slots
    }

    /// ThemeSave721010 writes +4 then +8. The active output slot and stream
    /// position are process state, not part of the native eight-byte record.
    pub(crate) fn saved_slots(&self) -> [i32; 2] {
        [self.slots.retained, self.slots.pending]
    }

    /// ThemeLoad721040, reached by LoadContent67F79A. InGameMusic gates both
    /// Play(saved +4) and Queue(saved +8). Reuse those same owners and observe
    /// the physical output after Play before Queue decides whether to fade.
    /// Native controls: tools/storage_oracle/sound_theme_metadata.
    pub(crate) fn restore_saved_slots(
        &mut self,
        saved: [i32; 2],
        in_game_music: bool,
        assets: &AssetManager,
        gates: ThemeGates,
        physical: MusicOutputState,
        mut apply_output: impl FnMut(ThemeAction) -> MusicOutputState,
    ) {
        if !in_game_music {
            return;
        }
        let opus = self.opus_sounds();
        let mut prepare = |stem: &str| prepare_track(stem, assets, &opus);
        let played = self.play_song(saved[0], gates, physical, &mut prepare);
        let physical = apply_output(played);
        let queued = self.queue_song(saved[1], gates, physical);
        apply_output(queued);
    }

    /// Native current query: retained (+4), or pending (+8) when retained is
    /// -1. B8 `6B65CE`, `6B67F8`, `6B6918`; launcher zero-volume `55FBE5`.
    pub(crate) fn current_song(&self) -> i32 {
        if self.slots.retained == THEME_NONE {
            self.slots.pending
        } else {
            self.slots.retained
        }
    }

    /// `OptionsClass__ReadFromINI @ 0x005FA620` writes `IsScoreRepeat` to
    /// `0x00A83D20` (@ `0x005FAB1C`) and `IsScoreShuffle` to `0x00A83D22`
    /// (@ `0x005FAB5B`).
    pub(crate) fn set_score_options(&mut self, repeat: bool, shuffle: bool) {
        self.global_repeat = repeat;
        self.shuffle = shuffle;
    }

    /// Start_Scenario-time context: pin the local player's side for
    /// `Is_Allowed`. Main RNG lifetime belongs to the caller, not Theme.
    pub(crate) fn begin_scenario(
        &mut self,
        context: ThemeAllowContext,
        resolve_side: impl Fn(&str) -> Option<i32>,
    ) {
        // A real match is running; the shared AUTO outlet now belongs to
        // in-match BGM, so the player's custom playlist may take part. WOL
        // lobby entry clears this again without rebinding the catalog.
        self.custom_music_in_match = true;
        self.allow_context = context;
        self.resolved_sides = self
            .entries()
            .iter()
            .map(|entry| match entry.side_name.as_deref() {
                None => -1,
                Some(name) => resolve_side(name).unwrap_or(i32::MAX),
            })
            .collect();
    }

    fn admitted(&self, gates: ThemeGates) -> bool {
        self.catalog.is_some() && gates.launcher_audio_available && !gates.startup_suppressed
    }

    /// Delegate every caller to the shared ThemeClass::From_Name721210 owner.
    #[expect(clippy::wrong_self_convention, reason = "native ThemeClass::From_Name")]
    pub(crate) fn from_name(&self, name: &str) -> i32 {
        self.catalog
            .as_ref()
            .map_or(THEME_NONE, |catalog| catalog.from_name(name))
    }

    /// Resolve a playlist index, including VERA's custom tracks appended past
    /// the retail catalog. Retail indices are unchanged; a virtual index maps
    /// to `custom_music[index - catalog_len]`.
    fn entry(&self, index: i32) -> Option<&ThemeEntry> {
        let retail_len = self
            .catalog
            .as_ref()
            .map_or(0, |catalog| catalog.entries().len()) as i32;
        if index < retail_len {
            return self.catalog.as_ref()?.entry(index);
        }
        let custom = self.custom_music.as_ref()?;
        usize::try_from(index - retail_len)
            .ok()
            .and_then(|offset| custom.entry(offset))
    }

    /// Resolved side for an admitted index. Custom tracks have no `Side=`, so
    /// they match every side just like a retail entry with `Side=-1`.
    fn resolved_side(&self, index: i32) -> i32 {
        self.resolved_sides
            .get(index as usize)
            .copied()
            .unwrap_or(-1)
    }

    fn entry_repeats(&self, index: i32) -> bool {
        self.entry(index).is_some_and(|entry| entry.repeat)
    }

    /// `ThemeClass__Is_Allowed @ 0x00721140`.
    pub(crate) fn is_allowed(&self, index: i32) -> bool {
        if index == THEME_HOLD || index == THEME_AUTO {
            return true;
        }
        // `idx >= count` (unsigned compare, so -1 too) is denied.
        let Some(entry) = self.entry(index) else {
            return false;
        };
        if !entry.available || !entry.normal {
            return false;
        }
        // entry() admitted a nonnegative index; custom indices fall outside
        // the retail-side projection and keep the constructor's any-side -1.
        let side = self.resolved_side(index);
        if let Some(local_side) = self.allow_context.local_side
            && side != -1
            && local_side != side
        {
            return false;
        }
        if let Some(scenario) = self.allow_context.campaign_scenario
            && scenario < entry.scenario
        {
            return false;
        }
        true
    }

    /// `ThemeClass__Next_Song @ 0x00720A80`: `0x00720AB5` draws inclusive
    /// `[lo, hi - 1]` from Main `0x00886B88`. Borrow the caller's draw so
    /// Sound, Vox and Theme (`AudioSystem::Pump 0x00406F70`) share one cursor.
    ///
    /// With retail-only playlists `lo=0, hi=catalog_len`, byte-for-byte the
    /// native draw. VERA's in-match custom music widens the same space: append
    /// keeps `lo=0`, exclusive raises `lo` to the first virtual index. Custom
    /// entries carry the same allowed/available/repeat flags as retail ones,
    /// so the selection rule, rejection budget and shared RNG are reused.
    fn next_song_in(
        &self,
        prev: i32,
        lo: i32,
        hi: i32,
        draw_main: &mut impl FnMut(i32, i32) -> i32,
    ) -> i32 {
        let count = hi - lo;
        if prev >= lo && (self.entry_repeats(prev) || self.global_repeat) {
            return prev;
        }
        if self.shuffle {
            let mut tries = 0u32;
            let mut draw;
            loop {
                draw = draw_main(lo, hi - 1);
                tries += 1;
                if tries >= SHUFFLE_TRIES {
                    break;
                }
                if draw != prev && self.is_allowed(draw) {
                    break;
                }
            }
            return if tries == SHUFFLE_TRIES { lo } else { draw };
        }
        let mut index = prev;
        let mut probes = count + 1;
        loop {
            index += 1;
            if index >= hi {
                index = lo;
            }
            probes -= 1;
            if probes == 0 {
                return lo;
            }
            if self.is_allowed(index) {
                return index;
            }
        }
    }

    /// Playlist bounds for in-match random selection. The retail catalog is
    /// `[0, retail_len)`; indexed custom music, when enabled, is appended as
    /// `[retail_len, retail_len + custom_len)`. Only the explicit exclusive
    /// switch removes the retail half. A missing/empty library is the exact
    /// native range, so all other scenes and stock play are untouched.
    fn in_match_playlist(&self) -> (i32, i32) {
        let retail_len = self
            .catalog
            .as_ref()
            .map_or(0, |catalog| catalog.entries().len()) as i32;
        let Some(custom) = self
            .custom_music
            .as_ref()
            .filter(|_| self.custom_music_in_match)
        else {
            return (0, retail_len);
        };
        if custom.exclusive() {
            (retail_len, retail_len + custom.len() as i32)
        } else {
            (0, retail_len + custom.len() as i32)
        }
    }

    fn next_song(&self, prev: i32, draw_main: &mut impl FnMut(i32, i32) -> i32) -> i32 {
        let (lo, hi) = self.in_match_playlist();
        self.next_song_in(prev, lo, hi, draw_main)
    }

    pub(crate) fn play_track(
        &mut self,
        track_name: &str,
        assets: &AssetManager,
        gates: ThemeGates,
        physical: MusicOutputState,
    ) -> ThemeAction {
        self.initialize_catalog(assets, gates);
        let index = self.from_name(track_name);
        let opus = self.opus_sounds();
        let mut prepare = |stem: &str| prepare_track(stem, assets, &opus);
        self.play_song(index, gates, physical, &mut prepare)
    }

    /// ReadTheme4758F0's name/default tail after the production ReadString128.
    /// A nonempty unknown name becomes-1; only missing/empty keeps the default.
    fn read_theme_name(&self, name: Option<&str>, default: i32) -> i32 {
        name.filter(|name| !name.is_empty())
            .map_or(default, |name| self.from_name(name))
    }

    /// Installed Ares1002FB80/1002FC20: ordered Side then Country, or one
    /// campaign Basic name. Exactly-2 retains retail LOADING; unknown-1 must
    /// reach the same Play_Song owner. Native: rules_oracle/ares_loading_themes.
    pub(crate) fn play_ares_loading_theme<'a>(
        &mut self,
        names: impl IntoIterator<Item = Option<&'a str>>,
        assets: &AssetManager,
        gates: ThemeGates,
        physical: MusicOutputState,
    ) -> ThemeAction {
        self.initialize_catalog(assets, gates);
        let selected = names
            .into_iter()
            .fold(THEME_AUTO, |prior, name| self.read_theme_name(name, prior));
        let selected = if selected == THEME_AUTO {
            self.from_name("LOADING")
        } else {
            selected
        };
        let opus = self.opus_sounds();
        let mut prepare = |stem: &str| prepare_track(stem, assets, &opus);
        self.play_song(selected, gates, physical, &mut prepare)
    }

    /// `Main__PrepareSession @ 0x0052D9A0`: `Play(From_Name("INTRO"))`.
    pub(crate) fn play_menu_theme(
        &mut self,
        assets: &AssetManager,
        gates: ThemeGates,
        physical: MusicOutputState,
    ) -> ThemeAction {
        self.play_track(MENU_THEME_SECTION, assets, gates, physical)
    }

    /// `ScenarioClass__Start_Scenario @ 0x00683AB0` after `Read_Scenario`:
    /// `Scen+0x1C70 == -1` (no resolvable `[Basic] Theme=`) → `Stop(fade=1)`;
    /// else `Queue_Song(index)`. `[Basic] Theme=` resolves through
    /// `0x004758F0` = `From_Name` of the read string.
    pub(crate) fn request_scenario_theme(
        &mut self,
        requested_section: Option<&str>,
        assets: &AssetManager,
        gates: ThemeGates,
        physical: MusicOutputState,
    ) -> ThemeAction {
        self.initialize_catalog(assets, gates);
        let index = self.read_theme_name(requested_section.map(str::trim), THEME_NONE);
        let admitted = self.admitted(gates);
        let action = if index == THEME_NONE {
            self.stop(gates, true, physical)
        } else {
            self.queue_song(index, gates, physical)
        };
        self.scenario_owns_pending = admitted;
        action
    }

    /// `Main_Tick @ 0x0055D360` head while a scenario runs: `cur = retained,
    /// or pending when retained == -1`; `InGameMusic == 0 && cur != -3` →
    /// `Stop(1)` + `Queue(-3)`; else `cur == -1` → `Queue(-2)`.
    pub(crate) fn main_tick(
        &mut self,
        in_game_music: bool,
        gates: ThemeGates,
        physical: MusicOutputState,
    ) -> ThemeAction {
        if !self.admitted(gates) || !physical.stream_exists() {
            return ThemeAction::default();
        }
        let current = self.current_song();
        if !in_game_music {
            if current != THEME_HOLD {
                let stopped = self.stop(gates, true, physical);
                let physical = physical.after(&stopped);
                return stopped.then(self.queue_song(THEME_HOLD, gates, physical));
            }
            ThemeAction::default()
        } else if current == THEME_NONE {
            self.queue_song(THEME_AUTO, gates, physical)
        } else {
            ThemeAction::default()
        }
    }

    /// `WOL_Main` entry (`0x0077B2D7..0x0077B31D`): with INTRO current,
    /// `Queue(-3)`; the score shuffle flag `[0x00A83D22]` is saved and forced
    /// on; then the lobby-music rule `0x0077E110`: with `LobMusic`, when no
    /// stream plays (`Still_Playing` `0x00720FD0`) or INTRO is still current,
    /// `Stop(0)` and `Queue(-2)` (Theme AI then shuffles the next track);
    /// without it, `Queue(-3)`. Returns the shuffle flag to restore on leaving.
    pub(crate) fn enter_wol_lobby(
        &mut self,
        lobby_music: bool,
        gates: ThemeGates,
        physical: MusicOutputState,
    ) -> (ThemeAction, bool) {
        // Lobby randomization shares the AUTO outlet; keep it on the retail
        // playlist even when a match's custom music was active.
        self.custom_music_in_match = false;
        let intro = self.from_name(MENU_THEME_SECTION);
        let mut action = ThemeAction::default();
        let mut physical = physical;
        if self.current_song() == intro {
            let queued = self.queue_song(THEME_HOLD, gates, physical);
            physical = physical.after(&queued);
            action = action.then(queued);
        }
        let saved_shuffle = std::mem::replace(&mut self.shuffle, true);
        action = action.then(self.wol_lobby_music_rule(lobby_music, gates, physical));
        (action, saved_shuffle)
    }

    /// The music half of `0x0077E110`, also WOL Options' Play Music preview
    /// (`0x0078EBC0` case `0x5F8`): with lobby music, `Stop(0)` and
    /// `Queue(-2)` when no stream plays or INTRO (current, else pending) is
    /// still the song; otherwise the current song stays. Without it,
    /// `Queue(-3)`.
    pub(crate) fn wol_lobby_music_rule(
        &mut self,
        lobby_music: bool,
        gates: ThemeGates,
        physical: MusicOutputState,
    ) -> ThemeAction {
        let mut action = ThemeAction::default();
        if lobby_music {
            let intro = self.from_name(MENU_THEME_SECTION);
            let (playing, settled) = self.still_playing(physical);
            let physical = physical.after(&settled);
            action = action.then(settled);
            if !playing || self.current_song() == intro {
                let stopped = self.stop(gates, false, physical);
                let physical = physical.after(&stopped);
                action = action.then(stopped);
                action = action.then(self.queue_song(THEME_AUTO, gates, physical));
            }
        } else {
            action = action.then(self.queue_song(THEME_HOLD, gates, physical));
        }
        action
    }

    /// Every `WOL_Main` exit restores the saved shuffle flag
    /// (`0x0077B549`, `0x0077B56D`, `0x0077B59C`, ...); the menu then plays
    /// INTRO again.
    pub(crate) fn leave_wol_lobby(&mut self, saved_shuffle: bool) {
        self.shuffle = saved_shuffle;
    }

    /// `Still_Playing @ 0x00720FD0..0x00721005`, also inlined in
    /// Queue/Stop/Play/AI. A fade is complete once the stream's own interp
    /// stops moving (`0x00720FE1`); it stops the stream (`0x00720FED`) before
    /// querying playback and does not clear Theme's fading flag. Play clears
    /// it later at720C6D. Return the resulting observation with the deferred output
    /// action so callers cannot reuse a stale Playing observation after Stop.
    pub(crate) fn still_playing(&self, physical: MusicOutputState) -> (bool, ThemeAction) {
        let mut action = ThemeAction::default();
        if physical.stream_exists() && self.fading && physical != MusicOutputState::Ramping {
            action.stop_output = true;
            return (false, action);
        }
        (physical.playing(), action)
    }

    fn start_fade(&mut self) -> ThemeAction {
        self.fading = true;
        // Queue720B20 / Stop720EA0 ->4080C0 ->407170 retargets the
        // existing ramp; SetTarget only restamps an interpolator at rest, so
        // repeated requests do not restart a fade already in flight.
        // Executed history: trigger_action_values --music-theme.
        ThemeAction {
            fade_out: true,
            ..Default::default()
        }
    }

    /// `ThemeClass__Queue_Song @ 0x00720B20`.
    pub(crate) fn queue_song(
        &mut self,
        index: i32,
        gates: ThemeGates,
        physical: MusicOutputState,
    ) -> ThemeAction {
        if !self.admitted(gates) {
            return ThemeAction::default();
        }
        self.slots.pending = index;
        self.scenario_owns_pending = false;
        let mut action = ThemeAction::default();
        if index != THEME_NONE
            && index != THEME_AUTO
            && index != self.slots.retained
            && physical.stream_exists()
        {
            let playing;
            (playing, action) = self.still_playing(physical);
            if playing {
                action = action.then(self.start_fade());
            }
        }
        action
    }

    /// Launcher `55FBE5..55FC06` and B8 `6B6918..6B6939` ScoreVolume zero:
    /// `Queue(retained, else pending)` followed immediately by `Stop(0)`.
    pub(crate) fn queue_then_stop_score_zero(
        &mut self,
        gates: ThemeGates,
        physical: MusicOutputState,
    ) -> ThemeAction {
        if !self.admitted(gates) {
            return ThemeAction::default();
        }
        let request = self.current_song();
        let queued = self.queue_song(request, gates, physical);
        let physical = physical.after(&queued);
        queued.then(self.stop(gates, false, physical))
    }

    /// B8 Play `6B67B1..6B6828`: an admitted list identity different from
    /// retained-or-pending requests Stop(1), then Queue(index). The app owns
    /// the preceding Options.IsScore=true write; Theme never owns the profile.
    pub(crate) fn play_selection(
        &mut self,
        index: i32,
        gates: ThemeGates,
        physical: MusicOutputState,
    ) -> ThemeAction {
        if !self.admitted(gates)
            || index < 0
            || !self.is_allowed(index)
            || self.current_song() == index
        {
            return ThemeAction::default();
        }
        let stopped = self.stop(gates, true, physical);
        let physical = physical.after(&stopped);
        stopped.then(self.queue_song(index, gates, physical))
    }

    /// B8 Stop `6B69C8..6B69E5`: fade the stream, then queue the hold sentinel.
    /// The app applies the following Options.IsScore=false write separately.
    pub(crate) fn stop_selection(
        &mut self,
        gates: ThemeGates,
        physical: MusicOutputState,
    ) -> ThemeAction {
        let stopped = self.stop(gates, true, physical);
        let physical = physical.after(&stopped);
        stopped.then(self.queue_song(THEME_HOLD, gates, physical))
    }

    /// `ThemeClass__Stop @ 0x00720EA0`. `fade` while playing starts the
    /// 1000 ms ramp and marks fading; every path clears all three slots. The
    /// immediate path (`fade == 0`, or nothing playing) only issues
    /// `StreamPlayer__Stop` and leaves `+0x11` as it stands — `Play_Song`
    /// clears it — so a stale flag survives here too; its only later effect is
    /// redundant stop/scale-reset actions from `still_playing`.
    pub(crate) fn stop(
        &mut self,
        gates: ThemeGates,
        fade: bool,
        physical: MusicOutputState,
    ) -> ThemeAction {
        if !self.admitted(gates) || self.slots.active == THEME_NONE {
            return ThemeAction::default();
        }
        let mut action = ThemeAction::default();
        if fade && physical.stream_exists() {
            let playing;
            (playing, action) = self.still_playing(physical);
            if playing {
                action = action.then(self.start_fade());
                self.slots = ThemeSlots::default();
                self.scenario_owns_pending = false;
                return action;
            }
        }
        self.slots = ThemeSlots::default();
        self.scenario_owns_pending = false;
        action.stop_output = true;
        action
    }

    /// Cancel only Start_Scenario's queued ownership during scenario reset.
    /// Active and retained identities remain owned by Theme. VERA-internal
    /// (native has no cancel): a fade in flight runs on in the stream's own
    /// interp and stops the stream when it ends, as it would natively.
    pub(crate) fn cancel_scenario_theme_request(&mut self) {
        if self.scenario_owns_pending {
            self.slots.pending = THEME_NONE;
        }
        self.scenario_owns_pending = false;
    }

    pub(crate) fn update(
        &mut self,
        assets: &AssetManager,
        gates: ThemeGates,
        physical: MusicOutputState,
        draw_main: &mut impl FnMut(i32, i32) -> i32,
    ) -> ThemeAction {
        self.initialize_catalog(assets, gates);
        let custom = self.custom_music.clone();
        let opus = self.opus_sounds();
        let mut prepare = |stem: &str| {
            if let Some(rest) = stem.strip_prefix(crate::audio::custom_music::CUSTOM_STEM_PREFIX)
                && let Ok(index) = rest.parse::<usize>()
                && let Some((bytes, is_opus)) =
                    custom.as_ref().and_then(|library| library.file_at(index))
            {
                return prepare_file(stem, bytes, is_opus);
            }
            prepare_track(stem, assets, &opus)
        };
        self.ai(gates, physical, &mut prepare, draw_main)
    }

    /// `ThemeClass__AI @ 0x007209D0`. Signed volume gate7209FF precedes
    /// stream/fade/pending/RNG work. An absent stream still consumes pending
    /// when the common device gate admits this owner and volume is positive.
    fn ai(
        &mut self,
        gates: ThemeGates,
        physical: MusicOutputState,
        prepare: &mut impl FnMut(&str) -> Option<PreparedTrack>,
        draw_main: &mut impl FnMut(i32, i32) -> i32,
    ) -> ThemeAction {
        if !self.admitted(gates) || self.score_volume <= 0 {
            return ThemeAction::default();
        }
        let (playing, mut action) = self.still_playing(physical);
        if playing {
            return action;
        }

        let pending = self.slots.pending;
        if pending == THEME_NONE || pending == THEME_HOLD {
            return action;
        }
        self.scenario_owns_pending = false;
        let index = if pending == THEME_AUTO {
            self.next_song(self.slots.retained, draw_main)
        } else {
            pending
        };
        // A released source is idle; an absent or held stream stays as it
        // is. Play's retained/pending writes still run without decoding
        // physical audio.
        let physical = match physical {
            MusicOutputState::Unavailable | MusicOutputState::Held => physical,
            _ => MusicOutputState::Idle,
        };
        action = action.then(self.play_song(index, gates, physical, prepare));
        // AI unconditionally restores -2 after attempting Play.
        self.slots.pending = THEME_AUTO;
        action
    }

    /// `ThemeClass__Play_Song @ 0x00720BB0`; ordinary loaded-song controls
    /// execute the body in tools/storage_oracle/sound_theme_metadata. Its
    /// no-disc branch (`0x00720CB7`) cannot run: the disc query `0x004790A0`
    /// jumps to `0x004A80D0`, `MOV EAX,2; RET`, and `-CD` makes it 0.
    fn play_song(
        &mut self,
        index: i32,
        gates: ThemeGates,
        physical: MusicOutputState,
        prepare: &mut impl FnMut(&str) -> Option<PreparedTrack>,
    ) -> ThemeAction {
        if !self.admitted(gates) {
            return ThemeAction::default();
        }
        let mut action = ThemeAction::default();
        if physical.stream_exists() {
            let playing;
            (playing, action) = self.still_playing(physical);
            if playing && self.slots.retained == index {
                return action;
            }
        }
        // Inline Stop(0).
        if self.slots.active != THEME_NONE {
            self.slots = ThemeSlots::default();
            action.stop_output = true;
        }
        self.fading = false;
        if index == THEME_NONE || index == THEME_HOLD {
            return action;
        }
        // Signed volume720C8E is checked after same-song admission, inline
        // Stop and sentinels. A muted request only replaces Pending.
        if index >= 0 && self.score_volume > 0 {
            self.slots.retained = index;
            if physical == MusicOutputState::Held {
                // PlayFile does nothing on a held stream; Play still writes
                // active (`0x00720CF2`/`0x00720D07`), so Theme AI moves on
                // through the list each pass while the paused song waits.
                self.slots.active = index;
            } else if physical.stream_exists() {
                let stem = self.entry(index).map(|entry| entry.sound.clone());
                match stem.as_deref().and_then(prepare) {
                    Some(prepared) => {
                        action.start = Some(prepared);
                        self.slots.active = index;
                    }
                    None => {
                        // PlayFile's failure is ignored (`0x00720CF2`):
                        // active is the index while nothing streams.
                        self.slots.active = index;
                    }
                }
            } else {
                self.slots.active = THEME_NONE;
            }
            if !self.global_repeat && !self.entry_repeats(index) {
                return action;
            }
        }
        // This pending request is Play's own, whatever a scenario queued
        // before it: a muted Play(LOADING) must outlive the scenario reset.
        self.slots.pending = index;
        self.scenario_owns_pending = false;
        action
    }
}

/// Resolve a track for optional physical submission; a WAV song decodes only
/// its first piece here (see [`PreparedTrack`]).
///
/// VERA: a stem the catalog scan found a `<stem>.opus` for (`opus`, see
/// [`ThemeCatalog::opus_sounds`]) plays that file. Retail catalogs find none,
/// so the set is empty and the WAV/AUD lookups below run as they always did.
fn prepare_track(
    track_name: &str,
    assets: &AssetManager,
    opus: &BTreeSet<String>,
) -> Option<PreparedTrack> {
    if !opus.is_empty()
        && opus.contains(&track_name.to_ascii_lowercase())
        && let Some(file) = assets.get_shared(&opus_file::override_name(track_name))
        && let Some(track) = PreparedTrack::opus(track_name, &file)
    {
        return Some(track);
    }
    for filename in [format!("{track_name}.wav"), format!("{track_name}.aud")] {
        let Some(file) = assets.get_shared(&filename) else {
            continue;
        };
        if let Some(track) = prepare_bytes(track_name, &file) {
            return Some(track);
        }
    }
    if first_report_of_missing_track(track_name) {
        log::warn!("Music track not found: resolved='{track_name}'");
    }
    None
}

/// Whether a file's bytes decode through the same path the engine plays
/// them with ([`prepare_file`]). `custom_music::load` calls this so only
/// indexed, playable files enter the custom playlist; a non-audio file in
/// `musics/` is silently skipped.
pub(crate) fn track_bytes_loadable(bytes: &SharedBytes, opus: bool) -> bool {
    prepare_file("", bytes, opus).is_some()
}

/// The first piece of a player's music file: Ogg Opus for a `.opus` file
/// (VERA), else WAV or AUD as [`prepare_bytes`] reads them.
fn prepare_file(track_name: &str, file: &SharedBytes, opus: bool) -> Option<PreparedTrack> {
    if opus {
        PreparedTrack::opus(track_name, file)
    } else {
        prepare_bytes(track_name, file)
    }
}

/// Decode the first piece of a WAV or AUD payload. Shared by archive-backed
/// retail tracks and player-supplied files so both use one decoder path.
fn prepare_bytes(track_name: &str, file: &SharedBytes) -> Option<PreparedTrack> {
    if let Some(track) = PreparedTrack::streamed(track_name, file) {
        return Some(track);
    }
    let (header, samples) = aud_file::decode_aud(file)?;
    if samples.is_empty() || header.sample_rate == 0 {
        return None;
    }
    let mut stereo = Vec::new();
    upmix_i16_to_f32_stereo(&mut stereo, &samples, header.channels());
    Some(PreparedTrack::decoded(
        track_name.to_string(),
        stereo,
        u32::from(header.sample_rate),
    ))
}

/// Whether `track_name`'s absence is new to the log. A repeating theme whose
/// file is missing retries every frame, as gamemd does (`0x00720CF2` ignores
/// the failed play); one warning per track keeps that out of the log. The
/// list is process-wide, like the log it guards.
fn first_report_of_missing_track(track_name: &str) -> bool {
    static REPORTED: std::sync::Mutex<std::collections::BTreeSet<String>> =
        std::sync::Mutex::new(std::collections::BTreeSet::new());
    REPORTED
        .lock()
        .is_ok_and(|mut reported| reported.insert(track_name.to_ascii_lowercase()))
}

#[cfg(all(test, tests_audio))]
mod missing_track_tests {
    use super::first_report_of_missing_track;

    #[test]
    fn a_missing_track_is_reported_once() {
        assert!(first_report_of_missing_track("vera_test_absent_track"));
        assert!(!first_report_of_missing_track("vera_test_absent_track"));
        assert!(!first_report_of_missing_track("VERA_TEST_ABSENT_TRACK"));
    }
}

#[cfg(all(test, tests_audio))]
mod tests {
    use super::*;

    const STOCK_SHAPED: &str = "[Themes]\n1=INTRO\n2=;Grinder\n14=SCORE\n15=LOADING\n\
        16=CREDITS\n17=RA2Options\n19=\n21=BrainFreeze\n22=Drok\n23=Deceiver\n24=PhatAttack\n\
        [INTRO]\nName=THEME:Intro\nSound=Drok\nNormal=no\nRepeat=yes\n\
        [LOADING]\nSound=Bully\nNormal=no\nRepeat=yes\n\
        [CREDITS]\nSound=OptionX\nNormal=no\nRepeat=yes\n\
        [SCORE]\nSound=ScoreX\nNormal=no\nRepeat=yes\n\
        [BrainFreeze]\nSound=BrainFre\nNormal=yes\n\
        [Drok]\nSound=Drok\nNormal=yes\n\
        [Deceiver]\nSound=$Deceiver\nNormal=yes\nSide=Soviet\n\
        [PhatAttack]\nSound=PhatAtta\nNormal=yes\nScenario=3\n";

    fn gates(enabled: bool) -> ThemeGates {
        ThemeGates {
            launcher_audio_available: enabled,
            startup_suppressed: false,
        }
    }

    fn stock_runtime() -> ThemeRuntime {
        let mut entries = catalog_from_ini(&IniFile::from_str(STOCK_SHAPED));
        for entry in &mut entries {
            entry.available = !entry.sound.is_empty();
        }
        ThemeRuntime::with_entries(entries)
    }

    fn prepared(stem: &str) -> Option<PreparedTrack> {
        Some(PreparedTrack::decoded(
            stem.to_string(),
            vec![0.0, 0.0],
            22_050,
        ))
    }

    fn no_draw(_low: i32, _high: i32) -> i32 {
        panic!("this Theme path must not draw Main")
    }

    #[test]
    fn wol_music_rule_keeps_a_playing_song_and_holds_without_lobby_music() {
        // 0x0077E110 and WOL Options' Play Music preview (0x0078EBC0 0x5F8).
        let mut theme = stock_runtime();
        let mut ok = |stem: &str| prepared(stem);
        theme.play_song(1, gates(true), MusicOutputState::Idle, &mut ok);
        let action = theme.wol_lobby_music_rule(true, gates(true), MusicOutputState::Playing);
        assert!(!action.stop_output, "a playing non-INTRO song stays");
        assert_eq!(theme.current_song(), 1);
        let action = theme.wol_lobby_music_rule(false, gates(true), MusicOutputState::Playing);
        assert!(!action.stop_output);
        assert_eq!(theme.slots().pending, THEME_HOLD, "Queue(-3)");
        // Checked again while the song still plays and Queue(-3)'s fade is
        // still moving: nothing changes.
        theme.wol_lobby_music_rule(true, gates(true), MusicOutputState::Ramping);
        assert_eq!(theme.current_song(), 1);
        // No stream plays: Stop(0), then Queue(-2).
        let action = theme.wol_lobby_music_rule(true, gates(true), MusicOutputState::Idle);
        assert!(action.stop_output);
        assert_eq!(theme.slots().pending, THEME_AUTO);
    }

    /// VERA: with no THEME.MIX, a theme's `<Sound>.opus` makes the entry
    /// available (and present to the install check) and streams at 48 kHz; a
    /// theme with neither file stays unavailable as before.
    #[test]
    fn an_opus_song_stands_in_for_its_missing_wav() {
        let dir = crate::assets::asset_manager::test_support::TestDirectory::new("theme-opus");
        std::fs::write(
            dir.path().join("thememd.ini"),
            "[Themes]\n1=Drok\n2=Bully\n[Drok]\nSound=Drok\n[Bully]\nSound=Bully\n",
        )
        .expect("write thememd.ini");
        let opus = crate::test_fixture::bytes("tests/fixtures/audio/sine440.opus");
        std::fs::write(dir.path().join("drok.opus"), opus).expect("write opus");
        let assets = AssetManager::from_loose_root_for_test(dir.path());
        let mut theme = ThemeRuntime::default();
        theme.initialize_catalog(&assets, gates(true));
        let available: Vec<bool> = theme.entries().iter().map(|e| e.available).collect();
        assert_eq!(available, [true, false]);
        assert_eq!(
            missing_install_music(&assets),
            ["Bully.wav: music track unavailable"]
        );

        let opus = theme.opus_sounds();
        let mut track = prepare_track("Drok", &assets, &opus).expect("opus song prepares");
        assert_eq!(track.sample_rate, 48_000);
        assert_eq!(
            track.by_ref().count(),
            9_600 * 2,
            "mono upmixed, streamed through"
        );
        assert!(prepare_track("Bully", &assets, &opus).is_none());
    }

    #[test]
    fn start_scenario_hand_off_loading_then_fade_then_first_allowed() {
        let mut theme = stock_runtime();
        let mut ok = prepared;
        // Shell: INTRO playing (Play sets pending = INTRO because Repeat=yes).
        let action = theme.play_song(0, gates(true), MusicOutputState::Idle, &mut ok);
        assert_eq!(action.start.as_ref().map(|p| p.stem.as_str()), Some("Drok"));
        assert_eq!(
            theme.slots(),
            ThemeSlots {
                active: 0,
                retained: 0,
                pending: 0
            }
        );

        // Start_Scenario: Play(From_Name("LOADING")) hard-replaces INTRO.
        let loading = theme.from_name("LOADING");
        let action = theme.play_song(loading, gates(true), MusicOutputState::Playing, &mut ok);
        assert!(action.stop_output);
        assert_eq!(
            action.start.as_ref().map(|p| p.stem.as_str()),
            Some("Bully")
        );
        assert_eq!(
            theme.slots(),
            ThemeSlots {
                active: 2,
                retained: 2,
                pending: 2
            }
        );

        // Map without [Basic] Theme= -> Stop(fade=1): fading, slots cleared.
        let action = theme.stop(gates(true), true, MusicOutputState::Playing);
        assert!(!action.stop_output && action.fade_out);
        assert!(theme.fading);
        assert_eq!(theme.slots(), ThemeSlots::default());

        // Main_Tick: nothing retained -> Queue(-2) (no fade for -2).
        theme.main_tick(true, gates(true), MusicOutputState::Playing);
        assert_eq!(theme.slots().pending, THEME_AUTO);

        // AI waits while the stream's own interp is still moving.
        let action = theme.ai(
            gates(true),
            MusicOutputState::Ramping,
            &mut ok,
            &mut no_draw,
        );
        assert!(!action.stop_output && action.start.is_none());

        // Fade reached target: stop the stream, Next_Song(-1) = BrainFreeze.
        let action = theme.ai(
            gates(true),
            MusicOutputState::Playing,
            &mut ok,
            &mut no_draw,
        );
        assert!(action.stop_output);
        assert_eq!(
            action.start.as_ref().map(|p| p.stem.as_str()),
            Some("BrainFre")
        );
        assert_eq!(
            theme.slots(),
            ThemeSlots {
                active: 5,
                retained: 5,
                pending: THEME_AUTO
            }
        );
        assert!(!theme.fading);

        // Natural end -> next cyclic track (Drok entry, index 6, not INTRO).
        let action = theme.ai(
            gates(true),
            MusicOutputState::Finished,
            &mut ok,
            &mut no_draw,
        );
        assert_eq!(action.start.as_ref().map(|p| p.stem.as_str()), Some("Drok"));
        assert_eq!(
            theme.slots(),
            ThemeSlots {
                active: 6,
                retained: 6,
                pending: THEME_AUTO
            }
        );
    }

    #[test]
    fn ai_ignores_none_hold_and_device_gate_and_restores_auto_after_failure() {
        let mut theme = stock_runtime();
        let mut ok = prepared;
        theme.slots = ThemeSlots {
            active: 5,
            retained: 5,
            pending: THEME_NONE,
        };
        theme.ai(
            gates(true),
            MusicOutputState::Finished,
            &mut ok,
            &mut no_draw,
        );
        assert_eq!(
            theme.slots(),
            ThemeSlots {
                active: 5,
                retained: 5,
                pending: THEME_NONE
            }
        );
        theme.slots.pending = THEME_HOLD;
        theme.ai(
            gates(true),
            MusicOutputState::Finished,
            &mut ok,
            &mut no_draw,
        );
        assert_eq!(theme.slots().pending, THEME_HOLD);
        theme.slots.pending = THEME_AUTO;
        theme.ai(
            gates(false),
            MusicOutputState::Unavailable,
            &mut ok,
            &mut no_draw,
        );
        assert_eq!(
            theme.slots(),
            ThemeSlots {
                active: 5,
                retained: 5,
                pending: THEME_AUTO
            }
        );

        let mut missing = |_stem: &str| None;
        theme.ai(
            gates(true),
            MusicOutputState::Finished,
            &mut missing,
            &mut no_draw,
        );
        // Play_Song ignores PlayFile's failure (`0x00720CF2`).
        assert_eq!(
            theme.slots(),
            ThemeSlots {
                active: 6,
                retained: 6,
                pending: THEME_AUTO
            }
        );
    }

}
