//! Client extension modules (`ui.wasm`, RFC 0001 section 10, phase 2).
//!
//! The built-in Lua companion and the map's `ui.wasm` run on the main thread once per
//! render frame: [`UiModules::render_frame`] gathers the frame's client
//! events, calls `client_on_events`, then `client_on_render`. Never during
//! catch-up; a rejoining player's modules get `client_on_start` once it
//! ends. Imports reach the game through [`host::FrameHost`], which hands
//! each call to its owner:
//!
//! - [`tree`]: nodes, the cursor, pointer routing (`Click`, `Hover`,
//!   `Dismiss`, `MapClick`).
//! - [`reads`]: `client_get`/`find`/`var_get`/`lookup` under this player's
//!   view.
//! - [`local`]: client actions, camera and local settings, hotkeys,
//!   selection changes, `Notify` and `SimEvent`, orders and messages into
//!   the command stream.
//! - [`storage`]: each source's local key-value store.
//!
//! The tree's nodes are laid out and drawn with the frame ([`paint`]).
//!
//! ## Lifetime
//!
//! The loader reads the modules' bytes with the scenario
//! ([`UiModuleSources::read`], beside `rules.wasm`); [`install`] builds the
//! match's [`UiModules`] once the world and its presentation are in place,
//! loading the mod's module, then the map's (unless the mod says
//! `[VeraWasm] MapUI=no`), each with its render-frame budget
//! (`UIBudget=`, `MapUIBudget=`), and runs `client_init`. They live in
//! `MatchState::ui_modules`, an `Option` that stays `None` for a match
//! without client modules or map `[VeraUI]` parts, so such a match pays
//! nothing. A new scenario or a restored save drops them and their nodes
//! ([`drop_modules`], from `reset_scenario_exit_runtime`).
//!
//! A save carries no client module (RFC 10): a restored match reads the
//! same sources again ([`UiModuleSources::read_restored`], the saved map's
//! file read again) and goes through the same [`install`], so its modules
//! start afresh, `client_init` then `client_on_start` on its first frame,
//! with their local storage as they left it.
//!
//! ## Frame order
//!
//! Per simulation frame, at the tick's tail (`sim_tick::after_frame`):
//! [`collect_sim_outbox`] takes the simulation's client outbox and keeps it
//! for the next render frame; during catch-up it is dropped.
//!
//! Per render frame (`App::render_frame`, after the match service and before
//! the picture is judged), [`render_frame`]:
//!
//! 1. Catch-up (a rejoin's restore or a watcher catching up): nothing runs;
//!    the outbox is dropped and `client_on_start` is owed again.
//! 2. `client_on_start` for each module, once since load or catch-up.
//! 3. `local.deliver_outbox` (the kept `Notify`/`SimEvent`s), then
//!    `local.observe_selection`.
//! 4. The tree's pointer events (for every module), then per module, mod
//!    first: its local events, `begin_frame`, `client_on_events`,
//!    `client_on_render(dt, alpha)`.
//! 5. Log lines to the in-game console; queued commands into the local
//!    player's command path; `local::apply` for the other effects.
//!
//! A fault disables that module alone: its nodes go
//! ([`tree::UiTree::remove_source`]), its player is told once, and the match
//! plays on (RFC section 3, "Error model").
//!
//! Input reaches the tree before the game ([`pointer_moved`],
//! [`pointer_button`], [`key_escape`]); a key the game did not use goes to
//! the modules' hotkeys ([`key_unused`]), which know the game's bound keys
//! ([`rebind_game_keys`]).

pub(crate) mod field;
#[cfg(not(target_arch = "wasm32"))]
mod gameplay;
#[cfg(not(target_arch = "wasm32"))]
mod hud_delivery;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use gameplay::developer::InspectorControls;
pub(crate) mod host;
pub(crate) mod local;
pub(crate) mod paint;
pub(crate) mod reads;
pub(crate) mod status;
pub(crate) mod storage;
pub(crate) mod tree;

use std::path::PathBuf;

use vera20k_gui::Gui;
use vera20k_wasm_ext::{ClientEvent, ClientModule, Fault, Limits};

pub(crate) use vera20k_wasm_ext::client::Source;

use crate::app::AppState;
use crate::app::input::camera::FollowTarget;
use crate::app::match_runtime::state::MatchState;
use crate::rules::ini_parser::IniFile;
use crate::sim::ext_modules::{ClientOutbox, MapUi, WasmPolicy};
use crate::util::time::Instant;
use host::FrameHost;
use local::{LocalEffects, LocalInputs, LocalState};
use reads::{ClientView, LocalFacts};
use storage::Storage;
use tree::UiTree;

use crate::app::ui_sound::{UiSounds, play_ui_sounds};
pub(crate) use crate::sim::ext_modules::client_reads::Viewer;

/// Module log lines shown in the console per module and render frame; the
/// rest go to the log file only (as the simulation modules' `log`).
const SHOWN_LOG_LINES: usize = 8;
/// Section prefix of a map's own interface parts (`[VeraUI]`,
/// `[VeraUI.<part>]`, RFC 10 "Static layouts").
const MAP_LAYOUT_PREFIX: &str = "VeraUI";

/// What the loader read for the match's client modules, before the world is
/// installed: the bytes, the map's `[VeraUI]` sections and its storage key.
#[derive(Default)]
pub(crate) struct UiModuleSources {
    pub map_module: Option<Vec<u8>>,
    /// The map's `[VeraUI]` and `[VeraUI.<part>]` sections, if any.
    pub map_layout: Option<IniFile>,
    /// `[VeraWasm] StorageId=`, else the map's file name.
    pub map_storage_id: String,
    /// The `[VeraStatus]` sections of the mod's `veraui.ini` and of the map
    /// ([`status`]).
    pub mod_status: Option<IniFile>,
    pub map_status: Option<IniFile>,
    /// Why a module could not be read; told to the player, the match plays
    /// without it.
    pub problems: Vec<String>,
}

impl UiModuleSources {
    /// Only the map can supply an external UI module. The presentation
    /// companion for a Lua mod is installed with the simulation below.
    pub(crate) fn read(
        assets: &crate::assets::asset_manager::AssetManager,
        map: &IniFile,
        map_source: &crate::map::source::LoadedMapSource,
    ) -> Self {
        let mut sources = Self::default();
        match crate::map::ext_module_pack::ui_module(map) {
            Ok(bytes) => sources.map_module = bytes,
            Err(error) => sources.problems.push(format!("the map's ui.wasm: {error}")),
        }
        let layout: Vec<_> = map
            .section_names()
            .into_iter()
            .filter(|name| is_map_layout_section(name))
            .filter_map(|name| map.section(name).cloned())
            .collect();
        if !layout.is_empty() {
            sources.map_layout = Some(IniFile::from_sections(layout));
        }
        sources.map_status = status_sections(map);
        sources.mod_status = assets
            .get_with_source_ref(crate::ui::match_layout::FILE_NAME)
            .and_then(|(bytes, _)| {
                let mut complete = bytes.to_vec();
                complete.push(b'\n');
                IniFile::from_bytes(&complete).ok()
            })
            .and_then(|ini| status_sections(&ini));
        sources.map_storage_id = map
            .section_or_empty(crate::map::ext_module_pack::SECTION)
            .read_name("StorageId", 64)
            .map(str::to_owned)
            .unwrap_or_else(|| map_file_name(map_source));
        sources
    }

