//! `BuildingClass::SellBuilding @ 0x00457DE0`: a garrison's occupant ejection.
//!
//! One exit cell is chosen before the occupant loop, then the occupants are
//! Unlimbo'd in LIFO order at that cell and each Scatters from the building.
//! Callers: the sale's stage 1 (`production::production_sell`), a destroyed
//! garrison (`Simulation`'s fatal lifecycle), the red-health ejection
//! (`reconcile_civilian_garrison_owner_for_building`) and a building's Unload
//! mission (`techno_ai::building_missions`).
//! AllToHunt501400 uses the same owner with SellBuilding(1,0).
//! Steam gamemd controls: trigger_action_values --all-to-hunt;
//! Unlimbo/Team/UnInit remain declared dependencies in that corpus.

use crate::rules::capability::Capability as Policy;
use crate::map::entities::EntityCategory;
use crate::map::resolved_terrain::NativeCellQuery;
use crate::map::resolved_terrain::ResolvedTerrainGrid;
use crate::rules::ruleset::RuleSet;
use crate::sim::ares_firestorm::FirestormHouses;
use crate::sim::ares_garrison::ares_eval_raid_status;
use crate::sim::cell_rect::PlayfieldBounds;
use crate::sim::entity_store::EntityStore;
use crate::sim::ext_modules::ModuleEvent;
use crate::sim::house_diplomacy::HouseAlliances;
use crate::sim::house_threat::refresh_spatial_threat;
use crate::sim::houses::Houses;
#[cfg(all(test, tests_sim_p_s))]
use crate::sim::intern::StringInterner;
use crate::sim::movement::infantry_entry::{InfantryEntryArgs, InfantryEntryClass};
use crate::sim::occupancy::OccupancyGrid;
use crate::sim::occupancy::RawCellOccupationGrid;
use crate::sim::overlay_grid::OverlayGrid;
use crate::sim::scenario_session::ScenarioSession;
use crate::sim::team_script_vm::TeamScriptVm;
use crate::sim::team_script_vm::leave_team;
use crate::sim::temporal::occupant_port_coord;
use crate::sim::terrain_object::TerrainObjectStore;
use crate::sim::vision::FogState;
use crate::sim::world::CallFollowUps;
use crate::sim::world::gated::DebugTools;
use crate::sim::world::infantry_can_enter;
use crate::sim::world::unlimbo_class_entry;
use crate::sim::world::{
    CallFollowUp, FrameEffects, PlacementEvidence, RevealOutcome, RevealRequest, Simulation,
    Teardown, UninitContext,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GarrisonEjectMode {
    /// SellBuilding(0,1): an interior fallback is allowed.
    PlayerSell,
    /// Unload or low health. A blocked building may retain its garrison.
    Release,
    /// The host is dying. An occupant without an exit must retire.
    Destroyed,
    /// SellBuilding(1,0): Scatter, leave the team and queue Hunt.
    Hunt,
}

fn push_nonnegative_cell(cells: &mut Vec<(u16, u16)>, x: i32, y: i32) {
    if x >= 0 && y >= 0 && x <= i32::from(u16::MAX) && y <= i32::from(u16::MAX) {
        cells.push((x as u16, y as u16));
    }
}

fn garrison_sellbuilding_exit_cells(rx: u16, ry: u16, width: u16, height: u16) -> Vec<(u16, u16)> {
    let mut cells = Vec::new();
    if width == 0 || height == 0 {
        return cells;
    }

    let ox = i32::from(rx);
    let oy = i32::from(ry);
    let east = ox + i32::from(width);
    let west = ox - 1;
    let south = oy + i32::from(height);
    let north = oy - 1;

    for y in (north..=south).rev() {
        push_nonnegative_cell(&mut cells, east, y);
    }
    // Steam gamemd, SellBuilding457DE0: second edge starts at east-1.
    // The first edge already tested the southeast corner.
    for x in (west..east).rev() {
        push_nonnegative_cell(&mut cells, x, south);
    }
    for x in ox..=east {
        push_nonnegative_cell(&mut cells, x, north);
    }
    for y in oy..=south {
        push_nonnegative_cell(&mut cells, west, y);
    }

    cells
}

/// `SellBuilding @ 0x00457DE0` picks one exit cell before its occupant loop:
/// the first ring cell where Occupants[0]'s own `Can_Enter_Cell(cell, -1,
/// -1, NULL, 1)` (vt+0x1AC, pushed at `0x00457E79..0x00457EB9` and its four
/// ring twins) answers zero. Infantry `0x0051BF90` never reads the fifth
/// argument. It asks the building-side list and never reads the occupant's
/// own Transporter link, which a killing hit's Destroy broadcast has already
/// cleared (`0x007078C0..0x007078D5`: the transport has Health 0).
fn choose_garrison_exit_cell(
    playfield_bounds: Option<PlayfieldBounds>,
    object_placement_scope_depth: u32,
    occupancy: &OccupancyGrid,
    raw_occupation: &RawCellOccupationGrid,
    entities: &EntityStore,
    interner: &crate::sim::intern::StringInterner,
    terrain_objects: &TerrainObjectStore,
    session: &ScenarioSession,
    debug_tools: &DebugTools,
    fog: &FogState,
    alliances: &HouseAlliances,
    teams: &TeamScriptVm,
    houses: &Houses,
    terrain: Option<&ResolvedTerrainGrid>,
    overlays: Option<&OverlayGrid>,
    ares_firestorm: &FirestormHouses,
    rules: &RuleSet,
    rx: u16,
    ry: u16,
    width: u16,
    height: u16,
    first_occupant_id: u64,
) -> Option<(u16, u16)> {
    let cells = NativeCellQuery::canonical(terrain?);
    garrison_sellbuilding_exit_cells(rx, ry, width, height)
        .into_iter()
        .find(|&(cx, cy)| {
            matches!(
                infantry_can_enter(
                    playfield_bounds,
                    object_placement_scope_depth,
                    occupancy,
                    raw_occupation,
                    entities,
                    interner,
                    terrain_objects,
                    session,
                    debug_tools,
                    fog,
                    alliances,
                    teams,
                    houses,
                    terrain,
                    overlays,
                    ares_firestorm,
                    first_occupant_id,
                    cells.lookup((cx as i16, cy as i16)),
                    InfantryEntryArgs::REPAIR,
                    rules,
                ),
                Ok(InfantryEntryClass::Clear)
            )
        })
}

fn garrison_inside_foundation_fallback(rx: u16, ry: u16, width: u16, height: u16) -> (u16, u16) {
    (
        rx.saturating_add(width.saturating_sub(1)),
        ry.saturating_add(height.saturating_sub(1)),
    )
}

/// An occupant with no exit cell: `SellBuilding`'s closing
/// `KillOccupants(NULL)` (`0x00458184`) UnInits each remaining occupant
/// (vtable `+0xF8`, `0x004585F3`), last first, with no RecordKill and no
/// Health store. The UnInit is left for the world caller
/// ([`Teardown::UnInit`](crate::sim::world::Teardown::UnInit)), which
/// applies it before the next occupant.
pub(crate) fn uninit_garrison_passenger_without_exit(
    entities: &mut EntityStore,
    call_follow_ups: &mut CallFollowUps,
    passenger_id: u64,
) {
    let Some(pax) = entities.get_mut(passenger_id) else {
        return;
    };
    pax.passenger_role_mut().clear_carrier_relation();
    // A synchronous exit action may just have retired this occupant.
    if !pax.lifecycle.object_alive() {
        return;
    }
    call_follow_ups.push(CallFollowUp::Teardown(Teardown::UnInit {
        id: passenger_id,
        effects: true,
    }));
}

/// `SellBuilding @ 0x00457DE0` hands each ejected occupant to its own
/// `Scatter(building->GetCoords(), 1, 1)` (vt+0x174 at `0x0045810A`, the
/// coordinate from the building's vt+0x48 at `0x00458104`). The building
/// GetCoords (`0x00447AC0`) is its foundation centre.
fn sellbuilding_direct_scatter_handoff(
    sim: &mut Simulation,
    rules: &RuleSet,
    registry: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
    passenger_id: u64,
    building_id: u64,
    frame_effects: &mut FrameEffects<'_>,
) {
    let Some(pax) = sim.substrate.entities.get(passenger_id) else {
        return;
    };
    if pax.category() != EntityCategory::Infantry
        || !pax.is_alive()
        || pax.death.is_dying()
        || pax.passenger_role().is_inside_transport()
        || pax.locomotor.is_none()
    {
        return;
    }
    // Read live for each occupant, as native does; the building is still
    // stored while SellBuilding runs, sold or dying.
    let [x, y] = crate::sim::movement::ground_pose::object_center_xy(
        sim.substrate
            .entities
            .get(building_id)
            .expect("SellBuilding's building is stored"),
    );
    if let Err(cause) = sim.infantry_scatter_from(
        passenger_id,
        (x, y),
        crate::sim::movement::ScatterFlags::new(true, true),
        rules,
        registry,
        frame_effects,
    ) {
        log::debug!("ejected occupant {passenger_id} did not scatter: {cause}");
    }
}

fn place_garrison_passenger_at_cell(
    sim: &mut Simulation,
    rules: &RuleSet,
    passenger_id: u64,
    exit: crate::sim::components::DriveCoord,
    building_id: u64,
    mode: GarrisonEjectMode,
    context: UninitContext<'_>,
) -> bool {
    let Some(requested) = sim
        .substrate
        .entities
        .get(passenger_id)
        .map(|pax| pax.position.at_location_with_level(exit))
    else {
        return false;
    };
    if let Some(pax) = sim.substrate.entities.get_mut(passenger_id) {
        pax.passenger_role_mut().clear_carrier_relation();
    }
    // SellBuilding4580xx's virtual FootUnlimbo reaches the full Techno6F6CA0
    // publication and Foot4D72F4 coefficient copy. Keep the enclosing borrowed
    // MapClass/overlay context and supply the RuleSet this receiver already has.
    // 4580AF..4580BD passes direction0; successful alive Techno6F6DAA snaps it.
    let mut context = context.with_unlimbo_facing(Some(0));
    // InfantryClass::Unlimbo places the man in the exit Cell (`0x0051DFF0`
    // -> `0x00481180`, the priority arm inside the `0x00A8E7AC` bracket),
    // which also skips Object's class query. No spot leaves him in limbo.
    let Some((position, placement)) = unlimbo_class_entry(
        sim.playfield_bounds(),
        sim.object_placement_scope_depth(),
        &sim.substrate.occupancy,
        &sim.substrate.raw_cell_occupation,
        &mut sim.substrate.entities,
        &sim.interner,
        &sim.terrain_objects,
        &sim.session,
        &sim.debug_tools,
        &mut sim.scenario_rng,
        &sim.fog,
        &sim.house_alliances,
        &sim.team_script_vm,
        &sim.houses,
        sim.map.path_grid.as_deref(),
        sim.map.resolved_terrain.as_ref(),
        sim.map.overlay_grid.as_ref(),
        &sim.ares_firestorm,
        passenger_id,
        requested,
        PlacementEvidence::EvaluateMark,
        rules,
    ) else {
        return false;
    };
    let reveal = sim.try_reveal_entity_with_context(
        passenger_id,
        RevealRequest {
            position,
            placement,
            logic_eligible: true,
        },
        context.reborrow(),
    );
    if !matches!(reveal, RevealOutcome::Revealed { .. }) {
        return false;
    }
    // `0x004580CB..0x004580E2`: a human house's occupant drops its garrison
    // seeks (`+0x691`, `+0x690`).
    if let Some(pax) = sim.substrate.entities.get_mut(passenger_id)
        && sim
            .houses
            .get(&pax.owner())
            .is_some_and(|house| house.is_human())
    {
        pax.seldom.building_entry.clear_occupy_seeks();
    }
    // 4580EF is Infantry51B1F0(NULL), not a carrier-pointer clear.
    // Use its existing target/path owner. Native51B25D..51B26D also clears a
    // reciprocal +2A8 pair; Rust has no corresponding state. That native-only
    // observation does not establish the pair's identity or retail use here.
    sim.assign_target_represented(passenger_id, None, rules, context.effects())
        .expect("a revealed garrison occupant has a represented target setter");
    sellbuilding_direct_scatter_handoff(
        sim,
        rules,
        context.registry(),
        passenger_id,
        building_id,
        context.effects(),
    );

    if mode == GarrisonEjectMode::Hunt {
        // 45811B..45813E: Scatter completes first, then Remove(-1,0)
        // and QueueMission(Hunt,0). Do not replace Scatter with Hunt.
        leave_team(
            sim.object_placement_scope_depth(),
            &mut sim.substrate.entities,
            &mut sim.substrate.call_follow_ups,
            &sim.session,
            &mut sim.team_script_vm,
            &sim.houses,
            &mut sim.trigger_runtime,
            passenger_id,
            false,
        );
        sim.apply_call_follow_ups(rules, context.effects());
        sim.mission_queue_exact(
            passenger_id,
            crate::sim::mission::MissionId::from_known(crate::sim::mission::MissionType::Hunt),
            0,
            sim.session.binary_frame(),
            &crate::sim::mission::authority::LiveReadyInputProvider { rules },
        )
        .expect("a revealed garrison occupant can queue Hunt");
    }

    true
}

/// SellBuilding4580A9 and KillOccupants4585E8 re-read each live vector
/// slot after earlier callbacks. The enclosing callback retains the building;
/// native out-of-count stale reads are outside represented safe references.
fn live_occupant_at(entities: &EntityStore, building_id: u64, index: usize) -> Option<u64> {
    let id = *entities
        .get(building_id)?
        .passenger_role()
        .occupants()
        .ids()
        .get(index)?;
    // A death notification may already have cleared the back-link. Do not
    // take a rider now attached elsewhere, on the map, or already retired.
    let rider = entities.get(id)?;
    (id != building_id
        && rider.lifecycle.object_alive()
        && rider.lifecycle.in_limbo()
        && rider
            .passenger_role()
            .inside_transport_id()
            .is_none_or(|host| host == building_id))
    .then_some(id)
}

/// `BuildingClass::KillOccupants @ 0x004585C0`: reset +69C, UnInit the live
/// vector last first, then clear it and refresh threat. This is separate
/// from Cargo KillPassengers707CB0 (which books kills and walks the Cargo
/// head).
///
/// With an `assaulter` (AddGarrisonOccupant's `Assaulter=` arm, `0x00522A18`),
/// each occupant first gets the `AssaultAnim=` of the assaulter's weapon 0
/// (vt+0x3F8(0), WeaponType `+0x114`) at its firing port
/// ([`Simulation::occupant_port_coord`]; `AnimClass(type, coord, 0, 1, 0x600,
/// 0, 0)`, then ZAdjust -200; `0x00458613..0x004586C0`), then the assaulter's
/// Record_The_Kill (vt+0xE0) with the occupant as the killer
/// (`0x004586CA..0x004586D9`). gamemd swaps the two there: the assaulter is
/// booked as lost to each occupant he kills, and the occupant earns the
/// experience. Ares fixes the swap (`1005C510`, hook `0x004586D6`).
pub(crate) fn kill_building_occupants(
    sim: &mut Simulation,
    building_id: u64,
    assaulter: Option<u64>,
    mut context: UninitContext<'_>,
) {
    let ares = context.rules().allows(Policy::EntityRelationsGarrisonRaid);
    let Some(building) = sim.substrate.entities.get_mut(building_id) else {
        return;
    };
    let occupants = &mut building.passenger_role_mut().occupants;
    if std::mem::replace(&mut occupants.releasing, true) {
        return;
    }
    occupants.reset_fire_index();
    let initial_count = occupants.ids().len();
    for index in (0..initial_count).rev() {
        let Some(id) = live_occupant_at(&sim.substrate.entities, building_id, index) else {
            continue;
        };
        if let Some(assaulter) = assaulter {
            let anim = crate::sim::world::weapon_at_index(
                &sim.substrate.entities,
                &sim.interner,
                context.rules(),
                assaulter,
                0,
            )
            .and_then(|weapon| weapon.assault_anim.clone());
            if let Some(anim) = anim
                && let Some(coord) = occupant_port_coord(
                    &sim.substrate.entities,
                    &sim.interner,
                    building_id,
                    index,
                    context.rules(),
                )
            {
                sim.spawn_once_anim(
                    &anim,
                    coord,
                    Some(crate::sim::temporal::PORT_ANIM_Z_ADJUST),
                    context.rules(),
                );
            }
            if ares {
                // Ares 3.0 100136C0 (hook 0x4586CA): evalRaidStatus; the
                // vector still holds every occupant here, so it returns
                // nothing yet.
                ares_eval_raid_status(
                    &sim.substrate.entities,
                    &mut sim.substrate.call_follow_ups,
                    &sim.houses,
                    building_id,
                );
                sim.apply_call_follow_ups(context.rules(), context.effects());
                // Ares 3.0 1005C510 (hook 0x4586D6) books the occupant as
                // killed by the assaulter, as it is UnInit next.
                sim.record_the_kill(
                    id,
                    crate::sim::combat::KillSource::Techno(Some(assaulter)),
                    crate::sim::combat::KillCallback::Terminal,
                    context.reborrow(),
                );
            } else {
                // The assaulter lives on: a callback that leaves its victim
                // alive.
                sim.record_the_kill(
                    assaulter,
                    crate::sim::combat::KillSource::Techno(Some(id)),
                    crate::sim::combat::KillCallback::OwnerChange,
                    context.reborrow(),
                );
            }
        }
        // Wasm module exit events (garrison form) while the occupant is
        // still there to read.
        for event in ModuleEvent::garrison_left(building_id, id, index as i32) {
            sim.raise_module_event(context.rules(), context.effects(), event);
        }
        uninit_garrison_passenger_without_exit(
            &mut sim.substrate.entities,
            &mut sim.substrate.call_follow_ups,
            id,
        );
        sim.apply_call_follow_ups(context.rules(), context.effects());
    }
    settle_garrison_exit(sim, GarrisonExit::Released(building_id), context);
}

/// Work still owned by a retiring object. Normal damage, sale and assault
/// already emptied the vector or detached the rider before calling UnInit.
/// A temporary Limbo is not a retirement.
pub(crate) enum GarrisonExit {
    Evacuate(u64),
    Leave(u64),
    Released(u64),
}

impl GarrisonExit {
    pub(crate) fn pending(entity: &crate::sim::game_entity::GameEntity) -> Option<Self> {
        match entity.category() {
            EntityCategory::Structure if !entity.passenger_role().occupants().is_empty() => {
                Some(Self::Evacuate(entity.stable_id()))
            }
            EntityCategory::Infantry if entity.passenger_role().is_inside_transport() => {
                Some(Self::Leave(entity.stable_id()))
            }
            _ => None,
        }
    }
}

/// Only a reciprocal link is a departure. A cargo passenger has no slot here.
/// An enclosing Sell/Kill loop clears the rider's link *before* nested UnInit
/// and owns its own exit events, live reverse traversal and final refresh.
fn detach_retiring_member(entities: &mut EntityStore, rider: u64) -> Option<(u64, i32)> {
    let building_id = entities
        .get(rider)?
        .passenger_role()
        .inside_transport_id()?;
    let host = entities.get_mut(building_id)?;
    if host.category() != EntityCategory::Structure
        || host.passenger_role().occupants().releasing
        || !host.passenger_role().occupants().ids().contains(&rider)
    {
        return None;
    }
    let slots = host.passenger_role_mut().occupants_mut();
    // Keep the admission order of all other riders. Duplicate references
    // name one departing unit and therefore emit one pair of exit events.
    slots.ids.retain(|&id| id != rider);
    slots.repair_fire_index();
    let inside = slots.count();
    if let Some(actor) = entities.get_mut(rider) {
        actor.passenger_role_mut().clear_carrier_relation();
    }
    Some((building_id, inside))
}

/// Resolve uninit and the two bulk-release paths in one place. The entity
/// store owns membership, while scripts and changes of owner can re-enter
/// the simulation. Never keep a store borrow across those callbacks.
pub(crate) fn settle_garrison_exit(
    sim: &mut Simulation,
    exit: GarrisonExit,
    mut context: UninitContext<'_>,
) {
    let (building_id, last_member) = match exit {
        GarrisonExit::Evacuate(id) => {
            // The evacuation owns the final membership refresh.
            sell_building_occupants(
                sim,
                context.rules(),
                id,
                GarrisonEjectMode::Destroyed,
                context.effects(),
            );
            return;
        }
        GarrisonExit::Leave(rider) => {
            let Some((host, inside)) = detach_retiring_member(&mut sim.substrate.entities, rider)
            else {
                return;
            };
            for event in ModuleEvent::garrison_left(host, rider, inside) {
                sim.raise_module_event(context.rules(), context.effects(), event);
            }
            (host, inside == 0)
        }
        GarrisonExit::Released(id) => {
            let Some(host) = sim.substrate.entities.get_mut(id) else {
                return;
            };
            host.passenger_role_mut().occupants.clear();
            (id, false)
        }
    };
    if context.rules().allows(Policy::EntityRelationsGarrisonRaid) {
        ares_eval_raid_status(
            &sim.substrate.entities,
            &mut sim.substrate.call_follow_ups,
            &sim.houses,
            building_id,
        );
        sim.apply_call_follow_ups(context.rules(), context.effects());
    }
    // Vanish already withdrew the building's contribution in Limbo.
    // Some(0) is also a valid *published* value, so check map presence
    // explicitly before replacing the old threat with the empty type's.
    if sim
        .substrate
        .entities
        .get(building_id)
        .is_none_or(|host| host.in_limbo())
    {
        return;
    }
    refresh_spatial_threat(
        &mut sim.substrate,
        &sim.interner,
        &sim.house_alliances,
        &mut sim.houses,
        sim.map.resolved_terrain.as_ref(),
        building_id,
        context.rules(),
        context.terrain(),
    );
    if last_member
        && sim.substrate.entities.get(building_id).is_some_and(|host| {
            host.is_live_on_map() && host.passenger_role().occupants().is_empty()
        })
    {
        super::reconcile_civilian_garrison_owner_for_building(
            sim,
            context.rules(),
            context.registry(),
            building_id,
            context.effects(),
        );
    }
}

/// The one SellBuilding457DE0 owner: sale (0,1), red-health/Unload/Action111
/// (0,0), AllToHunt (1,0), and a destroyed `CanBeOccupied` building's
/// Building44263B (0,0), after Techno's death weapon and before
/// DestructionEffects. A sale alone permits an interior exit. When the
/// building is destroyed, trapped occupants are always retired.
/// Empty-garrison ownership reconciliation stays with its callers.
pub(crate) fn sell_building_occupants(
    sim: &mut Simulation,
    rules: &RuleSet,
    building_id: u64,
    mode: GarrisonEjectMode,
    frame_effects: &mut FrameEffects<'_>,
) -> usize {
    let (rx, ry, width, height) = {
        let Some(entity) = sim.substrate.entities.get(building_id) else {
            return 0;
        };
        let Some(obj) = crate::sim::world::entity_object_type(&sim.interner, entity, rules) else {
            // A terminal host with no usable foundation cannot retry.
            if mode == GarrisonEjectMode::Destroyed
                && !entity.passenger_role().occupants().is_empty()
            {
                kill_building_occupants(
                    sim,
                    building_id,
                    None,
                    UninitContext::new(rules).with_effects(frame_effects),
                );
            }
            return 0;
        };
        let (fw, fh) = obj.foundation.dimensions();
        (entity.position.rx(), entity.position.ry(), fw, fh)
    };

    // SellBuilding457DEB clears CurrentFireIdx before testing Occupants.Count,
    // including CheckAutoSellOrCivilian's red-health call on an empty building.
    let Some(building) = sim.substrate.entities.get_mut(building_id) else {
        return 0;
    };
    if building.passenger_role().occupants().releasing {
        return 0;
    }
    building.passenger_role_mut().occupants.reset_fire_index();
    let initial_count = building.passenger_role().occupants().ids().len();
    if initial_count == 0 {
        return 0;
    }
    let mut uninit_context = UninitContext::new(rules).with_effects(frame_effects);
    // Reveal clears InLimbo *before* the first footprint callback. Only
    // completed placement grants an exit to a terminal host. This also
    // distinguishes a cancelled constructor from Vanish after placement.
    if mode == GarrisonEjectMode::Destroyed && !building.seldom.placement_history.has_been_placed()
    {
        kill_building_occupants(sim, building_id, None, uninit_context);
        return 0;
    }
    let Some(first_occupant_id) = (0..initial_count)
        .find_map(|index| live_occupant_at(&sim.substrate.entities, building_id, index))
    else {
        settle_garrison_exit(sim, GarrisonExit::Released(building_id), uninit_context);
        return 0;
    };

    let exit_cell = choose_garrison_exit_cell(
        sim.playfield_bounds(),
        sim.object_placement_scope_depth(),
        &sim.substrate.occupancy,
        &sim.substrate.raw_cell_occupation,
        &sim.substrate.entities,
        &sim.interner,
        &sim.terrain_objects,
        &sim.session,
        &sim.debug_tools,
        &sim.fog,
        &sim.house_alliances,
        &sim.team_script_vm,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        sim.map.overlay_grid.as_ref(),
        &sim.ares_firestorm,
        rules,
        rx,
        ry,
        width,
        height,
        first_occupant_id,
    )
    .or_else(|| {
        // An empty foundation has neither edges nor an interior.
        (mode == GarrisonEjectMode::PlayerSell && width > 0 && height > 0)
            .then(|| garrison_inside_foundation_fallback(rx, ry, width, height))
    });
    let mut ejected: usize = 0;
    // The occupants that left, LIFO, with how many stayed inside after each
    // (Wasm module exit events, raised after the bracket).
    let mut left: Vec<(u64, i32)> = Vec::new();

    let Some((exit_rx, exit_ry)) = exit_cell else {
        // Only a surviving host can retry an unsuccessful release. Do not
        // infer this from how many riders eventually managed to unlimbo.
        if mode == GarrisonEjectMode::Release
            && rules.allows(Policy::EntityRelationsGarrisonRelease)
        {
            return 0;
        }
        // 458180..458190: no exit and not interior -> KillOccupants(NULL),
        // then return without the placement bracket or the 4581D6 refresh.
        kill_building_occupants(sim, building_id, None, uninit_context);
        return 0;
    };

    // `0x0045806A..0x00458078`: the exit Cell's GetCoords, every occupant's
    // Unlimbo coordinate, read before the bracket.
    let exit = {
        let cells = uninit_context
            .terrain()
            .or(sim.map.resolved_terrain.as_ref())
            .map(crate::map::resolved_terrain::NativeCellQuery::canonical);
        crate::sim::movement::target_cell_coord(exit_rx, exit_ry, cells.as_ref())
    };
    // A failed release may have retained everyone above. Mark only
    // the actual handoff, through the final pair of exit callbacks.
    let Some(building) = sim.substrate.entities.get_mut(building_id) else {
        return 0;
    };
    building.passenger_role_mut().occupants.releasing = true;
    // 458092..4581B2 brackets the entire LIFO loop, including Scatter and
    // its live cell callbacks; no-exit removal above does not enter it.
    let bracket = sim.object_placement_scope.open();
    {
        for index in (0..initial_count).rev() {
            let Some(pax_id) = live_occupant_at(&sim.substrate.entities, building_id, index) else {
                continue;
            };
            if place_garrison_passenger_at_cell(
                sim,
                rules,
                pax_id,
                exit,
                building_id,
                mode,
                uninit_context.reborrow(),
            ) {
                ejected += 1;
                left.push((pax_id, index as i32));
            } else {
                for event in ModuleEvent::garrison_left(building_id, pax_id, index as i32) {
                    sim.raise_module_event(rules, uninit_context.effects(), event);
                }
                //458193..458197: failed Unlimbo is followed by UnInit.
                uninit_garrison_passenger_without_exit(
                    &mut sim.substrate.entities,
                    &mut sim.substrate.call_follow_ups,
                    pax_id,
                );
                sim.apply_call_follow_ups(rules, uninit_context.effects());
            }
        }
    }
    sim.object_placement_scope.close(bracket);
    // Wasm module `TransportExited` and `PassengerRemoved` (garrison form)
    // for each placed occupant, outside the placement bracket.
    for (pax_id, inside) in left {
        for event in ModuleEvent::garrison_left(building_id, pax_id, inside) {
            sim.raise_module_event(rules, uninit_context.effects(), event);
        }
    }

    settle_garrison_exit(sim, GarrisonExit::Released(building_id), uninit_context);
    ejected
}

#[cfg(all(test, tests_sim_p_s))]
pub(crate) mod tests {
    use super::*;
    use crate::rules::ini_parser::IniFile;
    use crate::sim::game_entity::GameEntity;

    /// A clear map with its playfield: `SellBuilding`'s exit probe and the
    /// occupants' Scatter read the live cells.
    pub(crate) fn garrison_map(rules: &RuleSet) -> Simulation {
        let mut sim = Simulation::new();
        crate::sim::arena_fixture::flat_ground(&mut sim, rules);
        sim
    }

    fn garrison_edge_rules() -> RuleSet {
        garrison_edge_rules_with_strength(400)
    }

    fn garrison_edge_rules_with_strength(strength: i32) -> RuleSet {
        garrison_rules("CAGAS01", strength)
    }

    pub(crate) fn garrison_rules(type_id: &str, strength: i32) -> RuleSet {
        garrison_fixture(type_id, strength, "2x2", "")
    }

    fn garrison_fixture(type_id: &str, strength: i32, foundation: &str, extra: &str) -> RuleSet {
        let ini = IniFile::from_str(&format!(
            "[InfantryTypes]\n\
             0=E1\n\
             [VehicleTypes]\n\
             0=BLOCKER\n\
             [AircraftTypes]\n\
             [BuildingTypes]\n\
             0={type_id}\n\
             [E1]\n\
             Name=GI\n\
             Cost=200\n\
             Strength=100\n\
             Armor=flak\n\
             Speed=4\n\
             Sight=5\n\
             TechLevel=1\n\
             Owner=Americans,Neutral\n\
             Occupier=yes\n\
             Size=1\n\
             [BLOCKER]\n\
             Strength=100\n\
             Armor=heavy\n\
             Speed=4\n\
             Owner=Neutral\n\
             [{type_id}]\n\
             Cost=400\n\
             Strength={strength}\n\
             Armor=wood\n\
             Foundation={foundation}\n\
             CanBeOccupied=yes\n\
             CanOccupyFire=yes\n\
             MaxNumberOccupants=5\n{extra}",
        ));
        let art = IniFile::from_str(&format!("[{type_id}]\nFoundation={foundation}\n"));
        RuleSet::from_ini_with_fixed_art_for_test(&ini, &art)
            .expect("garrison edge rules and ART should parse")
    }

    /// An unrevealed 2x2 building at (10, 10): the GetCoords SellBuilding
    /// scatters its occupants from.
    fn insert_garrison_building(
        entities: &mut EntityStore,
        interner: &mut StringInterner,
        building_id: u64,
    ) {
        let mut building = GameEntity::test_default_of_category(
            building_id,
            "CAGAS01",
            "Neutral",
            10,
            10,
            EntityCategory::Structure,
        );
        building
            .seldom
            .type_facts
            .set_foundation_for_test("2x2".to_string().into());
        building.set_type_ref_for_test(interner.intern("CAGAS01"));
        entities.insert(building);
    }

    fn insert_hidden_passenger_with_subcell(
        entities: &mut EntityStore,
        interner: &mut StringInterner,
        stable_id: u64,
        transport_id: u64,
        owner: &str,
        sub_cell: Option<u8>,
    ) -> u64 {
        let mut pax = GameEntity::test_default_of_category(
            stable_id,
            "E1",
            owner,
            0,
            0,
            EntityCategory::Infantry,
        );
        pax.set_sub_cell(sub_cell);
        pax.set_owner_for_test(interner.intern(owner));
        pax.set_type_ref_for_test(interner.intern("E1"));
        pax.passenger_role_mut_for_test()
            .set_inside_transport(transport_id, false);
        entities.insert(pax);
        if let Some(building) = entities.get_mut(transport_id)
            && !building
                .passenger_role()
                .occupants()
                .ids()
                .contains(&stable_id)
        {
            building
                .passenger_role_mut_for_test()
                .occupants_mut()
                .add_for_test(stable_id);
        }
        stable_id
    }

    fn insert_hidden_passenger(
        entities: &mut EntityStore,
        interner: &mut StringInterner,
        stable_id: u64,
        transport_id: u64,
        owner: &str,
    ) -> u64 {
        insert_hidden_passenger_with_subcell(
            entities,
            interner,
            stable_id,
            transport_id,
            owner,
            Some(2),
        )
    }

    fn insert_live_blocker(sim: &mut Simulation, rules: &RuleSet, rx: u16, ry: u16) {
        sim.spawn_object("BLOCKER", "Neutral", rx, ry, 0, rules)
            .expect("blocker vehicle spawns");
    }

    fn insert_map_infantry(sim: &mut Simulation, rules: &RuleSet, rx: u16, ry: u16) {
        sim.spawn_object("E1", "Neutral", rx, ry, 0, rules)
            .expect("map infantry spawns");
    }

    fn block_all_garrison_exit_cells(
        sim: &mut Simulation,
        rules: &RuleSet,
        rx: u16,
        ry: u16,
        w: u16,
        h: u16,
    ) {
        let mut cells = garrison_sellbuilding_exit_cells(rx, ry, w, h);
        cells.sort_unstable();
        cells.dedup();
        for (block_rx, block_ry) in cells {
            insert_live_blocker(sim, rules, block_rx, block_ry);
        }
    }

    fn insert_captured_player_owned_garrison(
        sim: &mut Simulation,
        rules: &RuleSet,
        building_id: u64,
        passenger_id: u64,
    ) {
        insert_player_owned_garrison(sim, rules, "CAGAS01", building_id, passenger_id);
    }

    pub(crate) fn insert_player_owned_garrison(
        sim: &mut Simulation,
        rules: &RuleSet,
        type_id: &str,
        building_id: u64,
        passenger_id: u64,
    ) {
        let americans = sim.interner.intern("Americans");
        // The refund (`0x0070ADA0`) reads the owner house.
        sim.houses
            .register(crate::sim::house_state::HouseState::new(
                americans, 0, None, true, 0, 10,
            ));

        let mut building = GameEntity::test_default_of_category(
            building_id,
            type_id,
            "Americans",
            10,
            10,
            EntityCategory::Structure,
        );
        building
            .seldom
            .type_facts
            .set_foundation_for_test("2x2".to_string().into());
        building.set_owner_for_test(americans);
        building.set_type_ref_for_test(sim.interner.intern(type_id));
        building
            .passenger_role_mut_for_test()
            .occupants_mut()
            .add_for_test(passenger_id);
        sim.substrate.entities.insert(building);
        assert!(matches!(
            sim.reveal_entity_with_rules(building_id, rules),
            RevealOutcome::Revealed { .. }
        ));
        if sim.map.resolved_terrain.is_some() {
            assert!(
                sim.substrate
                    .entities
                    .cached_spatial_threat(building_id)
                    .is_some()
            );
        }
        sim.add_entity_occupancy(building_id);

        insert_hidden_passenger(
            &mut sim.substrate.entities,
            &mut sim.interner,
            passenger_id,
            building_id,
            "Americans",
        );
    }

    #[test]
    fn all_to_hunt_garrison_without_exit_uninits_instead_of_using_sale_fallback() {
        let rules = garrison_edge_rules();
        let mut sim = garrison_map(&rules);
        insert_captured_player_owned_garrison(&mut sim, &rules, 20, 21);
        block_all_garrison_exit_cells(&mut sim, &rules, 10, 10, 2, 2);
        let owner = sim.interner.get("Americans").unwrap();
        crate::sim::house_strategy::all_to_hunt(
            &mut sim,
            &rules,
            owner,
            None,
            &mut FrameEffects::default(),
        );
        let pax = sim.substrate.entities.get(21).unwrap();
        assert!(!pax.lifecycle.object_alive());
        assert!(pax.passenger_role().is_none());
        assert!(sim.substrate.pending_delete.contains_object(&21));
        assert!(
            sim.substrate
                .entities
                .get(20)
                .unwrap()
                .passenger_role()
                .occupants()
                .is_empty()
        );
        sim.flush_pending_delete();
        assert!(sim.substrate.entities.get(21).is_none());
    }

    #[test]
    fn garrison_exit_probe_uses_first_occupant_only() {
        let rules = garrison_edge_rules();
        let mut sim = garrison_map(&rules);
        insert_hidden_passenger(
            &mut sim.substrate.entities,
            &mut sim.interner,
            12,
            10,
            "Neutral",
        );

        assert_eq!(
            choose_garrison_exit_cell(
                sim.playfield_bounds(),
                sim.object_placement_scope_depth(),
                &sim.substrate.occupancy,
                &sim.substrate.raw_cell_occupation,
                &sim.substrate.entities,
                &sim.interner,
                &sim.terrain_objects,
                &sim.session,
                &sim.debug_tools,
                &sim.fog,
                &sim.house_alliances,
                &sim.team_script_vm,
                &sim.houses,
                sim.map.resolved_terrain.as_ref(),
                sim.map.overlay_grid.as_ref(),
                &sim.ares_firestorm,
                &rules,
                10,
                10,
                2,
                2,
                11
            ),
            None,
            "slot 0 drives the scan; a later valid passenger must not be probed"
        );

        insert_hidden_passenger(
            &mut sim.substrate.entities,
            &mut sim.interner,
            11,
            10,
            "Neutral",
        );
        assert_eq!(
            choose_garrison_exit_cell(
                sim.playfield_bounds(),
                sim.object_placement_scope_depth(),
                &sim.substrate.occupancy,
                &sim.substrate.raw_cell_occupation,
                &sim.substrate.entities,
                &sim.interner,
                &sim.terrain_objects,
                &sim.session,
                &sim.debug_tools,
                &sim.fog,
                &sim.house_alliances,
                &sim.team_script_vm,
                &sim.houses,
                sim.map.resolved_terrain.as_ref(),
                sim.map.overlay_grid.as_ref(),
                &sim.ares_firestorm,
                &rules,
                10,
                10,
                2,
                2,
                11
            ),
            Some((12, 12))
        );
    }

    #[test]
    fn garrison_exit_probe_uses_infantry_subcell_entry_predicate() {
        let rules = garrison_edge_rules();
        let mut sim = garrison_map(&rules);
        insert_hidden_passenger(
            &mut sim.substrate.entities,
            &mut sim.interner,
            11,
            10,
            "Neutral",
        );
        insert_map_infantry(&mut sim, &rules, 12, 12);

        assert_eq!(
            choose_garrison_exit_cell(
                sim.playfield_bounds(),
                sim.object_placement_scope_depth(),
                &sim.substrate.occupancy,
                &sim.substrate.raw_cell_occupation,
                &sim.substrate.entities,
                &sim.interner,
                &sim.terrain_objects,
                &sim.session,
                &sim.debug_tools,
                &sim.fog,
                &sim.house_alliances,
                &sim.team_script_vm,
                &sim.houses,
                sim.map.resolved_terrain.as_ref(),
                sim.map.overlay_grid.as_ref(),
                &sim.ares_firestorm,
                &rules,
                10,
                10,
                2,
                2,
                11
            ),
            Some((12, 12)),
            "one exterior infantry leaves a free sub-cell, so slot-0 Can_Enter_Cell accepts"
        );

        insert_map_infantry(&mut sim, &rules, 12, 12);
        insert_map_infantry(&mut sim, &rules, 12, 12);

        assert_eq!(
            choose_garrison_exit_cell(
                sim.playfield_bounds(),
                sim.object_placement_scope_depth(),
                &sim.substrate.occupancy,
                &sim.substrate.raw_cell_occupation,
                &sim.substrate.entities,
                &sim.interner,
                &sim.terrain_objects,
                &sim.session,
                &sim.debug_tools,
                &sim.fog,
                &sim.house_alliances,
                &sim.team_script_vm,
                &sim.houses,
                sim.map.resolved_terrain.as_ref(),
                sim.map.overlay_grid.as_ref(),
                &sim.ares_firestorm,
                &rules,
                10,
                10,
                2,
                2,
                11
            ),
            Some((12, 11)),
            "full exterior infantry sub-cells reject the selected cell and continue the scan"
        );
    }

    /// Every occupant's Unlimbo gets the exit Cell's GetCoords
    /// (`0x0045806A..0x00458078`; the native corpus records (3200, 3200, 0)
    /// for Cell (12, 12)). Inside the `0x00A8E7AC` bracket InfantryClass::
    /// Unlimbo's PlaceInfantryInCell takes the priority arm, which keeps the
    /// spot of that coordinate, whatever sub-cell each man held inside.
    #[test]
    fn garrison_occupants_unlimbo_at_the_exit_cells_coords() {
        let rules = garrison_edge_rules();
        let mut sim = garrison_map(&rules);
        let building_id = 10;
        insert_garrison_building(&mut sim.substrate.entities, &mut sim.interner, building_id);
        assert!(matches!(
            sim.reveal_entity_with_rules(building_id, &rules),
            RevealOutcome::Revealed { .. }
        ));
        let ids: Vec<u64> = (11..)
            .zip([4, 3, 2])
            .map(|(id, sub)| {
                insert_hidden_passenger_with_subcell(
                    &mut sim.substrate.entities,
                    &mut sim.interner,
                    id,
                    building_id,
                    "Neutral",
                    Some(sub),
                )
            })
            .collect();
        assert_eq!(
            sell_building_occupants(
                &mut sim,
                &rules,
                building_id,
                GarrisonEjectMode::Release,
                &mut FrameEffects::default(),
            ),
            3
        );
        for id in ids {
            let position = sim.substrate.entities.get(id).unwrap().position;
            assert_eq!(
                crate::sim::movement::ground_pose::position_world_coord(&position),
                crate::sim::components::DriveCoord {
                    x: 3200,
                    y: 3200,
                    z: 0
                },
                "occupant {id}"
            );
        }
    }

    fn deletion_order(sim: &Simulation) -> Vec<u64> {
        sim.lifecycle_test_events_for_test()
            .iter()
            .filter_map(|event| match event {
                crate::sim::world::LifecycleTestEvent::PendingDeleteQueued { stable_id } => {
                    Some(*stable_id)
                }
                _ => None,
            })
            .collect()
    }

    fn fatal_stage(sim: &mut Simulation, rules: &RuleSet, building: u64) {
        sim.apply_fatal_lifecycle_stage(
            rules,
            crate::sim::combat::FatalLifecycleStage::BeforeBuildingDestruction,
            building,
            EntityCategory::Structure,
            UninitContext::new(rules).with_effects(&mut FrameEffects::default()),
        );
    }

    #[test]
    fn garrison_blocked_unload_red_health_and_sale_keep_distinct_policies() {
        for retain in [false, true] {
            let mut rules = garrison_fixture("CAGAS01", 400, "2x2", "TechLevel=-1\n");
            rules.set_npatch_fixes_for_test(retain);
            assert_eq!(rules.allows(Policy::EntityRelationsGarrisonRelease), retain);
            rules.general.condition_red = 0.25;
            assert_eq!(rules.object("CAGAS01").unwrap().tech_level, -1);
            let blocked = || {
                let mut sim = garrison_map(&rules);
                insert_captured_player_owned_garrison(&mut sim, &rules, 20, 21);
                block_all_garrison_exit_cells(&mut sim, &rules, 10, 10, 2, 2);
                sim.clear_lifecycle_test_events_for_test();
                sim
            };
            for red in [false, true] {
                let mut sim = blocked();
                let mut effects = FrameEffects::default();
                if red {
                    sim.substrate
                        .entities
                        .get_mut(20)
                        .unwrap()
                        .health
                        .set_for_test(1);
                    crate::sim::passenger::reconcile_civilian_garrison_owner_for_building(
                        &mut sim,
                        &rules,
                        None,
                        20,
                        &mut effects,
                    );
                } else {
                    assert_eq!(
                        sell_building_occupants(
                            &mut sim,
                            &rules,
                            20,
                            GarrisonEjectMode::Release,
                            &mut effects,
                        ),
                        0
                    );
                }
                let occupants = sim.entities().get(20).unwrap().passenger_role().occupants();
                if retain {
                    assert_eq!(occupants.ids(), [21]);
                    let gi = sim.entities().get(21).unwrap();
                    assert!(gi.lifecycle.object_alive() && gi.lifecycle.in_limbo());
                    assert_eq!(gi.passenger_role().inside_transport_id(), Some(20));
                    assert!(deletion_order(&sim).is_empty());
                } else {
                    assert!(occupants.is_empty());
                    assert_eq!(deletion_order(&sim), [21]);
                }
                // The same building can die before the next frame. Neither a
                // blocked release nor a previous retirement may strand or
                // double-release a rider.
                fatal_stage(&mut sim, &rules, 20);
                fatal_stage(&mut sim, &rules, 20);
                assert_eq!(deletion_order(&sim), [21]);
                assert!(
                    sim.entities()
                        .get(20)
                        .unwrap()
                        .passenger_role()
                        .occupants()
                        .is_empty()
                );
                sim.flush_pending_delete();
                assert!(!sim.entities().contains(21));
            }

            let mut sim = blocked();
            assert_eq!(
                sell_building_occupants(
                    &mut sim,
                    &rules,
                    20,
                    GarrisonEjectMode::PlayerSell,
                    &mut FrameEffects::default(),
                ),
                1
            );
            let gi = sim.entities().get(21).unwrap();
            assert!(gi.lifecycle.object_alive() && !gi.lifecycle.in_limbo());
            assert!(!gi.passenger_role().is_inside_transport());
            assert_eq!((gi.position.rx(), gi.position.ry()), (11, 11));
            assert!(sim.occupancy().contains_entity(11, 11, 21));
            fatal_stage(&mut sim, &rules, 20);
            assert!(deletion_order(&sim).is_empty());
            assert!(sim.occupancy().contains_entity(11, 11, 21));
        }
    }

    #[test]
    fn garrison_fatal_stage_handles_empty_foundations_and_stale_slots_once() {
        let mut rules = garrison_fixture("CAGAS01", 400, "0x0", "TechLevel=-1\n");
        rules.set_npatch_fixes_for_test(true);
        let object = rules.object("CAGAS01").unwrap();
        assert_eq!(object.foundation.dimensions(), (0, 0));
        let mut sim = garrison_map(&rules);
        insert_captured_player_owned_garrison(&mut sim, &rules, 20, 21);
        insert_hidden_passenger(
            &mut sim.substrate.entities,
            &mut sim.interner,
            22,
            20,
            "Americans",
        );
        // The first ID is gone. Another slot has already moved to a
        // different carrier. A duplicate must not enqueue a second UnInit.
        insert_garrison_building(&mut sim.substrate.entities, &mut sim.interner, 42);
        insert_hidden_passenger(
            &mut sim.substrate.entities,
            &mut sim.interner,
            23,
            42,
            "Americans",
        );
        sim.substrate
            .entities
            .get_mut(20)
            .unwrap()
            .passenger_role_mut_for_test()
            .set_occupants_for_test(vec![999, 21, 22, 22, 23], 0);
        sim.clear_lifecycle_test_events_for_test();
        fatal_stage(&mut sim, &rules, 20);
        fatal_stage(&mut sim, &rules, 20);
        assert_eq!(deletion_order(&sim), [22, 21]);
        assert!(
            sim.entities()
                .get(20)
                .unwrap()
                .passenger_role()
                .occupants()
                .is_empty()
        );
        sim.flush_pending_delete();
        assert!(!sim.entities().contains(21) && !sim.entities().contains(22));
        assert_eq!(
            sim.entities()
                .get(23)
                .unwrap()
                .passenger_role()
                .inside_transport_id(),
            Some(42)
        );
        assert_eq!(
            sim.entities()
                .get(42)
                .unwrap()
                .passenger_role()
                .occupants()
                .ids(),
            [23]
        );
        sim.occupancy()
            .validate_memberships(sim.entities())
            .unwrap();
    }

    // A complete, local fixture exercises the receiver, the build limit and
    // actual occupancy without requiring an optional retail installation.
    fn destruction_rules() -> RuleSet {
        retirement_rules("")
    }

    fn retirement_rules(extra: &str) -> RuleSet {
        let mut ini = crate::sim::arena_fixture::clear_ground_ini(
            "[General]\nThreatPerOccupant=10\n\
             [CombatDamage]\nC4Warhead=Super\n[Warheads]\n0=Super\n\
             [Super]\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\n\
             [InfantryTypes]\n0=E1\n[VehicleTypes]\n0=BLOCKER\n\
             [BuildingTypes]\n0=BUNKER\n\
             [E1]\nStrength=100\nSpeed=4\nSize=1\nTechLevel=1\nOwner=Americans\n\
             Occupier=yes\nThreatPosed=0\nBuildLimit=2\nLocomotor={4A582744-9839-11D1-B709-00A024DDAFD1}\n\
             [BLOCKER]\nStrength=300\nSpeed=4\nSpeedType=Track\nMovementZone=Normal\n\
             Locomotor={4A582741-9839-11D1-B709-00A024DDAFD1}\n\
             [BUNKER]\nTechLevel=1\nOwner=Americans\nStrength=400\nCanBeOccupied=yes\n\
             MaxNumberOccupants=2\nCanOccupyFire=yes\nThreatPosed=0\n",
        );
        ini.merge(&IniFile::from_str(extra));
        RuleSet::from_ini_with_fixed_art_for_test(
            &ini,
            &IniFile::from_str("[BUNKER]\nFoundation=2x2\n"),
        )
        .unwrap()
    }

    fn crowded_bunker(rules: &RuleSet, blocked: bool) -> (Simulation, u64, [u64; 2]) {
        let mut sim = crate::sim::arena_fixture::rival_arena(rules, 65);
        sim.intern_rule_type_ids(rules);
        sim.resolve_type_handles(rules);
        let host = sim
            .spawn_object("BUNKER", "Americans", 10, 10, 0, rules)
            .unwrap();
        let soldiers = [10, 11].map(|y| {
            let id = sim.spawn_object("E1", "Americans", 7, y, 0, rules).unwrap();
            assert!(
                crate::sim::passenger::add_garrison_occupant(
                    &mut sim,
                    rules,
                    id,
                    host,
                    None,
                    &mut FrameEffects::default(),
                )
                .unwrap()
            );
            id
        });
        if blocked {
            for x in 9..=12 {
                for y in 9..=12 {
                    if x == 9 || x == 12 || y == 9 || y == 12 {
                        sim.spawn_object("BLOCKER", "Russians", x, y, 0, rules)
                            .unwrap();
                    }
                }
            }
        }
        assert_eq!(sim.entities().cached_spatial_threat(host), Some(20));
        assert_eq!(
            sim.entities()
                .get(host)
                .unwrap()
                .passenger_role()
                .occupants()
                .ids(),
            soldiers
        );
        sim.clear_lifecycle_test_events_for_test();
        (sim, host, soldiers)
    }

    fn replacement_available(
        sim: &Simulation,
        rules: &RuleSet,
    ) -> crate::sim::production::CanBuild {
        crate::sim::production::can_build(
            sim.entities(),
            &sim.interner,
            &sim.type_tech_levels,
            &sim.production,
            &sim.session,
            &sim.debug_tools,
            &sim.houses,
            &sim.trigger_runtime,
            &sim.ext_modules,
            rules,
            sim.interner.get("Americans").unwrap(),
            rules.object("E1").unwrap(),
            true,
            false,
        )
    }

    fn destroy_bunker(sim: &mut Simulation, rules: &RuleSet, host: u64) {
        use crate::sim::combat::{EntityDamageEvent, RAD_NO_ATTACKER, ReceiverCallFlags};
        let hit = EntityDamageEvent::direct_receiver(
            host,
            rules.object("BUNKER").unwrap().strength,
            0,
            RAD_NO_ATTACKER,
            None,
            sim.interner.intern(&rules.bridge_warheads.c4_name),
            ReceiverCallFlags {
                ignore_defenses: true,
                arg6: false,
            },
        );
        sim.commit_direct_damage_receiver(rules, None, hit, &mut FrameEffects::default());
    }

    #[test]
    fn garrison_lethal_hit_reclaims_blocked_slots_and_keeps_survivors_once() {
        use crate::sim::production::CanBuild;
        use crate::sim::world::LifecycleTestEvent;

        let mut rules = destruction_rules();
        for retain in [false, true] {
            rules.set_npatch_fixes_for_test(retain);
            for blocked in [false, true] {
                let (mut sim, host, soldiers) = crowded_bunker(&rules, blocked);
                let owner = sim.interner.get("Americans").unwrap();
                let enemy = sim.interner.get("Russians").unwrap();
                let gi = sim.interner.get("E1").unwrap();
                assert_eq!(replacement_available(&sim, &rules), CanBuild::AtLimit);
                assert_eq!(
                    sim.houses[&enemy].spatial_threat_values().iter().max(),
                    Some(&20)
                );
                let depth = sim.object_placement_scope_depth();
                destroy_bunker(&mut sim, &rules, host);
                let order = deletion_order(&sim);
                let retired: Vec<_> = order
                    .iter()
                    .copied()
                    .filter(|id| soldiers.contains(id))
                    .collect();
                assert_eq!(
                    retired,
                    if blocked {
                        vec![soldiers[1], soldiers[0]]
                    } else {
                        vec![]
                    }
                );
                // A duplicate stage before deferred deletion must be inert.
                let rng = sim.scenario_rng.logical_state();
                fatal_stage(&mut sim, &rules, host);
                assert_eq!(sim.scenario_rng.logical_state(), rng);
                assert_eq!(sim.object_placement_scope_depth(), depth);
                assert_eq!(deletion_order(&sim), order);
                for id in soldiers {
                    assert_eq!(sim.substrate.pending_delete.contains_object(&id), blocked);
                }
                sim.flush_pending_delete();
                assert!(!sim.entities().contains(host));
                assert!(
                    sim.houses[&enemy]
                        .spatial_threat_values()
                        .iter()
                        .all(|&value| value == 0)
                );
                for id in soldiers {
                    let finalizations = sim.lifecycle_test_events_for_test().iter().filter(|event| {
                        matches!(event, LifecycleTestEvent::FinalizedCommon { stable_id } if *stable_id == id)
                    }).count();
                    assert_eq!(finalizations, usize::from(blocked));
                    if blocked {
                        assert!(!sim.entities().contains(id));
                    } else {
                        let actor = sim.entities().get(id).unwrap();
                        assert!(actor.lifecycle.object_alive() && !actor.lifecycle.in_limbo());
                        assert!(!actor.passenger_role().is_inside_transport());
                        assert!(sim.occupancy().contains_entity(
                            actor.position.rx(),
                            actor.position.ry(),
                            id
                        ));
                    }
                }
                sim.occupancy()
                    .validate_memberships(sim.entities())
                    .unwrap();
                let tracking = sim.houses[&owner].tracking();
                let expected = if blocked { 0 } else { 2 };
                assert_eq!(tracking.owned_count(EntityCategory::Infantry, gi), expected);
                assert_eq!(
                    tracking.active_count(EntityCategory::Infantry, gi),
                    expected
                );
                assert_eq!(
                    replacement_available(&sim, &rules),
                    if blocked {
                        CanBuild::Yes
                    } else {
                        CanBuild::AtLimit
                    }
                );
                // Verify that the old footprint can be occupied again.
                let rebuilt = sim
                    .spawn_object("BUNKER", "Americans", 10, 10, 0, &rules)
                    .unwrap();
                assert_ne!(host, rebuilt);
                for x in 10..=11 {
                    for y in 10..=11 {
                        assert!(sim.occupancy().contains_entity(x, y, rebuilt));
                        assert!(!sim.occupancy().contains_entity(x, y, host));
                    }
                }
            }
        }
    }

    #[test]
    #[ignore = "measurement: run optimized and with --nocapture"]
    fn measure_garrison_fatal_release_work() {
        use std::time::Instant;

        let mut rules = destruction_rules();
        rules.set_npatch_fixes_for_test(true);
        for blocked in [false, true] {
            let mut samples = [0_u128; 101];
            let mut reads = 0;
            let mut retired = 0;
            let mut observed = 0;
            let mut duplicates = 0;
            for sample in &mut samples {
                let (mut sim, host, occupants) = crowded_bunker(&rules, blocked);
                let before = sim.entities().lookups().0;
                let start = Instant::now();
                destroy_bunker(&mut sim, &rules, host);
                sim.flush_pending_delete();
                *sample = start.elapsed().as_nanos();
                reads += sim.entities().lookups().0 - before;
                let queued = deletion_order(&sim);
                for id in occupants {
                    let times = queued.iter().filter(|&&target| target == id).count();
                    observed += 1;
                    retired += times;
                    duplicates += times.saturating_sub(1);
                    assert_eq!(times, usize::from(blocked));
                    assert_eq!(sim.entities().contains(id), !blocked);
                }
                assert!(!sim.entities().contains(host));
                sim.occupancy()
                    .validate_memberships(sim.entities())
                    .unwrap();
            }
            samples.sort_unstable();
            eprintln!(
                "GARRISON_CLEANUP blocked={blocked} n={} retained={} retired={} duplicate_releases={} \
                 mean_id_reads={} median_ns={} p99_ns={}",
                samples.len(),
                observed - retired,
                retired,
                duplicates,
                reads / samples.len() as u64,
                samples[50],
                samples[99]
            );
        }
    }

    fn drain_retirements(sim: &mut Simulation, rules: &RuleSet) {
        let started = sim.session.started();
        sim.process_pending_delete_with(rules, &mut FrameEffects::default(), 1, started);
    }

    fn rider_slots(sim: &Simulation, host: u64) -> &[u64] {
        sim.entities()
            .get(host)
            .unwrap()
            .passenger_role()
            .occupants()
            .ids()
    }

    fn finalized(sim: &Simulation, id: u64) -> usize {
        use crate::sim::world::LifecycleTestEvent;
        sim.lifecycle_test_events_for_test().iter().filter(|event| {
            matches!(event, LifecycleTestEvent::FinalizedCommon { stable_id } if *stable_id == id)
        }).count()
    }

    fn host_retirement_rules(vanish: bool) -> RuleSet {
        retirement_rules(if vanish {
            "[BUNKER]\nThreatPosed=7\nAutoDeath.Behavior=vanish\nAutoDeath.AfterDelay=1\n"
        } else {
            "[BUNKER]\nThreatPosed=7\n"
        })
    }

    fn retire_host(
        sim: &mut Simulation,
        host: u64,
        rules: &RuleSet,
        vanish: bool,
        effects: &mut FrameEffects<'_>,
    ) {
        if vanish {
            sim.session.set_binary_frame_for_test(10);
            assert!(!sim.check_auto_death(host, rules, effects));
            sim.session.set_binary_frame_for_test(11);
            assert!(sim.check_auto_death(host, rules, effects));
        } else {
            sim.uninit_with_context(host, UninitContext::new(rules).with_effects(effects));
        }
        assert!(sim.object_is_pending_delete(host));
        assert_eq!(sim.entities().cached_spatial_threat(host), Some(0));
    }

    #[test]
    fn garrison_retirement_empty_bunker_withdraws_its_type_threat() {
        for vanish in [false, true] {
            let rules = host_retirement_rules(vanish);
            let mut sim = crate::sim::arena_fixture::rival_arena(&rules, 65);
            sim.intern_rule_type_ids(&rules);
            sim.resolve_type_handles(&rules);
            let host = sim
                .spawn_object("BUNKER", "Americans", 10, 10, 0, &rules)
                .unwrap();
            let enemy = sim.interner.get("Russians").unwrap();
            assert_eq!(sim.entities().cached_spatial_threat(host), Some(7));
            assert_eq!(
                sim.houses[&enemy].spatial_threat_values().iter().max(),
                Some(&7)
            );
            retire_host(&mut sim, host, &rules, vanish, &mut FrameEffects::default());
            drain_retirements(&mut sim, &rules);
            assert!(!sim.entities().contains(host));
            assert!(
                sim.houses[&enemy]
                    .spatial_threat_values()
                    .iter()
                    .all(|&v| v == 0)
            );
        }
    }

    fn retire_bunker(blocked: bool, vanish: bool) {
        use crate::sim::production::CanBuild;

        let mut rules = host_retirement_rules(vanish);
        // A live bunker may keep blocked occupants. A retired one cannot.
        rules.set_npatch_fixes_for_test(true);
        let (mut sim, host, riders) = crowded_bunker(&rules, blocked);
        let owner = sim.interner.get("Americans").unwrap();
        let enemy = sim.interner.get("Russians").unwrap();
        let gi = sim.interner.get("E1").unwrap();
        let mut effects = FrameEffects::default();
        let depth = sim.object_placement_scope_depth();
        assert_eq!(replacement_available(&sim, &rules), CanBuild::AtLimit);
        retire_host(&mut sim, host, &rules, vanish, &mut effects);
        // A repeated retirement before the queue drains must not eject or
        // retire a passenger twice. Existing host ticket coalescing is separate.
        let state = sim.rng_state();
        sim.uninit_with_context(host, UninitContext::new(&rules).with_effects(&mut effects));
        assert_eq!(sim.rng_state(), state);
        assert_eq!(sim.object_placement_scope_depth(), depth);
        let retired: Vec<_> = deletion_order(&sim)
            .into_iter()
            .filter(|id| riders.contains(id))
            .collect();
        drain_retirements(&mut sim, &rules);
        assert!(!sim.entities().contains(host));
        assert_eq!(finalized(&sim, host), 1);
        let expected = if blocked { 0 } else { 2 };
        let tracking = sim.houses[&owner].tracking();
        assert_eq!(
            (
                tracking.owned_count(EntityCategory::Infantry, gi),
                tracking.active_count(EntityCategory::Infantry, gi),
                replacement_available(&sim, &rules)
            ),
            (
                expected,
                expected,
                if blocked {
                    CanBuild::Yes
                } else {
                    CanBuild::AtLimit
                }
            ),
            "host vanished={vanish}, blocked={blocked}"
        );
        assert_eq!(
            retired,
            if blocked {
                vec![riders[1], riders[0]]
            } else {
                vec![]
            }
        );
        for id in riders {
            assert_eq!(finalized(&sim, id), usize::from(blocked));
            if blocked {
                assert!(!sim.entities().contains(id));
            } else {
                let actor = sim.entities().get(id).unwrap();
                assert!(actor.is_live_on_map());
                assert_eq!(actor.passenger_role().inside_transport_id(), None);
                assert!(sim.occupancy().contains_entity(
                    actor.position.rx(),
                    actor.position.ry(),
                    id
                ));
            }
        }
        assert!(
            sim.houses[&enemy]
                .spatial_threat_values()
                .iter()
                .all(|&v| v == 0)
        );
        sim.occupancy()
            .validate_memberships(sim.entities())
            .unwrap();
    }

    #[test]
    fn garrison_retirement_direct_uninit_releases_through_an_open_exit() {
        retire_bunker(false, false);
    }

    #[test]
    fn garrison_retirement_direct_uninit_clears_trapped_infantry_build_limit() {
        retire_bunker(true, false);
    }

    #[test]
    fn garrison_retirement_vanish_preserves_survivors_with_an_exit() {
        retire_bunker(false, true);
    }

    #[test]
    fn garrison_retirement_vanish_reclaims_blocked_build_limit() {
        retire_bunker(true, true);
    }

    #[test]
    fn garrison_retirement_ordinary_limbo_does_not_eject_the_live_hosts_occupants() {
        let rules = destruction_rules();
        let (mut sim, host, riders) = crowded_bunker(&rules, false);
        let _ = sim.techno_limbo_with_context(host, UninitContext::new(&rules));
        assert!(sim.entities().get(host).unwrap().in_limbo());
        drain_retirements(&mut sim, &rules);
        assert_eq!(rider_slots(&sim, host), riders);
        for id in riders {
            let actor = sim.entities().get(id).unwrap();
            assert!(actor.lifecycle.object_alive() && actor.in_limbo());
            assert_eq!(actor.passenger_role().inside_transport_id(), Some(host));
        }
        assert!(deletion_order(&sim).is_empty());
    }

    #[test]
    fn garrison_retirement_honours_reassigned_links_and_unlinked_limbo_members() {
        for blocked in [false, true] {
            let rules = destruction_rules();
            let (mut sim, host, [moved, orphan]) = crowded_bunker(&rules, blocked);
            let other = sim
                .spawn_object("BUNKER", "Americans", 16, 16, 0, &rules)
                .unwrap();
            assert!(sim.substrate.transfer_garrison_head(host, other));
            sim.substrate
                .entities
                .get_mut(orphan)
                .unwrap()
                .passenger_role_mut_for_test()
                .clear_carrier_relation();
            let outside = sim
                .spawn_object("BLOCKER", "Russians", 20, 18, 0, &rules)
                .unwrap();
            // Live old owner, expired back-link, duplicate, on-map and missing IDs.
            sim.substrate
                .entities
                .get_mut(host)
                .unwrap()
                .passenger_role_mut_for_test()
                .set_occupants_for_test(vec![moved, orphan, orphan, outside, 999], 3);
            sim.uninit_with_context(host, UninitContext::new(&rules));
            drain_retirements(&mut sim, &rules);
            assert_eq!(rider_slots(&sim, other), [moved]);
            assert_eq!(
                sim.entities()
                    .get(moved)
                    .unwrap()
                    .passenger_role()
                    .inside_transport_id(),
                Some(other)
            );
            assert!(sim.entities().get(outside).unwrap().is_live_on_map());
            assert_eq!(finalized(&sim, orphan), usize::from(blocked));
            if blocked {
                assert!(!sim.entities().contains(orphan));
            } else {
                assert!(sim.entities().get(orphan).unwrap().is_live_on_map());
            }
            sim.occupancy()
                .validate_memberships(sim.entities())
                .unwrap();
        }
    }

    #[test]
    fn garrison_retirement_limbo_auto_death_reopens_a_slot_and_updates_threat() {
        use crate::sim::production::CanBuild;
        let rules = retirement_rules(
            "[E1]\nAutoDeath.Behavior=vanish\nAutoDeath.AfterDelay=1\nAutoDeath.AllowLimboed=yes\n",
        );
        let (mut sim, host, [expired, remaining]) = crowded_bunker(&rules, false);
        let enemy = sim.interner.get("Russians").unwrap();
        sim.substrate
            .entities
            .get_mut(host)
            .unwrap()
            .passenger_role_mut_for_test()
            .occupants_mut()
            .set_fire_index_for_test(1);
        // Both were registered on first placement. Stagger their timers:
        // only the first is due when the scenario sweeps the limbo roster.
        assert_eq!(sim.auto_death_objects.registered(), [expired, remaining]);
        let mut effects = FrameEffects::default();
        sim.session.set_binary_frame_for_test(20);
        assert!(!sim.check_auto_death(expired, &rules, &mut effects));
        sim.session.set_binary_frame_for_test(21);
        sim.update_auto_death_objects_in_limbo(&rules, &mut effects);
        assert!(!sim.object_is_pending_delete(remaining));
        assert!(sim.object_is_pending_delete(expired));
        drain_retirements(&mut sim, &rules);
        assert_eq!(finalized(&sim, expired), 1);
        assert_eq!(rider_slots(&sim, host), [remaining]);
        let building = sim.entities().get(host).unwrap();
        assert_eq!(building.passenger_role().occupants().fire_index(), 0);
        assert_eq!(sim.entities().cached_spatial_threat(host), Some(10));
        assert_eq!(
            sim.houses[&enemy].spatial_threat_values().iter().max(),
            Some(&10)
        );
        assert_eq!(replacement_available(&sim, &rules), CanBuild::Yes);
        let replacement = sim
            .spawn_object("E1", "Americans", 7, 10, 0, &rules)
            .unwrap();
        let building = sim.entities().get(host).unwrap();
        assert!(sim.can_dock_occupier_garrison(
            sim.entities().get(replacement).unwrap(),
            building,
            rules.object("E1").unwrap(),
            rules.object("BUNKER").unwrap(),
            building.passenger_role().occupants(),
            &rules
        ));
        assert!(
            crate::sim::passenger::add_garrison_occupant(
                &mut sim,
                &rules,
                replacement,
                host,
                None,
                &mut effects
            )
            .unwrap()
        );
        assert_eq!(rider_slots(&sim, host), [remaining, replacement]);
        assert_eq!(sim.entities().cached_spatial_threat(host), Some(20));
        assert_eq!(replacement_available(&sim, &rules), CanBuild::AtLimit);
    }

    #[test]
    fn garrison_retirement_only_the_last_independent_exit_returns_a_raided_host() {
        let _mode = crate::rules::ares_switch::read_ares_way(true);
        let rules = retirement_rules("[BUNKER]\nBunker.Raidable=yes\n");
        assert!(rules.allows(Policy::EntityRelationsGarrison));
        assert!(rules.allows(Policy::EntityRelationsGarrisonRaid));
        let mut sim = crate::sim::arena_fixture::rival_arena(&rules, 65);
        sim.intern_rule_type_ids(&rules);
        sim.resolve_type_handles(&rules);
        let host = sim
            .spawn_object("BUNKER", "Russians", 10, 10, 0, &rules)
            .unwrap();
        let original = sim.interner.get("Russians").unwrap();
        let attacker = sim.interner.get("Americans").unwrap();
        let mut effects = FrameEffects::default();
        let [first, second] = [10, 11].map(|y| {
            let id = sim
                .spawn_object("E1", "Americans", 7, y, 0, &rules)
                .unwrap();
            assert!(
                crate::sim::passenger::add_garrison_occupant(
                    &mut sim,
                    &rules,
                    id,
                    host,
                    None,
                    &mut effects
                )
                .unwrap()
            );
            id
        });
        assert_eq!(sim.entities().get(host).unwrap().owner(), attacker);
        for (id, expected, threat) in [(first, attacker, 10), (second, original, 0)] {
            sim.uninit_with_context(id, UninitContext::new(&rules).with_effects(&mut effects));
            drain_retirements(&mut sim, &rules);
            assert_eq!(sim.entities().get(host).unwrap().owner(), expected);
            assert_eq!(sim.entities().cached_spatial_threat(host), Some(threat));
        }
        assert!(rider_slots(&sim, host).is_empty());
        assert!(
            !sim.entities()
                .get(host)
                .unwrap()
                .seldom
                .ares
                .ares_raid
                .raided()
        );
    }

    #[test]
    fn garrison_retirement_never_places_a_cancelled_constructors_initial_payload() {
        let _mode = crate::rules::ares_switch::read_ares_way(true);
        let rules = retirement_rules(
            "[BUNKER]\nThreatPosed=7\nInitialPayload.Types=E1\nInitialPayload.Nums=2\n",
        );
        for scalar in [true, false] {
            let mut sim = crate::sim::arena_fixture::rival_arena(&rules, 65);
            sim.intern_rule_type_ids(&rules);
            sim.resolve_type_handles(&rules);
            let mut effects = FrameEffects::default();
            let host = sim
                .construct_object_limbo_at_height(
                    "BUNKER",
                    "Americans",
                    10,
                    10,
                    0,
                    0,
                    &rules,
                    &mut effects,
                )
                .unwrap();
            let enemy = sim.interner.get("Russians").unwrap();
            let generation = sim.houses[&enemy].spatial_threat_generation();
            sim.create_ares_initial_payload(host, &rules, &mut effects);
            let occupants = rider_slots(&sim, host).to_vec();
            assert_eq!(occupants.len(), 2);
            assert_eq!(sim.entities().cached_spatial_threat(host), None);
            if scalar {
                assert!(sim.discard_constructed_limbo(host, &rules, &mut effects));
            } else {
                sim.uninit_with_context(
                    host,
                    UninitContext::new(&rules).with_effects(&mut effects),
                );
            }
            drain_retirements(&mut sim, &rules);
            assert!(!sim.entities().contains(host));
            for id in occupants {
                assert!(!sim.entities().contains(id));
                assert_eq!(finalized(&sim, id), 1);
            }
            assert_eq!(sim.houses[&enemy].spatial_threat_generation(), generation);
        }
    }

    #[test]
    fn garrison_retirement_reports_one_pair_per_rider_in_the_owners_order() {
        use crate::sim::world::ObservedEvent;
        let rules = destruction_rules();
        // Sale with an exit, destruction with no exit, and a single rider
        // retiring first. Each survivor is then handled by host retirement.
        for (sale, independent) in [(true, false), (false, false), (false, true)] {
            let (mut sim, host, [a, b]) = crowded_bunker(&rules, !sale);
            let kinds = ModuleEvent::garrison_left(host, a, 0).map(|e| e.kind);
            let mut exits = Vec::new();
            {
                let mut record = |e: ObservedEvent| {
                    if kinds.contains(&e.kind) {
                        exits.push((e.kind, e.subject, e.other, e.value, e.value2));
                    }
                };
                let mut effects = FrameEffects::default().with_event_observer(&mut record);
                if sale {
                    sell_building_occupants(
                        &mut sim,
                        &rules,
                        host,
                        GarrisonEjectMode::PlayerSell,
                        &mut effects,
                    );
                } else if independent {
                    sim.uninit_with_context(
                        a,
                        UninitContext::new(&rules).with_effects(&mut effects),
                    );
                    assert_eq!(rider_slots(&sim, host), [b]);
                }
                sim.uninit_with_context(
                    host,
                    UninitContext::new(&rules).with_effects(&mut effects),
                );
                let started = sim.session.started();
                sim.process_pending_delete_with(&rules, &mut effects, 1, started);
            }
            let [first, last] = if independent { [a, b] } else { [b, a] };
            assert_eq!(
                exits,
                [
                    (kinds[0], first, host, 1, 1),
                    (kinds[1], host, first, 1, 1),
                    (kinds[0], last, host, 0, 1),
                    (kinds[1], host, last, 0, 1),
                ]
            );
        }
    }

    #[test]
    fn garrison_retirement_remove_callback_cannot_reenter_the_current_host_or_member() {
        use crate::sim::ext_modules::PreparedExtModules;
        use crate::sim::world::ObservedEvent;
        // The real synchronous Remove action (1004), not a queued module
        // script. Other is the outgoing rider, Subject is its building.
        for (bulk, target) in [
            (true, "Other"),
            (true, "Subject"),
            (false, "Other"),
            (false, "Subject"),
        ] {
            let rules = destruction_rules();
            let (mut sim, host, [a, b]) = crowded_bunker(&rules, true);
            let ini = IniFile::from_str(&format!(
                "[BUNKER]\nWasm.Tags=ExitTag\n[ExitTag]\nTrigger=Exit\n\
                 [Exit]\nEvent=PassengerRemoved\nRepeat=OneTimeOr\n\
                 Action1=SetLocal(,9)\nAction2=Remove({target})\n"
            ));
            let modules = PreparedExtModules::load(&ini, None, &IniFile::empty(), 0, 0).unwrap();
            sim.install_scenario_ext_modules(&rules, modules, ini)
                .unwrap();
            let kinds = ModuleEvent::garrison_left(host, a, 0).map(|event| event.kind);
            let mut exits = Vec::new();
            let initial = if bulk { host } else { b };
            {
                let mut observe = |event: ObservedEvent| {
                    if kinds.contains(&event.kind) {
                        exits.push((
                            event.kind,
                            event.subject,
                            event.other,
                            event.value,
                            event.value2,
                        ));
                    }
                };
                let mut effects = FrameEffects::default().with_event_observer(&mut observe);
                sim.uninit_with_context(
                    initial,
                    UninitContext::new(&rules).with_effects(&mut effects),
                );
                assert!(
                    sim.trigger_runtime.local_variable_is_set(9),
                    "callback must fire"
                );
                if !bulk && target == "Other" {
                    assert_eq!(rider_slots(&sim, host), [a]);
                    assert_eq!(sim.entities().cached_spatial_threat(host), Some(10));
                    sim.uninit_with_context(
                        host,
                        UninitContext::new(&rules).with_effects(&mut effects),
                    );
                }
                assert!(rider_slots(&sim, host).is_empty());
                let started = sim.session.started();
                sim.process_pending_delete_with(&rules, &mut effects, 1, started);
            }
            assert_eq!(
                exits,
                [
                    (kinds[0], b, host, 1, 1),
                    (kinds[1], host, b, 1, 1),
                    (kinds[0], a, host, 0, 1),
                    (kinds[1], host, a, 0, 1),
                ],
                "bulk={bulk} target={target}"
            );
            for id in [a, b, host] {
                assert_eq!(
                    deletion_order(&sim)
                        .iter()
                        .filter(|&&entry| entry == id)
                        .count(),
                    1,
                    "duplicate UnInit {id} bulk={bulk} target={target}"
                );
                assert_eq!(finalized(&sim, id), 1);
                assert!(!sim.entities().contains(id));
            }
            assert_eq!(
                replacement_available(&sim, &rules),
                crate::sim::production::CanBuild::Yes
            );
        }
    }

    #[test]
    fn garrison_retirement_late_opening_cannot_attach_new_payload_to_a_retired_host() {
        let _mode = crate::rules::ares_switch::read_ares_way(true);
        let rules = retirement_rules(
            "[BUNKER]\nThreatPosed=7\nInitialPayload.Types=E1\nInitialPayload.Nums=2\n",
        );
        let mut sim = crate::sim::arena_fixture::rival_arena(&rules, 65);
        sim.intern_rule_type_ids(&rules);
        sim.resolve_type_handles(&rules);
        let mut effects = FrameEffects::default();
        let host = sim
            .construct_object_limbo_at_height(
                "BUNKER",
                "Americans",
                10,
                10,
                0,
                0,
                &rules,
                &mut effects,
            )
            .unwrap();
        let before = sim.entities().len();
        assert!(rider_slots(&sim, host).is_empty());
        sim.uninit_with_context(host, UninitContext::new(&rules).with_effects(&mut effects));
        assert!(sim.object_is_pending_delete(host));
        assert!(!sim.entities().get(host).unwrap().is_object_alive());
        // A Tag callback can leave this discovery tail to run synchronously.
        sim.grand_opening(
            host,
            false,
            false,
            &rules,
            Some(rules.overlay_registry()),
            &mut effects,
        );
        sim.create_ares_initial_payload(host, &rules, &mut effects);
        assert!(rider_slots(&sim, host).is_empty());
        assert_eq!(sim.entities().len(), before);
        drain_retirements(&mut sim, &rules);
        assert_eq!(sim.entities().len(), before - 1);
    }
}
