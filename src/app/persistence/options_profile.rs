//! Process-owned retail Options/Video/Audio profile transaction.
//!
//! This module translates the active-YR `OptionsClass` profile boundary into
//! one ordinary Rust value. It owns exact defaults, typed `VERA.INI` loading,
//! separate game-pair resolution and frontend selection, native-shaped formatting, and the one-read /
//! one-write preservation-safe commit. Runtime consumers remain in their
//! existing app, presentation, and audio owners.

use std::io;
use std::path::Path;

use crate::app::frontend::startup_options::{RetailStartupOptions, ScreenSize};
use crate::app::state::CapturePresentation;
use crate::rules::ini_parser::{IniFile, IniSection};
use crate::ui::chat_translation::ChatTranslation;
use crate::ui::main_menu_dialogs::options::{
    ColorVisionMode, DEFAULT_IN_GAME_UI_SCALE_POSITION, DisplayTarget, HealthBarMode,
    LauncherCheckboxId, LauncherTrackbarId, SidebarColumns, Zoom,
};
use crate::ui::main_menu_shell::MainMenuTypedCode;
use crate::ui::movies_credits_shell::{MovieCatalog, MovieEntry, MovieProgress};
use crate::ui::wol_options::WolPreferences;
use crate::util::ini_writer::set_ini_values;

use super::options::audio::AudioVolume;
use super::profile_file;

/// How many builds one Shift-click queues when `[VERA] ShiftQueueCount=` is
/// absent, and the inclusive bounds a configured value is clamped to.
///
/// Both bounds exist because `read_int` answers 0 for a present-but-nonnumeric
/// value: zero would make the click silently queue nothing, and an unbounded
/// upper end would let one press flood the strip. The maximum is the stock
/// `[General] MaximumQueuedObjects=` (29) plus the active build, so one press
/// can at most fill an otherwise empty strip; the factory's own check still
/// refuses anything beyond its real cap.
pub(crate) const DEFAULT_SHIFT_QUEUE_COUNT: u32 = 5;
pub(crate) const SHIFT_QUEUE_COUNT_RANGE: std::ops::RangeInclusive<u32> = 1..=30;

fn display_scale(id: LauncherTrackbarId, percent: i32) -> i32 {
    id.scale_percent(id.scale_position(percent))
}

const OPTIONS_SECTION: &str = "Options";
const VIDEO_SECTION: &str = "Video";
const AUDIO_SECTION: &str = "Audio";
const WONLINE_SECTION: &str = "WOnline";
const NETWORK_SECTION: &str = "Network";
/// VERA's own display preferences. gamemd never reads this section.
const VERA_SECTION: &str = "VERA";

/// The Windows renderer selected at startup. The external client can
/// override this standalone VERA.INI preference for its own game process.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum GraphicsApi {
    #[default]
    Vulkan,
    DirectX12,
}

impl GraphicsApi {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "vulkan" | "vk" => Some(Self::Vulkan),
            "dx12" | "directx12" | "directx 12" | "d3d12" => Some(Self::DirectX12),
            _ => None,
        }
    }

    pub(crate) fn ini_value(self) -> &'static str {
        match self {
            Self::Vulkan => "vulkan",
            Self::DirectX12 => "dx12",
        }
    }

    pub(crate) fn backend(self) -> wgpu::Backend {
        match self {
            Self::Vulkan => wgpu::Backend::Vulkan,
            Self::DirectX12 => wgpu::Backend::Dx12,
        }
    }
}

/// Destination units `OptionsClass__ReadFromINI` passes for NetID (`push 0xC8`).
const NET_ID_UNITS: usize = 0xC8;
/// Destination units `[VERA] Display=`'s ReadString copies into. A VERA key, so
/// the capacity is ours: a device name is at most `\\.\DISPLAY` plus a few
/// digits, and 64 leaves room for a backend that names screens differently.
const DISPLAY_CAPACITY: usize = 64;

const SCREEN_SIZE_UNSET: i32 = -1;
const DEFAULT_SCREEN_WIDTH: i32 = 800;
const DEFAULT_SCREEN_HEIGHT: i32 = 600;
pub(crate) const RETAIL_SHELL_SIZE: ScreenSize = ScreenSize {
    width: 800,
    height: 600,
};
/// The size VERA opens the player's window at in place of gamemd's 800x600
/// shell, in logical units. A VERA difference: 800x600 is small on today's
/// screens. Only the window is larger; the shell's 800x600 art scales to fit
/// it (`ShellScale`) and a match takes the window's size, as at any size the
/// player drags it to.
pub(crate) const VERA_LAUNCH_WINDOW_SIZE: ScreenSize = ScreenSize {
    width: 1024,
    height: 768,
};

/// The size the player's window opens at, and the Esc menu's Set Window Size
/// button and Full Screen going off return to, for gamemd's startup shell
/// size: [`VERA_LAUNCH_WINDOW_SIZE`] for the 800x600 shell, while the 640x480
/// one a player asks for with `AllowModeToggle` stays.
pub(crate) fn player_launch_window_size(startup_shell_screen: ScreenSize) -> ScreenSize {
    if startup_shell_screen == RETAIL_SHELL_SIZE {
        VERA_LAUNCH_WINDOW_SIZE
    } else {
        startup_shell_screen
    }
}

/// The process-lifetime subset of active-YR `OptionsClass` owned by
/// `VERA.INI` `[Options]`, `[Video]`, and `[Audio]`.
///
/// Signed integer and raw volume fields deliberately retain values that are
/// unsafe or outside a current UI control's range. Consumers clamp only at
/// their platform boundary; the profile can therefore round-trip what retail
/// loaded without silently becoming a second settings authority.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RetailOptionsProfile {
    client_owns_launch_preferences: bool,

    // [Options]
    game_speed: i32,
    difficulty: i32,
    camp_difficulty: i32,
    scroll_method: i32,
    scroll_rate: i32,
    auto_scroll: bool,
    detail_level: i32,
    sidebar_cameo_text: bool,
    unit_action_lines: bool,
    show_hidden: bool,
    tooltips: bool,

    // [Video]
    screen_width: i32,
    screen_height: i32,
    stretch_movies: bool,
    /// Read and retained, but deliberately omitted by the native writer. The
    /// main-menu code HIRES toggles it.
    allow_hi_res_modes: bool,
    /// Native stores this outside the contiguous Options object. The main-menu
    /// code TOGGLE toggles it; it is never serialized.
    allow_mode_toggle: bool,
    /// Read and retained, but deliberately omitted by the native writer.
    allow_vram_sidebar: bool,

    // [Audio]
    sound_volume: f32,
    voice_volume: f32,
    score_volume: f32,
    is_score_repeat: bool,
    is_score_shuffle: bool,
    sound_latency: u16,
    in_game_music: bool,

    // Indexed by MovieCatalog. YR keeps [Network] NetID (OptionsClass__ReadFromINI
    // 0x005FABA6, WriteToINI 0x005FAF9E). The two games have separate native
    // profiles, so VERA.INI keeps the RA2 campaign in [VERA] RA2MovieProgress.
    movie_progress: [MovieProgress; 2],

    // OptionsClass +0x4A/+0x54/+0x58; ReadFromINI 5FAC88..5FACDE.
    network_socket: u16,
    network_card: i32,
    network_destination: String,

    // [WOnline]'s nine WOL preferences, outside OptionsClass: the same
    // profile object (RA2MD.INI in native) `WOL_Main`'s reader `0x0077DED0` reads at every WOL
    // entry and WOL Options' writer `0x0077DFD0` writes.
    wol_preferences: crate::ui::wol_options::WolPreferences,

    // [VERA]: VERA's display preferences, not part of OptionsClass.
    /// Whether the window opens full screen. While the game runs the window
    /// itself owns this; `App::follow_window_full_screen` copies its state
    /// back every event-loop pass, so each write saves what the player sees.
    full_screen: bool,
    /// Resolution and statistics selected by the client before launch.
    game_resolution: Option<ScreenSize>,
    performance_stats: bool,
    /// The Options page's battle zoom.
    zoom: crate::ui::main_menu_dialogs::options::Zoom,
    /// Whether battles keep gamemd's 4:3 screen shape, with bars on a window
    /// of any other shape, instead of filling the window.
    original_shape: bool,
    /// `[VERA] SidebarColumns=`: the cameo columns the sidebar lays inside its
    /// own width, 2 to 5. Presentation only.
    sidebar_columns: crate::ui::main_menu_dialogs::options::SidebarColumns,
    /// `[VERA] YROriginalStyle=`: whether the startup splash, the menu movie,
    /// the offline Skirmish background and the LAN/WOL lobby backgrounds use
    /// Yuri's Revenge's art. Off by default, so new profiles show Red Alert
    /// 2's. Only those surfaces read it; see
    /// [`LauncherCheckboxId::YrOriginalStyle`](crate::ui::main_menu_dialogs::options::LauncherCheckboxId::YrOriginalStyle).
    yr_original_style: bool,
    /// `[VERA] SkipIntro=`: start straight at the main menu, without the logo
    /// movie, the splash and the first-run intro that `Init_Game` plays before
    /// it. Off by default, so new profiles start like gamemd. A profile from
    /// before the rename keeps its `SkipStartupLogo=` choice.
    skip_intro: bool,
    /// `[VERA] ShowStringKeys=`: the Developer page's String Keys box. On, it
    /// arms Ctrl+Alt+K, which switches every label between its text and its
    /// own string-table key. Off by default; a start with it on shows the
    /// texts until the hotkey asks for keys.
    show_string_keys: bool,
    /// `[VERA] MouseWheelZoom=`: let the mouse wheel zoom the battle's
    /// camera, continuously (`app::input::camera::wheel_zoom`). Off by
    /// default; this is a local camera preference.
    mouse_wheel_zoom: bool,
    in_game_ui_scale: i32,
    in_game_text_scale: i32,
    /// `[VERA] TouchControls=`: Android's battles play with the touch
    /// overlay (`app::mobile_hud`) in place of the sidebar and the command
    /// bar. Read as each battle begins (`touch_hud::set_enabled`), so a change
    /// applies from the next battle. On by default; no other build attaches
    /// that overlay, so elsewhere it does nothing.
    touch_controls: bool,
    /// `[VERA] RightClickOrders=`: left selects, right issues context orders,
    /// and a double-click on an object selects its type on screen (the T key's
    /// screen pass, done without the key). VERA-only input preference; off by
    /// default.
    right_click_orders: bool,
    /// `[VERA] LockCursor=`: keep the pointer inside the active game window.
    /// Defaults on for a profile without a saved choice.
    lock_cursor: bool,
    /// `[VERA] VeraIcon=`: the window, taskbar and Dock show VERA's artwork
    /// instead of Red Alert 2's red star. Off by default on the desktop, where
    /// the installed program's own icon stays the red star either way. On
    /// Android it picks the launcher icon and is on by default, matching the
    /// manifest's enabled alias: the VERA emblem on a radar (`docs/en/android.md`).
    vera_icon: bool,
    /// `[VERA] GraphicsAPI=`: see [`GraphicsApi`]. `auto` by default.
    graphics_api: GraphicsApi,
    /// `[VERA] HdRadar=`: when the sidebar draws at a whole multiple of its
    /// pixels, the radar draws at that multiple too (`render::radar::hd`).
    /// Off by default; presentation only.
    hd_radar: bool,
    /// `[VERA] SmoothSidebar=`: when the sidebar draws at a whole multiple of
    /// its pixels, its cameos and frame pieces draw from lightly smoothed xBR
    /// copies at that multiple (`render::sidebar_smoothing`). Off by default;
    /// presentation only.
    smooth_sidebar: bool,
    /// `[VERA] SmoothOnlineMenus=`: VERA's online client draws its enlarged
    /// art through the smooth shader (`BatchRenderer::draw_chrome`). Off by
    /// default; presentation only.
    smooth_online_menus: bool,
    /// `[VERA] WideMainMenu=`: the main menu, Single Player, Movies & Credits, the offline
    /// Skirmish page and Options fill a window wide enough for each (their
    /// `wide` layouts).
    /// Named for the first of them. Off by default; presentation only.
    wide_main_menu: bool,
    /// `[VERA] SkirmishPanelMap=`: the wide Skirmish page has its map preview
    /// in the right panel, not large under the player rows. Its Switch Layout
    /// button sets it. Off by default; presentation only.
    skirmish_panel_map: bool,
    /// `[VERA] VSync=`: the window presents in step with the display
    /// (`GpuContext::set_vsync`). On by default; untick it for lower input
    /// latency, with tearing. Presentation only.
    vsync: bool,
    /// `[VERA] HighRefreshRateInBattle=`: allow battlefield draws at the monitor's refresh rate.
    high_refresh_rate_in_battle: bool,
    /// `[VERA] HdMapPreviews=`: the setup screens' map preview shows VERA's
    /// own drawing of the whole map (`app::map_picture`) in place of
    /// the map's `[PreviewPack]` picture. On by default; presentation only.
    hd_map_previews: bool,
    /// `[VERA] HouseColorStrength=`: how strongly VERA boosts the `[Colors]`
    /// team-color bands, 1 (gamemd's own ramps) through 10. Presentation only:
    /// it never reaches simulation state, and a battle reads it when its
    /// colours are built. Clamped by `STRENGTH_MIN..=STRENGTH_MAX`.
    house_color_strength: u8,
    /// The legacy `[VERA] ShiftQueue=` preference still controls the
    /// optional Ctrl, Alt and right-click build shortcuts.
    production_shortcuts: bool,
    /// `[VERA] ShiftQueueCount=` sets the number of builds per Shift-click.
    /// Clamped by [`SHIFT_QUEUE_COUNT_RANGE`].
    shift_queue_count: u32,
    /// `[VERA] AutoRepair=`: when enabled, the
    /// player's own game sends the ordinary Repair order for each of their
    /// damaged buildings (`app::input::auto_repair`, `docs/en/auto-repair.md`).
    /// A local input preference: nothing in the rules or on the network
    /// changes. Off by default, so buildings wait for the wrench as in gamemd.
    auto_repair: bool,
    /// `[VERA] MinimapBeacons=`: the Options page's Minimap Beacons box. On,
    /// a left click on the radar in Place Beacon mode, with nothing selected,
    /// places the beacon at that cell (`app::input::radar`,
    /// `docs/en/minimap-beacons.md`); gamemd's radar answers that click with no
    /// action and only recentres the view. A local input preference: the
    /// beacon travels as the ordinary beacon record. Off by default.
    minimap_beacons: bool,
    /// `[VERA] TerrainDeformation=`: the skirmish Game Options' Terrain Deformation
    /// box. Explosions dent open ground as in Tiberian Sun and a nuke leaves a
    /// crater (`docs/en/terrain-deformation.md`). Unlike the presentation boxes it
    /// changes the rules each new game reads, so online peers must agree on it
    /// ([`crate::rules::personal_rules::PersonalRules::set_terrain_deformation`]).
    /// Off by default.
    terrain_deformation: bool,
    /// `[VERA] SkirmishCheats=` enables the command line in offline skirmish.
    skirmish_cheats: bool,
    /// `[VERA] SuperweaponLimit=`: the skirmish Game Options' Superweapon Limit.
    /// Each superweapon may be built that many times and each building
    /// charges its own shot (`docs/en/superweapon-limit.md`). Like Terrain
    /// Deformation it changes the rules each new game reads
    /// ([`crate::rules::personal_rules::PersonalRules::set_superweapon_limit`]).
    /// 0, off, by default; read as
    /// [`crate::rules::personal_rules::admitted_superweapon_limit`] admits it.
    superweapon_limit: u8,
    /// `[VERA] WasmBudget=`: the Wasm mod module's operations per frame in
    /// place of the mod's own (RFC 0001 15.4); 0, the mod's, by default.
    wasm_budget: u32,
    /// `[VERA] AutosaveMinutes=`: an offline match is saved every this many
    /// minutes of play (`persistence::autosave`), 0 never. 0 by default;
    /// read clamped to 0..=60.
    autosave_minutes: u8,
    /// `[VERA] SaveCompression=`: compress the body of newly written saves
    /// (`sim::snapshot::storage`), keeping their header clear for the Load page.
    /// Off by default, so existing saves stay byte-for-byte as gamemd wrote
    /// them; older and plain saves are still read either way.
    save_compression: bool,
    /// `[VERA] SoloSkirmish=`: Start accepts a skirmish that has fewer than two
    /// sides for an undisturbed test match — either no AI row enabled, or every
    /// enabled AI on the local player's own explicit team. Off by default, so
    /// retail's "at least two players" and "more than one team" gates stay.
    solo_skirmish: bool,
    /// `[VERA] MovieSubtitleOutline=`: draw a one-movie-pixel dark stroke under
    /// movie subtitles, so dark cue colours and pale text over bright frames
    /// stay legible. Off by default: retail draws subtitles in one flat colour
    /// and this option changes that look (`docs/en/movie-subtitles.md`).
    movie_subtitle_outline: bool,
    /// `[VERA] CommanderFeedback=`: draw the computer opponents' skirmish
    /// talking-head clips and their subtitles. On by default so a stock
    /// profile shows them; it is a presentation switch only — the house keeps
    /// its personality and its trigger weights either way, and the simulation
    /// never reads it.
    commander_feedback: bool,
    /// `[VERA] CustomEndGameBanner=`: the match's own verdict, shown where the
    /// match is decided — the country's `VictoryArt=`/`DefeatArt=` picture
    /// drawn over the tactical view where the retail `GRFXTXT` banner sits,
    /// and its `VictoryMusic=`/`DefeatMusic=` theme started with it. Off by
    /// default like every VERA box, so the retail banner shows and the battle
    /// theme runs on until the player ticks it in Options. Presentation only: the simulation never reads
    /// it, and the score page has its own switch below.
    custom_end_game_banner: bool,
    /// `[VERA] CustomEndGameScore=`: the score page's own picture and theme —
    /// `VictoryArt=`/`DefeatArt=` as its background instead of the side's, and
    /// `VictoryMusic=`/`DefeatMusic=` as its theme instead of the side's
    /// `WinTheme`/`LoseTheme`. Separate from the verdict switch so a player can
    /// keep one and drop the other. Presentation only.
    custom_end_game_score: bool,
    /// `[VERA] CustomEndGameMovie=`: let a destroyed computer commander's
    /// losing clip finish before the card and the score page. The simulation
    /// still publishes the result on its own frame; only the exit waits. Off
    /// restores gamemd's immediate handoff, which cuts the clip. Presentation
    /// only, and skirmish only: the clip layer's own `CommanderFeedback=`
    /// switch still decides whether clips exist at all.
    custom_end_game_movie: bool,
    /// `[VERA] HealthBars=`: which objects draw the health strip besides
    /// gamemd's selected/hovered pair, as a
    /// [`HealthBarMode`](crate::ui::main_menu_dialogs::options::HealthBarMode)
    /// value. Defaults to the native rule. Client presentation only: the
    /// simulation never reads it, and the profile writer round-trips the value.
    health_bars: crate::ui::main_menu_dialogs::options::HealthBarMode,
    /// `[VERA] ColorVisionMode=`: the whole-viewport colour-vision filter, as
    /// a [`ColorVisionMode`](crate::ui::main_menu_dialogs::options::ColorVisionMode)
    /// value. `Off` keeps the retail image. Client presentation only: the
    /// final frame pass reads it live, and the simulation never sees it.
    color_vision: crate::ui::main_menu_dialogs::options::ColorVisionMode,
    antialiasing: crate::ui::main_menu_dialogs::options::Antialiasing,
    /// `[VERA] HdArt=`: HD art (`render::hd_switch`), the HD art over the
    /// wheel-zoomed world, off by default; the Options list and the HD art key
    /// (Page Up) set it. Client presentation only: the frame reads it live,
    /// and the simulation never sees it.
    hd_art_on: bool,
    /// `[VERA] TranslateChat=` and `TranslateMatches=`: the language other
    /// players' online chat is translated into (off by default) and whether
    /// a match's chat is too (on by default). Only the online lobby's Options
    /// page changes them, and writes them alone
    /// ([`Self::commit_chat_translation`]).
    chat_translation: crate::ui::chat_translation::ChatTranslation,
    /// `[VERA] Language=`: the tag of the interface language the player chose
    /// ([`crate::i18n`]); `None`, the default, follows the system's languages.
    /// Only the Language list changes it; Options' accept writes it out.
    language: Option<String>,
    /// `[VERA] SkipUpdate=`: the release the player chose to skip when the
    /// updater offered it; empty, the default, offers every newer release.
    /// Only the updater changes it ([`Self::commit_skipped_update`]).
    skipped_update: String,
    /// `[VERA] OnlineName=`: the name of the last successful online sign-in,
    /// as a guest or an account; empty, the default, until one succeeds.
    /// A successful sign-in sets it and deleting that account clears it.
    online_name: String,
    /// `[VERA] OnlineLocale=`: the country (`WOL:Locale%02d`) the player chose
    /// on their player card, which every online sign-in sends; 0, the
    /// default, sends none. Only that card changes it
    /// ([`Self::commit_online_locale`]).
    online_locale: i32,
    /// `[VERA] Display=`: the screen the game opens on, by the window system's
    /// own name (`\\.\DISPLAY1`). Absent or empty means the system's choice,
    /// which is how every earlier build behaved. A name no longer attached
    /// stays here and opens on the system's choice, like [`Self::zoom`]'s
    /// unknown steps.
    display: crate::ui::main_menu_dialogs::options::DisplayTarget,
    /// `[VERA] DetailedEvaText=`: VERA-only accessibility text. When on, the
    /// app posts a line naming the unit or building behind EVA lines whose
    /// voice never names it. Client presentation only: no sim, audio, state
    /// hash or network protocol reads it. Off by default.
    detailed_eva_text: bool,
    /// `[VERA] ConvenienceHelp=`: VERA's umbrella switch for the quick status
    /// rows drawn as extra world tags — building repair and ammo reload today,
    /// more convenience lines later. Client presentation only: no sim, audio,
    /// state hash or network protocol reads it. Off by default.
    convenience_help: bool,
    /// `[VERA] BuildingProductionQueue=`: a BuildingType PRODUCE queues
    /// behind a running or completed building instead of being dropped or
    /// abandoning the held product. The next building starts only after the
    /// held one is placed. A rule switch (`rules::personal_rules`): offline
    /// scenarios read it as `[General] BuildingProductionQueue=yes`; network
    /// rooms play without it. Off by default, so gamemd play is unchanged.
    building_production_queue: bool,
    /// `[VERA] OriginalAI=`: computer houses play the original game's AI in
    /// place of VERA AI (docs/en/vera-ai.md). A rule switch
    /// (`rules::personal_rules`): offline scenarios read it as `[General]
    /// VeraAI=no`; network rooms and a launcher's network matches play VERA
    /// AI. Off by default, so computers play VERA AI.
    original_ai: bool,
    /// `[VERA] CompactSuperTimers=`: the battlefield's super weapon timer
    /// list shows at most six lines, the player's own first, with an arrow
    /// that opens and scrolls the rest
    /// (`app::presentation::super_timers::TimerDock`). Off by default, so the
    /// list stacks every line as gamemd does (`TacticalClass::Draw`
    /// `0x006D4941..0x006D4B25`). Client presentation only.
    compact_super_timers: bool,
    /// `[VERA] GroupedSuperTimers=`: the timer list shows one line per
    /// team and super weapon type, with how many are ready and the nearest
    /// countdown, in place of one line per Super
    /// (`app::presentation::super_timer_groups`). Takes precedence over
    /// `CompactSuperTimers`. Off by default, so the list stacks every line
    /// as gamemd does. Client presentation only.
    grouped_super_timers: bool,
    /// `[VERA] SuperweaponBuildingTimers=`: every building that provides one
    /// of the player's super weapons draws its countdown above itself
    /// (`app::presentation::ui_overlays`). A scenario starts from this value
    /// and the match's hotkey command flips it, writing the choice back here;
    /// the Options page keeps no box for it. Off by default, so the
    /// battlefield shows only gamemd's labels. Client presentation only.
    superweapon_building_timers: bool,
}