    /// A restored save re-reads its UI parts from the
    /// saved map file
    /// ([`crate::map::source::reread_saved_map_ini`]; a save does not carry
    /// the map's INI). A map file that is gone or changed leaves the map's
    /// parts out, logged. The built-in Lua companion can still load.
    pub(crate) fn read_restored(
        assets: &crate::assets::asset_manager::AssetManager,
        map_source: &crate::map::source::LoadedMapSource,
        ra2_dir: Option<&std::path::Path>,
        launch_dir: Option<&std::path::Path>,
    ) -> Self {
        let map = ra2_dir.map_or(Ok(None), |ra2_dir| {
            crate::map::source::reread_saved_map_ini(map_source, ra2_dir, launch_dir, assets)
        });
        let map = match map {
            Ok(map) => map.unwrap_or_else(IniFile::empty),
            Err(error) => {
                log::warn!(
                    target: "ext_module",
                    "the saved map is not read again for its client modules: {error:#}"
                );
                IniFile::empty()
            }
        };
        Self::read(assets, &map, map_source)
    }

    fn is_empty(&self) -> bool {
        self.map_module.is_none()
            && self.map_layout.is_none()
            && self.mod_status.is_none()
            && self.map_status.is_none()
    }
}

/// `ini`'s `[VeraStatus]` sections ([`status::is_status_section`]), if any.
fn status_sections(ini: &IniFile) -> Option<IniFile> {
    let sections: Vec<_> = ini
        .section_names()
        .into_iter()
        .filter(|name| status::is_status_section(name))
        .filter_map(|name| ini.section(name).cloned())
        .collect();
    (!sections.is_empty()).then(|| IniFile::from_sections(sections))
}

/// `VeraUI` or `VeraUI.<part>`, case as the INI reader keeps it.
fn is_map_layout_section(name: &str) -> bool {
    name.split_at_checked(MAP_LAYOUT_PREFIX.len())
        .is_some_and(|(prefix, rest)| {
            prefix.eq_ignore_ascii_case(MAP_LAYOUT_PREFIX)
                && (rest.is_empty() || rest.starts_with('.'))
        })
}

/// The map's file name, the default map storage key (RFC 10, "Storage").
fn map_file_name(source: &crate::map::source::LoadedMapSource) -> String {
    use crate::map::source::LoadedMapSource as S;
    match source {
        S::Loose { path, .. } => path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned(),
        S::Mix { logical_name, .. } | S::Bundled { logical_name, .. } => logical_name.clone(),
        S::Generated { seed_name, .. } => seed_name.clone(),
        S::LegacyFallback { label } => label.clone(),
    }
}

/// One loaded client module.
struct Slot {
    source: Source,
    module: ClientModule,
    storage: Storage,
}

/// The match's loaded client modules and their per-match state.
pub(crate) struct UiModules {
    #[cfg(not(target_arch = "wasm32"))]
    gameplay: Option<gameplay::Gameplay>,
    /// Mod first, then map (RFC section 5's source order).
    slots: Vec<Slot>,
    /// The mod's `[VeraWasm] MapUI=`.
    map_ui: MapUi,
    /// The modules' nodes, on the match's own `Gui`
    /// (`MatchPresentationState::dialog_ui`), beside the engine's and the
    /// `veraui.ini` parts (RFC 10, "Node ownership").
    tree: UiTree,
    /// What the tree's layers draw ([`paint`]).
    huds: paint::ModuleHuds,
    /// The pictures the tree's nodes name, found as they are named
    /// ([`paint`]).
    art: crate::render::sidebar_chrome::NamedPictures,
    /// The picture files (PNG, APNG, WebP) they name instead, drawn as the
    /// files show them ([`paint`]).
    pictures: crate::render::ui_pictures::UiPictures,
    /// The status templates over the battlefield ([`status`]).
    pub(crate) status: status::ModuleStatus,
    /// The decorations' revision the frames' local looks were last made
    /// from ([`publish_local_looks`]).
    published_looks: Option<u64>,
    pub(crate) captures: crate::app::presentation::render::draw_plan_lowering::Captures,
    local: LocalState,
    /// `client_on_start` given since load or the last catch-up.
    started: bool,
    /// What the simulation's frames since the last render frame sent the
    /// clients ([`collect_sim_outbox`]).
    outbox: ClientOutbox,
    /// Local mode camera request. A lent tick has a presentation frame, but
    /// its copy of the world has no gameplay view. Keep the id, not a pose.
    follow_target: Option<u64>,
    /// An explicit HUD camera move takes precedence for this picture only.
    camera_moved: bool,
    pub(crate) headlight: Option<u64>,
    /// The last render frame, for `dt`.
    last_render: Option<Instant>,
    /// When the modules were made: the start of the interface's clock, by
    /// which the picture files' animations play ([`Self::clock_ms`]).
    epoch: Instant,
    /// Buttons (bit 0 left, bit 1 right) whose press the tree consumed: their
    /// release is the tree's too.
    consumed_buttons: u8,
    /// Lines for the console that came before it could show them (load).
    pending_lines: Vec<(String, bool)>,
}

/// What one round of calls left for the app.
#[derive(Default)]
struct CallOutput {
    effects: LocalEffects,
    /// (line, is a fault) for the in-game console.
    lines: Vec<(String, bool)>,
}

impl UiModules {
    /// Only JumpCamera moves the current picture. CenterCamera requests a
    /// later scroll, which may also be rejected for an invalid velocity.
    fn note_camera_request(&mut self, velocity: Option<i32>) {
        self.camera_moved |= velocity.is_none();
    }

