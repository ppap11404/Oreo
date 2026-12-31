//! Client reads (`client_get`, `client_get_many`, `client_find`,
//! `client_var_get`, `client_lookup`, `client_name_of`,
//! `client_has_kind`): only what this player's own interface can show
//! (RFC 10, "Client reads"; appendix 7 "client" column, 8.2, RFC 6e).
//!
//! The values come from the simulation's own readers
//! ([`crate::sim::ext_modules::Reader`]); this module only decides what may
//! be read, and `find` asks it through [`ReadGate`]. It is the anti-maphack
//! boundary, so it errs on the side of hiding:
//!
//! | Reference | This player | Anyone else |
//! | --- | --- | --- |
//! | Own house | every `all` and `own` property | — |
//! | Other house (allies too) | — | `Name`, `Country`, `Side`, `Index`, `IsDefeated`, `IsHuman`, `IsCivilian`, `Relation`; the rest `Refused` |
//! | Own object, own superweapon | every `all`, `own`, `seen` property | — |
//! | Other object seen now | — | `Type`, `Owner`, `Category`, `Health`, `Strength`, `HealthPercent`, `X`, `Y`, `Z`, `Cell`, `UnderConstruction`, `DoorOpen`, `Animating`, tint, laser trail and `ImageOverride`; the rest `Refused` |
//! | Other object not seen now | — | `Gone` (and `find` skips it) |
//! | Other house's superweapon | — | `Refused` |
//! | Cell | `LandType`, `Height`, `Waypoint`, `Zone.*` always; `Overlay`, `Ore`, `Obstructed`, `Passable.*` in current sight; `Revealed`, `Placeable` for the own house | as for this player |
//! | Type, global rules | everything (viewpoint: the own house) | |
//!
//! `sim` properties (`Team`, `Tag`, `ControlDomains`, `AiTriggersActive`,
//! `CellTag`, projectile `Data0`/`Data1`) and sim-only `find` scopes answer an
//! empty value and `Refused`. A simulation-only object is `Gone`, like any
//! absent object. References from an owned object or projectile project
//! unseen objects to the same value as no object. `Selected` and
//! `ControlGroup` are the client's own ([`LocalFacts`]).
//!
//! What this player sees is what its screen shows, read from the same owner
//! the renderer, the pickers and the simulation's `Visible` use:
//! `Simulation::object_seen_by` (fog and shroud through
//! `FogState::shows_entity_site`, current sight under FogOfWar; cloaking,
//! sensors and `Invisible=` through the screen GetVisualState). Own objects
//! always exist for their player, in a transport too. A disguised enemy
//! (Infantry or Unit that `GameEntity::is_disguised_to` this player, as the
//! screen and the tooltip ask) reads as its disguise: `Type` and `Category`
//! of the worn type, `Owner` the worn house (`GameEntity::disguise_house`),
//! `Strength` the worn type's and `Health` the real `HealthPercent` of that;
//! terrain disguises and an unresolvable infantry disguise expose no object.
//! A vehicle with no disguise type and an assigned house retains the type
//! shown in its tooltip. A spectator has no house: with `Viewer::sees_whole_map` every
//! object and cell is in sight, as itself, else none is.
//!
//! Variables follow their declared visibility (RFC 6e) once their holder
//! exists for this viewer. `Public` cannot expose a hidden object. A disguise
//! supplies only the declaration default for a public or in-sight value.
//! Private and allied data always require actual ownership or permission.
//!
//! A view borrows one immutable frame. Its first objects query indexes
//! visible IDs once across client callbacks. Only those IDs can become
//! scan candidates, incur work charges or stop a page. In-process readers
//! use stable IDs. [`find_as`] lists and compares opaque handles instead.
//!
//! A spectator in a room that shows a house's details is not modelled:
//! spectators read no house's `own` properties.

use std::cell::OnceCell;
use std::rc::Rc;

use vera20k_wasm_ext::client::{client_action, client_event, node_kind};
use vera20k_wasm_ext::{
    Clause, ClauseSubject, FindPage, Invalid, NAME_ACTION_KIND, NAME_KINDS, NAME_PROPERTY,
    NAME_TECHNO_TYPE, Op, Query, SCOPE_MODIFIERS, SCOPE_OBJECTS, Status, TABLE_NAME_KIND,
    TABLE_PROPERTY, Visibility, action_kind_id, action_kind_name, property_id, property_name,
};

use super::vars::{FIRST_DECLARED_VAR, Holder};
use super::{
    ClientObjects, ModuleSource, ReadGate, Reader, Ref, View, decode_ref, house_ref, lookup_name,
    name_of_id, techno_type, type_ref,
};
use crate::map::entities::EntityCategory;
use crate::rules::object_type::ObjectCategory;
use crate::rules::ruleset::TypeHandle;
use crate::sim::combat::TargetKind;
use crate::sim::game_entity::GameEntity;
use crate::sim::intern::InternedId;
use crate::sim::projectile::Projectile;
use crate::sim::runtime::SimRuntime;
use crate::sim::world::Simulation;
use vera20k_wasm_ext::Source;

/// Whose view a client module reads with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Viewer {
    /// This player's house handle (reference kind 0); 0 for a spectator.
    pub house: i64,
    pub spectator: bool,
    /// A spectator in a room that shows the whole map.
    pub sees_whole_map: bool,
}