/// The two process-start products obtained from one physical `VERA.INI`
/// snapshot.
///
/// Native resolves the game preference after an early Video read, separately
/// selects the frontend window, then rereads the complete profile later.
/// Keeping both products explicit prevents game settings from sizing the shell.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RetailOptionsLoad {
    pub(crate) retained_profile: RetailOptionsProfile,
    pub(crate) startup_shell_screen: ScreenSize,
}

impl Default for RetailOptionsProfile {
    fn default() -> Self {
        // Retail provenance: Options profile defaults —
        // `OptionsClass__SetDefaults` @ `0x005FA350`.
        Self {
            client_owns_launch_preferences: false,
            game_speed: 3,
            difficulty: 1,
            // Native relies on the static object's zero initialization for
            // this one persisted field rather than storing it in the body.
            camp_difficulty: 0,
            scroll_method: 0,
            scroll_rate: 3,
            auto_scroll: true,
            detail_level: 2,
            sidebar_cameo_text: true,
            unit_action_lines: true,
            show_hidden: true,
            tooltips: true,
            screen_width: SCREEN_SIZE_UNSET,
            screen_height: SCREEN_SIZE_UNSET,
            stretch_movies: false,
            allow_hi_res_modes: false,
            allow_mode_toggle: false,
            allow_vram_sidebar: false,
            sound_volume: 0.7,
            voice_volume: 0.7,
            score_volume: 0.4,
            is_score_repeat: false,
            is_score_shuffle: false,
            sound_latency: 9,
            in_game_music: true,
            movie_progress: [MovieProgress::default(); 2],
            network_socket: u16::MAX,
            network_card: 0,
            network_destination: String::new(),
            wol_preferences: Default::default(),
            full_screen: false,
            game_resolution: None,
            performance_stats: false,
            zoom: crate::ui::main_menu_dialogs::options::Zoom::Auto,
            original_shape: false,
            sidebar_columns: crate::ui::main_menu_dialogs::options::SidebarColumns::Two,
            yr_original_style: false,
            skip_intro: false,
            show_string_keys: false,
            mouse_wheel_zoom: false,
            in_game_ui_scale: LauncherTrackbarId::InGameUiScale
                .scale_percent(DEFAULT_IN_GAME_UI_SCALE_POSITION),
            in_game_text_scale: LauncherTrackbarId::InGameTextScale.scale_percent(0),
            touch_controls: true,
            right_click_orders: false,
            lock_cursor: true,
            vera_icon: cfg!(target_os = "android"),
            graphics_api: GraphicsApi::Vulkan,
            hd_radar: false,
            smooth_sidebar: false,
            smooth_online_menus: false,
            wide_main_menu: false,
            skirmish_panel_map: false,
            vsync: true,
            high_refresh_rate_in_battle: false,
            hd_map_previews: true,
            house_color_strength: crate::rules::house_colors::STRENGTH_RETAIL,
            production_shortcuts: false,
            auto_repair: false,
            minimap_beacons: false,
            shift_queue_count: DEFAULT_SHIFT_QUEUE_COUNT,
            terrain_deformation: false,
            skirmish_cheats: false,
            superweapon_limit: 0,
            wasm_budget: 0,
            autosave_minutes: 0,
            save_compression: false,
            solo_skirmish: false,
            movie_subtitle_outline: false,
            commander_feedback: true,
            custom_end_game_banner: false,
            custom_end_game_score: false,
            custom_end_game_movie: false,
            health_bars: crate::ui::main_menu_dialogs::options::HealthBarMode::Vanilla,
            color_vision: crate::ui::main_menu_dialogs::options::ColorVisionMode::Off,
            antialiasing: Default::default(),
            hd_art_on: false,
            chat_translation: Default::default(),
            language: None,
            skipped_update: String::new(),
            online_name: String::new(),
            online_locale: 0,
            display: crate::ui::main_menu_dialogs::options::DisplayTarget::Auto,
            detailed_eva_text: false,
            convenience_help: false,
            building_production_queue: false,
            original_ai: false,
            compact_super_timers: false,
            grouped_super_timers: false,
            superweapon_building_timers: false,
        }
    }
}

