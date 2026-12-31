//! One strict vocabulary for player.check, player.step and replay. The
//! wire command still passes through the ordinary frame receiver.
use super::*;
use std::collections::BTreeSet;

fn action_description(op: &str, params: &str, help: &str) -> Value {
    let mut required = Vec::new();
    let mut optional = Vec::new();
    for key in params.split_whitespace() {
        if let Some(name) = key.strip_suffix('?') {
            optional.push(name)
        } else {
            required.push(key)
        }
    }
    json!({"op":op,"params":params,"required":required,"optional":optional,"help":help})
}

macro_rules! actions {
    ($( $variant:ident $name:literal $keys:literal $help:literal ; )+) => {
        #[derive(Clone,Copy,PartialEq,Eq)]
        enum Action { $($variant,)+ }
        fn parse(p:&Value) -> Result<Action> {
            match field(p,"op")? {
                $($name=>{object(p,concat!("op ",$keys))?;Ok(Action::$variant)},)+
                _=>bail!(Denied("UnknownOrder","see player.describe for available orders")),
            }
        }
        pub(super) fn catalog()->Value {
            Value::Array(vec![$(action_description($name,$keys,$help)),+])
        }
    }
}

actions! {
    Select "select" "actors" "Replace selection with owned units. Pass [] to clear.";
    Group "group" "group actors" "Assign selected IDs to keyboard digit 0..9.";
    Recall "recall" "group" "Select surviving members of this digit.";
    Move "move" "actor cell" "Move to a map cell. Shrouded travel depends on the unit.";
    AttackMove "attackMove" "actor cell" "Engage enemies encountered en route.";
    Attack "attack" "actor target" "Attack a visible hostile object.";
    ForceFire "forceFire" "actor cell" "Fire at a visible ground cell.";
    Stop "stop" "actor" "Stop the current order.";
    Guard "guard" "actor" "Guard this area.";
    Scatter "scatter" "actor" "Scatter the actor.";
    Deploy "deploy" "actor" "Deploy an MCV, vehicle or infantry, or toggle a gap generator.";
    Undeploy "undeploy" "actor" "Repack a building that has a mobile form.";
    Harvest "harvest" "actor cell" "Mine a visible ore cell.";
    Enter "enter" "actor target" "Enter a friendly carrier, bunker, dock or grinder, or lift a unit.";
    Unload "unload" "actor" "Disembark passengers or evacuate a garrison.";
    Capture "capture" "actor target" "Engineer action (capture, damage, repair) or spy infiltration.";
    Garrison "garrison" "actor target" "Occupy an admissible building with infantry.";
    Sabotage "sabotage" "actor target" "Send a C4 infantryman to a vulnerable building.";
    Produce "produce" "type" "Queue one product or resume the suspended head.";
    Pause "pause" "type" "Pause the running head of this type.";
    Cancel "cancel" "type all?" "Cancel a queued copy or the active one. all=true cancels every copy.";
    Place "place" "type cell" "Place a completed building at this foundation origin.";
    Rally "rally" "actor cell" "Set a factory rally point.";
    Primary "primary" "actor" "Select a nonprimary factory as primary.";
    Repair "repair" "actor" "Toggle repair on a building.";
    Sell "sell" "actor" "Sell a building.";
    Super "super" "type cell?" "Fire a charged sidebar superweapon or supply the second target in nextSuper. Omit cell only for an untargeted power.";
    CancelSuper "cancelSuper" "" "Cancel a paid two-stage superweapon selection.";
    Command "command" "plugin name actor? cell? target? arg?" "Send an ordinary module command with at most one target. The argument can be an int32 or an issued visible object handle at a player seat.";
    Surrender "surrender" "" "Surrender this offline battle.";
}

fn digit(v: &Value) -> Result<usize> {
    v["group"]
        .as_u64()
        .filter(|&n| n < 10)
        .map(|n| n as usize)
        .context("group must be a digit 0..9")
}

fn id(v: &Value) -> Result<u64> {
    item(v.as_u64().context("expected integer entity ID")?)
}