use crate::sim::cloak_disguise::forced_disguise_type;
use crate::sim::entity_store::EntityStore;
use crate::sim::world::object_seen_by;
/// Name kinds the glue routes elsewhere (appendix 8.1): `Notify` to the
/// simulation's declared notify table, `Hotkey` to the module's own.
use vera20k_wasm_ext::{NAME_HOTKEY, NAME_NOTIFY};
/// `find` scopes that are the simulation's only (appendix 8.2): `Teams`,
/// `Triggers`, `Tags` and `Modifiers`.
const SIM_SCOPES: [i32; 4] = [4, 5, 6, SCOPE_MODIFIERS];
/// `has_kind` tables the client adds (appendix 8.3 `Table`).
const TABLE_NODE_KIND: i32 = 5;
const TABLE_CLIENT_EVENT: i32 = 6;
const TABLE_CLIENT_ACTION: i32 = 7;

/// Object properties another house's seen object answers (appendix 7.1, 7.2
/// "seen"); every other object property is the owner's (`own`) unless
/// listed in [`SIM_OBJECT`].
const SEEN_OBJECT: &[&str] = &[
    "Type",
    "Owner",
    "Category",
    "Health",
    "Strength",
    "HealthPercent",
    "X",
    "Y",
    "Z",
    "Cell",
    "UnderConstruction",
    "DoorOpen",
    "Animating",
    "TintColor",
    "TintIntensity",
    "LaserTrailType",
    "ImageOverride",
];
const SIM_OBJECT: &[&str] = &["Team", "Tag"];
/// Projectile properties (appendix 7.4): `seen` and `sim`; the rest `own`.
const SEEN_PROJECTILE: &[&str] = &["Type", "Category", "X", "Y", "Z", "Cell"];
const SIM_PROJECTILE: &[&str] = &["Data0", "Data1"];
/// House properties (appendix 7.5): public and `sim`; the rest `own`.
const PUBLIC_HOUSE: &[&str] = &[
    "Name",
    "Country",
    "Side",
    "Index",
    "IsDefeated",
    "IsHuman",
    "IsCivilian",
    "Relation",
];
const SIM_HOUSE: &[&str] = &["AiTriggersActive", "ControlDomains"];
/// Cell properties (appendix 7.6): public (with every `Zone.*`), the own
/// house's viewpoint ones and `sim`; the rest need the cell in sight.
const PUBLIC_CELL: &[&str] = &["LandType", "Height", "Waypoint"];
const OWN_CELL: &[&str] = &["Revealed", "Placeable"];
const SIM_CELL: &[&str] = &["CellTag"];
/// Properties only the client has: object ones answered here from
/// [`LocalFacts`], node and client-global ones (appendix 7.10, v1) by the
/// tree and local state.
const CLIENT_PROPERTIES: &[&str] = &[
    "Selected",
    "ControlGroup",
    "Name",
    "Label",
    "Art",
    "ArtFrame",
    "ArtFrames",
    "ArtSpeed",
    "ArtLoop",
    "X",
    "Y",
    "Width",
    "Height",
    "Hold",
    "Gap",
    "Visible",
    "Enabled",
    "Dismissable",
    "Clickable",
    "Hoverable",
    "Items",
    "ItemTooltips",
    "Fill",
    "Backdrop",
    "Cell",
    "Viewer",
    "IsSpectator",
    "CaptureMapClick",
];

/// What a hidden property reads: an empty value and `Refused`.
const HIDDEN: (i64, Status) = (0, Status::Refused);

/// Local facts a read needs beside the world.
#[derive(Default, Clone, Copy)]
pub struct LocalFacts<'a> {
    /// This player's selection (`Selected`).
    pub selected: &'a [u64],
    /// (object, control group) pairs (`ControlGroup`).
    pub control_groups: &'a [(u64, i32)],
}

/// One immutable world and viewer. Module names differ by source, but
/// permission to see a row never does. A fresh frame or a different house
/// gets its own projection, even when the simulation tick did not advance.
pub struct ClientFrame<'a> {
    pub runtime: &'a SimRuntime,
    pub viewer: Viewer,
    visible: OnceCell<Vec<u64>>,
    encoded: OnceCell<Vec<(u64, u64)>>,
    enemy_positions: OnceCell<Vec<[i32; 2]>>,
}

/// A module's read-only view. Sharing the frame keeps the index local to
/// this borrow and out of the authoritative simulation and saved games.
#[derive(Clone)]
pub struct ClientView<'a> {
    pub frame: Rc<ClientFrame<'a>>,
    encode: Option<&'a dyn Fn(i64) -> i64>,
    /// Local selection and groups do not participate in visibility.
    pub local: LocalFacts<'a>,
    /// The calling module's source: variable names without a `mod.` or
    /// `map.` prefix are its own (RFC 2, "Names").
    pub source: Source,
}

impl<'a> ClientView<'a> {
    pub fn new(
        runtime: &'a SimRuntime,
        viewer: Viewer,
        local: LocalFacts<'a>,
        source: Source,
    ) -> Self {
        Self {
            frame: Rc::new(ClientFrame {
                runtime,
                viewer,
                visible: OnceCell::new(),
                encoded: OnceCell::new(),
                enemy_positions: OnceCell::new(),
            }),
            encode: None,
            local,
            source,
        }
    }

    /// Reconcile the copied selection, never the game's input ledger.
    /// The HUD and SelectionChanged must observe the same visible members.
    pub fn set_visible_selection(&mut self, selected: &'a mut Vec<u64>) {
        selected.retain(|&id| sees_object(self, id as i64));
        self.local.selected = selected;
    }

