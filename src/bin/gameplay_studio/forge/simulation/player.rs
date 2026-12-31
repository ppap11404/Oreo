//! Offline player controls. Use the client's visibility, House and input
//! owners, and keep omniscient inspection in sim.*.
use super::*;
use vera20k_core::{
    map::entities::EntityCategory,
    rules::{object_type::ObjectType, ruleset::RuleSet},
    sim::{
        combat::{TargetKind, fire_error::FireError},
        ext_modules::{client_reads, house_ref},
        game_entity::GameEntity,
        intern::InternedId,
        mission::MissionType,
        production::{self, ProductionCategory, ProductionFactoryVisit},
        superweapon,
        world::{
            CellActionQuery, EngineerBuildingAction, EntryBaseAction, EntryClickAction, MoveAction,
            Simulation,
        },
    },
    skirmish_launch::SkirmishLaunchSession,
};

mod commands;
mod seat_references;
pub(super) use seat_references::SeatReferences;
mod economy;
mod observe;
pub(super) use economy::strip;

type Cell = (u16, u16);
const MAX_GROUP: usize = 256;
const MAX_CELLS: usize = 4096;
const COUNTRIES: [&str; 10] = [
    "America",
    "Korea",
    "France",
    "Germany",
    "GreatBritain",
    "Libya",
    "Iraq",
    "Cuba",
    "Russia",
    "Yuri",
];

fn flag(v: &Value, key: &str, default: bool) -> Result<bool> {
    match v.get(key) {
        Some(n) => n
            .as_bool()
            .with_context(|| format!("{key} must be boolean")),
        None => Ok(default),
    }
}

fn country(v: &Value, key: &str, default: LaunchCountry) -> Result<LaunchCountry> {
    if v.get(key).is_none() {
        return Ok(default);
    }
    let name = field(v, key)?;
    let index = COUNTRIES
        .iter()
        .position(|n| n.eq_ignore_ascii_case(name))
        .with_context(|| format!("unknown country in {key}"))?;
    Ok(LaunchCountry::ALL[index])
}

fn positions(p: &Value) -> Result<(u8, u8)> {
    let start = number(p, "start", 0, 29, 0)? as u8;
    let other = number(p, "opponentStart", 0, 29, u64::from(start == 0))? as u8;
    ensure!(start != other, "players cannot share a starting waypoint");
    Ok((start, other))
}

// Reject a mistyped start before the launcher's automatic fallback can
// silently test a different corner of the same map.
pub(super) fn validate_starts(map: &MapFile, p: &Value) -> Result<()> {
    if p.get("start").is_none() && p.get("opponentStart").is_none() {
        return Ok(());
    }
    let (a, b) = positions(p)?;
    let cap = vera20k_core::map::waypoints::skirmish_player_capacity(&map.ini);
    for n in [a, b] {
        ensure!(
            i32::from(n) < cap && map.waypoints.contains_key(&u32::from(n)),
            "map has no player start {n}"
        );
    }
    Ok(())
}

// Opt-in at player.open. Studio scenarios still use exactly the graphical
// launch recipe. A recording includes this validated setup and no private IDs.
pub(super) fn configure(config: &mut SkirmishLaunchSession, p: &Value) -> Result<()> {
    object(
        p,
        "country? opponent? start? opponentStart? difficulty? credits? shortGame? superWeapons? mcvRedeploy? unitCount? techLevel? fogOfWar?",
    )?;
    if p.get("start").is_some() || p.get("opponentStart").is_some() {
        let (a, b) = positions(p)?;
        config.humans[0].slot.start_position = LaunchStartPosition::Position(a);
        config.opponents[0].start_position = LaunchStartPosition::Position(b);
    }
    config.humans[0].slot.country = country(p, "country", LaunchCountry::America)?;
    config.opponents[0].country = country(p, "opponent", LaunchCountry::Yuri)?;
    config.opponents[0].difficulty = match p.get("difficulty") {
        None => AiDifficulty::Normal,
        Some(_) => match field(p, "difficulty")?.to_ascii_lowercase().as_str() {
            "easy" => AiDifficulty::Easy,
            "normal" => AiDifficulty::Normal,
            "hard" => AiDifficulty::Hard,
            _ => bail!("difficulty must be easy, normal or hard"),
        },
    };
    let options = &mut config.options;
    options.starting_credits =
        number(p, "credits", 0, 100_000, options.starting_credits as u64)? as i32;
    options.unit_count = number(p, "unitCount", 0, 10, 0)? as i32;
    options.tech_level = number(p, "techLevel", 1, 10, 10)? as i32;
    options.short_game = flag(p, "shortGame", options.bases)?;
    options.super_weapons = flag(p, "superWeapons", true)?;
    options.mcv_redeploy = flag(p, "mcvRedeploy", true)?;
    options.shroud = true;
    options.fog_of_war = flag(p, "fogOfWar", true)?;
    Ok(())
}