    /// Give explicit moves priority over both the mode and ordinary Follow.
    /// Keep the mode target across a lent tick without a new gameplay view.
    pub(crate) fn picture_follow(&mut self, manual: Option<u64>) -> Option<FollowTarget> {
        if std::mem::take(&mut self.camera_moved) {
            return None;
        }
        self.follow_target
            .map(FollowTarget::Mode)
            .or_else(|| manual.map(FollowTarget::Player))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn trial_widgets(
        &self,
        font: &crate::render::bit_font::BitFont,
    ) -> serde_json::Value {
        self.gameplay
            .as_ref()
            .map(|hud| hud.observed_widgets(Some(font)))
            .unwrap_or_default()
    }
    /// Never serialized by a player session. Called by an explicit offline
    /// capture after the HUD has evaluated its live visibility and hit tests.
    pub(crate) fn visual_hud(&self) -> serde_json::Value {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(hud) = &self.gameplay {
            return hud.visual_hud(&self.pictures);
        }
        serde_json::Value::Null
    }
    /// Forget the pictures, drawn on a device that is gone: the nodes name
    /// them again on the next paint (`App::recover_graphics`).
    #[cfg(all(feature = "wasm", target_arch = "wasm32", target_os = "unknown"))]
    pub(crate) fn forget_art(&mut self) {
        self.art = Default::default();
        self.pictures.forget();
    }

    /// What a module's `ItemTooltips` on cameo grid `grid` adds to type
    /// `type_name`'s tooltip (appendix 7.10), for the sidebar's cameo tips.
    pub(crate) fn item_tooltip(
        &self,
        grid: vera20k_gui::NodeId,
        type_name: &str,
    ) -> Option<String> {
        self.tree.item_tooltip(grid, type_name)
    }

    /// The texture the named pictures are in, once one was found.
    pub(crate) fn picture_texture(&self) -> Option<&crate::render::batch::BatchTexture> {
        self.art.texture()
    }

    /// The interface's clock: milliseconds since the modules were made. The
    /// picture files' animations play by it (`render::ui_pictures`).
    pub(crate) fn clock_ms(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// What the shown animations show on the interface's clock as last set
    /// (`UiTree::set_clock`): the nodes' (`UiTree::art_phase`), and the
    /// decorations', markers' and status templates', which play from the
    /// clock's start. Folded into one number for the redraw gate
    /// (`paint::layers_key`).
    pub(crate) fn art_phase(&self, gui: &vera20k_gui::Gui) -> u64 {
        let mut phase = self.tree.art_phase(gui, &self.pictures);
        if !self.pictures.animates() {
            return phase;
        }
        let now = self.tree.clock();
        for name in self.tree.attached_art().chain(self.status.art_names()) {
            if let Some(timeline) = self.pictures.timeline(name).filter(|t| t.total() > 0) {
                let frame = timeline.frame_at(now, true) as u64;
                phase = phase.wrapping_mul(0x100_0000_01b3).wrapping_add(frame + 1);
            }
        }
        phase
    }

    /// Picture sheet `sheet`'s texture (`render::ui_pictures`).
    pub(crate) fn picture_sheet(&self, sheet: u16) -> Option<&crate::render::batch::BatchTexture> {
        self.pictures.sheet(sheet)
    }

    fn new(map_ui: MapUi) -> Self {
        Self {
            #[cfg(not(target_arch = "wasm32"))]
            gameplay: None,
            slots: Vec::new(),
            map_ui,
            tree: UiTree::new(),
            huds: paint::ModuleHuds::default(),
            art: Default::default(),
            pictures: Default::default(),
            status: status::ModuleStatus::default(),
            published_looks: None,
            captures: Default::default(),
            local: LocalState::new(),
            started: false,
            outbox: ClientOutbox::default(),
            follow_target: None,
            camera_moved: false,
            headlight: None,
            last_render: None,
            epoch: Instant::now(),
            consumed_buttons: 0,
            pending_lines: Vec::new(),
        }
    }

    /// Bind this pass to its viewer before callbacks can consume queued
    /// references. Input delivery may arrive independently of a render.
    fn begin_view(&mut self, viewer: Viewer) {
        if self.local.begin_view(viewer) {
            self.outbox = ClientOutbox::default();
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(hud) = &mut self.gameplay {
                hud.reset_view();
            }
        }
    }

    /// Runs `call` on every loaded module, mod first. A fault disables that
    /// module: its nodes go and its player is told.
    fn call_each(
        &mut self,
        gui: &mut Gui,
        base: &ClientView<'_>,
        inputs: &LocalInputs,
        out: &mut CallOutput,
        mut call: impl FnMut(&mut ClientModule, &mut FrameHost<'_, '_>) -> Result<(), Fault>,
    ) {
        let Self {
            slots,
            map_ui,
            tree,
            pictures,
            local,
            status,
            ..
        } = self;
        let mut failed = Vec::new();
        for (index, slot) in slots.iter_mut().enumerate() {
            let mut log = Vec::new();
            // Names without a `mod.`/`map.` prefix are the caller's own.
            let view = base.for_source(slot.source);
            let result = {
                let mut host = FrameHost {
                    source: slot.source,
                    map_ui: *map_ui,
                    view: &view,
                    inputs,
                    gui: &mut *gui,
                    tree: &mut *tree,
                    pictures: &*pictures,
                    status: &mut *status,
                    local: &mut *local,
                    storage: &mut slot.storage,
                    effects: &mut out.effects,
                    log: &mut log,
                };
                call(&mut slot.module, &mut host)
            };
            out.lines.extend(
                log.into_iter()
                    .take(SHOWN_LOG_LINES)
                    .map(|line| (line, false)),
            );
            if let Err(fault) = result {
                failed.push((index, fault));
            }
        }
        for (index, fault) in failed.into_iter().rev() {
            let slot = self.slots.remove(index);
            self.tree.remove_source(gui, slot.source);
            self.status
                .remove_origin(status::StatusOrigin::of_module(slot.source));
            let reason = format!("{} ui.wasm {fault}", source_label(slot.source));
            log::warn!(target: "ext_module", "client module stopped: {reason}");
            out.lines.push((reason, true));
        }
    }

    /// One render frame of every module (see the module docs, "Frame
    /// order"), steps 2..4.
    fn run_frame(
        &mut self,
        gui: &mut Gui,
        view: &ClientView<'_>,
        inputs: &LocalInputs,
        selected: &[u64],
        dt: f32,
        out: &mut CallOutput,
    ) {
        if !self.started {
            self.started = true;
            self.call_each(gui, view, inputs, out, |module, host| module.start(host));
        }
        let outbox = std::mem::take(&mut self.outbox);
        self.local.deliver_outbox(&outbox, view);
        self.local.observe_selection(selected);
        self.local
            .observe_placement(inputs.placement, inputs.placement_submits);
        let mut shared = Vec::new();
        self.tree.take_events(&mut shared);
        let mut per_source: Vec<(Source, Vec<ClientEvent>)> = self
            .slots
            .iter()
            .map(|slot| {
                let mut events = shared.clone();
                self.local.take_events(slot.source, &mut events);
                (slot.source, events)
            })
            .collect();
        // Render-frame interpolation: the picture shows the latest finished
        // simulation frame as it is, so no fraction of the next one.
        let alpha = 0.0;
        self.call_each(gui, view, inputs, out, |module, host| {
            let events = per_source
                .iter_mut()
                .find(|(source, _)| *source == host.source)
                .map(|(_, events)| std::mem::take(events))
                .unwrap_or_default();
            module.begin_frame();
            if !events.is_empty() {
                let clicks = events
                    .iter()
                    .filter(|event| host.tree.module_input(host.source, event))
                    .count();
                host.local.begin_input(host.source, &events, clicks);
                let handled = module.events(host, &events);
                host.local.end_input();
                handled?;
            }
            module.render(host, dt, alpha)
        });
    }
}

fn source_label(source: Source) -> &'static str {
    match source {
        Source::Mod => "the mod's",
        Source::Map => "the map's",
    }
}

/// Whether the match is catching up: a rejoin restoring the match or a
/// watcher playing its way to the present (RFC 11: client modules do not
/// run, notifications are suspended).
fn catching_up(match_state: &MatchState) -> bool {
    match_state
        .live_network
        .as_ref()
        .is_some_and(|live| live.restoring_match())
        || crate::app::match_runtime::watching::catching_up(
            match_state,
            crate::app::match_runtime::frame_pacer::wall_clock_ms() as u32,
        )
}

/// This player's view (RFC 10, "Client reads"). A watcher is a spectator
/// that sees the whole map on the observer's view. Observer seats and shell
/// replays see the whole map. Read every frame as a live watcher changes view.
fn viewer(state: &AppState) -> Viewer {
    let spectator = |sees_whole_map| Viewer {
        house: 0,
        spectator: true,
        sees_whole_map,
    };
    if state.frontend.replays.playing() {
        return spectator(true);
    }
    if crate::app::match_runtime::watching::active(&state.match_state) {
        return spectator(crate::app::match_runtime::watching::whole_map(
            &state.match_state,
        ));
    }
    let Some(runtime) = state.match_state.sim_runtime.runtime() else {
        return spectator(false);
    };
    let sim = &runtime.simulation;
    match sim.session().current_house() {
        Some(house) if sim.session().is_observer_house(house) => spectator(true),
        Some(house) => match sim.houses().index_of(house) {
            Some(index) => Viewer {
                house: crate::sim::ext_modules::house_ref(index),
                spectator: false,
                sees_whole_map: false,
            },
            None => spectator(false),
        },
        None => spectator(false),
    }
}

/// The cell under a screen point when the point is over the battlefield.
fn battlefield_cell(state: &AppState, x: f32, y: f32) -> Option<(u16, u16)> {
    let (left, top, width, height) = viewport(state);
    let inside = x >= left as f32
        && y >= top as f32
        && x < (left + width) as f32
        && y < (top + height) as f32;
    inside.then(|| {
        crate::app::match_runtime::sim_tick::screen_point_to_world_cell(&state.match_state, x, y)
    })
}

/// The battlefield's frame-pixel rect.
fn viewport(state: &AppState) -> (u32, u32, u32, u32) {
    crate::app::input::camera::tactical_viewport_px(
        &state.platform,
        &state.renderer,
        &state.frontend.screen,
        &state.match_state.match_presentation,
        &state.settings,
    )
}

/// What the camera and settings references read this frame.
fn local_inputs(state: &AppState) -> LocalInputs {
    let (left, top, width, height) = viewport(state);
    let centre = (
        left as f32 + width as f32 / 2.0,
        top as f32 + height as f32 / 2.0,
    );
    let input = &state.match_state.input;
    let type_id = |name: &str| {
        let runtime = state.match_state.sim_runtime.runtime()?;
        runtime
            .resources
            .rules
            .type_handle(name)
            .map(|handle| handle.0)
    };
    let (submits, submitted) = input.building_placement_submits();
    LocalInputs {
        camera_cell: battlefield_cell(state, centre.0, centre.1),
        placement: input.armed_building_type().and_then(type_id),
        placement_submits: (submits, submitted.and_then(type_id)),
    }
}

/// Builds the match's client modules once the world and its presentation
/// are installed (`loading::transitions::apply_map_load_result` for a new
/// match, `match_runtime::restore::commit_prepared_load` for a restored
/// save): the Lua companion, then the map's under `[VeraWasm] MapUI=`, the
/// map's `[VeraUI]` parts, then `client_init` for each module.
pub(crate) fn install(state: &mut AppState, sources: UiModuleSources) {
    drop_modules(&mut state.match_state);
    let mut lines: Vec<(String, bool)> = sources
        .problems
        .iter()
        .map(|problem| (problem.clone(), true))
        .collect();
    let Some(runtime) = state.match_state.sim_runtime.runtime() else {
        return;
    };
    // Trusted, bundled model-frame renderer, including when a saved Lua
    // session is restored without the original mod files.
    let lua_companion = runtime
        .simulation
        .ext_modules()
        .status()
        .iter()
        .any(|(source, _)| *source == crate::sim::ext_modules::ModuleSource::Mod);
    // Read from the mod's own rulesmd.ini each time, so a restored save
    // keeps the policy too: the simulation does not hold it. The budgets are
    // read with the room's `WasmBudget=`, as the match's start read them and
    // refused a bad one. A restored save is not refused, and its file or room
    // may have changed since, so an error there is shown and the defaults
    // apply.
    let (map_ui, policy) = state.process_assets.native_rules().map_or_else(
        || (MapUi::default(), Ok(WasmPolicy::default())),
        |rules| {
            let mod_rules = rules.selected_rules_root();
            (
                MapUi::read(mod_rules),
                WasmPolicy::read(mod_rules, rules.personal_rules().wasm_budget()),
            )
        },
    );
    if !lua_companion && sources.is_empty() && lines.is_empty() {
        return;
    }
    let policy = policy.unwrap_or_else(|error| {
        lines.push((
            format!("{error}; client modules use the default budgets"),
            true,
        ));
        WasmPolicy::default()
    });
    let storage_root = storage_root(state);
    let mod_key = state
        .frontend
        .mods
        .active
        .as_ref()
        .map(|active| crate::app::mods::name_and_version(active.dir.path(), &active.folder).0)
        .unwrap_or_else(|| "RA2".to_owned());
    let mut ui = UiModules::new(map_ui);
    #[cfg(not(target_arch = "wasm32"))]
    if lua_companion
        && let Some(root) = state
            .process_assets
            .manager()
            .and_then(|assets| assets.mod_dir())
        && (root.join("Plugins").is_dir()
            || root
                .join(crate::sim::gameplay_sdk::compiled::GAME)
                .is_file())
    {
        match gameplay::Gameplay::read(root) {
            Ok(hud) => {
                log::info!(target:"gameplay","Gameplay HUD installed");
                ui.gameplay = Some(hud);
            }
            Err(e) => lines.push((e, true)),
        }
    }
    let mut load =
        |source: Source, bytes: &[u8], limits: Limits, key: &str| match ClientModule::load(
            bytes,
            limits,
            policy.ui_budget_of(source),
        ) {
            Ok(module) => ui.slots.push(Slot {
                source,
                module,
                storage: Storage::open(&storage_root, key),
            }),
            Err(error) => {
                lines.push((format!("{} ui.wasm: {error}", source_label(source)), true));
            }
        };
    if lua_companion {
        let bytes = include_bytes!("../../../wasm-ext/lua/ui.wasm");
        load(Source::Mod, bytes, Limits::MOD, &mod_key);
    }
    let map_allowed = map_ui != MapUi::No;
    if let Some(bytes) = sources.map_module.as_deref() {
        if map_allowed {
            load(Source::Map, bytes, Limits::MAP, &sources.map_storage_id);
        } else {
            log::info!(
                target: "ext_module",
                "the mod's [VeraWasm] MapUI=no: the map's ui.wasm is not loaded"
            );
        }
    }
    let map_layout = sources.map_layout.filter(|_| map_allowed);
    if let Some(layout) = map_layout.as_ref() {
        let gui = state.match_state.match_presentation.dialog_ui.gui_mut();
        let problems = ui.tree.add_map_parts(gui, layout, map_ui, |name| {
            crate::app::presentation::layout_parts::command_named(name).is_some()
        });
        lines.extend(
            problems
                .into_iter()
                .map(|problem| (format!("[VeraUI] {problem}"), true)),
        );
    }
    if !ui.slots.is_empty() {
        let viewer = viewer(state);
        let inputs = local_inputs(state);
        let runtime = state
            .match_state
            .sim_runtime
            .runtime()
            .expect("checked above");
        let view = ClientView::new(runtime, viewer, LocalFacts::default(), Source::Mod);
        ui.begin_view(view.frame.viewer);
        let mut out = CallOutput::default();
        let gui = state.match_state.match_presentation.dialog_ui.gui_mut();
        ui.call_each(gui, &view, &inputs, &mut out, |module, host| {
            module.init(host)
        });
        lines.extend(out.lines);
        // `client_init` may only look names up and log (appendix 2.2):
        // nothing of it reaches the app.
        drop(out.effects);
    }
    if let Some(runtime) = state.match_state.sim_runtime.runtime() {
        let sim = &runtime.simulation;
        let type_id = |name: &str| sim.interner().get(name).map(|id| id.index());
        let names = status::Names {
            type_id: &type_id,
            vars: sim.ext_modules().vars(),
        };
        let map_status = sources.map_status.as_ref().filter(|_| map_allowed);
        for (origin, ini) in [
            (status::StatusOrigin::ModIni, sources.mod_status.as_ref()),
            (status::StatusOrigin::MapIni, map_status),
        ] {
            let Some(ini) = ini else {
                continue;
            };
            let problems = ui.status.add_ini(origin, ini, map_ui, &names);
            lines.extend(problems.into_iter().map(|problem| (problem, true)));
        }
    }
    ui.pending_lines = lines;
    if !ui.slots.is_empty() {
        // The simulation cannot see client modules: a match whose only
        // modules are `ui.wasm` still needs the `SimEvent`s forwarded.
        if let Some(runtime) = state
            .match_state
            .sim_runtime
            .write_sim(crate::app::match_runtime::sim_host::SimWrite::Presentation)
        {
            runtime.simulation.set_client_event_forwarding(true);
        }
    }
    if !ui.slots.is_empty()
        || map_layout.is_some()
        || !ui.status.is_empty()
        || !ui.pending_lines.is_empty()
    {
        state
            .match_state
            .sim_runtime
            .capture_status_amounts(ui.status.has_templates());
        state.match_state.ui_modules = Some(ui);
        rebind_game_keys(&mut state.match_state);
    }
}

/// Drops the match's client modules and takes their nodes and the map's
/// `[VeraUI]` parts off the match's `Gui`: a new scenario or a restored save
/// (`reset_scenario_exit_runtime`) and [`install`]. A load in the middle of
/// a match keeps that `Gui`, so the nodes would outlive their modules.
pub(crate) fn drop_modules(match_state: &mut MatchState) {
    match_state.match_presentation.story.clear_view();
    match_state
        .match_presentation
        .story
        .restore(&mut match_state.input);
    if match_state.ui_modules.take().is_none() {
        return;
    }
    match_state.sim_runtime.set_local_looks(Default::default());
    match_state.sim_runtime.capture_status_amounts(false);
    let gui = match_state.match_presentation.dialog_ui.gui_mut();
    for origin in [tree::MOD_MODULE, tree::MAP_MODULE, tree::MAP_LAYOUT] {
        gui.remove_origin(origin);
    }
}

/// `wasm-storage/` in the user's VERA profile folder (RFC 10, "Storage").
fn storage_root(state: &AppState) -> PathBuf {
    state
        .config
        .game_config()
        .map(|config| config.paths.wasm_storage_dir())
        .unwrap_or_else(|| PathBuf::from("wasm-storage"))
}

/// Takes the simulation's client outbox at a frame's tail and keeps it for
/// the next render frame; during catch-up, or without client modules, it is
/// dropped (RFC 11: notifications are suspended while catching up).
pub(crate) fn collect_sim_outbox(match_state: &mut MatchState) {
    if match_state
        .ui_modules
        .as_ref()
        .is_none_or(|ui| ui.slots.is_empty())
    {
        return;
    }
    let catching_up = catching_up(match_state);
    let Some(outbox) = match_state.sim_runtime.take_client_outbox() else {
        return;
    };
    let Some(ui) = match_state.ui_modules.as_mut() else {
        return;
    };
    if catching_up {
        return;
    }
    ui.outbox.append(outbox);
}

pub(super) enum HudPass {
    Render,
    #[cfg(not(target_arch = "wasm32"))]
    DeliverTrialInput,
}

/// One render frame of the match's client modules (see the module docs,
/// "Frame order"). Nothing without modules or outside the battlefield.
pub(super) fn render_frame(state: &mut AppState, pass: HudPass) {
    if state.match_state.ui_modules.is_none()
        || state.frontend.screen != crate::ui::game_screen::GameScreen::InGame
    {
        return;
    }
    match pass {
        HudPass::Render => {}
        #[cfg(not(target_arch = "wasm32"))]
        HudPass::DeliverTrialInput => {
            if state.external_launch.trial.controls_active() && !catching_up(&state.match_state) {
                let viewer = viewer(state);
                let Some(runtime) = state.match_state.sim_runtime.home_runtime() else {
                    return;
                };
                let Some(ui) = &mut state.match_state.ui_modules else {
                    return;
                };
                let view = ClientView::new(runtime, viewer, LocalFacts::default(), Source::Mod);
                ui.begin_view(view.frame.viewer);
                let mut out = CallOutput::default();
                // Only drain the input just injected. Invoking HUD callbacks
                // again would duplicate the frame and shift the command tick.
                hud_delivery::drain(ui, &view, &mut out, &mut state.external_launch.trial);
                drop(view);
                post_lines(state, out.lines);
                apply_effects(state, out.effects);
            }
            return;
        }
    }
    // The animations step on the interface's clock, set on every pass so a
    // probe judges the picture by the frames due now (`paint::layers_key`).
    if let Some(ui) = state.match_state.ui_modules.as_mut() {
        let now = ui.clock_ms();
        ui.tree.set_clock(now);
    }
    let pending = state
        .match_state
        .ui_modules
        .as_mut()
        .map(|ui| std::mem::take(&mut ui.pending_lines))
        .unwrap_or_default();
    post_lines(state, pending);
    if catching_up(&state.match_state) {
        state.match_state.match_presentation.story.clear_view();
        if let Some(ui) = state.match_state.ui_modules.as_mut() {
            ui.started = false;
            ui.outbox = ClientOutbox::default();
            ui.follow_target = None;
            ui.headlight = None;
            ui.last_render = None;
        }
        return;
    }
    let viewer = viewer(state);
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(ui) = state.match_state.ui_modules.as_mut() {
        if viewer.spectator || state.match_state.match_diagnostics.is_replay_playback() {
            ui.follow_target = None;
            ui.headlight = None;
        } else if let Some(runtime) = state.match_state.sim_runtime.home_runtime() {
            let sim = &runtime.simulation;
            let targets = sim.ext_modules().gameplay_view();
            let target = |key: &str| {
                targets
                    .and_then(|v| v.get(viewer.house, key))
                    .filter(|id| *id > 0)
                    .map(|id| id as u64)
                    .filter(|&id| {
                        sim.entities().get(id).is_some_and(|e| {
                            Some(e.owner()) == sim.session().current_house()
                                && e.is_alive()
                                && e.is_object_alive()
                                && !e.in_limbo()
                                && !e.passenger_role().is_inside_transport()
                        })
                    })
            };
            ui.follow_target = target("@follow");
            ui.headlight = target("@headlight");
        }
    }
    let inputs = local_inputs(state);
    let rules = crate::app::shell_rules::active_rules(
        crate::app::shell_rules::RulesSource::of(
            state.frontend.shell_route,
            &state.frontend.screen,
        ),
        &state.shell_rules,
        &state.match_state.sim_runtime,
    );
    let mut selected = crate::app::input::dispatch::selected_in_order(&state.match_state, rules);
    let playback = state.match_state.match_diagnostics.is_replay_playback();
    #[cfg(not(target_arch = "wasm32"))]
    let viewport = crate::app::input::camera::tactical_layout_px(
        &state.platform,
        &state.renderer,
        &state.frontend.screen,
        &state.match_state.match_presentation,
        &state.settings,
    );
    #[cfg(not(target_arch = "wasm32"))]
    let screen = (
        state.renderer.render_width(&state.frontend.screen),
        state.renderer.render_height(&state.frontend.screen),
    );
    #[cfg(not(target_arch = "wasm32"))]
    let local_scene =
        !playback && !viewer.spectator && !state.match_state.session_mode().is_network();
    let now = Instant::now();
    let mut out = CallOutput::default();
    {
        let match_state = &mut state.match_state;
        // Client reads need the live world: the frame a lent tick publishes
        // holds no objects. While a tick has the world, this render frame
        // skips the modules; their events wait for the next one.
        let (Some(ui), Some(runtime)) = (
            match_state.ui_modules.as_mut(),
            match_state.sim_runtime.home_runtime(),
        ) else {
            return;
        };
        let gui = match_state.match_presentation.dialog_ui.gui_mut();
        // The animations played once to their end say so before the modules
        // hear this frame's events.
        ui.tree.end_art(gui, &ui.pictures);
        if ui.slots.is_empty() {
            // Static map parts only: the tree's events have no reader, but
            // their buttons' commands run.
            ui.tree.take_events(&mut Vec::new());
            run_map_part_commands(state);
            return;
        }
        let dt = ui
            .last_render
            .map_or(0.0, |last| now.duration_since(last).as_secs_f32().min(1.0));
        ui.last_render = Some(now);
        let mut view = ClientView::new(runtime, viewer, LocalFacts::default(), Source::Mod);
        view.set_visible_selection(&mut selected);
        ui.begin_view(view.frame.viewer);
        ui.local.set_playback(playback);
        #[cfg(not(target_arch = "wasm32"))]
        if ui.gameplay.is_some() {
            let ms = ui.clock_ms();
            let hud = ui.gameplay.as_mut().unwrap();
            let at = [
                match_state.input.cursor_x as i32,
                match_state.input.cursor_y as i32,
            ];
            hud.mirror_pause(
                match_state.debug_pause,
                match_state.sandbox_full_visibility || (viewer.spectator && viewer.sees_whole_map),
            );
            hud.observe_controls(
                state.external_launch.trial.controls_active()
                    || state.external_launch.trial.visual_active(),
            );
            let movie = match_state.match_presentation.story.movie();
            hud.update(
                &view,
                &mut ui.local,
                viewport,
                at,
                ms,
                screen,
                local_scene,
                &mut match_state.match_presentation.story,
            );
            hud.queue_fx(
                &mut match_state.match_presentation.battle_fx,
                &view,
                &ui.local,
            );
            if !movie && match_state.match_presentation.story.movie() {
                match_state.input.cancel_tactical_drag();
                match_state.input.keys_held.clear();
            }
            hud.voice(state.audio.sfx_player.as_mut());
            hud_delivery::drain(ui, &view, &mut out, &mut state.external_launch.trial);
        }
        ui.run_frame(gui, &view, &inputs, view.local.selected, dt, &mut out);
    }
    post_lines(state, out.lines);
    apply_effects(state, out.effects);
    run_map_part_commands(state);
    publish_local_looks(&mut state.match_state);
}

/// The decorations' tint, visibility and live frame transforms on their
/// objects (the map's only under `MapUI=full`), handed to the frames ([`crate::app::match_runtime::sim_host::SimHost::set_local_looks`]):
/// a later decoration's tint replaces an earlier one's on the same object.
/// Only when the decorations changed since the last frame.
fn publish_local_looks(match_state: &mut MatchState) {
    let Some(ui) = match_state.ui_modules.as_mut() else {
        return;
    };
    match_state
        .sim_runtime
        .capture_status_amounts(ui.status.has_templates());
    let revision = ui.tree.attached_revision();
    if ui.published_looks == Some(revision) {
        return;
    }
    ui.published_looks = Some(revision);
    ui.captures.begin();
    let mut looks = crate::app::presentation::frame::LocalLooks::new();
    let map_may_restyle = ui.map_ui == MapUi::Full;
    for (decoration, attached) in ui.tree.attached() {
        if attached.by_map && !map_may_restyle {
            continue;
        }
        // An object reference (kind 0, neither house nor superweapon).
        let Ok(id) = u64::try_from(attached.anchor) else {
            continue;
        };
        if !decoration || id == 0 || attached.anchor >> 46 != 0 {
            continue;
        }
        if !attached.by_map && attached.anchor_frame && attached.model_frame.capture > 0 {
            ui.captures.request(id, attached.model_frame);
            continue;
        }
        let look = looks.entry(id).or_default();
        if let Some(rgb) = attached.tint {
            let color = [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8];
            look.tint = Some((color, attached.intensity as f64 / 65536.0));
        }
        // Reuse the original admitted draw in place. A different decoration
        // hiding the same object still wins; never resurrect an invisible body.
        if attached.anchor_frame {
            look.model_frame = Some(attached.model_frame);
        } else {
            look.hidden |= attached.hide_anchor;
        }
    }
    ui.captures.finish();
    looks.retain(|_, look| look.tint.is_some() || look.hidden || look.model_frame.is_some());
    match_state.sim_runtime.set_local_looks(looks);
}

/// The map's `[VeraUI]` buttons clicked this frame run their `Command=` as
/// the `veraui.ini` buttons do (`presentation::layout_parts::run`).
fn run_map_part_commands(state: &mut AppState) {
    let commands = state
        .match_state
        .ui_modules
        .as_mut()
        .map(|ui| ui.tree.take_commands())
        .unwrap_or_default();
    for name in commands {
        if let Some(command) = crate::app::presentation::layout_parts::command_named(&name) {
            crate::app::presentation::layout_parts::run(state, command, false);
        }
    }
}

/// The modules' log lines and faults in the in-game console, as the
/// simulation modules' (`TriggerEffect::ExtModuleNotice`/`ExtModuleStopped`).
fn post_lines(state: &mut AppState, lines: Vec<(String, bool)>) {
    if lines.is_empty() {
        return;
    }
    let name = crate::i18n::tr("VERA:ModuleSender");
    for (line, fault) in lines {
        if fault {
            let text = crate::i18n::tr_fill("VERA:ModuleStopped", &[("reason", &line)]);
            let mut sounds = UiSounds::default();
            let rules_source = crate::app::shell_rules::RulesSource::of(
                state.frontend.shell_route,
                &state.frontend.screen,
            );
            crate::app::input::messages::post_chat_line(
                &state.platform,
                &state.renderer,
                &state.diag,
                &state.frontend,
                &mut state.match_state,
                rules_source,
                &state.shell_rules,
                &state.strings,
                &mut sounds,
                &state.settings,
                &name,
                &text,
                [1.0, 0.4, 0.4],
            );
            play_ui_sounds(
                crate::app::shell_rules::active_rules(
                    crate::app::shell_rules::RulesSource::of(
                        state.frontend.shell_route,
                        &state.frontend.screen,
                    ),
                    &state.shell_rules,
                    &state.match_state.sim_runtime,
                ),
                state.process_assets.audio_catalog(),
                &mut state.audio.sfx_player,
                sounds,
            );
        } else {
            let mut sounds = UiSounds::default();
            let rules_source = crate::app::shell_rules::RulesSource::of(
                state.frontend.shell_route,
                &state.frontend.screen,
            );
            crate::app::input::messages::post_chat_line(
                &state.platform,
                &state.renderer,
                &state.diag,
                &state.frontend,
                &mut state.match_state,
                rules_source,
                &state.shell_rules,
                &state.strings,
                &mut sounds,
                &state.settings,
                &name,
                &line,
                [1.0, 0.8, 0.4],
            );
            play_ui_sounds(
                crate::app::shell_rules::active_rules(
                    crate::app::shell_rules::RulesSource::of(
                        state.frontend.shell_route,
                        &state.frontend.screen,
                    ),
                    &state.shell_rules,
                    &state.match_state.sim_runtime,
                ),
                state.process_assets.audio_catalog(),
                &mut state.audio.sfx_player,
                sounds,
            );
        }
    }
}

/// Queued commands go through the local player's ordinary command path
/// (`input::commands::try_schedule_command`: replays and locks refuse them
/// there); the other effects are [`local::apply`]'s.
fn apply_effects(state: &mut AppState, effects: LocalEffects) {
    local::apply(effects, state);
}

/// Pointer motion over the match, before the game sees it.
pub(crate) fn pointer_moved(state: &mut AppState) {
    if state.match_state.ui_modules.is_none() {
        return;
    }
    let (x, y) = (
        state.match_state.input.cursor_x,
        state.match_state.input.cursor_y,
    );
    let cell = battlefield_cell(state, x, y);
    let match_state = &mut state.match_state;
    if let Some(ui) = match_state.ui_modules.as_mut() {
        let gui = match_state.match_presentation.dialog_ui.gui();
        ui.tree.pointer_move(gui, x as i32, y as i32, cell);
    }
}

/// Exact-step observations use the same physical mouse dispatcher as play.
/// A captured overlay press belongs to its HUD, never to a band box.
pub(crate) fn gameplay_holds(state: &MatchState, right: bool) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    return state
        .ui_modules
        .as_ref()
        .and_then(|ui| ui.gameplay.as_ref())
        .is_some_and(|hud| hud.pressed & (1 << u8::from(right)) != 0);
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (state, right);
        false
    }
}