    pub fn for_source(&self, source: Source) -> Self {
        Self {
            frame: Rc::clone(&self.frame),
            encode: self.encode,
            local: self.local,
            source,
        }
    }
}

/// This player's house: array index and id; `None` for a spectator.
#[derive(Clone, Copy)]
struct Me {
    index: Option<usize>,
    id: Option<InternedId>,
}

impl ClientView<'_> {
    fn visible_ids(&self) -> &[u64] {
        self.frame.visible.get_or_init(|| {
            self.sim()
                .entities()
                .iter_sorted()
                .filter_map(|(id, entity)| object_exists(self, entity).then_some(id))
                .collect()
        })
    }

    fn sim(&self) -> &Simulation {
        &self.frame.runtime.simulation
    }

    /// The simulation's reader for values this module has admitted. Cell
    /// reads that consult live occupancy also need to check related objects.
    fn reader(&self) -> Reader<'_> {
        let rules = &self.frame.runtime.resources.rules;
        Reader {
            playfield_bounds: self.frame.runtime.simulation.playfield_bounds(),
            object_placement_scope_depth: self
                .frame
                .runtime
                .simulation
                .object_placement_scope_depth(),
            occupancy: &self.frame.runtime.simulation.substrate.occupancy,
            raw_occupation: &self.frame.runtime.simulation.substrate.raw_cell_occupation,
            entities: &self.frame.runtime.simulation.substrate.entities,
            bombs: &self.frame.runtime.simulation.bombs,
            voxel_anims: &self.frame.runtime.simulation.substrate.voxel_anims,
            interner: &self.frame.runtime.simulation.interner,
            type_tech_levels: &self.frame.runtime.simulation.type_tech_levels,
            production: &self.frame.runtime.simulation.production,
            terrain_objects: &self.frame.runtime.simulation.terrain_objects,
            session: &self.frame.runtime.simulation.session,
            debug_tools: &self.frame.runtime.simulation.debug_tools,
            fog: &self.frame.runtime.simulation.fog,
            alliances: &self.frame.runtime.simulation.house_alliances,
            projectiles: &self.frame.runtime.simulation.projectiles,
            active_wave_links: &self.frame.runtime.simulation.active_wave_links,
            teams: &self.frame.runtime.simulation.team_script_vm,
            houses: &self.frame.runtime.simulation.houses,
            map: &self.frame.runtime.simulation.map,
            power_states: &self.frame.runtime.simulation.power_states,
            super_weapons: &self.frame.runtime.simulation.super_weapons,
            lightning_storm: &self.frame.runtime.simulation.lightning_storm,
            triggers: &self.frame.runtime.simulation.trigger_runtime,
            ext_modules: &self.frame.runtime.simulation.ext_modules,
            rules,
            overlay_registry: Some(rules.overlay_registry()),
            gate: None,
        }
    }

    fn gated_reader(&self) -> Reader<'_> {
        Reader {
            gate: Some(self),
            ..self.reader()
        }
    }

    fn me(&self) -> Me {
        let none = Me {
            index: None,
            id: None,
        };
        if self.frame.viewer.spectator {
            return none;
        }
        let Ok(Some(Ref::House(index))) = decode_ref(self.frame.viewer.house) else {
            return none;
        };
        match self.sim().houses.order().get(index) {
            Some(&id) => Me {
                index: Some(index),
                id: Some(id),
            },
            None => none,
        }
    }

    /// The viewpoint this player's reads use: its own house (RFC 10).
    fn own_view(&self) -> View {
        View {
            house: self.me().index,
            object: None,
            placing: None,
        }
    }

    /// Whether this player has cell (`x`, `y`) in sight now: as its screen
    /// shows other houses' objects there (`FogState::shows_objects_to`,
    /// current sight under FogOfWar, not under a hostile gap).
    fn cell_in_sight(&self, x: u16, y: u16) -> bool {
        let sim = self.sim();
        match self.me().id {
            Some(viewer) => sim.fog.shows_objects_to(
                viewer,
                x,
                y,
                sim.effective_fog_of_war(Some(viewer)),
                sim.resolved_terrain(),
            ),
            None => self.frame.viewer.spectator && self.frame.viewer.sees_whole_map,
        }
    }

    /// Whether `find(Cells)` lists cell (`x`, `y`): one this player's screen
    /// draws, explored and not under a hostile gap.
    fn cell_listed(&self, x: u16, y: u16) -> bool {
        match self.me().id {
            Some(viewer) => {
                self.sim()
                    .fog
                    .shows_objects_to(viewer, x, y, false, self.sim().resolved_terrain())
            }
            None => self.frame.viewer.spectator && self.frame.viewer.sees_whole_map,
        }
    }

    /// A second lazy index supports repeated NearbyEnemyCount reads,
    /// including a clause evaluated for many of this player's units.
    fn visible_enemies(&self) -> &[[i32; 2]] {
        self.frame.enemy_positions.get_or_init(|| {
            let reader = self.reader();
            let at = self.own_view();
            let mut points = self
                .visible_ids()
                .iter()
                .filter_map(|&id| self.sim().entities().get(id))
                .filter_map(|entity| {
                    if !entity.lifecycle.object_alive()
                        || entity.lifecycle.in_limbo()
                        || self.me().id == Some(entity.owner())
                    {
                        return None;
                    }
                    let owner = match sight(self, entity) {
                        Sight::Unseen => return None,
                        Sight::AsItself => entity.owner(),
                        Sight::Disguised { house, .. } => *self.sim().houses.order().get(house)?,
                    };
                    reader.enemy_of(owner, at).then(|| {
                        crate::sim::movement::ground_pose::position_world_xy(&entity.position)
                    })
                })
                .collect::<Vec<_>>();
            points.sort_unstable_by_key(|p| p[0]);
            points
        })
    }

    /// Whether `a` and `b` count each other as allies.
    fn mutually_allied(&self, a: InternedId, b: InternedId) -> bool {
        let sim = self.sim();
        let alliances = &sim.house_alliances;
        alliances.is_allied(&sim.interner, a, b) && alliances.is_allied(&sim.interner, b, a)
    }
}