pub(super) fn describe() -> Value {
    json!({
        "scope":"Offline human seat. A trusted host opens the match. Give a bot only player.observe, player.check, player.placeOptions and player.step. Authoring tools remain privileged.",
        "setup":{"map":"map.list ID, preferably project/<name>.map", "battle":{
            "country":"America","opponent":"Yuri","start":0,"opponentStart":1,"difficulty":"normal","credits":10000,"unitCount":0,"techLevel":10,
            "shortGame":true, "superWeapons":true, "mcvRedeploy":true,"fogOfWar":true
        },"sampleOverrides":{"credits":0,"shortGame":false},"countries":COUNTRIES,"difficulty":["easy","normal","hard"]},
        "params":{"actor":"owned live ID","actors":"distinct selectable owned IDs","target":"visible ID","cell":"[x,y] in native map cells",
            "group":"keyboard digit 0..9","type":"rules ID","name":"registered command","plugin":"plugin ID","arg":"signed int32 or an issued, currently visible object handle at a player seat","all":"boolean"},
        "limits":{"credits":[0,100000],"unitCount":[0,10],"techLevel":[1,10],"framesPerStep":10000,"ordersPerStep":32,"groupSize":MAX_GROUP,"areaCells":MAX_CELLS,
            "placeRadius":16,"maxPlacements":128,"maxEntities":1024,"frames":MAX_FRAMES,"orders":MAX_INPUTS},
        "identity":"Use IDs returned by this room's player API. They are not simulation IDs. Re-observe after restoring a checkpoint. Player results omit the project digest.",
        "filters":{"actor":"player entity ID","relation":["self","ally","enemy","neutral"],"type":"rules ID",
            "area":"[x,y,width,height] returns only known map cells, live facts require sight. Also filters entity anchors.",
            "limit":"page size, default 256","after":"pass returned after until null","catalog":"include current build choices, default true"},
        "orders":commands::catalog(),
        "steps":[
            "player.open with map, optional seed and battle options. Advance at least one frame to initialize the match.",
            "player.observe returns owned units, visible contacts, own factories, wallet, power, control groups, supers and HUD data. Group numbers are keyboard digits.",
            "player.check validates each order in the same paused state, without submitting. actor and target must be IDs visible to this player.",
            "player.step optionally sends orders on the first frame. A failed preflight advances nothing. Inspect firstReceipts and resulting state. A command receipt cannot certify a script effect.",
            "produce starts or resumes a queue. A short wallet stalls paid steps. For a completed structure, ask player.placeOptions then place. Mobile products leave automatically.",
            "Author tools can use sim.checkpoint, sim.restore, sim.record and sim.replay on this same room."
        ]
    })
}

#[derive(Debug)]
struct Denied(&'static str, &'static str);
impl std::fmt::Display for Denied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.0, self.1)
    }
}
impl std::error::Error for Denied {}

struct Player<'a> {
    sim: &'a Simulation,
    rules: &'a RuleSet,
    owner: InternedId,
    client: client_reads::ClientView<'a>,
    slots: &'a BTreeMap<String, u8>,
}

impl<'a> Player<'a> {
    fn new(world: &'a HeadlessScenario, slots: &'a BTreeMap<String, u8>) -> Result<Self> {
        let sim = world.sim();
        let owner = sim
            .session()
            .current_house()
            .context("no playable human house")?;
        let index = sim
            .houses()
            .index_of(owner)
            .context("player has no registered house")?;
        Ok(Self {
            sim,
            rules: &world.runtime.resources.rules,
            owner,
            client: client_reads::ClientView::new(
                &world.runtime,
                client_reads::Viewer {
                    house: house_ref(index),
                    spectator: false,
                    sees_whole_map: false,
                },
                client_reads::LocalFacts::default(),
                vera20k_wasm_ext::Source::Mod,
            ),
            slots,
        })
    }