impl Player<'_> {
    fn selection_ids(&self, p: &Value) -> Result<Vec<u64>> {
        let ids = p["actors"].as_array().context("actors must be an array")?;
        ensure!(ids.len() <= MAX_GROUP, "too many actors");
        let mut seen = BTreeSet::new();
        ids.iter()
            .map(|v| {
                let n = id(v)?;
                self.actor(n)?;
                ensure!(seen.insert(n), "duplicate actor in group");
                ensure!(
                    self.sim.can_select_object(n, self.rules),
                    Denied("NotSelectable", "cannot select this object")
                );
                Ok(n)
            })
            .collect()
    }

    pub(super) fn groups(&self) -> [Vec<u64>; 10] {
        let mut groups = self.sim.projected_control_groups();
        for group in &mut groups {
            group.retain(|&n| self.actor(n).is_ok() && self.sim.can_select_object(n, self.rules));
        }
        groups
    }

    fn extension_command(&self, v: &Value) -> Result<Order> {
        ensure!(
            v.get("cell").is_none() || v.get("target").is_none(),
            "choose at most one target"
        );
        let actor = if let Some(a) = v.get("actor") {
            self.actor(id(a)?)?.stable_id() as i64
        } else {
            0
        };
        let (kind, target) = if let Some(c) = v.get("cell") {
            let (x, y) = self.cell(c)?;
            (1, vera20k_core::sim::ext_modules::client_cell_ref(x, y))
        } else if let Some(t) = v.get("target") {
            (2, self.target(id(t)?)?.stable_id() as i64)
        } else {
            (0, 0)
        };
        let arg = if let Some(n) = v.get("arg") {
            i32::try_from(n.as_i64().context("invalid argument")?)?
        } else {
            0
        };
        let slot = *self
            .slots
            .get(field(v, "plugin")?)
            .context("unknown plugin")?;
        let data = packet(slot, field(v, "name")?, actor, kind, target, arg)
            .context("invalid command name")?;
        Ok(Order::ModuleMessage { source: 0, data })
    }

    pub(super) fn command(&self, p: &Value) -> Result<(CommandEnvelope, Value)> {
        let action = parse(p)?;
        ensure!(
            !self.sim.viewer_is_defeated(Some(self.owner)),
            Denied("Defeated", "a defeated house cannot issue orders")
        );
        let mut advice = Value::Null;
        let command = match action {
            Action::Select => Order::Select {
                entity_ids: self.selection_ids(p)?,
                additive: false,
            },
            Action::Group => {
                let entity_ids = self.selection_ids(p)?;
                ensure!(!entity_ids.is_empty(), "a group needs at least one actor");
                Order::AssignControlGroup {
                    group: ((digit(p)? + 9) % 10) as i32,
                    entity_ids,
                }
            }
            Action::Recall => {
                let entity_ids = std::mem::take(&mut self.groups()[digit(p)?]);
                ensure!(
                    !entity_ids.is_empty(),
                    Denied("EmptyGroup", "no selectable members remain in this group")
                );
                Order::Select {
                    entity_ids,
                    additive: false,
                }
            }
            Action::Command => self.extension_command(p)?,
            Action::Produce => {
                let (cmd, info) = self.produce(p)?;
                advice = info;
                cmd
            }
            Action::Pause => self.pause(p)?,
            Action::Cancel => self.cancel(p)?,
            Action::Place => {
                let (cmd, info) = self.place(p)?;
                advice = info;
                cmd
            }
            Action::Super => self.fire_super(p)?,
            Action::CancelSuper => Order::CancelPaidSuperWeapon {
                selection: self
                    .sim
                    .paid_super_weapon_selection(self.owner)
                    .context(Denied("NoSelection", "no paid superweapon selection"))?,
            },
            Action::Surrender => Order::Destruct,
            _ => self.actor_command(action, p, &mut advice)?,
        };
        ensure!(
            self.sim.can_issue_local_command(&command, self.rules),
            Denied(
                "ControlDenied",
                "the ordinary command lane refused this action"
            )
        );
        Ok((
            CommandEnvelope::new(self.owner, self.sim.session().tick() + 1, command),
            advice,
        ))
    }

    fn actor_command(&self, op: Action, p: &Value, advice: &mut Value) -> Result<Order> {
        use Action::*;
        let sim = self.sim;
        let rules = self.rules;
        let actor = self.actor(id(&p["actor"])?)?;
        let n = actor.stable_id();
        let obj = self.entity_type(actor)?;
        let category = actor.category();
        if matches!(op, Repair | Sell | Primary | Rally | Undeploy) {
            ensure!(
                category == EntityCategory::Structure,
                Denied("NotBuilding", "expected a building")
            );
            return self.building_command(op, p, actor, obj);
        }
        // Occupied civilian buildings can evacuate via self-click even
        // though Techno::IsControllable refuses ordinary movement orders.
        if op == Unload {
            return self.unload(actor, obj);
        }
        ensure!(
            sim.techno_player_controllable(n, rules),
            Denied(
                "NotControllable",
                "player control is disabled for this actor"
            )
        );
        let target = || self.target(id(&p["target"])?);
        let cell = || self.cell(&p["cell"]);
        let hostile = |e: &GameEntity| {
            !sim.house_alliances()
                .is_allied(sim.interner(), self.owner, e.owner())
        };
        let active = || sim.local_techno_is_active(n, rules);
        Ok(match op {
            Stop => Order::Stop { entity_id: n },
            Guard => sim
                .area_guard_key_command(n, rules)
                .context(Denied("CannotGuard", "area guard is not available"))?,
            Scatter => sim
                .scatter_key_command(n, rules)
                .context(Denied("CannotScatter", "scatter is not available"))?,
            Move | AttackMove => {
                ensure!(
                    category != EntityCategory::Structure,
                    Denied("Immobile", "this actor cannot move")
                );
                ensure!(
                    op != AttackMove || obj.can_attack_move(),
                    Denied(
                        "CannotAttackMove",
                        "attack move is disabled or actor has no primary weapon"
                    )
                );
                let clicked = cell()?;
                let (x, y) = if self.knows(clicked, true) {
                    sim.cell_click_destination(self.owner, n, clicked, false, rules)
                        .ok()
                        .flatten()
                        .context(Denied("CannotMove", "no movement destination at this cell"))?
                } else {
                    // Never run the terrain or occupant resolver against unknown
                    // ground from a read-only check, even to return a bool.
                    ensure!(
                        obj.move_to_shroud || self.knows(clicked, false),
                        Denied("Shrouded", "this actor cannot explore shroud")
                    );
                    clicked
                };
                if op == Move {
                    Order::Move {
                        entity_id: n,
                        target_rx: x,
                        target_ry: y,
                    }
                } else {
                    Order::AttackMove {
                        entity_id: n,
                        target: None,
                        destination: Some(TargetKind::Cell(x, y)),
                    }
                }
            }
            Attack => {
                let t = target()?;
                ensure!(
                    hostile(t),
                    Denied("FriendlyTarget", "attack requires a hostile target")
                );
                ensure!(
                    active(),
                    Denied("Inactive", "actor cannot attack in its current state")
                );
                let target = TargetKind::Entity(t.stable_id());
                ensure!(
                    (self.entity_type(t)?.legal_target
                        || sim.fires_at_terrain(n, &target, rules, Some(rules.overlay_registry())))
                        && !sim.selected_warhead_type_immune(rules, n, t.stable_id()),
                    Denied(
                        "IllegalTarget",
                        "target is immune or unavailable for a normal attack"
                    )
                );
                let fire = sim.selected_weapon_fire_error(rules, n, target, true);
                ensure!(
                    fire != FireError::Illegal,
                    Denied("IllegalTarget", "no usable weapon for this target")
                );
                if fire != FireError::Ok {
                    *advice = json!({"fire":format!("{fire:?}")});
                }
                Order::Attack {
                    attacker_id: n,
                    target_id: t.stable_id(),
                }
            }
            ForceFire => {
                let c = cell()?;
                ensure!(
                    self.knows(c, true),
                    Denied("UnseenCell", "ground fire needs a visible cell")
                );
                let fire =
                    sim.selected_weapon_fire_error(rules, n, TargetKind::Cell(c.0, c.1), true);
                ensure!(
                    active() && fire != FireError::Illegal,
                    Denied("IllegalTarget", "no usable ground weapon")
                );
                Order::ForceAttackCell {
                    attacker_id: n,
                    target_rx: c.0,
                    target_ry: c.1,
                }
            }
            Deploy => self.deploy(actor, obj)?,
            Harvest => {
                let c = cell()?;
                ensure!(
                    self.knows(c, true),
                    Denied("UnseenCell", "ore must be visible")
                );
                let q = CellActionQuery {
                    mouse_over: false,
                    shift: false,
                };
                ensure!(
                    actor.is_harvester()
                        && matches!(
                            sim.cell_move_action(self.owner, n, c, q, rules),
                            Ok(MoveAction::Harvest)
                        ),
                    Denied("CannotHarvest", "requires a harvester and mineable ore")
                );
                Order::clicked_mission(n, MissionType::Harvest, TargetKind::Cell(c.0, c.1))
            }
            Enter => {
                let t = target()?.stable_id();
                match sim.entry_click_action_with(
                    &sim.control_projection(),
                    n,
                    t,
                    EntryBaseAction::Select,
                    rules,
                ) {
                    Some(EntryClickAction::Enter) => {
                        Order::clicked_mission(n, MissionType::Enter, TargetKind::Entity(t))
                    }
                    Some(EntryClickAction::Grind) => {
                        Order::clicked_mission(n, MissionType::Eaten, TargetKind::Entity(t))
                    }
                    Some(EntryClickAction::Tote) => Order::MoveToObject {
                        entity_id: n,
                        target_id: t,
                    },
                    _ => bail!(Denied("CannotEnter", "not an available entry or pickup")),
                }
            }
            Capture | Garrison | Sabotage => {
                let t = target()?;
                let tid = t.stable_id();
                let b = self.entity_type(t)?;
                ensure!(
                    category == EntityCategory::Infantry
                        && t.category() == EntityCategory::Structure,
                    Denied("IllegalTarget", "requires infantry and a visible building")
                );
                if op == Sabotage {
                    ensure!(
                        hostile(t)
                            && obj.c4
                            && b.can_c4
                            && !b.invisible_in_game
                            && !b.is_1x1_with_undeploy(),
                        Denied("CannotSabotage", "C4 cannot be used on this target")
                    );
                    Order::PlantC4 {
                        attacker_id: n,
                        target_building_id: tid,
                    }
                } else {
                    if op == Capture {
                        use EngineerBuildingAction as E;
                        let action = sim.engineer_building_action(n, tid, rules);
                        ensure!(
                            matches!(action, Some(E::Capture | E::Damage | E::Repair(_)))
                                || sim.infiltrator_building_action(n, tid, rules),
                            Denied(
                                "CannotCapture",
                                "no engineer action or infiltration available"
                            )
                        );
                        *advice = json!({"action":match action{
                            Some(E::Capture)=>"Capture",Some(E::Damage)=>"Damage",Some(E::Repair(_))=>"Repair",_=>"Infiltrate"
                        }});
                    } else {
                        ensure!(
                            sim.can_dock_occupier_garrison(
                                actor,
                                t,
                                obj,
                                b,
                                t.passenger_role().occupants(),
                                rules
                            ),
                            Denied(
                                "CannotGarrison",
                                "this building cannot admit the infantryman"
                            )
                        );
                    }
                    Order::CaptureBuilding {
                        engineer_id: n,
                        target_building_id: tid,
                    }
                }
            }
            _ => unreachable!("non-actor action"),
        })
    }

    fn building_command(
        &self,
        op: Action,
        p: &Value,
        e: &GameEntity,
        obj: &ObjectType,
    ) -> Result<Order> {
        let sim = self.sim;
        let rules = self.rules;
        let entity_id = e.stable_id();
        Ok(match op {
            Action::Primary => {
                ensure!(
                    production::can_select_factory_primary(
                        sim.entities(),
                        sim.interner(),
                        sim.production(),
                        rules,
                        entity_id
                    ),
                    Denied("CannotSetPrimary", "requires a nonprimary factory")
                );
                Order::TogglePrimaryFactory { entity_id }
            }
            Action::Repair => {
                ensure!(
                    production::can_repair_building(
                        sim.entities(),
                        sim.interner(),
                        rules,
                        entity_id
                    ),
                    Denied("CannotRepair", "building repair is not available")
                );
                Order::ToggleRepair { entity_id }
            }
            Action::Sell => {
                ensure!(
                    production::can_sell_building(sim, rules, entity_id),
                    Denied("CannotSell", "building cannot be sold")
                );
                Order::SellBuilding { entity_id }
            }
            Action::Rally => {
                ensure!(
                    obj.has_rally_line() && sim.takes_rally_point(entity_id, self.name(), rules),
                    Denied(
                        "CannotRally",
                        "requires an active factory with a rally point"
                    )
                );
                let c = self.cell(&p["cell"])?;
                let (rx, ry) = if self.knows(c, true) {
                    sim.factory_rally_cell_input(entity_id, c, rules)
                        .ok()
                        .flatten()
                        .context(Denied("CannotRally", "no rally point here"))?
                } else {
                    c
                };
                Order::SetRally {
                    rx,
                    ry,
                    producer_ids: vec![entity_id],
                }
            }
            Action::Undeploy => {
                ensure!(
                    obj.undeploys_into.is_some()
                        && (!obj.construction_yard
                            || sim.can_redeploy_construction_yard_from_input(e, None)),
                    Denied(
                        "CannotUndeploy",
                        "repacking is disabled or the building has no mobile form"
                    )
                );
                Order::UndeployBuilding { entity_id }
            }
            _ => unreachable!("non-building action"),
        })
    }

    pub(super) fn unload(&self, actor: &GameEntity, obj: &ObjectType) -> Result<Order> {
        let transport_id = actor.stable_id();
        let hold = actor.passenger_role();
        let any = hold.passenger_count() > 0;
        let offered = match actor.category() {
            EntityCategory::Structure => {
                hold.occupants().count() > 0
                    || (obj.infantry_absorb && any)
                    || self.sim.ares_tunnel_offers_unload(transport_id, self.rules)
            }
            EntityCategory::Unit => obj.passengers > 0 && any,
            EntityCategory::Aircraft => any,
            EntityCategory::Infantry => false,
        };
        ensure!(
            offered,
            Denied("EmptyHold", "no passengers or occupants to unload")
        );
        ensure!(
            actor.category() == EntityCategory::Structure
                || (!obj.no_manual_unload()
                    && self
                        .sim
                        .techno_player_controllable(transport_id, self.rules)
                    && (actor.category() != EntityCategory::Unit
                        || self.sim.can_deploy_slash_unload(transport_id, self.rules))),
            Denied("CannotUnload", "passengers cannot disembark here")
        );
        Ok(Order::UnloadPassengers { transport_id })
    }

    pub(super) fn deploy(&self, actor: &GameEntity, obj: &ObjectType) -> Result<Order> {
        let entity_id = actor.stable_id();
        if actor.category() == EntityCategory::Structure
            && self.sim.gap_generator_self_action(entity_id, self.rules) == Some(true)
        {
            return Ok(Order::UnloadPassengers {
                transport_id: entity_id,
            });
        }
        if actor.category() == EntityCategory::Infantry && obj.deploy_fire {
            return Ok(Order::ToggleInfantryDeploy { entity_id });
        }
        ensure!(
            actor.category() == EntityCategory::Unit
                && (obj.deploys_into.is_some()
                    || obj.is_simple_deployer
                    || obj.deploy_fire
                    || actor.bunker.link().installed_in().is_some()),
            Denied("CannotDeploy", "no self-deploy action")
        );
        ensure!(
            self.sim.can_deploy_slash_unload(entity_id, self.rules)
                && !self.sim.unit_self_deploy_site_refused(
                    entity_id,
                    self.rules,
                    Some(self.rules.overlay_registry())
                ),
            Denied("DeploymentBlocked", "the actor cannot deploy at this site")
        );
        Ok(Order::DeployMcv { entity_id })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gameplay_studio_player_schema_matches_strict_order_parser() {
        let mut names = BTreeSet::new();
        let schema = catalog();
        for row in schema.as_array().unwrap() {
            let name = row["op"].as_str().unwrap();
            assert!(names.insert(name), "duplicate order {name}");
            let mut payload = json!({"op":name});
            for k in row["required"].as_array().unwrap() {
                payload[k.as_str().unwrap()] = Value::Null;
            }
            assert!(parse(&payload).is_ok(), "required fields of {name}");
            for k in row["optional"].as_array().unwrap() {
                payload[k.as_str().unwrap()] = Value::Null;
            }
            assert!(parse(&payload).is_ok(), "optional fields of {name}");
            payload["owner"] = json!("Other");
            assert!(parse(&payload).is_err(), "owner override for {name}");
        }
        assert!(parse(&json!({"op":"attack","actor":1})).is_err());
        assert!(parse(&json!({"op":"setCredits","amount":1000})).is_err());
    }
}
