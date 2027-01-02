//! Projections of the local House's real sidebar and placement evaluator.
use vera20k_core::rules::capability::Capability as Policy;
use super::*;
use production::{
    BuildDisabledReason, BuildOption, BuildingPlacementError, BuildingPlacementPreview,
};

const CATEGORIES: [ProductionCategory; 6] = [
    ProductionCategory::Building,
    ProductionCategory::Defense,
    ProductionCategory::Infantry,
    ProductionCategory::Vehicle,
    ProductionCategory::Aircraft,
    ProductionCategory::Ship,
];

// A graphical client lends its retained sidebar links to FrameEffects. A
// headless player has one active head per House tab. Without this visit a
// finished mobile stays in limbo forever: in this engine PLACE is emitted by
// the strip, not by Factory::step. Never visit the opponent's factories.
pub(in super::super) fn strip(sim: &Simulation) -> Vec<ProductionFactoryVisit> {
    let Some(owner) = sim.session().current_house() else {
        return Vec::new();
    };
    CATEGORIES
        .iter()
        .copied()
        .filter_map(|category| {
            let f = sim.production().factories().view(owner, category)?;
            Some(ProductionFactoryVisit {
                category,
                type_id: f.object?.type_id,
                construction_order: f.construction_order(),
            })
        })
        .collect()
}

fn builds_structure(category: ProductionCategory) -> bool {
    matches!(
        category,
        ProductionCategory::Building | ProductionCategory::Defense
    )
}