    fn name(&self) -> &str {
        self.sim.interner().resolve(self.owner)
    }
    fn entity_type(&self, e: &GameEntity) -> Result<&'a ObjectType> {
        self.sim
            .interner()
            .object_type(e.type_ref(), self.rules)
            .context(Denied("UnknownType", "unit has no registered rules type"))
    }
    fn on_map(e: &GameEntity) -> bool {
        e.is_active()
            && e.is_alive()
            && !e.in_limbo()
            && !e.passenger_role().is_inside_transport()
            && !e.is_warped_out()
    }
    fn knows(&self, cell: Cell, current: bool) -> bool {
        // The graphical client becomes a spectator after defeat. A bot
        // never gets that map reveal, including the last step response.
        if self.sim.viewer_is_defeated(Some(self.owner)) {
            return false;
        }
        self.sim.fog().shows_objects_to(
            self.owner,
            cell.0,
            cell.1,
            current && self.sim.effective_fog_of_war(Some(self.owner)),
            self.sim.resolved_terrain(),
        )
    }
    fn visible(&self, e: &GameEntity) -> bool {
        if !Self::on_map(e) {
            return false;
        }
        if e.owner() == self.owner {
            return true;
        }
        // A disguised unit is deliberately absent rather than unmasked.
        // Do not return its actual type or a distinguishable rejection.
        let sim = self.sim;
        !sim.viewer_is_defeated(Some(self.owner))
            && client_reads::sees_object(&self.client, e.stable_id() as i64)
            && sim.fog().shows_entity_site(
                self.owner,
                e,
                sim.effective_fog_of_war(Some(self.owner)),
                sim.resolved_terrain(),
            )
            && !sim.fog().is_object_fogged(self.owner, e.stable_id())
            && !e.is_disguised_to(
                self.owner,
                Some(sim.fog()),
                Some(sim.house_alliances()),
                sim.interner(),
            )
            && self.entity_type(e).is_ok_and(|obj| {
                !obj.invisible
                    && !(e.category() == EntityCategory::Structure && obj.invisible_in_game)
            })
    }
    fn actor(&self, id: u64) -> Result<&'a GameEntity> {
        self.sim
            .entities()
            .get(id)
            .filter(|e| e.owner() == self.owner && Self::on_map(e))
            .context(Denied(
                "UnavailableActor",
                "expected an active unit owned by this player",
            ))
    }
    fn target(&self, id: u64) -> Result<&'a GameEntity> {
        self.sim
            .entities()
            .get(id)
            .filter(|e| self.visible(e))
            .context(Denied("UnavailableTarget", "no visible target"))
    }
    fn cell(&self, v: &Value) -> Result<Cell> {
        let c = position(v)?;
        ensure!(
            self.sim.map_cell_in_bounds((c.0 as i16, c.1 as i16)),
            Denied("OutsideMap", "cell is outside this scenario")
        );
        Ok(c)
    }
    fn inspect(
        &self,
        orders: &[Value],
        references: Option<&SeatReferences>,
    ) -> (Value, Vec<CommandEnvelope>, Vec<Value>) {
        let mut decoded = Vec::with_capacity(orders.len());
        let mut batch = Vec::with_capacity(orders.len());
        let mut checks = Vec::with_capacity(orders.len());
        for (index, v) in orders.iter().enumerate() {
            let parsed = references.map_or_else(
                || Ok(v.clone()),
                |r| {
                    if v.get("op").and_then(Value::as_str) == Some("command")
                        && v.get("arg").and_then(Value::as_u64).is_some_and(
                            vera20k_core::sim::vision::ObserverHandles::in_handle_range,
                        )
                    {
                        let plugin = field(v, "plugin")?;
                        let name = field(v, "name")?;
                        let route = self
                            .sim
                            .ext_modules()
                            .gameplay_view()
                            .and_then(|view| view.get(-1, &format!("{plugin}:cmd.{name}")))
                            .and_then(
                                vera20k_core::sim::gameplay_sdk::presentation::CommandRoute::decode,
                            );
                        ensure!(
                            route
                                .is_some_and(|r| r.accepts_object()
                                    && self.slots.get(plugin) == Some(&r.slot)),
                            Denied("ArgumentType", "command does not accept object arguments")
                        );
                    }
                    r.decode_order(v, |id, is_target| {
                        if is_target {
                            self.target(id).is_ok()
                        } else {
                            self.actor(id).is_ok()
                        }
                    })
                },
            );
            checks.push(
                match parsed
                    .and_then(|raw| self.command(&raw).map(|(cmd, advice)| (raw, cmd, advice)))
                {
                    Ok((raw, command, advice)) => {
                        decoded.push(raw);
                        batch.push(command);
                        json!({"index":index,"allowed":true,"advice":advice})
                    }
                    Err(e) => {
                        let code = e
                            .downcast_ref::<Denied>()
                            .map_or("InvalidOrder", |err| err.0);
                        json!({"index":index,"allowed":false,"code":code,"reason":e.to_string()})
                    }
                },
            );
        }
        (
            json!({"ok":batch.len()==orders.len(),"checks":checks}),
            batch,
            decoded,
        )
    }
}