/// A left or right button edge over the match, before the game sees it.
/// True: the tree took it (a clickable node, a `Dismiss`, a captured map
/// click), and the game must not see it; a consumed press's release is
/// taken too.
pub(crate) fn pointer_button(
    state: &mut AppState,
    button: winit::event::MouseButton,
    pressed: bool,
) -> bool {
    let index: u8 = match button {
        winit::event::MouseButton::Left => 0,
        winit::event::MouseButton::Right => 1,
        _ => return false,
    };
    if state.match_state.ui_modules.is_none() {
        return false;
    }
    let (x, y) = (
        state.match_state.input.cursor_x,
        state.match_state.input.cursor_y,
    );
    let cell = battlefield_cell(state, x, y);
    #[cfg(not(target_arch = "wasm32"))]
    if state
        .match_state
        .ui_modules
        .as_ref()
        .is_some_and(|ui| ui.gameplay.is_some())
    {
        let target = if pressed && index == 0 && cell.is_some() {
            gameplay_target(&state.match_state, &state.config)
        } else {
            None
        };
        if let Some(hud) = state
            .match_state
            .ui_modules
            .as_mut()
            .and_then(|ui| ui.gameplay.as_mut())
            && hud.pointer(index, pressed, [x as i32, y as i32], cell, target)
        {
            return true;
        }
    }
    let match_state = &mut state.match_state;
    let Some(ui) = match_state.ui_modules.as_mut() else {
        return false;
    };
    let gui = match_state.match_presentation.dialog_ui.gui_mut();
    let bit = 1 << index;
    if !pressed {
        // A held button comes up wherever the release is.
        ui.tree.pointer_up(index);
        let consumed = ui.consumed_buttons & bit != 0;
        ui.consumed_buttons &= !bit;
        return consumed;
    }
    let consumed = ui.tree.pointer_down(gui, x as i32, y as i32, index, cell);
    if consumed {
        ui.consumed_buttons |= bit;
    }
    consumed
}

