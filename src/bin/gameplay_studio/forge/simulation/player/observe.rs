//! Only information available to the active human. No projectiles,
//! spectator scopes, command logs, opponent queues or world digest.
use super::*;

#[derive(Clone, Copy, Debug)]
struct Area {
    x: u16,
    y: u16,
    width: u16,
    height: u16,
}

impl Area {
    fn parse(v: &Value) -> Result<Self> {
        let a = v
            .as_array()
            .filter(|a| a.len() == 4)
            .context("area must be [x,y,width,height]")?;
        let coord = |v: &Value| {
            v.as_u64()
                .filter(|n| *n < 4096)
                .map(|n| n as u16)
                .context("invalid area coordinate")
        };
        let area = Self {
            x: coord(&a[0])?,
            y: coord(&a[1])?,
            width: coord(&a[2])?,
            height: coord(&a[3])?,
        };
        ensure!(
            (1..=MAX_CELLS).contains(&(area.width as usize * area.height as usize))
                && area.x + area.width <= 4096
                && area.y + area.height <= 4096,
            "area must be non-empty and cover at most {MAX_CELLS} map cells"
        );
        Ok(area)
    }

    fn contains(&self, e: &GameEntity) -> bool {
        (self.x..self.x + self.width).contains(&e.position.rx())
            && (self.y..self.y + self.height).contains(&e.position.ry())
    }
}