pub(super) fn order(
    scene: &HeadlessScenario,
    slots: &BTreeMap<String, u8>,
    v: &Value,
) -> Result<CommandEnvelope> {
    Player::new(scene, slots)?.command(v).map(|(cmd, _)| cmd)
}

impl Room {
    fn pilot(&self) -> Result<Player<'_>> {
        Player::new(&self.world, &self.recipe.slots)
    }
    pub(super) fn as_player(&self, p: &Value) -> Result<Value> {
        self.pilot()?.observe(self, p, None)
    }

    // Trusted cartography and replay keep simulation IDs. Only player RPCs
    // cross this boundary, and raw orders reach the recorder after validation.
    pub(super) fn player_call(&mut self, method: &str, p: &Value) -> Result<Value> {
        self.run_player(method, p, None)
    }

    pub(super) fn seat_call(&mut self, method: &str, p: &Value) -> Result<Value> {
        let mut refs = std::mem::take(&mut self.references);
        let result = self.run_player(method, p, Some(&mut refs));
        refs.sweep(self.world.sim());
        self.references = refs;
        result
    }

    fn run_player(
        &mut self,
        method: &str,
        p: &Value,
        references: Option<&mut SeatReferences>,
    ) -> Result<Value> {
        match method {
            "player.observe" => return self.pilot()?.observe(self, p, references),
            "player.placeOptions" => return self.pilot()?.placements(p),
            "player.check" | "player.step" => {}
            _ => bail!("unknown player method"),
        }
        let orders = match p.get("orders") {
            Some(v) => v.as_array().context("orders must be an array")?.as_slice(),
            None => &[],
        };
        let check_only = method == "player.check";
        ensure!(
            !check_only || !orders.is_empty(),
            "supply at least one order to check"
        );
        let n = number(p, "frames", 1, 10000, 1)? as u32;
        self.check_run(n, orders)?;
        let (check, batch, decoded) = self.pilot()?.inspect(orders, references.as_deref());
        if check_only {
            return Ok(check);
        }
        let before = self.frame;
        let valid = check["ok"] == true;
        let receipts = if valid && !self.ended {
            self.advance(n, &decoded, &batch)?
        } else {
            Vec::new()
        };
        let rejection = receipts.iter().any(|r| r["applied"] == false);
        let mut out = self.pilot()?.observe(self, &json!({}), references)?;
        out["ok"] = json!(valid && !rejection);
        out["advanced"] = json!(self.frame - before);
        out["requested"] = json!(n);
        out["submitted"] = json!(valid && !orders.is_empty());
        out["checks"] = check["checks"].clone();
        out["firstReceipts"] = json!(receipts);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> SkirmishLaunchSession {
        headless_scenario::battle_session(
            "player.map",
            &[(LaunchCountry::Yuri, AiDifficulty::Hard)],
        )
    }

    #[test]
    fn gameplay_studio_player_battle_defaults_are_machine_readable() -> Result<()> {
        let mut launch = fixture();
        configure(&mut launch, &describe()["setup"]["battle"])?;
        assert!(launch.options.fog_of_war && launch.options.shroud && launch.options.short_game);
        assert_eq!(launch.options.unit_count, 0);
        assert_eq!(launch.options.starting_credits, 10000);
        for (index, country) in COUNTRIES.iter().enumerate() {
            configure(&mut launch, &json!({"country":country,"opponent":country}))?;
            assert_eq!(launch.humans[0].slot.country, LaunchCountry::ALL[index]);
            assert_eq!(launch.opponents[0].country, LaunchCountry::ALL[index]);
        }
        Ok(())
    }

    #[test]
    fn explicit_starts_are_distinct_and_bounded() -> Result<()> {
        let mut config = fixture();
        configure(&mut config, &json!({"start":1}))?;
        assert_eq!(
            config.humans[0].slot.start_position,
            LaunchStartPosition::Position(1)
        );
        assert_eq!(
            config.opponents[0].start_position,
            LaunchStartPosition::Position(0)
        );
        assert!(configure(&mut config, &json!({"start":2,"opponentStart":2})).is_err());
        assert!(configure(&mut config, &json!({"start":30})).is_err());
        Ok(())
    }

    #[test]
    fn gameplay_studio_player_refuses_debug_overrides_and_invalid_battle_parameters() {
        for params in [
            json!({"credits":-1}),
            json!({"unitCount":11}),
            json!({"techLevel":0}),
            json!({"observer":true}),
            json!({"country":"bad"}),
            json!({"shroud":false}),
            json!({"difficulty":1}),
            json!({"superWeapons":"yes"}),
        ] {
            assert!(configure(&mut fixture(), &params).is_err(), "{params}");
        }
    }
}