/// Esc in the match, before the game's own: true when it dismissed a
/// module's node (`Dismiss`).
pub(crate) fn key_escape(state: &mut AppState) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    if state
        .match_state
        .ui_modules
        .as_mut()
        .and_then(|ui| ui.gameplay.as_mut())
        .is_some_and(|h| h.cancel())
    {
        return true;
    }
    let match_state = &mut state.match_state;
    let gui = match_state.match_presentation.dialog_ui.gui();
    match_state
        .ui_modules
        .as_mut()
        .is_some_and(|ui| ui.tree.key_escape(gui))
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn claimed_shortcut(
    ms: &mut MatchState,
    key: &winit::keyboard::Key,
    repeat: bool,
) -> bool {
    let winit::keyboard::Key::Character(c) = key else {
        return false;
    };
    ms.input.hotkey_modifiers.is_empty()
        && !ms.match_diagnostics.is_replay_playback()
        && !ms.match_presentation.in_game_menu.is_open()
        && ms
            .ui_modules
            .as_mut()
            .and_then(|ui| ui.gameplay.as_mut())
            .is_some_and(|hud| hud.claimed_shortcut(c.as_str(), repeat))
}

/// A key press the game did not use: the modules' hotkeys (game hotkeys
/// win, RFC 10). `key` is the key the bindings resolve (`hotkeys::
/// binding_logical_key`) and `modifiers` theirs, so a module hotkey reads the
/// key word a game binding would (`virtual key | Shift 0x100 | Ctrl 0x200 |
/// Alt 0x400`). True when a module hotkey fired.
pub(crate) fn key_unused(
    state: &mut AppState,
    key: &winit::keyboard::Key,
    location: winit::keyboard::KeyLocation,
    modifiers: winit::keyboard::ModifiersState,
) -> bool {
    let Some(ui) = state.match_state.ui_modules.as_mut() else {
        return false;
    };
    #[cfg(not(target_arch = "wasm32"))]
    if let winit::keyboard::Key::Character(c) = key
        && modifiers.is_empty()
        && ui
            .gameplay
            .as_mut()
            .is_some_and(|hud| hud.shortcut(c.as_str()))
    {
        return true;
    }
    let Some(virtual_key) = crate::app::input::hotkeys::logical_virtual_key(key, location) else {
        return false;
    };
    let encoded = virtual_key | crate::app::input::hotkeys::modifier_bits(modifiers);
    local::key_text(encoded).is_some_and(|text| ui.local.key_down(&text))
}