impl Player<'_> {
    fn relation(&self, e: &GameEntity) -> &'static str {
        if self.owner == e.owner() {
            "self"
        } else if self
            .sim
            .houses()
            .get(&e.owner())
            .is_none_or(|h| h.multiplay_passive())
        {
            "neutral"
        } else if self
            .sim
            .house_alliances()
            .is_allied(self.sim.interner(), self.owner, e.owner())
        {
            "ally"
        } else {
            "enemy"
        }
    }

    fn row(&self, e: &GameEntity) -> Value {
        let sim = self.sim;
        let rules = self.rules;
        let names = sim.interner();
        let id = e.stable_id();
        let obj = self.entity_type(e).ok();
        let mut v = json!({"id":id,"owner":names.resolve(e.owner()),"relation":self.relation(e),
            "type":names.resolve(e.type_ref()),"category":e.category(),"cell":[e.position.rx(),e.position.ry()],
            "health":e.health.current(),"strength":obj.map(|o|o.strength)});
        if e.owner() != self.owner {
            return v;
        }
        let controllable = sim.techno_player_controllable(id, rules);
        let building = e.category() == EntityCategory::Structure;
        let raw = e.control_group();
        let hold = e.passenger_role();
        let group = (0..10).contains(&raw).then(|| (raw + 1) % 10);
        v["control"] = json!({
            "controllable":controllable,"active":sim.local_techno_is_active(id,rules),
            "selected":e.seldom.selection.is_selected(),"selectable":sim.can_select_object(id,rules),"group":group,
            "mission":e.mission.current().known().map(|m|format!("{m:?}")),"missionId":e.mission.current().raw(),
            "deployed":e.is_deployed(),"harvester":e.is_harvester(),"ammo":e.ammo().map(|a|a.current()),
            "passengers":hold.passenger_count(),"occupants":hold.occupants().count(),
            "canUnload":obj.is_some_and(|o|self.unload(e,o).is_ok()),
            "canDeploy":controllable&&obj.is_some_and(|o|self.deploy(e,o).is_ok()),
            "canAttackMove":controllable&&obj.is_some_and(|o|o.can_attack_move())
        });
        if building {
            v["building"] = json!({
                "constructing":e.in_construction_bstate(),"repairing":e.building.repairing.is_on(),
                "primary":sim.production().is_primary_factory(id),"rally":e.rally_cell(),
                "size":obj.map(|o|o.foundation.dimensions()),
                "canRally":obj.is_some_and(|o|o.has_rally_line())&&sim.takes_rally_point(id,self.name(),rules),
                "canRepair":production::can_repair_building(sim.entities(),names,rules,id),
                "canSell":production::can_sell_building(sim,rules,id),
                "canSetPrimary":production::can_select_factory_primary(sim.entities(),names,sim.production(),rules,id)
            });
        }
        v
    }

    fn cells(&self, area: Area) -> Value {
        let mut cells = Vec::new();
        for y in area.y..area.y + area.height {
            for x in area.x..area.x + area.width {
                let c = (x, y);
                if !self.sim.map_cell_in_bounds((x as i16, y as i16)) || !self.knows(c, false) {
                    continue;
                }
                let visible = self.knows(c, true);
                let mut row = json!({"cell":c,"visible":visible});
                if visible {
                    if let Some(t) = self.sim.resolved_terrain().and_then(|t| t.cell(x, y)) {
                        row["terrain"] = json!({"land":t.land_type,"level":t.level,"slope":t.slope_type,
                            "ramp":t.has_ramp,"blocked":t.ground_walk_blocked});
                    }
                    if let Some(grid) = self.sim.overlay_grid() {
                        let overlay = grid.cell(x, y);
                        if let Some(id) = overlay.overlay_id {
                            let registry = self.rules.overlay_registry();
                            row["overlay"] = json!(registry.name(id));
                            if registry.flags(id).is_some_and(|o| o.tiberium) {
                                row["ore"] = json!({"density":overlay.overlay_data});
                            }
                        }
                    }
                }
                cells.push(row);
            }
        }
        Value::Array(cells)
    }

    pub(super) fn observe(
        &self,
        room: &Room,
        p: &Value,
        mut references: Option<&mut SeatReferences>,
    ) -> Result<Value> {
        let area = p.get("area").map(Area::parse).transpose()?;
        let actor = p
            .get("actor")
            .map(|v| item(v.as_u64().context("invalid actor ID")?))
            .transpose()?;
        let ty = p.get("type").map(|_| field(p, "type")).transpose()?;
        let relation = p
            .get("relation")
            .map(|_| field(p, "relation"))
            .transpose()?;
        ensure!(
            matches!(relation, None | Some("self" | "ally" | "enemy" | "neutral")),
            "invalid relation"
        );
        let after = number(p, "after", 0, (1 << 46) - 1, 0)?;
        let limit = number(p, "limit", 1, 1024, 256)? as usize;
        let catalog = flag(p, "catalog", true)?;
        let sim = self.sim;
        // Newly visible units may have earlier simulation IDs than the
        // existing page. Select in the public order, retaining only limit+1.
        let mut page = BTreeMap::new();
        for (id, e) in sim.entities().iter_sorted() {
            if !self.visible(e) {
                continue;
            }
            let key = match references.as_deref_mut() {
                Some(refs) => refs.expose(id)?,
                None => id,
            };
            if key <= after
                || actor.is_some_and(|n| n != key)
                || area.is_some_and(|a| !a.contains(e))
                || ty.is_some_and(|t| !sim.interner().resolve(e.type_ref()).eq_ignore_ascii_case(t))
                || relation.is_some_and(|r| self.relation(e) != r)
            {
                continue;
            }
            page.insert(key, e);
            if page.len() > limit + 1 {
                page.pop_last();
            }
            if references.is_none() && page.len() > limit {
                break;
            }
        }
        let cursor = if page.len() > limit {
            page.pop_last();
            page.last_key_value().map(|(&key, _)| key)
        } else {
            None
        };
        let entities = page
            .into_iter()
            .map(|(key, e)| {
                let mut row = self.row(e);
                row["id"] = json!(key);
                row
            })
            .collect::<Vec<_>>();
        let mut groups = self.groups();
        if let Some(refs) = references.as_deref_mut() {
            for id in groups.iter_mut().flatten() {
                *id = refs.expose(*id)?;
            }
        }
        let (output, drain) = production::power_balance_for_owner(sim, self.rules, self.name());
        let powers = self.supers();
        let next_super = self.follow_up(&powers).map(|id| sim.interner().resolve(id));
        let supers=powers.into_iter().map(|s|json!({
            "type":sim.interner().resolve(s.type_id),"name":s.display_name,"ready":s.is_ready,"online":s.is_online,
            "progress":s.progress,"shots":s.ready_shots,"affordable":s.can_afford,
            "canFire":s.can_fire&&s.can_afford&&s.sidebar_enabled()&&s.ares_refusal.is_none()
        })).collect::<Vec<_>>();
        let hud = sim.ext_modules().gameplay_view();
        let unrestricted = references.is_none();
        let mut entries = hud
            .into_iter()
            .flat_map(|v| v.fields(self.client.frame.viewer.house))
            .filter(|(key, _)| unrestricted || client_reads::public_hud_field(key));
        let mut fields = BTreeMap::new();
        for (key, value) in entries.by_ref().take(1024) {
            let field = match references.as_deref_mut() {
                Some(refs) if client_reads::house_object_field(key) => {
                    if let Ok(id) = u64::try_from(value)
                        && self.target(id).is_ok()
                    {
                        refs.expose(id)? as i64
                    } else {
                        0
                    }
                }
                _ => value,
            };
            fields.insert(key, field);
        }
        let map = &room.world.map.header;
        let mut out = json!({
            "frame":room.frame,"tick":sim.session().tick(),
            "ended":room.ended,"result":sim.ready_outcome_for_owner(self.owner).map(|r|r.kind),
            "pendingResult":sim.houses().get(&self.owner).and_then(|h|h.outcome()).map(|r|r.kind),
            "owner":self.name(),"fogOfWar":sim.effective_fog_of_war(Some(self.owner)),
            "map":{"id":room.recipe.map,"size":[map.width,map.height],"local":[map.local_left,map.local_top,map.local_width,map.local_height]},
            "credits":self.credits(),"power":{"output":output,"drain":drain,"balance":output.saturating_sub(drain)},
            "entities":entities,"after":cursor,"groups":groups,"queue":self.queue(),"superWeapons":supers,
            "nextSuper":next_super,"canCancelSuper":sim.paid_super_weapon_selection(self.owner).is_some(),
            "view":hud.map(|_|fields),"viewTruncated":entries.next().is_some()
        });
        if references.is_none() {
            out["revision"] = json!(room.recipe.revision);
        }
        if catalog {
            out["catalog"] = self.catalog();
        }
        if let Some(a) = area {
            out["cells"] = self.cells(a);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limits_submaps_before_iterating() {
        assert!(Area::parse(&json!([0, 2, 64, 64])).is_ok());
        for invalid in [
            json!([1, 1, 64, 65]),
            json!([1, 2, 0, 3]),
            json!([1, 4095, 2, 2]),
            json!([1, -1, 1, 2]),
            json!([0, 0, 1]),
        ] {
            assert!(Area::parse(&invalid).is_err(), "{invalid}");
        }
    }
}