impl Player<'_> {
    pub(super) fn credits(&self) -> i32 {
        production::credits_for_owner(self.sim, self.name())
    }
    fn type_id(&self, p: &Value) -> Result<InternedId> {
        self.sim
            .interner()
            .get(field(p, "type")?)
            .filter(|&id| self.sim.interner().object_type(id, self.rules).is_some())
            .context(Denied("UnknownType", "expect a unit or building rules ID"))
    }
    fn line(&self, type_id: InternedId) -> Result<ProductionCategory> {
        self.sim
            .interner()
            .object_type(type_id, self.rules)
            .map(production::category_for_object)
            .context(Denied("UnknownType", "no production category"))
    }
    fn factory(&self, category: ProductionCategory) -> Option<production::FactoryView<'_>> {
        self.sim.production().factories().view(self.owner, category)
    }

    fn production_check(&self, option: &BuildOption) -> Result<bool> {
        // A suspended head of this same type is resumed, not appended.
        let category = option.queue_category;
        if let Some(f) = self.factory(category)
            && let Some(head) = f.object
        {
            if head.type_id == option.type_id && f.suspended && f.complete_object().is_none() {
                ensure!(
                    option.visible_in_sidebar(),
                    Denied(
                        "Prerequisite",
                        "production prerequisites no longer satisfied"
                    )
                );
                return Ok(true);
            }
            if builds_structure(category) && !self.rules.general.building_production_queue {
                ensure!(
                    f.complete_object().is_none(),
                    Denied(
                        "AwaitingPlacement",
                        "place or cancel the completed structure first"
                    )
                );
                ensure!(
                    !f.is_running(),
                    Denied(
                        "QueueFull",
                        "a structure in this category is under construction"
                    )
                );
                // Do not implicitly cancel the suspended building when asked to
                // order a different one. Require an explicit cancellation.
                bail!(Denied(
                    "OnHold",
                    "resume or cancel the suspended structure first"
                ));
            }
            ensure!(
                f.queue.len() < self.rules.general.maximum_queued_objects.max(0) as usize,
                Denied("QueueFull", "the factory queue is full")
            );
        }
        if let Some(reason) = &option.reason {
            bail!(match reason {
                BuildDisabledReason::NoFactory => Denied("NoFactory", "a producer is required"),
                BuildDisabledReason::CannotBuild =>
                    Denied("Prerequisite", "type prerequisites not met"),
                BuildDisabledReason::NoReadyFactory =>
                    Denied("NoReadyFactory", "no producer is online"),
                BuildDisabledReason::AtBuildLimit =>
                    Denied("AtBuildLimit", "production limit reached"),
            });
        }
        ensure!(
            option.enabled && !option.at_build_limit,
            Denied("AtBuildLimit", "production limit reached")
        );
        Ok(false)
    }

    pub(super) fn produce(&self, p: &Value) -> Result<(Order, Value)> {
        let type_id = self.type_id(p)?;
        let option =
            production::build_options_for_types(self.sim, self.rules, self.name(), [type_id])
                .into_iter()
                .find(|o| o.type_id == type_id)
                .context(Denied("Prerequisite", "no build option for this type"))?;
        let resume = self.production_check(&option)?;
        // Funds are collected step by step, not reserved by a click.
        let credits = self.credits();
        let advice = json!({"category":option.queue_category,"price":option.cost,"resume":resume,"credits":credits,
            "warning":(credits<option.cost).then_some("InsufficientFunds")});
        Ok((Order::QueueProduction { type_id }, advice))
    }

    pub(super) fn pause(&self, p: &Value) -> Result<Order> {
        let type_id = self.type_id(p)?;
        let category = self.line(type_id)?;
        ensure!(
            self.factory(category)
                .is_some_and(|f| f.is_running() && f.object.is_some_and(|h| h.type_id == type_id)),
            Denied("NotRunning", "only the active running item can be paused")
        );
        Ok(Order::SuspendProduction { category })
    }

    pub(super) fn cancel(&self, p: &Value) -> Result<Order> {
        let type_id = self.type_id(p)?;
        ensure!(
            self.factory(self.line(type_id)?)
                .is_some_and(|f| f.object.is_some_and(|h| h.type_id == type_id)
                    || f.queue.iter().any(|h| h.type_id == type_id)),
            Denied("NotQueued", "no queued or active product of this type")
        );
        Ok(Order::CancelProductionByType {
            type_id,
            all: flag(p, "all", false)?,
        })
    }

    pub(super) fn catalog(&self) -> Value {
        let options = production::build_options_for_owner(self.sim, self.rules, self.name());
        let credits = self.credits();
        let mut choices = Vec::new();
        for option in options {
            let check = self.production_check(&option);
            let code = check
                .as_ref()
                .err()
                .and_then(|e| e.downcast_ref::<Denied>())
                .map(|d| d.0);
            choices.push(json!({"type":self.sim.interner().resolve(option.type_id),"category":option.queue_category,
                "price":option.cost,"affordable":credits>=option.cost,"allowed":check.is_ok(),"reason":code,"resume":check.unwrap_or(false)}));
        }
        Value::Array(choices)
    }

    pub(super) fn queue(&self) -> Vec<Value> {
        let mut queue = Vec::new();
        for category in CATEGORIES {
            let Some(f) = self.factory(category) else {
                continue;
            };
            let names = self.sim.interner();
            if let Some(head) = f.object {
                queue.push(json!({"type":names.resolve(head.type_id),"category":category,"state":f.cameo_state(),
                    "progress":f.progress,"steps":production::PRODUCTION_STEPS,"onHold":f.on_hold,
                    "readyToPlace":builds_structure(category)&&f.complete_object().is_some()}));
            }
            queue.extend(f.queue.iter().map(|q|json!({"type":names.resolve(q.type_id),"category":category,"state":"Queued","progress":0,"steps":production::PRODUCTION_STEPS,"readyToPlace":false})));
        }
        queue
    }

    fn ready_id(&self, p: &Value) -> Result<InternedId> {
        let type_id = self.type_id(p)?;
        let category = self.line(type_id)?;
        ensure!(
            builds_structure(category),
            Denied("NotBuilding", "only structures use placement")
        );
        ensure!(
            self.factory(category)
                .is_some_and(|f| f.complete_object().is_some_and(|h| h.type_id == type_id)),
            Denied("NotReady", "finish this building before checking placement")
        );
        Ok(type_id)
    }

    fn preview(&self, type_id: InternedId, cell: Cell) -> Result<BuildingPlacementPreview> {
        let object = self
            .sim
            .interner()
            .object_type(type_id, self.rules)
            .context("placement type")?;
        let (w, h) = object.foundation.dimensions();
        ensure!(
            (0..w).all(|x| (0..h).all(|y| {
                let Some(x) = cell.0.checked_add(x) else {
                    return false;
                };
                let Some(y) = cell.1.checked_add(y) else {
                    return false;
                };
                self.sim.map_cell_in_bounds((x as i16, y as i16)) && self.knows((x, y), true)
            })),
            Denied(
                "UnseenFoundation",
                "the complete footprint must be in sight"
            )
        );
        let preview = production::placement_preview_for_owner_with_overlays(
            self.sim,
            self.rules,
            self.name(),
            self.sim.interner().resolve(type_id),
            cell.0,
            cell.1,
            Some(self.rules.overlay_registry()),
        )
        .context(Denied("UnknownType", "no placement preview"))?;
        ensure!(
            preview.foundation_visible,
            Denied("UnseenFoundation", "the completed building must be visible")
        );
        if let Some(reason) = &preview.reason {
            // Terrain and occupancy share the ordinary red-foundation response.
            // Do not identify the blocker, which could be cloaked.
            bail!(match reason {
                BuildingPlacementError::NotReady =>
                    Denied("NotReady", "finish this building first"),
                BuildingPlacementError::NotBuilding =>
                    Denied("NotBuilding", "only structures use placement"),
                BuildingPlacementError::OutOfBuildArea =>
                    Denied("OutOfBuildArea", "outside construction radius"),
                BuildingPlacementError::BlockedTerrain
                | BuildingPlacementError::OverlapsStructure =>
                    Denied("Blocked", "foundation is obstructed"),
            });
        }
        ensure!(
            preview.valid,
            Denied("CannotPlace", "the game rejected this location")
        );
        Ok(preview)
    }

    pub(super) fn place(&self, p: &Value) -> Result<(Order, Value)> {
        let type_id = self.ready_id(p)?;
        let (rx, ry) = self.cell(&p["cell"])?;
        let q = self.preview(type_id, (rx, ry))?;
        Ok((
            Order::PlaceReadyBuilding { type_id, rx, ry },
            json!({"size":[q.width,q.height]}),
        ))
    }

    pub(super) fn placements(&self, p: &Value) -> Result<Value> {
        let type_id = self.ready_id(p)?;
        let center = match p.get("near") {
            Some(v) => self.cell(v)?,
            None => self
                .sim
                .entities()
                .iter_sorted()
                .filter(|(_, e)| {
                    e.owner() == self.owner
                        && Self::on_map(e)
                        && e.category() == EntityCategory::Structure
                })
                .min_by_key(|(id, e)| {
                    (!self.entity_type(e).is_ok_and(|o| o.construction_yard), *id)
                })
                .map(|(_, e)| (e.position.rx(), e.position.ry()))
                .context("provide near when no building remains")?,
        };
        let radius = number(p, "radius", 0, 16, 9)? as u16;
        let limit = number(p, "limit", 1, 128, 16)? as usize;
        let mut candidates = Vec::new();
        for x in center.0.saturating_sub(radius)..=center.0.saturating_add(radius) {
            for y in center.1.saturating_sub(radius)..=center.1.saturating_add(radius) {
                if self.sim.map_cell_in_bounds((x as i16, y as i16)) {
                    candidates.push((x, y));
                }
            }
        }
        candidates.sort_unstable_by_key(|&(x, y)| {
            (
                x.abs_diff(center.0).pow(2) + y.abs_diff(center.1).pow(2),
                x,
                y,
            )
        });
        let mut checked = 0;
        let mut placements = Vec::new();
        for &cell in &candidates {
            checked += 1;
            if let Ok(q) = self.preview(type_id, cell) {
                placements.push(json!({"cell":cell,"size":[q.width,q.height]}));
                if placements.len() == limit {
                    break;
                }
            }
        }
        Ok(
            json!({"type":self.sim.interner().resolve(type_id),"near":center,"radius":radius,"checked":checked,
            "exhausted":checked==candidates.len(),"placements":placements}),
        )
    }

    pub(super) fn supers(&self) -> Vec<superweapon::SuperWeaponView> {
        superweapon::superweapon_views_for_owner(self.sim, self.rules, &self.owner)
            .into_iter()
            .filter(|s| s.ares_show_cameo)
            .collect()
    }

    // The second Chronosphere click is not a sidebar cameo. The ordinary
    // client follows its active placement marker. Paid pairs instead have
    // an authoritative per-house ticket. Never accept an arbitrary hidden
    // superweapon by name, or serialize a ticket supplied by the caller.
    pub(super) fn follow_up(&self, powers: &[superweapon::SuperWeaponView]) -> Option<InternedId> {
        use vera20k_core::rules::superweapon_type::SuperWeaponKind;
        if let Some(ticket) = self.sim.paid_super_weapon_selection(self.owner) {
            return Some(ticket.destination);
        }
        let sphere = powers.iter().find_map(|sw| {
            self.rules
                .super_weapon(self.sim.interner().resolve(sw.type_id))
                .filter(|ty| ty.kind == SuperWeaponKind::ChronoSphere)
        })?;
        if !self
            .sim
            .super_placement_anims()
            .iter()
            .any(|(house, _)| *house == self.owner)
        {
            return None;
        }
        let name = if self.rules.allows(Policy::GameplaySuperweaponChronoFollowup) {
            superweapon::ares_chrono_warp_for(self.rules, sphere)?
        } else {
            self.rules
                .super_weapon_order
                .get(superweapon::CHRONO_WARP_SELECTION_INDEX)?
                .as_str()
        };
        let warp = self.rules.super_weapon(name)?;
        if warp.kind != SuperWeaponKind::ChronoWarp {
            return None;
        }
        self.sim.interner().get(name)
    }

    pub(super) fn fire_super(&self, p: &Value) -> Result<Order> {
        let name = field(p, "type")?;
        let names = self.sim.interner();
        let powers = self.supers();
        let follow = self
            .follow_up(&powers)
            .filter(|&id| names.resolve(id).eq_ignore_ascii_case(name));
        let sw_type_id = if let Some(dest) = follow {
            dest
        } else {
            ensure!(
                self.sim.paid_super_weapon_selection(self.owner).is_none(),
                Denied(
                    "AwaitingSecondTarget",
                    "supply nextSuper or cancel the paid selection"
                )
            );
            let sw = powers
                .iter()
                .find(|s| names.resolve(s.type_id).eq_ignore_ascii_case(name))
                .context(Denied(
                    "UnavailableSuper",
                    "no such superweapon in this sidebar",
                ))?;
            ensure!(
                sw.can_afford,
                Denied(
                    "InsufficientFunds",
                    "superweapon price exceeds available funds"
                )
            );
            ensure!(
                sw.can_fire && sw.sidebar_enabled() && sw.ares_refusal.is_none(),
                Denied("NotReady", "superweapon has not charged or is blocked")
            );
            sw.type_id
        };
        let ty = self
            .rules
            .super_weapon(names.resolve(sw_type_id))
            .context(Denied("UnavailableSuper", "missing superweapon type"))?;
        let cell = match p.get("cell") {
            Some(c) => self.cell(c)?,
            None if ty.action.is_none() => (0, 0),
            None => bail!(Denied("MissingTarget", "this power needs a cell")),
        };
        // Do not let an uncommitted cursor inspect hidden occupancy.
        // The live receiver rechecks the actual launch in all cases.
        if self.knows(cell, true) {
            ensure!(
                self.sim
                    .super_weapon_target_check(self.rules, self.owner, sw_type_id, cell, false)
                    .is_ok(),
                Denied("IllegalTarget", "superweapon cannot be used here")
            );
        }
        let (target_rx, target_ry) = cell;
        Ok(
            if let Some(selection) = self.sim.paid_super_weapon_selection(self.owner) {
                Order::CompletePaidSuperWeapon {
                    selection,
                    target_rx,
                    target_ry,
                }
            } else if let Some(mut selection) = self
                .sim
                .next_paid_super_weapon_selection(self.rules, self.owner, sw_type_id)
            {
                if let Some(seq) = self
                    .sim
                    .pending_paid_super_weapon_sequence(self.owner, sw_type_id, self.rules)
                {
                    selection.sequence = selection
                        .sequence
                        .max(seq.checked_add(1).context("superweapon sequence limit")?);
                }
                Order::BeginPaidSuperWeapon {
                    selection,
                    target_rx,
                    target_ry,
                }
            } else {
                Order::LaunchSuperWeapon {
                    sw_type_id,
                    target_rx,
                    target_ry,
                }
            },
        )
    }
}