/// How this player sees an object of another house.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sight {
    /// Not at all: under shroud or fog, cloaked, in limbo, or worn as
    /// terrain. It does not exist for the reader.
    Unseen,
    AsItself,
    /// The worn TechnoType (`None` for a vehicle showing its real type)
    /// and the worn house's index.
    Disguised {
        worn: Option<TypeHandle>,
        house: usize,
    },
}

/// How this player sees `entity`, an object of another house (or any
/// object, for a spectator).
fn sight(view: &ClientView<'_>, entity: &GameEntity) -> Sight {
    let sim = view.sim();
    let rules = &view.frame.runtime.resources.rules;
    let Some(viewer) = view.me().id else {
        let shown = view.frame.viewer.spectator
            && view.frame.viewer.sees_whole_map
            && entity.lifecycle.object_alive()
            && !entity.lifecycle.in_limbo();
        return if shown {
            Sight::AsItself
        } else {
            Sight::Unseen
        };
    };
    if sim.fog.is_object_fogged(viewer, entity.stable_id()) {
        return Sight::Unseen;
    }
    if !object_seen_by(
        &sim.interner,
        &sim.session,
        &sim.fog,
        &sim.house_alliances,
        sim.map.resolved_terrain.as_ref(),
        rules,
        entity,
        viewer,
    ) {
        return Sight::Unseen;
    }
    let disguised = matches!(
        entity.category(),
        EntityCategory::Infantry | EntityCategory::Unit
    ) && entity.is_disguised_to(
        viewer,
        Some(&sim.fog),
        Some(&sim.house_alliances),
        &sim.interner,
    );
    if !disguised {
        return Sight::AsItself;
    }
    let Some(house) = entity
        .disguise_house(true, Some(viewer), false)
        .and_then(|house| sim.houses.index_of(house))
    else {
        return Sight::Unseen;
    };
    match forced_disguise_type(
        &sim.substrate.entities,
        &sim.interner,
        &sim.session,
        &sim.houses,
        entity.stable_id(),
        rules,
    ) {
        // The infantry tooltip has no type to display without a disguise
        // or side fallback. The unit tooltip falls through to the real
        // name if its type is null (see app/input/tooltips.rs).
        None if entity.category() == EntityCategory::Unit => Sight::Disguised { worn: None, house },
        None => Sight::Unseen,
        Some(worn) => match sim.interner.type_handle(worn, rules) {
            Some(handle) => Sight::Disguised {
                worn: Some(handle),
                house,
            },
            // Worn as terrain or an overlay: not an object on screen.
            None => Sight::Unseen,
        },
    }
}

/// Whether `entity` exists for this player: its own, or seen now.
fn object_exists(view: &ClientView<'_>, entity: &GameEntity) -> bool {
    view.me().id == Some(entity.owner()) || sight(view, entity) != Sight::Unseen
}

/// The house a projectile belongs to: its source object's owner.
fn projectile_owner(entities: &EntityStore, projectile: &Projectile) -> Option<InternedId> {
    entities.get(projectile.source_id()).map(GameEntity::owner)
}

/// Whether `projectile` exists for this player: its own or an ally's, or
/// over a cell in sight.
fn projectile_exists(view: &ClientView<'_>, projectile: &Projectile) -> bool {
    let sim = view.sim();
    let owner = projectile_owner(&sim.substrate.entities, projectile);
    if let (Some(me), Some(owner)) = (view.me().id, owner)
        && (me == owner || sim.house_alliances.is_allied(&sim.interner, me, owner))
    {
        return true;
    }
    let position = projectile.position();
    match (
        u16::try_from(position.x / 256),
        u16::try_from(position.y / 256),
    ) {
        (Ok(x), Ok(y)) => view.cell_in_sight(x, y),
        _ => false,
    }
}

/// Typed fields automatically published by the gameplay SDK for a House.
/// Other names are project-defined integers, even when equal to object IDs.
pub fn house_object_field(key: &str) -> bool {
    matches!(key, "@headlight" | "@controlled" | "@follow")
        || key
            .split_once(':')
            .is_some_and(|(_, suffix)| suffix == "hero" || suffix.starts_with('@'))
}

/// SDK modifier tokens are assigned by a global counter inside each plugin.
/// The aggregate attribute and stack count are public. The per-instance
/// source belongs only in explicit full diagnostics.
pub fn public_hud_field(key: &str) -> bool {
    let Some((_, name)) = key.split_once(':') else {
        return true;
    };
    let Some(modifier) = name.strip_prefix("mod.") else {
        return true;
    };
    !modifier
        .rsplit_once(".sdk.fx.")
        .is_some_and(|(_, token)| !token.is_empty() && token.bytes().all(|c| c.is_ascii_digit()))
}