/// Fully formatted owned sections, in native write order.
///
/// The read-only Video `Allow*` values are intentionally absent. Keeping the
/// groups explicit makes it impossible for the filesystem transaction to
/// accidentally emit a partially modeled settings snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FormattedProfileSections {
    pub(crate) options: [(&'static str, String); 11],
    pub(crate) video: [(&'static str, String); 3],
    pub(crate) audio: [(&'static str, String); 7],
    pub(crate) network: [(&'static str, String); 4],
    /// VERA's own section, written after the native ones.
    pub(crate) vera: [(&'static str, String); 54],
}

impl RetailOptionsLoad {
    /// Replay startup with no profile snapshot.
    ///
    /// This is used when configuration is unavailable and by sealed capture
    /// after passing exact constructor defaults instead of operator argv.
    pub(crate) fn without_settings(startup: &RetailStartupOptions) -> Self {
        Self::from_ini_snapshot(startup, None)
    }

    /// Read and parse one physical `VERA.INI` snapshot, then replay native's
    /// early Video-only read and later complete profile read over it.
    ///
    /// Missing/unreadable/malformed input is non-fatal and follows the same
    /// no-snapshot path. Capture callers intentionally use
    /// [`Self::without_settings`] so user profile state cannot contaminate sealed
    /// capture output.
    pub(crate) fn from_settings(ra2_dir: &Path, startup: &RetailStartupOptions) -> Self {
        Self::from_settings_with(ra2_dir, startup, |path| {
            crate::util::file_system::read(path)
        })
    }

    /// Injectable form of [`Self::from_settings`] used to prove that both
    /// semantic reads share one physical filesystem read.
    fn from_settings_with<Read>(ra2_dir: &Path, startup: &RetailStartupOptions, read: Read) -> Self
    where
        Read: FnOnce(&Path) -> io::Result<Vec<u8>>,
    {
        let path = profile_file::path(ra2_dir);
        let bytes = match read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Self::without_settings(startup);
            }
            Err(error) => {
                log::warn!(
                    "Could not read {} for retail options: {error}",
                    path.display()
                );
                return Self::without_settings(startup);
            }
        };
        let ini = match IniFile::from_bytes(&bytes) {
            Ok(ini) => ini,
            Err(error) => {
                log::warn!(
                    "Could not parse {} for retail options: {error}",
                    path.display()
                );
                return Self::without_settings(startup);
            }
        };
        Self::from_ini_snapshot(startup, Some(&ini))
    }

    fn from_ini_snapshot(startup: &RetailStartupOptions, ini: Option<&IniFile>) -> Self {
        let mut retained_profile = RetailOptionsProfile::from_startup(startup);

        // Retail provenance: WinMain's pre-window Video-only read and paired
        // fallback — `WinMain` @ `0x006BB9A0`, branch
        // `0x006BD94A..0x006BD9B5`.
        if let Some(ini) = ini {
            retained_profile.apply_startup_video_ini(ini);
        }
        retained_profile.resolve_screen_size();
        // WinMain 006BD9B5 selects the independent shell pair A8EB8C/90
        // (defaults 800x600 at 005FA3D0), not the configured game pair.
        // Explicit AllowModeToggle takes the separate 640x480 startup branch.
        let allow_mode_toggle = ini
            .and_then(|ini| ini.section(VIDEO_SECTION))
            .is_some_and(|video| video.read_bool("AllowModeToggle", false));
        let startup_shell_screen = if allow_mode_toggle {
            ScreenSize {
                width: 640,
                height: 480,
            }
        } else {
            RETAIL_SHELL_SIZE
        };

        // Retail provenance: the complete `OptionsClass__ReadFromINI` @
        // `0x005FA620`, called by `Init_Game` at `0x0052C630`. Reusing the
        // parsed immutable snapshot preserves the ordering without introducing
        // a second filesystem authority.
        if let Some(ini) = ini {
            retained_profile.apply_ini(ini);
        }

        Self {
            retained_profile,
            startup_shell_screen,
        }
    }
}

impl RetailOptionsProfile {
    pub(crate) fn unlocked_movies(&self, catalog: MovieCatalog) -> Vec<MovieEntry> {
        catalog.entries(self.movie_progress[catalog as usize])
    }

    pub(crate) fn note_movie_played(&mut self, catalog: MovieCatalog, stem: &str) {
        catalog.note_played(&mut self.movie_progress[catalog as usize], stem);
    }

    /// The YR Original Style presentation option.
    pub(crate) fn plays_yr_original_style(&self) -> bool {
        self.yr_original_style
    }

    /// `OptionsClass::Set_Score_Volume` at `0x005FA4A0` stores an upper-only
    /// clamped f32. Reuse the INI reader's normalization so live setters retain
    /// negative and unordered inputs instead of copying the output clamp.
    fn set_score_volume(&mut self, value: f64) {
        self.score_volume = upper_only_volume(value);
    }

    /// Seed native constructor defaults with the screen fields already chosen
    /// by the command-line switch pass.
    ///
    /// A later INI read uses these values as its per-key defaults, so a present
    /// profile key overrides the switch while a missing key leaves it intact.
    pub(crate) fn from_startup(startup: &RetailStartupOptions) -> Self {
        Self {
            screen_width: startup.screen_width,
            screen_height: startup.screen_height,
            ..Default::default()
        }
    }

    /// Apply only the two Video fields read before window creation.
    fn apply_startup_video_ini(&mut self, ini: &IniFile) {
        if let Some(video) = ini.section(VIDEO_SECTION) {
            self.screen_width = video.read_int("ScreenWidth", self.screen_width);
            self.screen_height = video.read_int("ScreenHeight", self.screen_height);
        }
    }

    /// Apply all modeled fields through the shared native typed-reader service.
    /// Missing sections/keys preserve the current field value.
    pub(crate) fn apply_ini(&mut self, ini: &IniFile) {
        // Retail provenance: complete typed profile load and field transforms —
        // `OptionsClass__ReadFromINI` @ `0x005FA620`.
        if let Some(options) = ini.section(OPTIONS_SECTION) {
            self.game_speed = options.read_int("GameSpeed", self.game_speed);
            self.difficulty = options.read_int("Difficulty", self.difficulty).clamp(0, 4);
            self.camp_difficulty = options
                .read_int("CampDifficulty", self.camp_difficulty)
                .clamp(0, 2);
            self.scroll_method = options.read_int("ScrollMethod", self.scroll_method);
            self.scroll_rate = options.read_int("ScrollRate", self.scroll_rate);
            self.auto_scroll = options.read_bool("AutoScroll", self.auto_scroll);
            self.detail_level = options
                .read_int("DetailLevel", self.detail_level)
                .clamp(0, 2);
            self.sidebar_cameo_text =
                options.read_bool("SidebarCameoText", self.sidebar_cameo_text);
            self.unit_action_lines = options.read_bool("UnitActionLines", self.unit_action_lines);
            self.show_hidden = options.read_bool("ShowHidden", self.show_hidden);
            self.tooltips = options.read_bool("ToolTips", self.tooltips);
        }

        if let Some(video) = ini.section(VIDEO_SECTION) {
            self.screen_width = video.read_int("ScreenWidth", self.screen_width);
            self.screen_height = video.read_int("ScreenHeight", self.screen_height);
            // Native additionally ANDs StretchMovies with a legacy capability
            // byte. No equivalent consumer/capability probe exists yet, so the
            // requested value is retained under the design's bounded residual.
            self.stretch_movies = video.read_bool("StretchMovies", self.stretch_movies);
            self.allow_hi_res_modes = video.read_bool("AllowHiResModes", self.allow_hi_res_modes);
            self.allow_mode_toggle = video.read_bool("AllowModeToggle", self.allow_mode_toggle);
            self.allow_vram_sidebar = video.read_bool("AllowVRAMSidebar", self.allow_vram_sidebar);
        }

        if let Some(audio) = ini.section(AUDIO_SECTION) {
            self.sound_volume =
                upper_only_volume(audio.read_double("SoundVolume", f64::from(self.sound_volume)));
            self.voice_volume =
                upper_only_volume(audio.read_double("VoiceVolume", f64::from(self.voice_volume)));
            self.set_score_volume(audio.read_double("ScoreVolume", f64::from(self.score_volume)));
            self.is_score_repeat = audio.read_bool("IsScoreRepeat", self.is_score_repeat);
            self.is_score_shuffle = audio.read_bool("IsScoreShuffle", self.is_score_shuffle);
            self.in_game_music = audio.read_bool("InGameMusic", self.in_game_music);
            // Native performs an ordinary signed ReadInt and stores the low
            // sixteen bits into the profile object after its intervening
            // Network NetID decode. Network semantics stay outside this slice.
            self.sound_latency =
                audio.read_int("SoundLatency", i32::from(self.sound_latency)) as u16;
        }

        let network = ini.section_or_empty(NETWORK_SECTION);
        let yr = decode_net_id(network, "NetID", MovieCatalog::YurisRevenge);
        let vera = ini.section_or_empty(VERA_SECTION);
        // Older VERA profiles shared NetID across both editions. Seed both
        // lists from that progress until their first separate write.
        let ra2 = if vera.is_present("RA2MovieProgress") {
            decode_net_id(vera, "RA2MovieProgress", MovieCatalog::RedAlert2)
        } else {
            decode_net_id(network, "NetID", MovieCatalog::RedAlert2)
        };
        self.movie_progress = [yr, ra2];
        self.network_socket = network.read_int("Socket", i32::from(self.network_socket)) as u16;
        self.network_card = network.read_int("NetCard", self.network_card);
        self.network_destination = network.read_string("DestNet", "", 0x40);
        self.wol_preferences = read_wol_preferences(ini.section_or_empty(WONLINE_SECTION));

        if let Some(vera) = ini.section(VERA_SECTION) {
            self.full_screen = vera.read_bool("FullScreen", self.full_screen);
            self.game_resolution = vera
                .read_name("GameResolution", 20)
                .and_then(|value| {
                    let (width, height) = value.split_once('x')?;
                    let (width, height) = (width.parse().ok()?, height.parse().ok()?);
                    ((640..=7680).contains(&width) && (480..=4320).contains(&height))
                        .then_some(ScreenSize { width, height })
                });
            self.performance_stats = vera.read_bool("PerformanceStats", self.performance_stats);
            self.zoom = crate::ui::main_menu_dialogs::options::Zoom::from_ini_value(
                vera.read_int("Zoom", self.zoom.ini_value()),
            );
            self.original_shape = vera.read_bool("OriginalShape", self.original_shape);
            self.sidebar_columns =
                crate::ui::main_menu_dialogs::options::SidebarColumns::from_ini_value(
                    vera.read_int("SidebarColumns", self.sidebar_columns.ini_value()),
                );
            self.yr_original_style = vera.read_bool("YROriginalStyle", self.yr_original_style);
            // `SkipStartupLogo=` named this switch while it skipped only the
            // logo; the writer drops it.
            let legacy_skip = vera.read_bool("SkipStartupLogo", self.skip_intro);
            self.skip_intro = vera.read_bool("SkipIntro", legacy_skip);
            self.show_string_keys = vera.read_bool("ShowStringKeys", self.show_string_keys);
            self.mouse_wheel_zoom = vera.read_bool("MouseWheelZoom", self.mouse_wheel_zoom);
            self.choose_in_game_ui_scale(vera.read_int("InGameUiScale", self.in_game_ui_scale));
            self.choose_in_game_text_scale(vera.read_int("InGameTextScale", self.in_game_text_scale));
            self.touch_controls = vera.read_bool("TouchControls", self.touch_controls);
            self.right_click_orders = vera.read_bool("RightClickOrders", self.right_click_orders);
            self.lock_cursor = vera.read_bool("LockCursor", self.lock_cursor);
            self.vera_icon = vera.read_bool("VeraIcon", self.vera_icon);
            if let Some(value) = vera.read_name("GraphicsAPI", 32) {
                self.graphics_api = GraphicsApi::parse(value).unwrap_or_default();
            }
            self.hd_radar = vera.read_bool("HdRadar", self.hd_radar);
            self.smooth_sidebar = vera.read_bool("SmoothSidebar", self.smooth_sidebar);
            self.smooth_online_menus =
                vera.read_bool("SmoothOnlineMenus", self.smooth_online_menus);
            self.wide_main_menu = vera.read_bool("WideMainMenu", self.wide_main_menu);
            self.skirmish_panel_map = vera.read_bool("SkirmishPanelMap", self.skirmish_panel_map);
            self.vsync = vera.read_bool("VSync", self.vsync);
            self.high_refresh_rate_in_battle =
                vera.read_bool("HighRefreshRateInBattle", self.high_refresh_rate_in_battle);
            self.hd_map_previews = vera.read_bool("HdMapPreviews", self.hd_map_previews);
            // A non-numeric value answers 0, which the clamp lifts to the
            // retail strength rather than to a negative boost.
            self.house_color_strength = crate::rules::house_colors::clamped_strength(
                vera.read_int("HouseColorStrength", i32::from(self.house_color_strength)),
            );
            self.production_shortcuts = vera.read_bool("ShiftQueue", self.production_shortcuts);
            // Absent keeps the current value; present-but-nonnumeric answers 0,
            // which the range lifts to 1 rather than a click that queues nothing.
            self.shift_queue_count = clamp_shift_queue_count(
                vera.read_int("ShiftQueueCount", self.shift_queue_count as i32),
            );
            self.terrain_deformation =
                vera.read_bool("TerrainDeformation", self.terrain_deformation);
            self.skirmish_cheats = vera.read_bool("SkirmishCheats", self.skirmish_cheats);
            self.superweapon_limit = crate::rules::personal_rules::admitted_superweapon_limit(
                vera.read_int("SuperweaponLimit", i32::from(self.superweapon_limit)),
            );
            self.wasm_budget =
                u32::try_from(vera.read_int("WasmBudget", self.wasm_budget as i32)).unwrap_or(0);
            self.auto_repair = vera.read_bool("AutoRepair", self.auto_repair);
            self.minimap_beacons = vera.read_bool("MinimapBeacons", self.minimap_beacons);
            self.autosave_minutes = vera
                .read_int("AutosaveMinutes", i32::from(self.autosave_minutes))
                .clamp(0, 60) as u8;
            self.save_compression = vera.read_bool("SaveCompression", self.save_compression);
            self.solo_skirmish = vera.read_bool("SoloSkirmish", self.solo_skirmish);
            self.movie_subtitle_outline =
                vera.read_bool("MovieSubtitleOutline", self.movie_subtitle_outline);
            self.commander_feedback = vera.read_bool("CommanderFeedback", self.commander_feedback);
            self.custom_end_game_banner =
                vera.read_bool("CustomEndGameBanner", self.custom_end_game_banner);
            self.custom_end_game_score =
                vera.read_bool("CustomEndGameScore", self.custom_end_game_score);
            self.custom_end_game_movie =
                vera.read_bool("CustomEndGameMovie", self.custom_end_game_movie);
            self.detailed_eva_text = vera.read_bool("DetailedEvaText", self.detailed_eva_text);
            self.convenience_help = vera.read_bool("ConvenienceHelp", self.convenience_help);
            self.building_production_queue =
                vera.read_bool("BuildingProductionQueue", self.building_production_queue);
            self.original_ai = vera.read_bool("OriginalAI", self.original_ai);
            self.compact_super_timers =
                vera.read_bool("CompactSuperTimers", self.compact_super_timers);
            self.grouped_super_timers =
                vera.read_bool("GroupedSuperTimers", self.grouped_super_timers);
            self.superweapon_building_timers = vera.read_bool(
                "SuperweaponBuildingTimers",
                self.superweapon_building_timers,
            );
            // Absent keeps the current value; a value this build does not know
            // reads as the native rule instead of hiding the original strip.
            self.health_bars = crate::ui::main_menu_dialogs::options::HealthBarMode::from_ini_value(
                vera.read_int("HealthBars", self.health_bars.ini_value()),
            );
            // Absent keeps the current value; a value this build does not know
            // reads as Off instead of enabling a filter with no matrix.
            self.color_vision =
                crate::ui::main_menu_dialogs::options::ColorVisionMode::from_ini_value(
                    vera.read_int("ColorVisionMode", self.color_vision.ini_value()),
                );
            self.antialiasing = crate::ui::main_menu_dialogs::options::Antialiasing::from_ini_value(
                vera.read_int("Antialiasing", self.antialiasing.ini_value()),
            );
            // Absent keeps the current value.
            self.hd_art_on = vera.read_bool("HdArt", self.hd_art_on);
            // `off`, or a tag this build does not offer, is off.
            if let Some(value) = vera.read_name("TranslateChat", 16) {
                self.chat_translation.language =
                    crate::ui::chat_translation::ChatLanguage::from_tag(value);
            }
            self.chat_translation.in_matches =
                vera.read_bool("TranslateMatches", self.chat_translation.in_matches);
            // Empty, as a profile that never picked one writes it, follows
            // the system again.
            if let Some(value) = vera.read_name("Language", 16) {
                self.language = Some(value).filter(|tag| !tag.is_empty()).map(str::to_owned);
            }
            if let Some(value) = vera.read_name("SkipUpdate", 16) {
                self.skipped_update = value.to_owned();
            }
            if let Some(value) =
                vera.read_name("OnlineName", crate::ui::wol_account::NAME_LIMIT + 1)
            {
                self.online_name = value.to_owned();
            }
            let locale = vera.read_int("OnlineLocale", self.online_locale);
            if (0..crate::ui::wol_persona::LOCALE_COUNT).contains(&locale) {
                self.online_locale = locale;
            }
            if let Some(value) = vera.read_name("Display", DISPLAY_CAPACITY) {
                self.display =
                    crate::ui::main_menu_dialogs::options::DisplayTarget::from_ini_value(value);
            }
        }
    }

    /// Mutate the early-read live pair through startup fallback.
    ///
    /// If either field is still the exact `-1` sentinel, retail replaces both
    /// as one pair. The later full read may then reapply a present single key
    /// over this fallback for retained profile state. Explicit non-sentinel
    /// zero/negative values are retained. VERA sizes no window from the pair:
    /// it only round-trips to VERA.INI.
    fn resolve_screen_size(&mut self) {
        // Retail provenance: pre-window screen-pair fallback — `WinMain` @
        // `0x006BB9A0`, branch `0x006BD94A..0x006BD9B5`.
        if self.screen_width == SCREEN_SIZE_UNSET || self.screen_height == SCREEN_SIZE_UNSET {
            self.screen_width = DEFAULT_SCREEN_WIDTH;
            self.screen_height = DEFAULT_SCREEN_HEIGHT;
        }
    }

    /// Format the complete owned snapshot in `WriteToINI` field order.
    pub(crate) fn formatted_sections(&self) -> FormattedProfileSections {
        // Retail provenance: Options/Video/Audio write set, order, and lexical
        // forms — `OptionsClass__WriteToINI` @ `0x005FAD10`, helpers
        // `0x005275C0`, `0x00529560`, and `0x005285B0`.
        FormattedProfileSections {
            options: [
                ("GameSpeed", self.game_speed.to_string()),
                ("Difficulty", self.difficulty.to_string()),
                ("CampDifficulty", self.camp_difficulty.to_string()),
                ("ScrollMethod", self.scroll_method.to_string()),
                ("ScrollRate", self.scroll_rate.to_string()),
                ("AutoScroll", format_bool(self.auto_scroll).to_string()),
                ("DetailLevel", self.detail_level.to_string()),
                (
                    "SidebarCameoText",
                    format_bool(self.sidebar_cameo_text).to_string(),
                ),
                (
                    "UnitActionLines",
                    format_bool(self.unit_action_lines).to_string(),
                ),
                ("ShowHidden", format_bool(self.show_hidden).to_string()),
                ("ToolTips", format_bool(self.tooltips).to_string()),
            ],
            video: [
                ("ScreenWidth", self.screen_width.to_string()),
                ("ScreenHeight", self.screen_height.to_string()),
                (
                    "StretchMovies",
                    format_bool(self.stretch_movies).to_string(),
                ),
            ],
            audio: [
                ("SoundVolume", format!("{:.6}", self.sound_volume)),
                ("VoiceVolume", format!("{:.6}", self.voice_volume)),
                ("ScoreVolume", format!("{:.6}", self.score_volume)),
                (
                    "IsScoreRepeat",
                    format_bool(self.is_score_repeat).to_string(),
                ),
                (
                    "IsScoreShuffle",
                    format_bool(self.is_score_shuffle).to_string(),
                ),
                ("SoundLatency", self.sound_latency.to_string()),
                ("InGameMusic", format_bool(self.in_game_music).to_string()),
            ],
            network: [
                ("Socket", self.network_socket.to_string()),
                ("NetCard", self.network_card.to_string()),
                ("DestNet", self.network_destination.clone()),
                (
                    "NetID",
                    encode_net_id(self.movie_progress[MovieCatalog::YurisRevenge as usize]),
                ),
            ],
            vera: [
                ("FullScreen", format_bool(self.full_screen).to_string()),
                ("Zoom", self.zoom.ini_value().to_string()),
                (
                    "OriginalShape",
                    format_bool(self.original_shape).to_string(),
                ),
                (
                    "SidebarColumns",
                    self.sidebar_columns.ini_value().to_string(),
                ),
                (
                    "YROriginalStyle",
                    format_bool(self.yr_original_style).to_string(),
                ),
                ("SkipIntro", format_bool(self.skip_intro).to_string()),
                ("ShiftQueue", format_bool(self.production_shortcuts).to_string()),
                ("ShiftQueueCount", self.shift_queue_count.to_string()),
                ("SoloSkirmish", format_bool(self.solo_skirmish).to_string()),
                (
                    "MovieSubtitleOutline",
                    format_bool(self.movie_subtitle_outline).to_string(),
                ),
                ("AutosaveMinutes", self.autosave_minutes.to_string()),
                (
                    "SaveCompression",
                    format_bool(self.save_compression).to_string(),
                ),
                (
                    "CommanderFeedback",
                    format_bool(self.commander_feedback).to_string(),
                ),
                (
                    "CustomEndGameBanner",
                    format_bool(self.custom_end_game_banner).to_string(),
                ),
                (
                    "CustomEndGameScore",
                    format_bool(self.custom_end_game_score).to_string(),
                ),
                (
                    "CustomEndGameMovie",
                    format_bool(self.custom_end_game_movie).to_string(),
                ),
                (
                    "MouseWheelZoom",
                    format_bool(self.mouse_wheel_zoom).to_string(),
                ),
                ("InGameUiScale", self.in_game_ui_scale.to_string()),
                ("InGameTextScale", self.in_game_text_scale.to_string()),
                (
                    "TouchControls",
                    format_bool(self.touch_controls).to_string(),
                ),
                (
                    "RightClickOrders",
                    format_bool(self.right_click_orders).to_string(),
                ),
                ("HouseColorStrength", self.house_color_strength.to_string()),
                ("Display", self.display.ini_value().to_owned()),
                ("LockCursor", format_bool(self.lock_cursor).to_string()),
                ("VeraIcon", format_bool(self.vera_icon).to_string()),
                ("GraphicsAPI", self.graphics_api.ini_value().to_owned()),
                ("HealthBars", self.health_bars.ini_value().to_string()),
                ("HdRadar", format_bool(self.hd_radar).to_string()),
                (
                    "SmoothSidebar",
                    format_bool(self.smooth_sidebar).to_string(),
                ),
                (
                    "SmoothOnlineMenus",
                    format_bool(self.smooth_online_menus).to_string(),
                ),
                ("WideMainMenu", format_bool(self.wide_main_menu).to_string()),
                (
                    "SkirmishPanelMap",
                    format_bool(self.skirmish_panel_map).to_string(),
                ),
                ("VSync", format_bool(self.vsync).to_string()),
                (
                    "HighRefreshRateInBattle",
                    format_bool(self.high_refresh_rate_in_battle).to_string(),
                ),
                (
                    "HdMapPreviews",
                    format_bool(self.hd_map_previews).to_string(),
                ),
                ("Language", self.language.clone().unwrap_or_default()),
                (
                    "DetailedEvaText",
                    format_bool(self.detailed_eva_text).to_string(),
                ),
                (
                    "ConvenienceHelp",
                    format_bool(self.convenience_help).to_string(),
                ),
                (
                    "BuildingProductionQueue",
                    format_bool(self.building_production_queue).to_string(),
                ),
                ("OriginalAI", format_bool(self.original_ai).to_string()),
                (
                    "CompactSuperTimers",
                    format_bool(self.compact_super_timers).to_string(),
                ),
                (
                    "GroupedSuperTimers",
                    format_bool(self.grouped_super_timers).to_string(),
                ),
                (
                    "SuperweaponBuildingTimers",
                    format_bool(self.superweapon_building_timers).to_string(),
                ),
                (
                    "TerrainDeformation",
                    format_bool(self.terrain_deformation).to_string(),
                ),
                ("SuperweaponLimit", self.superweapon_limit.to_string()),
                ("WasmBudget", self.wasm_budget.to_string()),
                (
                    "SkirmishCheats",
                    format_bool(self.skirmish_cheats).to_string(),
                ),
                ("AutoRepair", format_bool(self.auto_repair).to_string()),
                (
                    "RA2MovieProgress",
                    encode_net_id(self.movie_progress[MovieCatalog::RedAlert2 as usize]),
                ),
                (
                    "MinimapBeacons",
                    format_bool(self.minimap_beacons).to_string(),
                ),
                (
                    "ShowStringKeys",
                    format_bool(self.show_string_keys).to_string(),
                ),
                ("ColorVisionMode", self.color_vision.ini_value().to_string()),
                ("Antialiasing", self.antialiasing.ini_value().to_string()),
                ("HdArt", format_bool(self.hd_art_on).to_string()),
            ],
        }
    }

    /// Transform one raw profile snapshot without performing filesystem I/O.
    pub(crate) fn transform_settings(&self, input: &[u8]) -> Vec<u8> {
        let formatted = self.formatted_sections();
        let options: Vec<_> = formatted
            .options
            .into_iter()
            .filter(|(key, _)| !self.client_owns_launch_preferences || *key != "Difficulty")
            .collect();
        let output = apply_formatted_section(input, OPTIONS_SECTION, &options);
        let output = apply_formatted_section(&output, VIDEO_SECTION, &formatted.video);
        let output = apply_formatted_section(&output, AUDIO_SECTION, &formatted.audio);
        // DestNet is the native byte string returned by NewEdit/ReadString.
        // Re-encoding it as UTF-8 would alter high-byte suffixes accepted by %x.
        let network: Vec<_> = formatted
            .network
            .iter()
            .map(|(key, value)| {
                (
                    *key,
                    value
                        .encode_utf16()
                        .map(|unit| unit as u8)
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        let network: Vec<_> = network
            .iter()
            .map(|(key, bytes)| (*key, bytes.as_slice()))
            .collect();
        let output =
            crate::util::ini_writer::set_ini_byte_values(&output, NETWORK_SECTION, &network);
        let settings: Vec<_> = formatted
            .vera
            .into_iter()
            .filter(|(key, _)| {
                if matches!(*key, "FullScreen" | "VSync") {
                    return false;
                }
                !self.client_owns_launch_preferences
                    || !matches!(
                        *key,
                        "Language"
                            | "HouseColorStrength"
                            | "BuildingProductionQueue"
                            | "OriginalAI"
                            | "CustomEndGameBanner"
                            | "CustomEndGameScore"
                            | "CustomEndGameMovie"
                            | "HdMapPreviews"
                            | "GraphicsAPI"
                    )
            })
            .collect();
        let output = apply_formatted_section(&output, VERA_SECTION, &settings);
        // Keys earlier builds wrote: a windowed launch now always opens
        // centred, at gamemd's startup size, and only shell captures select
        // the offline WOL test service.
        crate::util::ini_writer::remove_ini_keys(
            &output,
            VERA_SECTION,
            &[
                "RA2Look",
                "AudioOutput",
                "Sidebar",
                "RenderInterpolation",
                "VoxelCache",
                "RA2Mode",
                "Kratos",
                "NPatch",
                "Phobos",
                "SoundDefaultsApplied",
                "SkipStartupLogo",
                "WindowX",
                "WindowY",
                "WindowWidth",
                "WindowHeight",
                "WindowMaximized",
                "WolTestService",
            ],
        )
    }

    /// Commit the complete modeled profile with one read and one write.
    ///
    /// `NotFound` is the only read failure that permits creating a new file.
    /// Refusing to replace other unreadable inputs prevents a partial snapshot
    /// from destroying profile bytes owned by other systems.
    pub(crate) fn commit_settings(&self, ra2_dir: &Path) -> io::Result<()> {
        profile_file::update(ra2_dir, |input| self.transform_settings(input))
    }

    /// WOL Options' writer `0x0077DFD0`: the nine `[WOnline]` keys in the
    /// reader's order, `WriteInt` decimal then `WriteBool` yes/no, and then
    /// `INIClass::Save`. Every other section and key is left as it is.
    pub(crate) fn commit_wol_preferences(&self, ra2_dir: &Path) -> io::Result<()> {
        profile_file::update(ra2_dir, |input| self.transform_wol_preferences(input))
    }

    /// The online lobby Options page's writer for `[VERA] TranslateChat=` and
    /// `TranslateMatches=` alone.
    pub(crate) fn commit_chat_translation(&self, ra2_dir: &Path) -> io::Result<()> {
        profile_file::update(ra2_dir, |input| self.transform_chat_translation(input))
    }

    /// The updater's Skip This Version writer: `[VERA] SkipUpdate=` alone.
    pub(crate) fn commit_skipped_update(&self, settings_dir: &Path) -> io::Result<()> {
        profile_file::update(settings_dir, |input| self.transform_skipped_update(input))
    }

    fn transform_skipped_update(&self, input: &[u8]) -> Vec<u8> {
        set_ini_values(
            input,
            VERA_SECTION,
            &[("SkipUpdate", self.skipped_update.as_str())],
        )
    }

    /// The online sign-in's writer: `[VERA] OnlineName=` alone.
    pub(crate) fn commit_online_name(&self, settings_dir: &Path) -> io::Result<()> {
        profile_file::update(settings_dir, |input| self.transform_online_name(input))
    }

    fn transform_online_name(&self, input: &[u8]) -> Vec<u8> {
        set_ini_values(
            input,
            VERA_SECTION,
            &[("OnlineName", self.online_name.as_str())],
        )
    }

    /// The player card's writer: `[VERA] OnlineLocale=` alone.
    pub(crate) fn commit_online_locale(&self, settings_dir: &Path) -> io::Result<()> {
        profile_file::update(settings_dir, |input| self.transform_online_locale(input))
    }

    fn transform_online_locale(&self, input: &[u8]) -> Vec<u8> {
        let locale = self.online_locale.to_string();
        set_ini_values(input, VERA_SECTION, &[("OnlineLocale", locale.as_str())])
    }

    fn transform_chat_translation(&self, input: &[u8]) -> Vec<u8> {
        let chat = self.chat_translation;
        let language = chat
            .language
            .map_or("off", crate::ui::chat_translation::ChatLanguage::tag);
        let output = set_ini_values(
            input,
            VERA_SECTION,
            &[
                ("TranslateChat", language),
                ("TranslateMatches", format_bool(chat.in_matches)),
            ],
        );
        // Earlier builds' Chat Translation page wrote these; nothing reads
        // them. It wrote TranslateMatches too, with the same meaning.
        crate::util::ini_writer::remove_ini_keys(
            &output,
            VERA_SECTION,
            &[
                "TranslateLobby",
                "TranslateRooms",
                "TranslatePrivate",
                "TranslateShowSource",
                "TranslateSameAlphabet",
                "TranslateKnown",
            ],
        )
    }

    fn transform_wol_preferences(&self, input: &[u8]) -> Vec<u8> {
        let p = &self.wol_preferences;
        apply_formatted_section(
            input,
            WONLINE_SECTION,
            &[
                ("AllowPage", p.allow_page.to_string()),
                ("AllowFind", p.allow_find.to_string()),
                ("LangFilter", p.lang_filter.to_string()),
                ("LobMusic", p.lobby_music.to_string()),
                ("ShowAll", p.show_all.to_string()),
                ("DisplayAsian", p.display_asian.to_string()),
                ("DisplayLatin", p.display_latin.to_string()),
                ("DisplayBuddies", format_bool(p.display_buddies).to_owned()),
                ("DisplayClan", format_bool(p.display_clan).to_owned()),
            ],
        )
    }

    /// Injectable form of [`Self::commit_settings`] used to verify the physical
    /// one-read/one-write transaction without touching a user's profile.
    #[cfg(test)]
    pub(crate) fn commit_settings_with<Read, Write>(
        &self,
        ra2_dir: &Path,
        read: Read,
        write: Write,
    ) -> io::Result<()>
    where
        Read: FnOnce(&Path) -> io::Result<Vec<u8>>,
        Write: FnOnce(&Path, &[u8]) -> io::Result<()>,
    {
        profile_file::update_with(ra2_dir, read, write, |input| self.transform_settings(input))
    }
}

/// What the profile answers. Each value's meaning is on its field; the
/// profile changes only through the operations below it.
impl RetailOptionsProfile {
    /// CnCNet owns the next launch's preferences even when the previous game
    /// is still open and saves live controls against an older profile.
    pub(crate) fn leave_launch_preferences_to_client(&mut self) {
        self.client_owns_launch_preferences = true;
    }

    // [Options]
    pub(crate) fn game_speed(&self) -> i32 {
        self.game_speed
    }
    pub(crate) fn difficulty(&self) -> i32 {
        self.difficulty
    }
    pub(crate) fn scroll_rate(&self) -> i32 {
        self.scroll_rate
    }
    pub(crate) fn detail_level(&self) -> i32 {
        self.detail_level
    }
    pub(crate) fn unit_action_lines(&self) -> bool {
        self.unit_action_lines
    }
    pub(crate) fn show_hidden(&self) -> bool {
        self.show_hidden
    }
    pub(crate) fn tooltips(&self) -> bool {
        self.tooltips
    }

    // [Video]
    /// `ScreenWidth` and `ScreenHeight`, the game's screen size.
    pub(crate) fn screen_size(&self) -> (i32, i32) {
        (self.screen_width, self.screen_height)
    }

    // [Audio]
    pub(crate) fn sound_volume(&self) -> f32 {
        self.sound_volume
    }
    pub(crate) fn voice_volume(&self) -> f32 {
        self.voice_volume
    }
    pub(crate) fn score_volume(&self) -> f32 {
        self.score_volume
    }
    pub(crate) fn is_score_repeat(&self) -> bool {
        self.is_score_repeat
    }
    pub(crate) fn is_score_shuffle(&self) -> bool {
        self.is_score_shuffle
    }
    pub(crate) fn in_game_music(&self) -> bool {
        self.in_game_music
    }

    // [WOnline]
    pub(crate) fn wol_preferences(&self) -> WolPreferences {
        self.wol_preferences
    }

    // [VERA]
    pub(crate) fn full_screen(&self) -> bool {
        self.full_screen
    }
    /// Retire the old user choices before projecting a running game.
    pub(crate) fn apply_display_defaults(&mut self) {
        self.detail_level = 2;
        self.high_refresh_rate_in_battle = true;
        self.original_shape = false;
        self.color_vision = ColorVisionMode::Off;
        self.zoom = Zoom::Auto;
        self.display = DisplayTarget::Auto;
    }

    /// Retire the old interface preferences before the running game uses them.
    pub(crate) fn apply_interface_defaults(&mut self) {
        self.sidebar_columns = SidebarColumns::Two;
        self.health_bars = HealthBarMode::Vanilla;
        self.hd_radar = false;
        self.smooth_sidebar = false;
        self.compact_super_timers = false;
        self.grouped_super_timers = false;
        self.detailed_eva_text = false;
        self.convenience_help = false;
    }

    /// Resolve the client's auto choice once for this launch.
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    pub(crate) fn set_default_game_resolution(&mut self, resolution: ScreenSize) {
        self.game_resolution.get_or_insert(resolution);
    }

    pub(crate) fn game_resolution(&self) -> Option<ScreenSize> {
        self.game_resolution
    }

    pub(crate) fn performance_stats(&self) -> bool {
        self.performance_stats
    }

    pub(crate) fn zoom(&self) -> Zoom {
        self.zoom
    }
    pub(crate) fn original_shape(&self) -> bool {
        self.original_shape
    }
    pub(crate) fn sidebar_columns(&self) -> SidebarColumns {
        self.sidebar_columns
    }
    pub(crate) fn skip_intro(&self) -> bool {
        self.skip_intro
    }
    pub(crate) fn show_string_keys(&self) -> bool {
        self.show_string_keys
    }
    pub(crate) fn mouse_wheel_zoom(&self) -> bool {
        self.mouse_wheel_zoom
    }
    #[cfg(target_os = "android")]
    pub(crate) fn touch_controls(&self) -> bool {
        self.touch_controls
    }
    pub(crate) fn right_click_orders(&self) -> bool {
        self.right_click_orders
    }
    pub(crate) fn lock_cursor(&self) -> bool {
        self.lock_cursor
    }
    pub(crate) fn vera_icon(&self) -> bool {
        self.vera_icon
    }
    pub(crate) fn graphics_api(&self) -> GraphicsApi {
        self.graphics_api
    }

    pub(crate) fn wide_main_menu(&self) -> bool {
        self.wide_main_menu
    }
    pub(crate) fn skirmish_panel_map(&self) -> bool {
        self.skirmish_panel_map
    }
    pub(crate) fn vsync(&self) -> bool {
        self.vsync
    }
    pub(crate) fn high_refresh_rate_in_battle(&self) -> bool {
        self.high_refresh_rate_in_battle
    }
    pub(crate) fn house_color_strength(&self) -> u8 {
        self.house_color_strength
    }
    pub(crate) fn production_shortcuts(&self) -> bool {
        self.production_shortcuts
    }
    pub(crate) fn shift_queue_count(&self) -> u32 {
        self.shift_queue_count
    }
    pub(crate) fn auto_repair(&self) -> bool {
        self.auto_repair
    }
    pub(crate) fn minimap_beacons(&self) -> bool {
        self.minimap_beacons
    }
    pub(crate) fn terrain_deformation(&self) -> bool {
        self.terrain_deformation
    }
    pub(crate) fn skirmish_cheats(&self) -> bool {
        self.skirmish_cheats
    }
    pub(crate) fn superweapon_limit(&self) -> u8 {
        self.superweapon_limit
    }
    pub(crate) fn wasm_budget(&self) -> u32 {
        self.wasm_budget
    }
    pub(crate) fn autosave_minutes(&self) -> u8 {
        self.autosave_minutes
    }
    pub(crate) fn save_compression(&self) -> bool {
        self.save_compression
    }
    pub(crate) fn solo_skirmish(&self) -> bool {
        self.solo_skirmish
    }
    pub(crate) fn movie_subtitle_outline(&self) -> bool {
        self.movie_subtitle_outline
    }
    pub(crate) fn commander_feedback(&self) -> bool {
        self.commander_feedback
    }
    pub(crate) fn custom_end_game_banner(&self) -> bool {
        self.custom_end_game_banner
    }
    pub(crate) fn custom_end_game_score(&self) -> bool {
        self.custom_end_game_score
    }
    pub(crate) fn custom_end_game_movie(&self) -> bool {
        self.custom_end_game_movie
    }
    pub(crate) fn health_bars(&self) -> HealthBarMode {
        self.health_bars
    }
    pub(crate) fn antialiasing(&self) -> crate::ui::main_menu_dialogs::options::Antialiasing {
        self.antialiasing
    }

    pub(crate) fn color_vision(&self) -> ColorVisionMode {
        self.color_vision
    }
    pub(crate) fn hd_art_on(&self) -> bool {
        self.hd_art_on
    }
    pub(crate) fn chat_translation(&self) -> ChatTranslation {
        self.chat_translation
    }
    pub(crate) fn language(&self) -> Option<&str> {
        self.language.as_deref()
    }
    pub(crate) fn skipped_update(&self) -> &str {
        &self.skipped_update
    }
    pub(crate) fn online_name(&self) -> &str {
        &self.online_name
    }
    pub(crate) fn online_locale(&self) -> i32 {
        self.online_locale
    }
    pub(crate) fn display(&self) -> &DisplayTarget {
        &self.display
    }
    pub(crate) fn detailed_eva_text(&self) -> bool {
        self.detailed_eva_text
    }
    pub(crate) fn convenience_help(&self) -> bool {
        self.convenience_help
    }
    pub(crate) fn building_production_queue(&self) -> bool {
        self.building_production_queue
    }
    pub(crate) fn original_ai(&self) -> bool {
        self.original_ai
    }
    pub(crate) fn compact_super_timers(&self) -> bool {
        self.compact_super_timers
    }
    pub(crate) fn grouped_super_timers(&self) -> bool {
        self.grouped_super_timers
    }
    pub(crate) fn superweapon_building_timers(&self) -> bool {
        self.superweapon_building_timers
    }

    /// Whether an Options page box shows ticked from the profile: false for
    /// Full Screen and the FPS readout, which it does not store.
    pub(crate) fn box_ticked(&self, id: LauncherCheckboxId) -> bool {
        self.stored_box(id).is_some_and(|on| *on)
    }

    /// This frame's matrix for the shared frame-output filter
    /// (`[VERA] ColorVisionMode=`), or `None` for `Off`. Presentation only;
    /// the simulation never reads it, and the frame reads it live. Startup
    /// publishes it before an `AppState` exists: `render/` only ever sees a
    /// plain matrix.
    pub(crate) fn color_vision_matrix(&self) -> Option<crate::render::color_vision::Mat3> {
        use crate::render::color_vision as cv;
        use crate::ui::main_menu_dialogs::options::ColorVisionMode as Mode;
        match self.color_vision {
            Mode::Off => None,
            Mode::Generic | Mode::Deuteranopia => Some(cv::CORRECT_DEUTERANOPIA),
            Mode::Protanopia => Some(cv::CORRECT_PROTANOPIA),
            Mode::Tritanopia => Some(cv::CORRECT_TRITANOPIA),
        }
    }

    /// Whether VERA's HD radar draws (`[VERA] HdRadar=`); a capture takes its
    /// profile's choice (`CaptureRun::choices`).
    pub(crate) fn draws_hd_radar(&self, capture: Option<&CapturePresentation>) -> bool {
        capture.map_or(self.hd_radar, |capture| capture.hd_radar)
    }

    /// Whether VERA's smooth sidebar draws (`[VERA] SmoothSidebar=`); a
    /// capture takes its profile's choice.
    pub(crate) fn draws_smooth_sidebar(&self, capture: Option<&CapturePresentation>) -> bool {
        capture.map_or(self.smooth_sidebar, |capture| capture.smooth_sidebar)
    }

    pub(crate) fn in_game_ui_scale(&self) -> i32 {
        self.in_game_ui_scale
    }

    pub(crate) fn choose_in_game_ui_scale(&mut self, percent: i32) {
        self.in_game_ui_scale = display_scale(LauncherTrackbarId::InGameUiScale, percent);
    }

    pub(crate) fn in_game_text_scale(&self) -> i32 {
        self.in_game_text_scale
    }

    pub(crate) fn battle_text_scale(&self) -> f32 {
        self.in_game_text_scale as f32 / 100.0
    }

    pub(crate) fn choose_in_game_text_scale(&mut self, percent: i32) {
        self.in_game_text_scale = display_scale(LauncherTrackbarId::InGameTextScale, percent);
    }

    /// Leave room for the smallest supported in-game menu at the chosen scale.
    /// Keep the preferred size so it can take effect on a larger frame.
    pub(crate) fn sidebar_percent(
        &self,
        capture: Option<&CapturePresentation>,
        width: u32,
        height: u32,
    ) -> u32 {
        if let Some(capture) = capture {
            return capture.sidebar.percent(width, height);
        }
        let fit = (width.saturating_mul(100) / 640).min(height.saturating_mul(100) / 480);
        (self.in_game_ui_scale as u32).min(fit.max(100))
    }

    /// Whether the setup screens show VERA's own map pictures
    /// (`[VERA] HdMapPreviews=`, `app::map_picture`). Captures keep the map's
    /// `[PreviewPack]` picture, which retail comparisons check, and the
    /// browser build cannot start the hidden run that draws one.
    pub(crate) fn shows_hd_map_previews(&self, capture: Option<&CapturePresentation>) -> bool {
        crate::ui::main_menu_dialogs::options::HAS_HD_MAP_PREVIEWS
            && capture.is_none()
            && self.hd_map_previews
    }

    /// Whether VERA's online client draws its enlarged art smoothed
    /// (`[VERA] SmoothOnlineMenus=`). The native-UI diagnostics, the only
    /// sessions without that client, keep their art's own pixels.
    pub(crate) fn draws_smooth_online_menus(&self, native_shell_ui: bool) -> bool {
        self.smooth_online_menus && !native_shell_ui
    }
}

/// The profile value behind an Options page box, borrowed with `$borrow`
/// (`&` or `&mut`). Full Screen and the FPS readout are the window's and the
/// renderer's live state, which no profile stores.
macro_rules! stored_box {
    ($profile:expr, $id:expr, $($borrow:tt)+) => {{
        use LauncherCheckboxId as C;
        Some(match $id {
            C::FullScreen | C::PerformanceStats => return None,
            C::Tooltips => $($borrow)+ $profile.tooltips,
            C::TargetLines => $($borrow)+ $profile.unit_action_lines,
            C::ShowHidden => $($borrow)+ $profile.show_hidden,
            C::OriginalShape => $($borrow)+ $profile.original_shape,
            C::YrOriginalStyle => $($borrow)+ $profile.yr_original_style,
            C::MouseWheelZoom => $($borrow)+ $profile.mouse_wheel_zoom,
            #[cfg(target_os = "android")]
            C::TouchControls => $($borrow)+ $profile.touch_controls,
            C::RightClickOrders => $($borrow)+ $profile.right_click_orders,
            C::MinimapBeacons => $($borrow)+ $profile.minimap_beacons,
            C::LockCursor => $($borrow)+ $profile.lock_cursor,
            C::VeraIcon => $($borrow)+ $profile.vera_icon,
            C::SmoothOnlineMenus => $($borrow)+ $profile.smooth_online_menus,
            C::WideMainMenu => $($borrow)+ $profile.wide_main_menu,
            C::VSync => $($borrow)+ $profile.vsync,
            C::HighRefreshRateInBattle => $($borrow)+ $profile.high_refresh_rate_in_battle,
            C::HdMapPreviews => $($borrow)+ $profile.hd_map_previews,
            C::SkipIntro => $($borrow)+ $profile.skip_intro,
            C::ShowStringKeys => $($borrow)+ $profile.show_string_keys,
            C::CustomEndGameBanner => $($borrow)+ $profile.custom_end_game_banner,
            C::CustomEndGameScore => $($borrow)+ $profile.custom_end_game_score,
            C::CustomEndGameMovie => $($borrow)+ $profile.custom_end_game_movie,
            C::BuildingProductionQueue => $($borrow)+ $profile.building_production_queue,
            C::OriginalAi => $($borrow)+ $profile.original_ai,
        })
    }};
}

/// How the profile changes, named for what the player or the game does. The
/// caller that changes it saves it where it did before.
impl RetailOptionsProfile {
    fn stored_box(&self, id: LauncherCheckboxId) -> Option<&bool> {
        stored_box!(self, id, &)
    }

    fn stored_box_mut(&mut self, id: LauncherCheckboxId) -> Option<&mut bool> {
        stored_box!(self, id, &mut)
    }

    /// An Options page box ticked or unticked, which the profile keeps at
    /// once; Full Screen and the FPS readout keep nothing here.
    pub(crate) fn tick_box(&mut self, id: LauncherCheckboxId, on: bool) {
        if let Some(stored) = self.stored_box_mut(id) {
            *stored = on;
        }
    }

    /// The Options page's Zoom list.
    pub(crate) fn choose_zoom(&mut self, zoom: Zoom) {
        self.zoom = zoom;
    }

    /// The Options page's Colour Vision list.
    pub(crate) fn choose_antialiasing(&mut self, mode: crate::ui::main_menu_dialogs::options::Antialiasing) {
        self.antialiasing = mode;
    }

    pub(crate) fn choose_color_vision(&mut self, mode: ColorVisionMode) {
        self.color_vision = mode;
    }

    /// HD art on or off: the Options page's HD Look list and the HD art key.
    pub(crate) fn show_hd_art(&mut self, on: bool) {
        self.hd_art_on = on;
    }

    /// The Options page's Display list.
    pub(crate) fn choose_display(&mut self, display: DisplayTarget) {
        self.display = display;
    }

    /// The Options page's House Color Strength slider.
    pub(crate) fn choose_house_color_strength(&mut self, strength: u8) {
        self.house_color_strength = strength;
    }

    /// The Options page's Language list, once the language is in use.
    pub(crate) fn choose_language(&mut self, tag: String) {
        self.language = Some(tag);
    }

    /// The accepted Detail of `OptionsClass__ApplyFromLauncherDialog`
    /// `0x0055FAA0`. Answers whether it changed: the lighting resamples
    /// only then.
    pub(crate) fn choose_detail_level(&mut self, detail: i32) -> bool {
        let changed = self.detail_level != detail;
        self.detail_level = detail;
        changed
    }

    /// The difficulty the Options page, the campaign's difficulty choice or a
    /// spawned campaign chose.
    pub(crate) fn choose_difficulty(&mut self, difficulty: i32) {
        self.difficulty = difficulty;
    }

    /// The Options page's accepted Scroll Rate.
    pub(crate) fn choose_scroll_rate(&mut self, rate: i32) {
        self.scroll_rate = rate;
    }

    /// The game speed the in-game Game Controls page or a spawned match chose.
    pub(crate) fn choose_game_speed(&mut self, speed: i32) {
        self.game_speed = speed;
    }

    /// One channel's volume through its setter, `0x005FA4A0` (Score, with
    /// [`Self::set_score_volume`]'s upper-only clamp), `0x005FA510` (Sound) or
    /// `0x005FA590` (Voice). Answers the value stored, which the channel's
    /// output then takes.
    pub(crate) fn store_volume(&mut self, channel: AudioVolume, volume: f32) -> f32 {
        match channel {
            AudioVolume::Score => {
                self.set_score_volume(f64::from(volume));
                self.score_volume
            }
            AudioVolume::Sound => {
                self.sound_volume = volume;
                volume
            }
            AudioVolume::Voice => {
                self.voice_volume = volume;
                volume
            }
        }
    }

    /// The Sound page's Play (on) and Stop (off).
    pub(crate) fn choose_in_game_music(&mut self, on: bool) {
        self.in_game_music = on;
    }

    /// The Sound page's Shuffle (`shuffle`) or Repeat box: the two exclude
    /// each other (`0x006B6300`). Answers `(repeat, shuffle)`, which the theme
    /// player takes.
    pub(crate) fn toggle_score_option(&mut self, shuffle: bool) -> (bool, bool) {
        if shuffle {
            self.is_score_shuffle = !self.is_score_shuffle;
            if self.is_score_shuffle {
                self.is_score_repeat = false;
            }
        } else {
            self.is_score_repeat = !self.is_score_repeat;
            if self.is_score_repeat {
                self.is_score_shuffle = false;
            }
        }
        (self.is_score_repeat, self.is_score_shuffle)
    }

    /// A match's hotkey shows or hides the super weapon building timers; the
    /// next scenario starts from the choice.
    pub(crate) fn show_superweapon_building_timers(&mut self, on: bool) {
        self.superweapon_building_timers = on;
    }


    /// A main-menu typed code (`0x00531EB9..0x00531EC8`): `HIRES` and `TOGGLE`
    /// toggle the `[Video]` bytes behind them, which the native writer never
    /// saves; the other codes' flags are the typed-code buffer's own. VERA's
    /// Options page has no resolution list to read AllowHiResModes
    /// (`0x0056017A..0x005601FA`), and AllowModeToggle is read only at
    /// startup, so neither code changes anything else this session.
    pub(crate) fn toggle_typed_code(&mut self, code: MainMenuTypedCode) {
        let flag = match code {
            MainMenuTypedCode::HiRes => &mut self.allow_hi_res_modes,
            MainMenuTypedCode::Toggle => &mut self.allow_mode_toggle,
            MainMenuTypedCode::Pengo | MainMenuTypedCode::TheTeam => return,
        };
        *flag = !*flag;
    }

    /// `Main__PrepareSession` before a LAN or WOL session clears `HIRES`'s
    /// byte; `TOGGLE`'s row keeps its own.
    pub(crate) fn prepare_network_session(&mut self) {
        self.allow_hi_res_modes = false;
    }

    /// VERA's Switch Layout on the wide Skirmish page: its map preview moves
    /// between the right panel and large under the player rows.
    pub(crate) fn switch_skirmish_layout(&mut self) {
        self.skirmish_panel_map = !self.skirmish_panel_map;
    }

    /// The skirmish Game Options box's OK: the rules the next game reads.
    pub(crate) fn keep_skirmish_rules(
        &mut self,
        superweapon_limit: u8,
        terrain_deformation: bool,
        skirmish_cheats: bool,
    ) {
        self.superweapon_limit = superweapon_limit;
        self.terrain_deformation = terrain_deformation;
        self.skirmish_cheats = skirmish_cheats;
    }

    /// WOL Options' OK: the nine `[WOnline]` preferences and the page's chat
    /// translation. Answers whether the translation changed, which decides
    /// its own write.
    pub(crate) fn accept_wol_options(
        &mut self,
        preferences: WolPreferences,
        translation: ChatTranslation,
    ) -> bool {
        self.wol_preferences = preferences;
        let changed = self.chat_translation != translation;
        self.chat_translation = translation;
        changed
    }

    /// WOL Options' Lobby Music box.
    pub(crate) fn choose_lobby_music(&mut self, lobby_music: i32) {
        self.wol_preferences.lobby_music = lobby_music;
    }

    /// The online lobby Options page's translation list. Answers whether the
    /// pick changed the translation.
    pub(crate) fn choose_chat_translation(&mut self, translation: ChatTranslation) -> bool {
        let changed = self.chat_translation != translation;
        self.chat_translation = translation;
        changed
    }

    /// The name of a successful online sign-in, or none once that account is
    /// deleted. Answers whether it changed.
    pub(crate) fn remember_online_name(&mut self, name: &str) -> bool {
        if self.online_name == name {
            return false;
        }
        self.online_name = name.to_owned();
        true
    }

    /// The player card's country. Answers whether it changed.
    pub(crate) fn choose_online_locale(&mut self, locale: i32) -> bool {
        let changed = self.online_locale != locale;
        self.online_locale = locale;
        changed
    }

    /// The `WOL:ResolutionLimited*` box's Yes: the channel's limited screen
    /// size.
    pub(crate) fn accept_resolution_limit(&mut self, width: i32, height: i32) {
        self.screen_width = width;
        self.screen_height = height;
    }

    /// The updater's Skip This Version.
    pub(crate) fn skip_update(&mut self, version: String) {
        self.skipped_update = version;
    }

    /// The window's own full-screen state, which the profile follows every
    /// event-loop pass. Answers whether it changed.
    pub(crate) fn follow_full_screen(&mut self, full_screen: bool) -> bool {
        let changed = self.full_screen != full_screen;
        self.full_screen = full_screen;
        changed
    }

    /// A shell capture's request: its wide menus and the wide Skirmish page's
    /// map placement.
    pub(crate) fn apply_capture_layout(&mut self, wide_main_menu: bool, skirmish_panel_map: bool) {
        self.wide_main_menu = wide_main_menu;
        self.skirmish_panel_map = skirmish_panel_map;
    }

    /// The movies capture's diagnostic override: every movie of `catalog`
    /// unlocked.
    pub(crate) fn unlock_every_movie(&mut self, catalog: MovieCatalog) {
        self.movie_progress[catalog as usize] = catalog.full_progress();
    }
}

#[cfg(test)]
impl RetailOptionsProfile {
    /// Test hook: the profile a `VERA.INI` holding `text` loads, through the
    /// production reader.
    pub(crate) fn from_ini_text(text: &str) -> Self {
        let ini = IniFile::from_bytes(text.as_bytes()).expect("test VERA.INI parses");
        let mut profile = Self::default();
        profile.apply_ini(&ini);
        profile
    }

    /// Test hook: a profile whose three volumes hold `volume` as stored, past
    /// the clamps of the reader and of [`Self::store_volume`], for the edges
    /// of the controls' own projections.
    pub(crate) fn with_raw_volumes(volume: f32) -> Self {
        Self {
            score_volume: volume,
            sound_volume: volume,
            voice_volume: volume,
            ..Self::default()
        }
    }
}

/// `0x0077DED0`: ReadInt `0x5276D0` for seven keys and ReadBool `0x5295F0`
/// for two, each with a constant default (not the retained value), no clamps.
fn read_wol_preferences(
    wonline: &crate::rules::ini_parser::IniSection,
) -> crate::ui::wol_options::WolPreferences {
    crate::ui::wol_options::WolPreferences {
        allow_page: wonline.read_int("AllowPage", 1),
        allow_find: wonline.read_int("AllowFind", 1),
        lang_filter: wonline.read_int("LangFilter", 1),
        lobby_music: wonline.read_int("LobMusic", 1),
        show_all: wonline.read_int("ShowAll", 1),
        display_asian: wonline.read_int("DisplayAsian", 1),
        display_latin: wonline.read_int("DisplayLatin", 1),
        display_buddies: wonline.read_bool("DisplayBuddies", false),
        display_clan: wonline.read_bool("DisplayClan", false),
    }
}

fn upper_only_volume(value: f64) -> f32 {
    // An explicit branch matters for NaN: native's ordered comparison is
    // false, so NaN passes through instead of `min` selecting the other input.
    if value >= 1.0 { 1.0 } else { value as f32 }
}

fn format_bool(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

/// Lift a configured `[VERA] ShiftQueueCount=` into the range a click can use.
///
/// `read_int` answers 0 for a present-but-nonnumeric value and a hand-edited
/// file can hold any `i32`, so both ends are clamped: below the minimum a
/// click would queue nothing, above the maximum one press could flood the
/// strip past what the factory would ever accept from one click.
fn clamp_shift_queue_count(value: i32) -> u32 {
    value.clamp(
        *SHIFT_QUEUE_COUNT_RANGE.start() as i32,
        *SHIFT_QUEUE_COUNT_RANGE.end() as i32,
    ) as u32
}

fn apply_formatted_section(
    input: &[u8],
    section: &str,
    values: &[(&'static str, String)],
) -> Vec<u8> {
    let borrowed: Vec<(&str, &str)> = values
        .iter()
        .map(|(key, value)| (*key, value.as_str()))
        .collect();
    set_ini_values(input, section, &borrowed)
}

/// The NetID obfuscation: every UTF-16 unit is bitwise-NOT'd, and a unit
/// that becomes zero is stored as `0xFFFF` so the string keeps its length
/// (`0x005FABD2..0x005FABEC`, `0x005FAFC6..0x005FAFE0`).
fn flip_net_id_units(units: &[u16]) -> Vec<u16> {
    units
        .iter()
        .map(|unit| match !unit {
            0 => 0xFFFF,
            flipped => flipped,
        })
        .collect()
}

/// Decode `[Network] NetID` into movie progress. Both fields start at -1, the
/// first two `wcstok(L" ")` tokens are read with `wcstol` minus one, and a
/// value beyond the edition's last row falls back to -1 (gamemd 0x005FAC36,
/// RA2 game.exe 0x005D90D3).
fn decode_net_id(section: &IniSection, key: &str, catalog: MovieCatalog) -> MovieProgress {
    let units = section.read_comma_hex_utf16(key, &[], NET_ID_UNITS);
    let text = flip_net_id_units(&units);
    let mut tokens = text
        .split(|unit| *unit == u16::from(b' '))
        .filter(|token| !token.is_empty());
    let mut progress = MovieProgress::default();
    if let Some(token) = tokens.next() {
        progress.soviet = crate::util::native_string::crt_wcstol(token, 10).wrapping_sub(1);
        if let Some(token) = tokens.next() {
            progress.allied = crate::util::native_string::crt_wcstol(token, 10).wrapping_sub(1);
        }
    }
    let last = catalog.full_progress();
    let clamp = |value, last| {
        if (-1..=last).contains(&value) {
            value
        } else {
            -1
        }
    };
    progress.soviet = clamp(progress.soviet, last.soviet);
    progress.allied = clamp(progress.allied, last.allied);
    progress
}

/// Encode movie progress the way `WriteToINI` does: `swprintf(L"%d %d",
/// soviet + 1, allied + 1)`, flipped, then written as comma hex.
fn encode_net_id(progress: MovieProgress) -> String {
    let text = format!(
        "{} {}",
        progress.soviet.wrapping_add(1),
        progress.allied.wrapping_add(1)
    );
    let units: Vec<u16> = text.encode_utf16().collect();
    crate::rules::ini_value::encode_comma_hex_utf16(&flip_net_id_units(&units))
}

#[cfg(all(test, tests_app))]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    #[test]
    fn network_settings_read_native_defaults_and_narrow_socket_only() {
        let defaults = load_snapshot(&RetailStartupOptions::default(), b"").retained_profile;
        assert_eq!((defaults.network_socket, defaults.network_card), (65535, 0));
        assert!(defaults.network_destination.is_empty());
        let loaded = load_snapshot(
            &RetailStartupOptions::default(),
            b"[Network]\nSocket=65536\nNetCard=-2\nDestNet=  aa.bb.cc.dd  \n",
        )
        .retained_profile;
        assert_eq!((loaded.network_socket, loaded.network_card), (0, -2));
        assert_eq!(loaded.network_destination, "aa.bb.cc.dd");
    }

    #[test]
    fn destination_round_trips_native_bytes_without_utf8_encoding() {
        let loaded = load_snapshot(
            &RetailStartupOptions::default(),
            b"[Network]\nDestNet=1\xe9.2.3.4\n",
        )
        .retained_profile;
        let output = loaded.transform_settings(b"[Network]\nDestNet=old\n");
        let reloaded = load_snapshot(&RetailStartupOptions::default(), &output).retained_profile;
        assert_eq!(loaded.network_destination, "1é.2.3.4");
        assert_eq!(reloaded.network_destination, loaded.network_destination);
    }

    fn load_snapshot(startup: &RetailStartupOptions, bytes: &[u8]) -> RetailOptionsLoad {
        RetailOptionsLoad::from_settings_with(Path::new("C:/retail"), startup, |_| {
            Ok(bytes.to_vec())
        })
    }

    /// Executed Options5FA4A0 controls retain the input/store f32 bits,
    /// including upper clamp, signed zero, negative and nonfinite values.
    #[test]
    fn score_volume_store_matches_native_options_setter() {
        let corpus: serde_json::Value = serde_json::from_str(crate::test_fixture::text(
            "tools/storage_oracle/sound_theme_metadata.json",
        ))
        .unwrap();
        let cases = corpus["score_volume_cases"].as_array().unwrap();
        assert_eq!(cases.len(), 16);
        for case in cases {
            let input = f32::from_bits(case["input_f32_bits"].as_u64().unwrap() as u32);
            let mut profile = RetailOptionsProfile::default();
            profile.set_score_volume(f64::from(input));
            assert_eq!(
                profile.score_volume.to_bits(),
                case["stored_f32_bits"].as_u64().unwrap() as u32,
                "{case}"
            );
        }
    }

    #[test]
    fn first_start_preserves_imported_audio_and_keeps_saved_choices() {
        let audio = |p: &RetailOptionsProfile| {
            (
                p.sound_volume,
                p.voice_volume,
                p.score_volume,
                p.is_score_repeat,
                p.is_score_shuffle,
                p.sound_latency,
                p.in_game_music,
            )
        };
        let startup = RetailStartupOptions::default();
        // A profile the original game or an older VERA20k wrote.
        let old = b"[Options]\nGameSpeed=5\n[Audio]\nSoundVolume=0.5\nVoiceVolume=0.6\n\
ScoreVolume=0.3\nIsScoreShuffle=yes\nSoundLatency=4\nInGameMusic=no\n[VERA]\nZoom=150\n";
        let first = load_snapshot(&startup, old).retained_profile;
        assert_eq!(first.sound_volume, 0.5);
        assert_eq!(first.voice_volume, 0.6);
        assert_eq!(first.score_volume, 0.3);
        assert!(first.is_score_shuffle);
        assert!(!first.in_game_music);
        assert_eq!(first.game_speed, 5);

        // Any save records it, so the player's choices survive restarts.
        let chosen = RetailOptionsProfile {
            sound_volume: 0.25,
            ..first
        };
        let saved = chosen.transform_settings(old);
        let second = load_snapshot(&startup, &saved).retained_profile;
        assert_eq!(audio(&second), audio(&chosen));
    }

    #[test]
    fn width_only_snapshot_uses_fallback_window_then_rereads_retained_width() {
        let reads = Cell::new(0);
        let load = RetailOptionsLoad::from_settings_with(
            Path::new("C:/retail"),
            &RetailStartupOptions::default(),
            |path| {
                reads.set(reads.get() + 1);
                assert_eq!(path, Path::new("C:/retail").join(profile_file::FILENAME));
                Ok(b"[Options]\nGameSpeed=5\n[Video]\nScreenWidth=640\n".to_vec())
            },
        );

        assert_eq!(reads.get(), 1, "both semantic reads share one snapshot");
        assert_eq!(
            load.startup_shell_screen,
            ScreenSize {
                width: 800,
                height: 600,
            }
        );
        assert_eq!(
            (
                load.retained_profile.screen_width,
                load.retained_profile.screen_height,
            ),
            (640, 600)
        );
        assert_eq!(
            load.retained_profile.game_speed, 5,
            "the later pass still loads non-Video profile fields"
        );
    }

    #[test]
    fn no_snapshot_paths_preserve_complete_argv_and_fallback_partial_argv() {
        let complete = RetailStartupOptions {
            screen_width: 1024,
            screen_height: 768,
            ..RetailStartupOptions::default()
        };
        let missing =
            RetailOptionsLoad::from_settings_with(Path::new("C:/retail"), &complete, |_| {
                Err(io::Error::new(io::ErrorKind::NotFound, "missing"))
            });
        assert_eq!(
            missing.startup_shell_screen,
            ScreenSize {
                width: 800,
                height: 600,
            }
        );
        assert_eq!(
            (
                missing.retained_profile.screen_width,
                missing.retained_profile.screen_height,
            ),
            (1024, 768)
        );

        let partial = RetailStartupOptions {
            screen_width: 1280,
            screen_height: SCREEN_SIZE_UNSET,
            ..RetailStartupOptions::default()
        };
        let partial = RetailOptionsLoad::without_settings(&partial);
        assert_eq!(
            partial.startup_shell_screen,
            ScreenSize {
                width: 800,
                height: 600,
            }
        );
        assert_eq!(
            (
                partial.retained_profile.screen_width,
                partial.retained_profile.screen_height,
            ),
            (800, 600)
        );
    }

    #[test]
    fn vera_display_preferences_round_trip_in_their_own_section() {
        use crate::ui::main_menu_dialogs::options::{SidebarColumns, Zoom};
        let defaults = load_snapshot(
            &RetailStartupOptions::default(),
            b"[Video]\nScreenWidth=800\n",
        );
        assert!(!defaults.retained_profile.full_screen);
        assert_eq!(defaults.retained_profile.zoom, Zoom::Auto);
        assert!(!defaults.retained_profile.original_shape);
        // The sidebar keeps gamemd's two columns until the list says otherwise.
        assert_eq!(
            defaults.retained_profile.sidebar_columns,
            SidebarColumns::Two
        );
        assert!(!defaults.retained_profile.yr_original_style);
        assert!(!defaults.retained_profile.production_shortcuts);
        // The retail minimum-player gate stays until SoloSkirmish= is enabled.
        assert!(!defaults.retained_profile.solo_skirmish);
        assert_eq!(
            defaults.retained_profile.shift_queue_count,
            DEFAULT_SHIFT_QUEUE_COUNT
        );

        let load = load_snapshot(
            &RetailStartupOptions::default(),
            b"[VERA]\nFullScreen=yes\nZoom=2\nOriginalShape=yes\nSidebar=150\nShiftQueue=yes\nShiftQueueCount=8\nSoloSkirmish=yes\n",
        );
        assert!(load.retained_profile.full_screen);
        // The first release saved the whole factor.
        assert_eq!(load.retained_profile.zoom, Zoom::Percent(200));
        assert!(load.retained_profile.original_shape);
        assert!(!load.retained_profile.yr_original_style);
        assert!(!load.retained_profile.skip_intro);
        assert!(load.retained_profile.production_shortcuts);
        assert!(load.retained_profile.solo_skirmish);
        assert_eq!(load.retained_profile.shift_queue_count, 8);
        // A value this build doesn't know reads as Auto.
        let unknown = load_snapshot(&RetailStartupOptions::default(), b"[VERA]\nZoom=9\n");
        assert_eq!(unknown.retained_profile.zoom, Zoom::Auto);
        // Nor does an unknown column count leave the original layout.
        let unknown_columns = load_snapshot(
            &RetailStartupOptions::default(),
            b"[VERA]\nSidebarColumns=9\n",
        );
        assert_eq!(
            unknown_columns.retained_profile.sidebar_columns,
            SidebarColumns::Two
        );

        let profile = RetailOptionsProfile {
            full_screen: true,
            zoom: Zoom::Percent(150),
            original_shape: true,
            sidebar_columns: SidebarColumns::Four,
            yr_original_style: true,
            skip_intro: true,
            show_string_keys: true,
            production_shortcuts: true,
            shift_queue_count: 7,
            solo_skirmish: true,
            ..RetailOptionsProfile::default()
        };
        let output = String::from_utf8(
            profile.transform_settings(b"[Video]\r\nScreenWidth=800\r\n[VERA]\r\nFullScreen=yes\r\n"),
        )
        .unwrap();
        assert!(
            output.contains(
                "[VERA]\r\nFullScreen=yes\r\nZoom=150\r\nOriginalShape=yes\r\nSidebarColumns=4\r\nYROriginalStyle=yes\r\nSkipIntro=yes\r\nShiftQueue=yes\r\nShiftQueueCount=7\r\nSoloSkirmish=yes\r\n"
            ),
            "{output}"
        );
        let reread = load_snapshot(&RetailStartupOptions::default(), output.as_bytes());
        assert!(reread.retained_profile.full_screen);
        assert_eq!(reread.retained_profile.zoom, Zoom::Percent(150));
        assert!(reread.retained_profile.original_shape);
        assert_eq!(
            reread.retained_profile.sidebar_columns,
            SidebarColumns::Four
        );
        assert!(reread.retained_profile.yr_original_style);
        assert!(reread.retained_profile.skip_intro);
        assert!(reread.retained_profile.show_string_keys);
        assert!(reread.retained_profile.production_shortcuts);
        assert!(reread.retained_profile.solo_skirmish);
        assert_eq!(reread.retained_profile.shift_queue_count, 7);

        // A profile saved while the switch was `SkipStartupLogo=` keeps its
        // choice, and the next write renames the key.
        let legacy = b"[VERA]\nSkipStartupLogo=yes\n";
        let load = load_snapshot(&RetailStartupOptions::default(), legacy);
        assert!(load.retained_profile.skip_intro);
        let written = String::from_utf8(load.retained_profile.transform_settings(legacy)).unwrap();
        assert!(
            written.contains("SkipIntro=yes") && !written.contains("SkipStartupLogo"),
            "{written}"
        );
    }

    /// A windowed launch opens centred, so the window keys earlier builds
    /// wrote are dropped at the next save.
    #[test]
    fn saved_window_keys_retire() {
        let startup = RetailStartupOptions::default();
        let output = RetailOptionsProfile::default().transform_settings(
            b"[VERA]\nWindowX=5\nWindowY=6\nWindowWidth=1280\nWindowHeight=720\n\
              WindowMaximized=yes\n",
        );
        let ini = IniFile::from_bytes(&output).unwrap();
        let vera = ini.section(VERA_SECTION).unwrap();
        assert!(!vera.keys().any(|key| key.starts_with("Window")));
        let unset = load_snapshot(&startup, &output).retained_profile;
        // The lock starts on, the game icon is the red star, the radar is native
        // and the sidebar and online menus sharp, and map previews are VERA's
        // own, and the main menu 4:3 and wide Skirmish's map large; all
        // eight round-trip.
        assert!(unset.lock_cursor && !unset.vera_icon);
        assert!(!unset.hd_radar && !unset.smooth_sidebar && unset.hd_map_previews);
        assert!(!unset.smooth_online_menus && !unset.wide_main_menu);
        assert!(!unset.skirmish_panel_map);
        assert_eq!(unset.graphics_api, GraphicsApi::Vulkan);
        let changed = RetailOptionsProfile {
            lock_cursor: false,
            vera_icon: true,
            graphics_api: GraphicsApi::DirectX12,
            hd_radar: true,
            smooth_sidebar: true,
            smooth_online_menus: true,
            wide_main_menu: true,
            skirmish_panel_map: true,
            hd_map_previews: false,
            ..RetailOptionsProfile::default()
        }
        .transform_settings(b"");
        let changed = load_snapshot(&startup, &changed).retained_profile;
        assert!(!changed.lock_cursor && changed.vera_icon);
        assert!(changed.hd_radar && changed.smooth_sidebar && !changed.hd_map_previews);
        assert!(changed.smooth_online_menus && changed.wide_main_menu);
        assert!(changed.skirmish_panel_map);
        assert_eq!(changed.graphics_api, GraphicsApi::DirectX12);
        // A hand-typed key reads in any case and spelling the player may use;
        // unrecognized and old automatic settings use Vulkan.
        let typed = load_snapshot(&startup, b"[VERA]\nGraphicsAPI=DirectX12\n").retained_profile;
        assert_eq!(typed.graphics_api, GraphicsApi::DirectX12);
        assert_eq!(typed.graphics_api.backend(), wgpu::Backend::Dx12);
        let typed = load_snapshot(&startup, b"[VERA]\nGraphicsAPI= Vulkan \n").retained_profile;
        assert_eq!(typed.graphics_api.backend(), wgpu::Backend::Vulkan);
        let typed = load_snapshot(&startup, b"[VERA]\nGraphicsAPI=unknown\n").retained_profile;
        assert_eq!(typed.graphics_api, GraphicsApi::Vulkan);
    }

    #[test]
    fn old_opengl_setting_migrates_to_vulkan_on_save() {
        let startup = RetailStartupOptions::default();
        let input = b"[VERA]\nGraphicsAPI=OpenGL\n";
        let profile = load_snapshot(&startup, input).retained_profile;
        assert_eq!(profile.graphics_api.backend(), wgpu::Backend::Vulkan);
        let saved = profile.transform_settings(b"");
        let reloaded = load_snapshot(&startup, &saved).retained_profile;
        assert_eq!(reloaded.graphics_api.backend(), wgpu::Backend::Vulkan);
    }

    #[test]
    fn client_display_preferences_survive_a_save_and_retire_old_choices() {
        let startup = RetailStartupOptions::default();
        let defaults = load_snapshot(&startup, b"").retained_profile;
        assert!(defaults.vsync());
        assert!(!defaults.performance_stats());
        let saved = b"[Options]\nDetailLevel=0\n[VERA]\nGameResolution=1600x900\n\
                      FullScreen=yes\nVSync=no\nPerformanceStats=yes\nHighRefreshRateInBattle=no\n\
                      OriginalShape=yes\nColorVisionMode=2\nZoom=200\nDisplay=old\n";
        let mut profile = load_snapshot(&startup, saved).retained_profile;
        profile.apply_display_defaults();
        assert_eq!(profile.detail_level(), 2);
        assert!(profile.high_refresh_rate_in_battle());
        assert!(!profile.original_shape());
        assert_eq!(profile.color_vision(), ColorVisionMode::Off);
        assert_eq!(profile.zoom(), Zoom::Auto);
        assert_eq!(profile.display(), &DisplayTarget::Auto);

        // The game does not overwrite client choices when it saves an older snapshot.
        let persisted = defaults.transform_settings(saved);
        let profile = load_snapshot(&startup, &persisted).retained_profile;
        assert_eq!(profile.game_resolution(), Some(ScreenSize { width: 1600, height: 900 }));
        assert!(profile.full_screen());
        assert!(!profile.vsync());
        assert!(profile.performance_stats());

        for invalid in ["auto", "0x900", "1280x", "640x479", "9999x1080"] {
            let ini = format!("[VERA]\nGameResolution={invalid}\n");
            assert!(load_snapshot(&startup, ini.as_bytes()).retained_profile.game_resolution().is_none());
        }
    }

    #[test]
    fn active_client_game_preserves_preferences_saved_for_the_next_launch() {
        let startup = RetailStartupOptions::default();
        let mut active = load_snapshot(&startup, b"[Options]\nDifficulty=0\n").retained_profile;
        active.leave_launch_preferences_to_client();
        active.choose_scroll_rate(5);
        let newer = b"[Options]\nDifficulty=2\n[VERA]\nLanguage=de\nHouseColorStrength=4\n\
                      BuildingProductionQueue=yes\nOriginalAI=yes\nCustomEndGameBanner=yes\n\
                      CustomEndGameScore=yes\nCustomEndGameMovie=yes\nHdMapPreviews=no\nGraphicsAPI=dx12\n";
        let saved = active.transform_settings(newer);
        let next_launch = load_snapshot(&startup, &saved).retained_profile;
        assert_eq!(next_launch.difficulty(), 2);
        assert_eq!(next_launch.scroll_rate(), 5);
        assert_eq!(next_launch.language(), Some("de"));
        assert_eq!(next_launch.house_color_strength, 4);
        assert_eq!(next_launch.graphics_api, GraphicsApi::DirectX12);
        assert!(next_launch.building_production_queue && next_launch.original_ai);
        assert!(next_launch.custom_end_game_banner && next_launch.custom_end_game_score);
        assert!(next_launch.custom_end_game_movie && !next_launch.hd_map_previews);

        let standalone = load_snapshot(&startup, b"").retained_profile;
        let saved = standalone.transform_settings(newer);
        let next_launch = load_snapshot(&startup, &saved).retained_profile;
        assert_eq!(next_launch.difficulty(), 1);
        assert_eq!(next_launch.house_color_strength, 1);
    }

    #[test]
    fn interface_defaults_retire_legacy_choices_and_keep_the_three_toggles_editable() {
        let startup = RetailStartupOptions::default();
        let defaults = load_snapshot(&startup, b"").retained_profile;
        assert!(defaults.tooltips && defaults.unit_action_lines && defaults.show_hidden);

        let old = b"[Options]\nToolTips=no\nShowHidden=no\nUnitActionLines=no\n\
                    [VERA]\nSidebar=150\nSidebarColumns=5\nHealthBars=2\nHdRadar=yes\n\
                    SmoothSidebar=yes\nCompactSuperTimers=yes\nGroupedSuperTimers=yes\n\
                    DetailedEvaText=yes\nConvenienceHelp=yes\n";
        let mut profile = load_snapshot(&startup, old).retained_profile;
        profile.apply_interface_defaults();
        assert_eq!(profile.sidebar_percent(None, 800, 600), 125);
        let saved = profile.transform_settings(old);
        assert!(!String::from_utf8_lossy(&saved).contains("\nSidebar="));
        assert_eq!(profile.sidebar_columns(), SidebarColumns::Two);
        assert_eq!(profile.health_bars(), HealthBarMode::Vanilla);
        assert!(!profile.hd_radar && !profile.smooth_sidebar);
        assert!(!profile.compact_super_timers && !profile.grouped_super_timers);
        assert!(!profile.detailed_eva_text && !profile.convenience_help);
        assert!(!profile.tooltips && !profile.unit_action_lines && !profile.show_hidden);
        let reloaded = load_snapshot(&startup, &saved).retained_profile;
        assert!(!reloaded.tooltips && !reloaded.unit_action_lines && !reloaded.show_hidden);
    }

    #[test]
    fn high_refresh_rate_in_battle_round_trips_independently_of_vsync() {
        let startup = RetailStartupOptions::default();
        let saved = b"[VERA]\nVSync=no\n";
        let mut profile = load_snapshot(&startup, saved).retained_profile;
        assert!(!profile.high_refresh_rate_in_battle);

        profile.high_refresh_rate_in_battle = true;
        let enabled = profile.transform_settings(saved);
        let mut profile = load_snapshot(&startup, &enabled).retained_profile;
        assert!(profile.high_refresh_rate_in_battle);
        assert!(!profile.vsync);

        profile.high_refresh_rate_in_battle = false;
        let disabled = profile.transform_settings(&enabled);
        let vera = IniFile::from_bytes(&disabled).unwrap();
        assert!(
            !vera
                .section(VERA_SECTION)
                .unwrap()
                .read_bool("HighRefreshRateInBattle", true)
        );
    }

    #[test]
    fn display_preference_round_trips_through_the_vera_section() {
        use crate::ui::main_menu_dialogs::options::DisplayTarget;
        let startup = RetailStartupOptions::default();
        // Absent and empty both mean Auto: the system chooses, as every
        // earlier build did.
        for input in [
            b"".as_slice(),
            b"[VERA]\n".as_slice(),
            b"[VERA]\nDisplay=\n".as_slice(),
        ] {
            assert_eq!(
                load_snapshot(&startup, input).retained_profile.display,
                DisplayTarget::Auto
            );
        }
        // A named screen survives a restart even when it is unplugged now; the
        // window layer falls back at use, never at read.
        let named = load_snapshot(&startup, b"[VERA]\nDisplay=\\\\.\\DISPLAY2\n");
        assert_eq!(
            named.retained_profile.display,
            DisplayTarget::Fixed("\\\\.\\DISPLAY2".to_owned())
        );
        // The writer emits the key in the VERA block, and a re-read agrees.
        let profile = RetailOptionsProfile {
            display: DisplayTarget::Fixed("\\\\.\\DISPLAY1".to_owned()),
            ..RetailOptionsProfile::default()
        };
        let output = profile.transform_settings(b"[Video]\r\nScreenWidth=800\r\n");
        assert!(
            String::from_utf8_lossy(&output).contains("Display=\\\\.\\DISPLAY1\r\n"),
            "{}",
            String::from_utf8_lossy(&output)
        );
        assert_eq!(
            load_snapshot(&startup, &output).retained_profile.display,
            DisplayTarget::Fixed("\\\\.\\DISPLAY1".to_owned())
        );
        // Auto writes an empty value, which reads back as Auto.
        let auto = RetailOptionsProfile::default()
            .transform_settings(b"[VERA]\nDisplay=\\\\.\\DISPLAY1\n");
        assert_eq!(
            load_snapshot(&startup, &auto).retained_profile.display,
            DisplayTarget::Auto
        );
    }

    #[test]
    fn legacy_audio_output_is_retired_and_volumes_are_preserved() {
        let startup = RetailStartupOptions::default();
        let legacy = b"[VERA]\nAudioOutput=wasapi:old-device\n[Audio]\nSoundVolume=0.4\n";
        let saved = load_snapshot(&startup, legacy).retained_profile.transform_settings(legacy);
        assert!(!String::from_utf8_lossy(&saved).contains("AudioOutput"));
        assert_eq!(load_snapshot(&startup, &saved).retained_profile.sound_volume(), 0.4);
    }

    #[test]
    fn skipped_update_round_trips_and_survives_the_quit_writer() {
        let startup = RetailStartupOptions::default();
        let input = b"[VERA]\nTranslateChat=off\n";
        let mut profile = load_snapshot(&startup, input).retained_profile;
        assert_eq!(profile.skipped_update, "");
        profile.skipped_update = "0.2.4".to_owned();
        let written = profile.transform_skipped_update(input);
        assert!(String::from_utf8_lossy(&written).contains("TranslateChat=off"));
        // Quit writes the profile loaded at startup, which predates the skip.
        let quit = load_snapshot(&startup, input)
            .retained_profile
            .transform_settings(&written);
        assert_eq!(
            load_snapshot(&startup, &quit)
                .retained_profile
                .skipped_update,
            "0.2.4"
        );
    }

    #[test]
    fn online_name_round_trips_and_survives_the_quit_writer() {
        let startup = RetailStartupOptions::default();
        let input = b"[VERA]\nTranslateChat=off\n";
        let mut profile = load_snapshot(&startup, input).retained_profile;
        assert_eq!(profile.online_name, "");
        profile.online_name = "Boris_2".to_owned();
        let written = profile.transform_online_name(input);
        assert!(String::from_utf8_lossy(&written).contains("TranslateChat=off"));
        // Quit writes the profile loaded at startup, which predates the sign-in.
        let quit = load_snapshot(&startup, input)
            .retained_profile
            .transform_settings(&written);
        assert_eq!(
            load_snapshot(&startup, &quit).retained_profile.online_name,
            "Boris_2"
        );
    }

    #[test]
    fn online_locale_round_trips_survives_the_quit_writer_and_drops_unknown_ones() {
        let startup = RetailStartupOptions::default();
        let input = b"[VERA]\nOnlineName=Boris_2\n";
        let mut profile = load_snapshot(&startup, input).retained_profile;
        assert_eq!(profile.online_locale, 0);
        profile.online_locale = 15;
        let written = profile.transform_online_locale(input);
        assert!(String::from_utf8_lossy(&written).contains("OnlineName=Boris_2"));
        let quit = load_snapshot(&startup, input)
            .retained_profile
            .transform_settings(&written);
        assert_eq!(
            load_snapshot(&startup, &quit)
                .retained_profile
                .online_locale,
            15
        );
        // WOL:Locale37 is the last the retail CSF names.
        for (value, kept) in [("37", 37), ("38", 0), ("-1", 0)] {
            let input = format!("[VERA]\nOnlineLocale={value}\n");
            let profile = load_snapshot(&startup, input.as_bytes()).retained_profile;
            assert_eq!(profile.online_locale, kept, "{value}");
        }
    }

    /// Android's Touch Controls box: on until `VERA.INI` says otherwise, and
    /// written back when turned off.
    #[test]
    fn touch_controls_default_on_and_round_trip() {
        let startup = RetailStartupOptions::default();
        let mut profile = load_snapshot(&startup, b"[VERA]\n").retained_profile;
        assert!(profile.touch_controls);
        profile.touch_controls = false;
        let written = profile.transform_settings(b"[VERA]\n");
        assert!(
            !load_snapshot(&startup, &written)
                .retained_profile
                .touch_controls
        );
    }

    #[test]
    fn in_game_display_preferences_round_trip_and_ui_scale_fits_the_frame() {
        let startup = RetailStartupOptions::default();
        let profile = load_snapshot(&startup, b"").retained_profile;
        assert_eq!((profile.in_game_ui_scale(), profile.in_game_text_scale()), (167, 150));

        let input = b"[VERA]\nInGameUiScale=300\nInGameTextScale=400\nMouseWheelZoom=yes\n";
        let profile = load_snapshot(&startup, input).retained_profile;
        let written = profile.transform_settings(input);
        let reloaded = load_snapshot(&startup, &written).retained_profile;
        assert_eq!((reloaded.in_game_ui_scale(), reloaded.in_game_text_scale()), (300, 400));
        assert!(reloaded.mouse_wheel_zoom());
        assert_eq!(reloaded.sidebar_percent(None, 640, 480), 100);
        assert_eq!(reloaded.sidebar_percent(None, 1280, 720), 150);
        assert_eq!(reloaded.sidebar_percent(None, 1920, 1080), 225);
        assert_eq!(reloaded.sidebar_percent(None, 1920, 1440), 300);

        let legacy = b"[VERA]\nInGameUiScale=180\nInGameTextScale=85\n";
        let profile = load_snapshot(&startup, legacy).retained_profile;
        assert_eq!((profile.in_game_ui_scale(), profile.in_game_text_scale()), (183, 150));

        let invalid = b"[VERA]\nInGameUiScale=900\nInGameTextScale=garbage\n";
        let profile = load_snapshot(&startup, invalid).retained_profile;
        assert_eq!((profile.in_game_ui_scale(), profile.in_game_text_scale()), (300, 150));
    }

    #[test]
    fn mouse_wheel_zoom_preference_round_trips_in_the_existing_vera_section() {
        let startup = RetailStartupOptions::default();
        assert!(
            !load_snapshot(&startup, b"")
                .retained_profile
                .mouse_wheel_zoom
        );
        let input = b"[VERA]\nMouseWheelZoom=yes\nUnowned=keep\n";
        let mut profile = load_snapshot(&startup, input).retained_profile;
        assert!(profile.mouse_wheel_zoom);
        let written = profile.transform_settings(input);
        assert!(
            load_snapshot(&startup, &written)
                .retained_profile
                .mouse_wheel_zoom
        );
        profile.mouse_wheel_zoom = false;
        let written = profile.transform_settings(&written);
        let reloaded = load_snapshot(&startup, &written).retained_profile;
        assert!(!reloaded.mouse_wheel_zoom);
        assert!(String::from_utf8_lossy(&written).contains("Unowned=keep"));
    }

    #[test]
    fn right_click_orders_preference_defaults_off_and_round_trips() {
        let startup = RetailStartupOptions::default();
        assert!(
            !load_snapshot(&startup, b"")
                .retained_profile
                .right_click_orders
        );
        let input = b"[VERA]\nRightClickOrders=yes\nUnowned=keep\n";
        let mut profile = load_snapshot(&startup, input).retained_profile;
        assert!(profile.right_click_orders);
        let written = profile.transform_settings(input);
        assert!(
            load_snapshot(&startup, &written)
                .retained_profile
                .right_click_orders
        );
        profile.right_click_orders = false;
        let written = profile.transform_settings(&written);
        assert!(
            !load_snapshot(&startup, &written)
                .retained_profile
                .right_click_orders
        );
        assert!(String::from_utf8_lossy(&written).contains("Unowned=keep"));
    }

    #[test]
    fn minimap_beacons_preference_defaults_off_and_round_trips() {
        let startup = RetailStartupOptions::default();
        let mut profile = load_snapshot(&startup, b"").retained_profile;
        assert!(!profile.minimap_beacons);
        profile.minimap_beacons = true;
        let written = profile.transform_settings(b"[VERA]\nUnowned=keep\n");
        assert!(String::from_utf8_lossy(&written).contains("MinimapBeacons=yes"));
        assert!(
            load_snapshot(&startup, &written)
                .retained_profile
                .minimap_beacons
        );
    }

    /// `[VERA] CommanderFeedback=` is the talking-head switch. It defaults to
    /// on and lives in the existing profile transaction, so a player can turn
    /// the layer off without touching the personality data.
    #[test]
    fn commander_feedback_switch_defaults_on_and_round_trips() {
        let startup = RetailStartupOptions::default();
        assert!(
            load_snapshot(&startup, b"")
                .retained_profile
                .commander_feedback,
            "a stock profile shows the clips"
        );
        for (value, expected) in [("no", false), ("yes", true)] {
            let input = format!("[VERA]\nCommanderFeedback={value}\nUnowned=keep\n");
            let profile = load_snapshot(&startup, input.as_bytes()).retained_profile;
            assert_eq!(profile.commander_feedback, expected);
            let written = profile.transform_settings(input.as_bytes());
            assert!(String::from_utf8_lossy(&written).contains("Unowned=keep"));
            assert_eq!(
                load_snapshot(&startup, &written)
                    .retained_profile
                    .commander_feedback,
                expected
            );
        }
    }

    /// `[VERA] HealthBars=` is the client health-strip policy: zero is the
    /// native rule and the default, and a value this build does not know reads
    /// as it, so a hand-edited INI never hides the original strip.
    #[test]
    fn health_bar_modes_read_and_round_trip() {
        use crate::ui::main_menu_dialogs::options::HealthBarMode;

        let startup = RetailStartupOptions::default();
        assert_eq!(
            load_snapshot(&startup, b"").retained_profile.health_bars,
            HealthBarMode::Vanilla
        );
        for (value, expected) in [
            (0, HealthBarMode::Vanilla),
            (1, HealthBarMode::Always),
            (2, HealthBarMode::AlwaysExceptFull),
            (7, HealthBarMode::Vanilla),
        ] {
            let input = format!("[VERA]\nHealthBars={value}\nUnowned=keep\n");
            let profile = load_snapshot(&startup, input.as_bytes()).retained_profile;
            assert_eq!(profile.health_bars, expected, "HealthBars={value}");
            let written = String::from_utf8(profile.transform_settings(input.as_bytes())).unwrap();
            assert!(written.contains("Unowned=keep"), "{written}");
            assert_eq!(
                load_snapshot(&startup, written.as_bytes())
                    .retained_profile
                    .health_bars,
                expected,
                "HealthBars={value} survives the profile writer"
            );
        }
    }

    #[test]
    fn antialiasing_modes_read_and_round_trip() {
        use crate::ui::main_menu_dialogs::options::Antialiasing;

        let startup = RetailStartupOptions::default();
        assert_eq!(
            load_snapshot(&startup, b"").retained_profile.antialiasing(),
            Antialiasing::Off
        );
        for (stored, expected) in [
            (0, Antialiasing::Off),
            (1, Antialiasing::Fxaa),
            (2, Antialiasing::Smaa1x),
            (3, Antialiasing::Off),
        ] {
            let input = format!("[VERA]\nAntialiasing={stored}\n");
            let profile = load_snapshot(&startup, input.as_bytes()).retained_profile;
            assert_eq!(profile.antialiasing(), expected);
            let saved = profile.transform_settings(input.as_bytes());
            assert_eq!(
                load_snapshot(&startup, &saved).retained_profile.antialiasing(),
                expected
            );
        }
    }

    /// `[VERA] ColorVisionMode=` is the whole-viewport filter: zero is the
    /// retail image and the default, and a value this build does not know
    /// reads as Off, so a hand-edited INI never enables an unknown matrix.
    #[test]
    fn color_vision_modes_read_and_round_trip() {
        use crate::ui::main_menu_dialogs::options::ColorVisionMode;

        let startup = RetailStartupOptions::default();
        assert_eq!(
            load_snapshot(&startup, b"").retained_profile.color_vision,
            ColorVisionMode::Off
        );
        for (value, expected) in [
            (0, ColorVisionMode::Off),
            (1, ColorVisionMode::Generic),
            (2, ColorVisionMode::Deuteranopia),
            (3, ColorVisionMode::Protanopia),
            (4, ColorVisionMode::Tritanopia),
            (7, ColorVisionMode::Off),
            (-1, ColorVisionMode::Off),
        ] {
            let input = format!("[VERA]\nColorVisionMode={value}\nUnowned=keep\n");
            let profile = load_snapshot(&startup, input.as_bytes()).retained_profile;
            assert_eq!(profile.color_vision, expected, "ColorVisionMode={value}");
            let written = String::from_utf8(profile.transform_settings(input.as_bytes())).unwrap();
            assert!(written.contains("Unowned=keep"), "{written}");
            assert_eq!(
                load_snapshot(&startup, written.as_bytes())
                    .retained_profile
                    .color_vision,
                expected,
                "ColorVisionMode={value} survives the profile writer"
            );
        }
    }

    /// HD art starts off (the original picture) and `HdArt=` survives the
    /// profile writer.
    #[test]
    fn hd_art_reads_and_round_trips() {
        let startup = RetailStartupOptions::default();
        assert!(!load_snapshot(&startup, b"").retained_profile.hd_art_on);
        let input = b"[VERA]\nHdArt=yes\nUnowned=keep\n";
        let profile = load_snapshot(&startup, input).retained_profile;
        assert!(profile.hd_art_on);
        let written = String::from_utf8(profile.transform_settings(input)).unwrap();
        assert!(written.contains("Unowned=keep"), "{written}");
        assert!(written.contains("HdArt=yes"), "{written}");
        assert!(
            load_snapshot(&startup, written.as_bytes())
                .retained_profile
                .hd_art_on
        );
        let off = b"[VERA]\nHdArt=no\n";
        assert!(!load_snapshot(&startup, off).retained_profile.hd_art_on);
    }

    /// The three `CustomEndGame*=` switches start off and are independent:
    /// turning one on never touches the other two, so a player can take the
    /// score page's picture without the battlefield verdict, or both without
    /// waiting for the closing movie.
    #[test]
    fn the_custom_end_game_switches_round_trip_independently() {
        let startup = RetailStartupOptions::default();
        let stock = load_snapshot(&startup, b"").retained_profile;
        assert!(!stock.custom_end_game_banner, "verdict defaults off");
        assert!(!stock.custom_end_game_score, "score page defaults off");
        assert!(!stock.custom_end_game_movie, "movie defaults off");
        for key in [
            "CustomEndGameBanner",
            "CustomEndGameScore",
            "CustomEndGameMovie",
        ] {
            let input = format!("[VERA]\n{key}=yes\nUnowned=keep\n");
            let profile = load_snapshot(&startup, input.as_bytes()).retained_profile;
            let (banner, score, movie) = (
                profile.custom_end_game_banner,
                profile.custom_end_game_score,
                profile.custom_end_game_movie,
            );
            let on = match key {
                "CustomEndGameBanner" => banner,
                "CustomEndGameScore" => score,
                _ => movie,
            };
            assert!(on, "{key}=yes switched its own key on");
            assert_eq!(
                (banner, score, movie),
                (
                    key == "CustomEndGameBanner",
                    key == "CustomEndGameScore",
                    key == "CustomEndGameMovie"
                ),
                "{key}=yes left the other two alone"
            );
            let written = profile.transform_settings(input.as_bytes());
            let text = String::from_utf8_lossy(&written).into_owned();
            assert!(text.contains("Unowned=keep"));
            assert!(
                text.contains(&format!("{key}=yes")),
                "{key} is written back"
            );
            let reloaded = load_snapshot(&startup, &written).retained_profile;
            assert_eq!(
                (
                    reloaded.custom_end_game_banner,
                    reloaded.custom_end_game_score,
                    reloaded.custom_end_game_movie
                ),
                (banner, score, movie),
                "{key} survives a write and reread"
            );
        }
    }

    #[test]
    fn original_yr_style_and_saved_tank_smoothing_round_trip_independently() {
        let startup = RetailStartupOptions::default();
        for style in [false, true] {
            let input = format!(
                "[VERA]\nYROriginalStyle={}\nRenderInterpolation={}\nRA2Look=yes\nWolTestService=yes\nUnowned=keep\n",
                format_bool(style),
                format_bool(!style),
            );
            let profile = load_snapshot(&startup, input.as_bytes()).retained_profile;
            assert_eq!(profile.yr_original_style, style);
            let written = profile.transform_settings(input.as_bytes());
            let text = String::from_utf8_lossy(&written);
            assert!(!text.contains("RA2Look="));
            assert!(!text.contains("RenderInterpolation="));
            assert!(!text.contains("WolTestService="), "{text}");
            assert!(text.contains("Unowned=keep"));
            let reloaded = load_snapshot(&startup, &written).retained_profile;
            assert_eq!(reloaded.yr_original_style, style);
        }
    }

    #[test]
    fn saved_profiles_drop_the_retired_extension_switches() {
        let old = b"[VERA]
Phobos=Off
Kratos=Auto
NPatch=Off
YROriginalStyle=yes
";
        let profile = load_snapshot(&RetailStartupOptions::default(), old).retained_profile;
        let output = String::from_utf8(profile.transform_settings(old)).unwrap();
        for key in ["Phobos=", "Kratos=", "NPatch="] {
            assert!(!output.contains(key), "{output}");
        }
        assert!(output.contains("YROriginalStyle=yes"), "{output}");
    }

    #[test]
    fn a_legacy_ra2_mode_setting_preserves_yuri_original_style() {
        let old = b"[VERA]\nRA2Mode=yes\nYROriginalStyle=yes\n";
        let profile = load_snapshot(&RetailStartupOptions::default(), old).retained_profile;
        assert!(profile.plays_yr_original_style());
        let output = String::from_utf8(profile.transform_settings(old)).unwrap();
        assert!(!output.contains("RA2Mode="), "{output}");
        assert!(output.contains("YROriginalStyle=yes"), "{output}");
    }

    /// The dark subtitle stroke is opt-in: a stock profile leaves retail's
    /// flat-colour subtitles alone, and a player's choice survives a save.
    #[test]
    fn movie_subtitle_outline_defaults_off_and_round_trips() {
        let default = load_snapshot(
            &RetailStartupOptions::default(),
            b"[VERA]\nFullScreen=yes\n",
        )
        .retained_profile;
        assert!(!default.movie_subtitle_outline);

        let on = load_snapshot(
            &RetailStartupOptions::default(),
            b"[VERA]\nMovieSubtitleOutline=yes\n",
        )
        .retained_profile;
        assert!(on.movie_subtitle_outline);
        let output = String::from_utf8(on.transform_settings(b"[VERA]\n")).unwrap();
        assert!(
            output.contains("MovieSubtitleOutline=yes"),
            "the option must be saved under its own key: {output}"
        );
    }

    #[test]
    fn save_compression_defaults_off_and_round_trips_from_the_profile() {
        let off = load_snapshot(&RetailStartupOptions::default(), b"[VERA]\n").retained_profile;
        assert!(!off.save_compression);
        let explicit_off = load_snapshot(
            &RetailStartupOptions::default(),
            b"[VERA]\nSaveCompression=no\n",
        )
        .retained_profile;
        assert!(!explicit_off.save_compression);
        let on = load_snapshot(
            &RetailStartupOptions::default(),
            b"[VERA]\nSaveCompression=yes\n",
        )
        .retained_profile;
        assert!(on.save_compression);
        let output = String::from_utf8(on.transform_settings(b"[VERA]\n")).unwrap();
        assert!(output.contains("SaveCompression=yes"), "{output}");
    }

    #[test]
    fn unreadable_existing_profile_aborts_without_a_write() {
        let writes = Cell::new(0);
        let result = RetailOptionsProfile::default().commit_settings_with(
            Path::new("C:/retail"),
            |_| Err(io::Error::new(io::ErrorKind::PermissionDenied, "locked")),
            |_, _| {
                writes.set(writes.get() + 1);
                Ok(())
            },
        );
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(writes.get(), 0);
    }

    #[test]
    fn missing_profile_is_created_as_one_complete_snapshot() {
        let writes = Cell::new(0);
        let written = RefCell::new(Vec::new());
        RetailOptionsProfile::default()
            .commit_settings_with(
                Path::new("C:/retail"),
                |_| Err(io::Error::new(io::ErrorKind::NotFound, "missing")),
                |_, bytes| {
                    writes.set(writes.get() + 1);
                    written.replace(bytes.to_vec());
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(writes.get(), 1);
        let output = String::from_utf8(written.into_inner()).unwrap();
        assert!(output.starts_with("[Options]\r\nGameSpeed=3\r\n"));
        assert!(output.contains("[Video]\r\nScreenWidth=-1\r\n"));
        assert!(output.contains("[Audio]\r\nSoundVolume=0.700000\r\n"));
    }

    #[test]
    fn net_id_encodes_like_write_to_ini_and_round_trips() {
        assert_eq!(encode_net_id(MovieProgress::default()), "ffcf,ffdf,ffcf,");
        for soviet in -1..8 {
            for allied in -1..8 {
                let value = MovieProgress { soviet, allied };
                let mut network = IniSection::new(NETWORK_SECTION.to_string());
                network.set("NetID", &encode_net_id(value));
                assert_eq!(
                    decode_net_id(&network, "NetID", MovieCatalog::YurisRevenge),
                    value
                );
            }
        }
    }

    /// The accessibility switch is off by default and survives the VERA.INI
    /// transaction in both directions, exactly like the other VERA-only boxes.
    #[test]
    fn detailed_eva_text_defaults_off_and_round_trips_through_the_vera_section() {
        let startup = RetailStartupOptions::default();
        assert!(
            !load_snapshot(&startup, b"")
                .retained_profile
                .detailed_eva_text
        );
        let input = b"[VERA]\nDetailedEvaText=yes\nUnowned=keep\n";
        let mut profile = load_snapshot(&startup, input).retained_profile;
        assert!(profile.detailed_eva_text);
        let written = profile.transform_settings(input);
        assert!(
            load_snapshot(&startup, &written)
                .retained_profile
                .detailed_eva_text
        );
        profile.detailed_eva_text = false;
        let written = profile.transform_settings(&written);
        assert!(
            !load_snapshot(&startup, &written)
                .retained_profile
                .detailed_eva_text
        );
        assert!(String::from_utf8_lossy(&written).contains("Unowned=keep"));
    }

    /// The build queue is a player option, off by default, with no ruleset
    /// presence: it round-trips through VERA.INI like the other VERA boxes.
    #[test]
    fn convenience_help_defaults_off_and_round_trips_through_the_vera_section() {
        let startup = RetailStartupOptions::default();
        let read = |bytes: &[u8]| load_snapshot(&startup, bytes).retained_profile;
        assert!(!read(b"").convenience_help);
        let mut profile = read(b"[VERA]\nConvenienceHelp=yes\nUnowned=keep\n");
        assert!(profile.convenience_help);
        let written = profile.transform_settings(b"[VERA]\nConvenienceHelp=yes\nUnowned=keep\n");
        assert!(read(&written).convenience_help);
        profile.convenience_help = false;
        let written = profile.transform_settings(&written);
        assert!(!read(&written).convenience_help);
        assert!(String::from_utf8_lossy(&written).contains("Unowned=keep"));
    }

    #[test]
    fn building_production_queue_defaults_off_and_round_trips_through_the_vera_section() {
        let startup = RetailStartupOptions::default();
        let read = |bytes: &[u8]| load_snapshot(&startup, bytes).retained_profile;
        assert!(!read(b"").building_production_queue);
        let mut profile = read(b"[VERA]\nBuildingProductionQueue=yes\nUnowned=keep\n");
        assert!(profile.building_production_queue);
        let written =
            profile.transform_settings(b"[VERA]\nBuildingProductionQueue=yes\nUnowned=keep\n");
        assert!(read(&written).building_production_queue);
        profile.building_production_queue = false;
        let written = profile.transform_settings(&written);
        assert!(!read(&written).building_production_queue);
        assert!(String::from_utf8_lossy(&written).contains("Unowned=keep"));
    }

    #[test]
    fn compact_super_timers_defaults_off_and_round_trips_through_the_vera_section() {
        let startup = RetailStartupOptions::default();
        let read = |bytes: &[u8]| load_snapshot(&startup, bytes).retained_profile;
        assert!(!read(b"").compact_super_timers);
        let mut profile = read(b"[VERA]\nCompactSuperTimers=yes\n");
        assert!(profile.compact_super_timers);
        profile.compact_super_timers = false;
        let written = profile.transform_settings(b"[VERA]\nCompactSuperTimers=yes\n");
        assert!(!read(&written).compact_super_timers);
    }

    #[test]
    fn superweapon_building_timers_defaults_off_and_round_trips_through_the_vera_section() {
        let startup = RetailStartupOptions::default();
        let read = |bytes: &[u8]| load_snapshot(&startup, bytes).retained_profile;
        assert!(!read(b"").superweapon_building_timers);
        let mut profile = read(b"[VERA]\nSuperweaponBuildingTimers=yes\n");
        assert!(profile.superweapon_building_timers);
        profile.superweapon_building_timers = false;
        let written = profile.transform_settings(b"[VERA]\nSuperweaponBuildingTimers=yes\n");
        assert!(!read(&written).superweapon_building_timers);
    }

    #[test]
    fn skirmish_checkboxes_default_off_and_round_trip_through_the_vera_section() {
        let startup = RetailStartupOptions::default();
        let read = |bytes: &[u8]| load_snapshot(&startup, bytes).retained_profile;
        let defaults = read(b"");
        assert!(!defaults.terrain_deformation && !defaults.skirmish_cheats);
        let mut profile = read(b"[VERA]\nTerrainDeformation=yes\n");
        assert!(profile.terrain_deformation);
        assert!(!profile.skirmish_cheats);
        profile.skirmish_cheats = true;
        let written = profile.transform_settings(b"");
        let enabled = read(&written);
        assert!(enabled.terrain_deformation && enabled.skirmish_cheats);
        profile.terrain_deformation = false;
        profile.skirmish_cheats = false;
        let disabled = read(&profile.transform_settings(&written));
        assert!(!disabled.terrain_deformation && !disabled.skirmish_cheats);
    }
}