#[cfg(not(target_arch = "wasm32"))]
fn gameplay_target(ms: &MatchState, config: &crate::app::config::Config) -> Option<u64> {
    let runtime = ms.sim_runtime.home_runtime()?;
    let (x, y) = crate::app::match_runtime::sim_tick::screen_point_to_world(
        &ms.input,
        ms.input.cursor_x,
        ms.input.cursor_y,
    );
    crate::app::input::commands::visible_object_under_point(
        config,
        ms,
        Some(&runtime.resources.rules),
        x,
        y,
    )
}

/// Only the UI boundary borrows the match. The inspector gets the active
/// HUD, the offline simulation host and the two pause states.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn gameplay_key(
    s: &mut MatchState,
    controls: InspectorControls<'_>,
    code: winit::keyboard::KeyCode,
    pressed: bool,
    repeat: bool,
) -> bool {
    if !gameplay::developer::handles(code)
        || s.live_network.is_some()
        || s.match_diagnostics.is_replay_playback()
        || s.match_presentation.in_game_menu.is_open()
        || (controls.paused_event && s.local_modal_paused())
        || !s
            .sim_runtime
            .runtime()
            .is_some_and(|r| !r.simulation.session().execution_topology().is_lockstep())
    {
        return false;
    }
    let paused = s.paused();
    let Some(hud) = s.ui_modules.as_mut().and_then(|ui| ui.gameplay.as_mut()) else {
        return false;
    };
    let session = gameplay::developer::Session {
        hud,
        host: &mut s.sim_runtime,
        debug_pause: &mut s.debug_pause,
        paused,
    };
    gameplay::developer::key(session, controls, code, pressed, repeat)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn gameplay_wheel(state: &mut MatchState, lines: f32) -> bool {
    state
        .ui_modules
        .as_mut()
        .and_then(|ui| ui.gameplay.as_mut())
        .is_some_and(|h| h.wheel(lines))
}

/// Tells the modules' hotkeys which keys the game's bindings hold: at the
/// match's start and whenever the player rebinds (game hotkeys win, RFC 10).
pub(crate) fn rebind_game_keys(match_state: &mut MatchState) {
    let MatchState {
        ui_modules, input, ..
    } = match_state;
    if let Some(ui) = ui_modules.as_mut() {
        ui.local.set_game_keys(input.hotkey_bindings.bound_keys());
    }
}

#[cfg(all(test, tests_app))]
mod tests {
    use super::*;
    #[test]
    fn explicit_camera_move_wins_once_over_player_and_mode_follow() {
        let mut ui = UiModules::new(MapUi::default());
        let player = Some(7);
        ui.note_camera_request(Some(i32::MAX));
        assert_eq!(ui.picture_follow(player), Some(FollowTarget::Player(7)));
        ui.note_camera_request(None);
        assert_eq!(ui.picture_follow(player), None);
        assert_eq!(ui.picture_follow(player), Some(FollowTarget::Player(7)));

        ui.follow_target = Some(12);
        ui.note_camera_request(Some(2));
        assert_eq!(ui.picture_follow(player), Some(FollowTarget::Mode(12)));
        ui.note_camera_request(None);
        ui.note_camera_request(Some(-1));
        assert_eq!(ui.picture_follow(player), None);
        assert_eq!(ui.picture_follow(player), Some(FollowTarget::Mode(12)));
        ui.follow_target = None;
        assert_eq!(ui.picture_follow(None), None);
    }

    #[test]
    fn map_layout_sections_are_veraui_and_its_parts() {
        assert!(is_map_layout_section("VeraUI"));
        assert!(is_map_layout_section("VeraUI.Score"));
        assert!(is_map_layout_section("veraui.score"));
        assert!(!is_map_layout_section("VeraWasmUIPack"));
        assert!(!is_map_layout_section("VeraUIx"));
        assert!(!is_map_layout_section("Vera"));
    }

    #[test]
    fn a_map_layout_and_storage_key_are_read_from_the_map() {
        use crate::assets::asset_manager::{AssetManager, test_support::TestDirectory};

        let directory = TestDirectory::new("map-ui-sections");
        let assets = AssetManager::from_loose_root_for_test(directory.path());
        let map = IniFile::from_bytes(
            b"[Alpha\xe9]\nValue=1\n[VeraUI]\nParts=Score\n[VeraUI.Score]\nType=Text\n[VeraWasm]\nStorageId=my-map\n",
        )
        .unwrap();
        let bundled = crate::map::source::LoadedMapSource::Bundled {
            logical_name: "Isle.map".to_owned(),
            payload_len: 8,
            source_sha256: String::new(),
        };
        let sources = UiModuleSources::read(&assets, &map, &bundled);
        let layout = sources.map_layout.unwrap();
        assert_eq!(layout.section_names(), ["VeraUI", "VeraUI.Score"]);
        assert_eq!(sources.map_storage_id, "my-map");
        assert_eq!(map_file_name(&bundled), "Isle.map");
    }
}