/// Resolve a player-side read before validating its schema. Otherwise a
/// malformed property or variable distinguishes an absent handle from a
/// still-existing object outside sight. Non-object references keep their ABI.
pub fn read_reference(
    view: &ClientView<'_>,
    handles: &crate::sim::vision::ObserverHandles,
    reference: i64,
) -> Option<i64> {
    let Ok(key) = super::client_object(reference) else {
        return Some(reference);
    };
    let raw = i64::try_from(handles.resolve(key)?).ok()?;
    sees_object(view, raw).then_some(raw)
}

/// Whether this player can see object `handle` now (fog, shroud,
/// cloak/detection; spectators per room). Its own objects always count as
/// seen; a disguise worn as terrain does not.
pub fn sees_object(view: &ClientView<'_>, handle: i64) -> bool {
    let Ok(Some(Ref::Object(id))) = decode_ref(handle) else {
        return false;
    };
    let sim = view.sim();
    match sim.entities().get(id) {
        Some(entity) => object_exists(view, entity),
        None => sim
            .projectiles
            .get(id)
            .is_some_and(|projectile| projectile_exists(view, projectile)),
    }
}

/// Client-readable properties whose value can be an object or projectile
/// reference. `Target` and `Destination` can also hold a tagged cell.
/// The other supported reference kinds (house, cell, superweapon, type,
/// global rules and waypoint) currently publish no object-valued property.
pub fn returns_object(prop: i32) -> bool {
    matches!(
        property_name(prop),
        Some("Source" | "Target" | "Destination" | "Transport" | "Parasite")
    )
}

/// References returned by an owned subject are a second visibility
/// boundary. A cell is the player's explicit order or a ground aim point.
/// An unknown object looks the same as an empty target, even in a clause.
fn visible_link(view: &ClientView<'_>, prop: i32, answer: (i64, Status)) -> (i64, Status) {
    let (value, status) = answer;
    if status != Status::Ok || value == 0 || !returns_object(prop) {
        return answer;
    }
    match decode_ref(value) {
        Ok(Some(Ref::Cell { .. })) => answer,
        Ok(Some(Ref::Object(_))) if sees_object(view, value) => (
            view.encode.map_or(value, |encode| encode(value)),
            Status::Ok,
        ),
        _ => (0, Status::Ok),
    }
}

/// `client_get` for simulation references (kinds 0..4).
pub fn get(view: &ClientView<'_>, reference: i64, prop: i32) -> Result<(i64, Status), Invalid> {
    read_gated(view, reference, prop, view.own_view())
}

/// A property as this player may read it, viewpoint properties for `at`
/// (always this player's house; a cells query adds its type).
fn read_gated(
    view: &ClientView<'_>,
    reference: i64,
    prop: i32,
    at: View,
) -> Result<(i64, Status), Invalid> {
    let reader = view.reader();
    let name = property_name(prop).unwrap_or_default();
    let Some(target) = decode_ref(reference)? else {
        return Ok((0, Status::Gone));
    };
    let sim = view.sim();
    let me = view.me();
    Ok(match target {
        Ref::Object(id) => {
            if let Some(entity) = sim.entities().get(id) {
                return object_read(view, entity, reference, prop, name, at);
            }
            if let Some(projectile) = sim.projectiles.get(id) {
                let own = me.id.is_some()
                    && projectile_owner(&sim.substrate.entities, projectile) == me.id;
                if !own && !projectile_exists(view, projectile) {
                    return Ok((0, Status::Gone));
                }
                if SIM_PROJECTILE.contains(&name) || !own && !SEEN_PROJECTILE.contains(&name) {
                    return Ok(HIDDEN);
                }
                let answer = reader.read_in(reference, prop, at)?;
                return Ok(visible_link(view, prop, answer));
            }
            // A simulation-only handle must not confirm an allocation.
            (0, Status::Gone)
        }
        Ref::House(index) => {
            if sim.houses.order().get(index).is_none() {
                (0, Status::Gone)
            } else if PUBLIC_HOUSE.contains(&name) {
                reader.read_in(reference, prop, at)?
            } else if SIM_HOUSE.contains(&name) || me.index != Some(index) {
                HIDDEN
            } else {
                reader.read_in(reference, prop, at)?
            }
        }
        // Superweapons are `own` (appendix 7.9).
        Ref::SuperWeapon { house, .. } if me.index == Some(house) => {
            reader.read_in(reference, prop, at)?
        }
        Ref::SuperWeapon { .. } => HIDDEN,
        Ref::Type { .. } | Ref::Global => reader.read_in(reference, prop, at)?,
        Ref::Cell { x, y } => cell_read(view, (x, y), reference, prop, name, at)?,
        Ref::Waypoint(number) => match reader.waypoint_cell(number) {
            Some(cell) => cell_read(view, cell, reference, prop, name, at)?,
            None => (0, Status::NotFound),
        },
    })
}

/// An object's property for this player (module docs).
fn object_read(
    view: &ClientView<'_>,
    entity: &GameEntity,
    reference: i64,
    prop: i32,
    name: &str,
    at: View,
) -> Result<(i64, Status), Invalid> {
    let id = entity.stable_id();
    let own = view.me().id == Some(entity.owner());
    let seen = if own {
        Sight::AsItself
    } else {
        sight(view, entity)
    };
    if seen == Sight::Unseen {
        return Ok((0, Status::Gone));
    }
    match name {
        "Selected" => return Ok((i64::from(view.local.selected.contains(&id)), Status::Ok)),
        "ControlGroup" => {
            let group = view
                .local
                .control_groups
                .iter()
                .find(|(object, _)| *object == id)
                .map_or(-1, |&(_, group)| i64::from(group));
            return Ok((group, Status::Ok));
        }
        _ => {}
    }
    if SIM_OBJECT.contains(&name) || !own && !SEEN_OBJECT.contains(&name) {
        return Ok(HIDDEN);
    }
    let reader = view.reader();
    if name == "NearbyEnemyCount" {
        let count = reader.nearby_enemy_count(entity, Some(view.visible_enemies()));
        return Ok((count, Status::Ok));
    }
    let Sight::Disguised { worn, house } = seen else {
        if matches!(name, "TargetInRange" | "CanFireAtTarget")
            && let Some(TargetKind::Entity(target)) = entity.attack_target.target()
            && !sees_object(view, target as i64)
        {
            return Ok((0, Status::Ok));
        }
        let answer = reader.read_in(reference, prop, at)?;
        return Ok(visible_link(view, prop, answer));
    };
    // The projected type determines which display properties exist.
    // In particular a false door state and Unsupported differ to a guest.
    Ok(match (name, worn) {
        ("ImageOverride" | "TintColor" | "TintIntensity" | "UnderConstruction", _) => {
            (0, Status::Ok)
        }
        ("Owner", _) => (house_ref(house), Status::Ok),
        ("Type", Some(handle)) => (type_ref(NAME_TECHNO_TYPE, handle.0), Status::Ok),
        ("Category" | "Strength", Some(handle)) => {
            reader.read_in(type_ref(NAME_TECHNO_TYPE, handle.0), prop, at)?
        }
        ("Health", Some(handle)) => {
            let percent = property_id("HealthPercent")
                .map_or(Ok((0, Status::Unsupported)), |p| {
                    reader.read_in(reference, p, at)
                })?;
            match percent {
                (percent, Status::Ok) => {
                    let strength = view
                        .frame
                        .runtime
                        .resources
                        .rules
                        .object_by_handle(handle)
                        .strength;
                    (percent * i64::from(strength) / 100, Status::Ok)
                }
                (_, status) => (0, status),
            }
        }
        ("DoorOpen" | "Animating", Some(handle)) => {
            let object = view.frame.runtime.resources.rules.object_by_handle(handle);
            let applicable = match object.category {
                ObjectCategory::Building => {
                    name == "Animating" || object.weapons_factory || object.gate
                }
                ObjectCategory::Vehicle => name == "DoorOpen" && object.passengers > 0,
                _ => false,
            };
            if applicable {
                (0, Status::Ok)
            } else {
                (0, Status::Unsupported)
            }
        }
        ("X" | "Y" | "Z" | "Cell" | "HealthPercent", _)
        | ("Type" | "Category" | "Strength" | "Health" | "DoorOpen" | "Animating", None) => {
            reader.read_in(reference, prop, at)?
        }
        _ => (0, Status::Unsupported),
    })
}

/// A cell's property for this player (module docs); `reference` is the
/// cell or the waypoint read.
fn cell_read(
    view: &ClientView<'_>,
    (x, y): (u16, u16),
    reference: i64,
    prop: i32,
    name: &str,
    at: View,
) -> Result<(i64, Status), Invalid> {
    let reader = view.gated_reader();
    if PUBLIC_CELL.contains(&name) || name.starts_with("Zone.") {
        return reader.read_in(reference, prop, at);
    }
    let on_map = view
        .sim()
        .resolved_terrain()
        .is_none_or(|terrain| terrain.cell(x, y).is_some());
    if !on_map {
        return Ok((0, Status::NotFound));
    }
    let readable = if SIM_CELL.contains(&name) {
        false
    } else if OWN_CELL.contains(&name) {
        view.me().index.is_some()
    } else {
        view.cell_in_sight(x, y)
    };
    if readable {
        reader.read_in(reference, prop, at)
    } else {
        Ok(HIDDEN)
    }
}

/// `client_find`: the simulation's `find`, through this player's gate.
/// The viewpoint is always this player's house. Objects are filtered by
/// owner and type as this player sees them (a disguise's), so those filters
/// become clauses; the sim-only scopes answer an empty page and `Refused`.
pub fn find(
    view: &ClientView<'_>,
    query: &Query,
    cap: usize,
) -> Result<(FindPage, Status), Invalid> {
    if SIM_SCOPES.contains(&query.scope) {
        return Ok((FindPage::default(), Status::Refused));
    }
    // Still a reference, though the client's viewpoint is its own house.
    decode_ref(query.viewpoint)?;
    let mut query = query.clone();
    query.viewpoint = view.me().index.map_or(0, house_ref);
    if query.scope == SCOPE_OBJECTS
        && let Some(answer) = seen_filters(view, &mut query)?
    {
        return Ok(answer);
    }
    view.gated_reader().find(&query, cap)
}

/// As [`find`] using a seat's opaque, positive object handles. The encoder
/// must use one stable mapping for this viewer and immutable frame, across
/// both module sources. A zero handle omits the row. Never encode a hidden
/// object or a tagged cell. Both cursor keys and property comparisons are
/// in the guest's namespace, while variable holders remain simulation IDs.
fn find_as(
    view: &ClientView<'_>,
    query: &Query,
    cap: usize,
    encode: &dyn Fn(i64) -> i64,
) -> Result<(FindPage, Status), Invalid> {
    let encoded = ClientView {
        frame: Rc::clone(&view.frame),
        encode: Some(encode),
        local: view.local,
        source: view.source,
    };
    find(&encoded, query, cap)
}

/// Bind initial disclosure order once before filtering on reference
/// values. Both modules use the match-local table for this viewer.
pub fn find_for(
    view: &ClientView<'_>,
    query: &Query,
    cap: usize,
    handles: &mut crate::sim::vision::ObserverHandles,
) -> Result<(FindPage, Status), Invalid> {
    if query.scope == SCOPE_OBJECTS && view.frame.encoded.get().is_none() {
        for &id in view.visible_ids() {
            handles.expose(id);
        }
    }
    find_as(view, query, cap, &|raw| match super::client_object(raw) {
        Ok(id) => handles.handle(id).map_or(0, |h| h as i64),
        Err(_) => raw,
    })
}

/// Turns an objects query's `owner` and `type` into leading `Owner =` and
/// `Type =` clauses, which read as this player sees them. Checks them as
/// the simulation's `find` does; `Some` answers a query whose owner is gone.
fn seen_filters(
    view: &ClientView<'_>,
    query: &mut Query,
) -> Result<Option<(FindPage, Status)>, Invalid> {
    let rules = &view.frame.runtime.resources.rules;
    if query.type_ref != 0 {
        let techno = match decode_ref(query.type_ref)? {
            Some(Ref::Type {
                kind: NAME_TECHNO_TYPE,
                id,
            }) => i32::try_from(id).is_ok_and(|id| techno_type(rules, id).is_some()),
            _ => false,
        };
        if !techno {
            return Err(Invalid(format!(
                "{:#x} is not a TechnoType for an Objects query",
                query.type_ref
            )));
        }
    }
    match decode_ref(query.owner)? {
        None => {}
        Some(Ref::House(index)) if index < view.sim().houses.order().len() => {}
        Some(Ref::House(_)) => return Ok(Some((FindPage::default(), Status::Gone))),
        Some(_) => {
            return Err(Invalid(format!(
                "{:#x} is not a house reference",
                query.owner
            )));
        }
    }
    let clause = |name: &str, value: i64| {
        property_id(name).map(|prop| Clause {
            subject: ClauseSubject::Property(prop),
            op: Op::Eq,
            value,
        })
    };
    let mut clauses: Vec<Clause> = [("Owner", query.owner), ("Type", query.type_ref)]
        .into_iter()
        .filter(|&(_, value)| value != 0)
        .filter_map(|(name, value)| clause(name, value))
        .collect();
    clauses.append(&mut query.clauses);
    query.clauses = clauses;
    query.owner = 0;
    query.type_ref = 0;
    Ok(None)
}

impl ReadGate for ClientView<'_> {
    fn objects(&self) -> ClientObjects<'_> {
        let Some(encode) = self.encode else {
            return ClientObjects::Stable(self.visible_ids());
        };
        let rows = self.frame.encoded.get_or_init(|| {
            let mut rows = self
                .visible_ids()
                .iter()
                .filter_map(|&id| {
                    let key = encode(id as i64);
                    (key > 0).then_some((key as u64, id))
                })
                .collect::<Vec<_>>();
            rows.sort_unstable_by_key(|&(key, _)| key);
            rows
        });
        ClientObjects::Encoded(rows)
    }

    fn cell_in_sight(&self, x: u16, y: u16) -> bool {
        ClientView::cell_in_sight(self, x, y)
    }

    fn lists(&self, reference: i64) -> bool {
        match decode_ref(reference) {
            Ok(Some(Ref::Object(_))) => sees_object(self, reference),
            Ok(Some(Ref::Cell { x, y })) => self.cell_listed(x, y),
            Ok(Some(Ref::SuperWeapon { house, .. })) => self.me().index == Some(house),
            _ => false,
        }
    }

    fn clause_read(&self, reference: i64, prop: i32, view: View) -> Result<(i64, Status), Invalid> {
        read_gated(self, reference, prop, view)
    }

    fn clause_var(&self, scope: i64, var: i32) -> Result<(i64, Status), Invalid> {
        var_get(self, scope, var)
    }
}

/// `client_var_get`: a variable under its declared visibility (RFC 6e;
/// module docs). A wrong scope or unknown variable is invalid, as in the
/// simulation.
pub fn var_get(view: &ClientView<'_>, scope: i64, var: i32) -> Result<(i64, Status), Invalid> {
    // Variable lookup errors from the simulation may name the internal
    // scope. This projection also applies to a failing client_find clause.
    var_get_inner(view, scope, var).map_err(|error| {
        if super::client_object(scope).is_ok() {
            Invalid(format!("variable {var} cannot be read with object scope"))
        } else {
            error
        }
    })
}

fn var_get_inner(view: &ClientView<'_>, scope: i64, var: i32) -> Result<(i64, Status), Invalid> {
    if var < FIRST_DECLARED_VAR {
        // Validate the index and scope even though stock variables are private.
        super::stock_variable(scope, var)?;
        return Ok(HIDDEN);
    }
    let sim = view.sim();
    let vars = sim.ext_modules.vars();
    let Some(holder) =
        super::module_var_holder(sim.entities(), &sim.houses, &sim.ext_modules, scope, var)?
    else {
        return Ok((0, Status::Gone));
    };
    let visibility = vars
        .visibility(var)
        .ok_or_else(|| Invalid(format!("unknown variable {var}")))?;
    let me = view.me();
    let shared = |house: InternedId| {
        me.id.is_some_and(|me| {
            me == house || visibility == Visibility::Allies && view.mutually_allied(me, house)
        })
    };
    let public = visibility == Visibility::Public;
    let readable = match holder {
        Holder::Global => public,
        Holder::House(index) => {
            public
                || sim
                    .houses
                    .order()
                    .get(index as usize)
                    .is_some_and(|&h| shared(h))
        }
        Holder::Object(id) => {
            let Some(entity) = sim.entities().get(id) else {
                return Ok((0, Status::Gone));
            };
            let exposed = public || visibility == Visibility::InSight;
            if me.id == Some(entity.owner()) {
                true
            } else {
                match sight(view, entity) {
                    Sight::Unseen => return Ok((0, Status::Gone)),
                    // A disguise cannot publish a real object's state, nor
                    // can a worn house grant access to that house's data.
                    Sight::Disguised { .. } if exposed => {
                        let (_, _, default) = vars
                            .declared(var)
                            .ok_or_else(|| Invalid(format!("unknown variable {var}")))?;
                        return Ok((default, Status::Ok));
                    }
                    Sight::Disguised { .. } => false,
                    Sight::AsItself => exposed || shared(entity.owner()),
                }
            }
        }
    };
    Ok(if readable {
        (vars.get(var, holder), Status::Ok)
    } else {
        HIDDEN
    })
}

/// `client_lookup` for every name kind but `Notify` and `Hotkey` (the glue
/// routes those; here they answer `Unsupported`). Variable names are the
/// match's declared ones, found for this module's source.
pub fn lookup(view: &ClientView<'_>, kind: i32, name: &str) -> Result<(i32, Status), Invalid> {
    if !(0..NAME_KINDS).contains(&kind) {
        return Err(Invalid(format!("unknown name kind {kind}")));
    }
    let found = |id: Option<i32>| id.map_or((-1, Status::NotFound), |id| (id, Status::Ok));
    Ok(match kind {
        NAME_NOTIFY | NAME_HOTKEY => (-1, Status::Unsupported),
        NAME_PROPERTY => found(property_id(name)),
        NAME_ACTION_KIND => found(action_kind_id(name)),
        _ => lookup_name(
            &view.frame.runtime.simulation.trigger_runtime,
            &view.frame.runtime.simulation.ext_modules,
            &view.frame.runtime.resources.rules,
            module_source(view.source),
            kind,
            name,
        ),
    })
}

/// `client_name_of`, the counterpart of [`lookup`].
pub fn name_of(view: &ClientView<'_>, kind: i32, id: i32) -> Result<(String, Status), Invalid> {
    if !(0..NAME_KINDS).contains(&kind) {
        return Err(Invalid(format!("unknown name kind {kind}")));
    }
    let named = |name: Option<&str>| {
        name.map_or((String::new(), Status::NotFound), |name| {
            (name.to_owned(), Status::Ok)
        })
    };
    match kind {
        NAME_NOTIFY | NAME_HOTKEY => Ok((String::new(), Status::Unsupported)),
        _ if id == -1 => Ok((String::new(), Status::NotFound)),
        NAME_PROPERTY => property_name(id)
            .map(|name| (name.to_owned(), Status::Ok))
            .ok_or_else(|| Invalid(format!("unknown property {id}"))),
        NAME_ACTION_KIND => action_kind_name(id)
            .map(named)
            .ok_or_else(|| Invalid(format!("unknown action kind {id}"))),
        _ => name_of_id(
            &view.frame.runtime.simulation.trigger_runtime,
            &view.frame.runtime.simulation.ext_modules,
            &view.frame.runtime.resources.rules,
            kind,
            id,
        ),
    }
}

/// `client_has_kind`: the simulation's tables (events, actions, properties,
/// name kinds, scopes) plus what the client adds: its own properties, the
/// `Notify` and `Hotkey` name kinds, node kinds, client events and client
/// actions (`HomeCamera` is `later`).
pub fn has_kind(view: &ClientView<'_>, table: i32, id: i32) -> bool {
    let rules = &view.frame.runtime.resources.rules;
    match table {
        TABLE_PROPERTY => {
            crate::sim::ext_modules::has_kind(rules, table, id)
                || property_name(id).is_some_and(|name| CLIENT_PROPERTIES.contains(&name))
        }
        TABLE_NAME_KIND => {
            matches!(id, NAME_NOTIFY | NAME_HOTKEY)
                || crate::sim::ext_modules::has_kind(rules, table, id)
        }
        TABLE_NODE_KIND => (node_kind::TEXT..=node_kind::BAR).contains(&id),
        TABLE_CLIENT_EVENT => (client_event::CLICK..=client_event::ART_ENDED).contains(&id),
        TABLE_CLIENT_ACTION => {
            (client_action::PLAY_SOUND..=client_action::BEGIN_PLACEMENT).contains(&id)
                && id != client_action::HOME_CAMERA
        }
        _ => crate::sim::ext_modules::has_kind(rules, table, id),
    }
}

const fn module_source(source: Source) -> ModuleSource {
    match source {
        Source::Mod => ModuleSource::Mod,
        Source::Map => ModuleSource::Map,
    }
}

#[cfg(all(test, tests_sim_c_g))]
#[path = "client_reads_tests.rs"]
mod tests;
