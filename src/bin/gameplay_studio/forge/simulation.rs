//! A private, paused-by-default world. The ordinary frame lane, resolved
//! launch, rules, module loader, commands and gameplay VM are all production
//! code. No render loop or client transports are needed.
mod cartography;
mod player;
mod probe;
pub(super) use cartography::playability;
mod replay;
use super::*;
use player::order;
use scenario::Trial;
use std::{collections::VecDeque, time::Instant};
use vera20k_core::{
    headless_scenario::{self, HeadlessScenario, SIM_TICK_MS},
    map::map_file::MapFile,
    sim::{
        command::{Command as Order, CommandEnvelope},
        gameplay_sdk::{Project, presentation::packet},
        projectile::ProjectileTarget,
        world::{FrameEffects, ObservedEvent, TickLane},
    },
    skirmish_launch::{AiDifficulty, LaunchCountry, LaunchStartPosition},
    util::config::GameConfig,
};

const MAX_FRAMES: u32 = 100_000;
const EVENTS: usize = 4096;
const MAX_INPUTS: usize = 8192;
const CHECKPOINTS: usize = 8;

pub(super) fn data_dir(ws: &Workspace, data: Option<&Path>) -> Result<PathBuf> {
    if let Some(dir) = data {
        ensure!(plain(dir)?.is_dir(), "--data must name an installation");
        return Ok(dir.canonicalize()?);
    }
    let exe = ws
        .game
        .as_deref()
        .context("set --data or select a game with config.toml")?;
    Ok(
        GameConfig::load_from(exe.parent().context("game folder")?, exe)?
            .paths
            .ra2_dir
            .canonicalize()?,
    )
}

struct Recipe {
    _dir: tempfile::TempDir,
    setup: Value,
    project: PathBuf,
    path: String,
    data: PathBuf,
    slots: BTreeMap<String, u8>,
    map: String,
    sample: bool,
    seed: u32,
    revision: String,
    map_digest: String,
    case: Option<Trial>,
}

impl Recipe {
    fn prepare(ws: &Workspace, data: &Path, params: &Value) -> Result<Self> {
        let mut doc = Document::read(&ws.root)?;
        let image = content::Image::read(ws)?;
        let revision = image.revision();
        for (key, bytes) in &doc.files {
            let path = key.to_str().context("bad role path")?.replace('\\', "/");
            ensure!(
                image
                    .files
                    .get(&path)
                    .is_some_and(|raw| raw.as_ref() == bytes),
                "conflict: inconsistent project snapshots"
            )
        }
        if let Some(expected) = params.get("base") {
            ensure!(expected == revision.as_str(), "conflict: changed project")
        }
        if let Some(draft) = params.get("draft") {
            doc.apply(serde_json::from_value(draft.clone())?)?;
        }
        let case = params
            .get("scenario")
            .map(|source| {
                if let Some(name) = source.as_str() {
                    let name = content::name(name)?;
                    Trial::parse(image.text(&format!("Scenarios/{name}"))?.as_bytes())
                } else {
                    Trial::parse(&serde_json::to_vec(source)?)
                }
            })
            .transpose()?;
        let (map, seed) = if let Some(plan) = case.as_ref() {
            ensure!(
                params.get("map").is_none() && params.get("seed").is_none(),
                "scenario specifies map and seed"
            );
            ws.staged_check(&doc)?;
            plan.instrument(&mut doc)?;
            (plan.map.clone(), plan.seed)
        } else {
            (
                field(params, "map")?.to_owned(),
                number(params, "seed", 1, i32::MAX as u64, 1592590337)? as u32,
            )
        };
        let bytes = if let Some(name) = map.strip_prefix("project/") {
            let raw = image
                .files
                .get(&format!("Maps/{name}"))
                .context("map is absent from project snapshot")?;
            ensure!(raw.len() <= 16 << 20, "map exceeds limit");
            raw.to_vec()
        } else {
            ws.map_bytes(&map)?
        };
        let directory = ws.validation_dir(&std::env::temp_dir())?;
        let project = directory.path().join("Project");
        for (k, b) in &doc.files {
            put_file(&project, k, b)?;
        }
        for f in ws.extra(&doc, true)? {
            if !doc.files.contains_key(&f) && !f.starts_with("Maps") {
                let k = f.to_str().context("invalid asset path")?.replace('\\', "/");
                put_file(
                    &project,
                    &f,
                    image.files.get(&k).context("asset absent from snapshot")?,
                )?;
            }
        }
        let file = Path::new("forge.map");
        put_file(directory.path(), file, &bytes)?;
        let path = directory
            .path()
            .join(file)
            .into_os_string()
            .into_string()
            .map_err(|_| anyhow!("UTF-8 path required"))?;
        validate_directory(&project).map_err(anyhow::Error::msg)?;
        let plugins = Project::read(&project).map_err(anyhow::Error::msg)?.plugins;
        let slots = plugins
            .into_iter()
            .enumerate()
            .map(|(i, v)| (v.id, (i + 1) as u8))
            .collect();
        ensure!(
            content::Image::read(ws)?.revision() == revision,
            "conflict: project changed while staging"
        );
        Ok(Self {
            _dir: directory,
            setup: params.clone(),
            project,
            path,
            data: data.to_owned(),
            slots,
            map,
            sample: bytes == preview::SAMPLE,
            seed,
            revision,
            map_digest: sha256_hex(&bytes),
            case,
        })
    }
    fn start_observed(
        &self,
        probe: Option<&mut headless_scenario::RuleObservation>,
    ) -> Result<HeadlessScenario> {
        let mut config = headless_scenario::battle_session(
            &self.path,
            &[(LaunchCountry::Yuri, AiDifficulty::Hard)],
        );
        config.humans[0].name = "Pilot".into();
        config.humans[0].slot.start_position = LaunchStartPosition::Position(0);
        config.opponents[0].start_position = LaunchStartPosition::Position(1);
        config.opponents[0].color_index = 3;
        config.options.unit_count = 0;
        config.options.bases = !self.sample;
        config.options.starting_credits = if self.sample { 0 } else { 10000 };
        config.options.short_game = false;
        config.options.game_speed = 2;
        config.options.crates = false;
        // Match the spawner's explicit defaults, including its silent switches.
        config.options.build_off_ally = false;
        config.options.ally_change_allowed = false;
        config.options.default_ai_difficulty = 1;
        config.options.super_weapons = false;
        if let Some(battle) = self.setup.get("battle") {
            ensure!(
                self.case.is_none(),
                "battle and scenario cannot be combined"
            );
            player::configure(&mut config, battle)?;
        }
        let validate = |map: &MapFile| {
            player::validate_starts(map, &self.setup["battle"]).map_err(|e| e.to_string())?;
            if !(map.waypoints.contains_key(&0) && map.waypoints.contains_key(&1)) {
                return Err("need starting waypoints 0 and 1".to_string());
            }
            Ok(())
        };
        let mut session = headless_scenario::load_with_mod_folder_checked(
            &self.data,
            &self.path,
            self.seed,
            config,
            &self.project,
            headless_scenario::ScenarioInspection {
                rules: probe,
                check_map: &validate,
            },
        )
        .map_err(anyhow::Error::msg)?;
        vera20k_core::sim::runtime::configure_match_execution(&mut session.runtime.simulation);
        Ok(session)
    }
}

#[derive(Clone)]
struct Mark {
    references: player::SeatReferences,
    frame: u32,
    hash: u64,
    commands: BTreeMap<u32, std::sync::Arc<[Value]>>,
    subjects: Value,
    metrics: Value,
}
pub(super) struct Room {
    references: player::SeatReferences,
    pub(super) task: jobs::Task,
    recipe: Recipe,
    world: HeadlessScenario,
    frame: u32,
    commands: BTreeMap<u32, std::sync::Arc<[Value]>>,
    marks: BTreeMap<String, Mark>,
    events: VecDeque<Value>,
    history: probe::History,
    sources: headless_scenario::RuleObservation,
    dropped: u64,
    event_hash: [u8; 32],
    seen: u64,
    omitted: u64,
    receipt: Vec<Value>,
    peak_us: u64,
    elapsed_us: u64,
    failed: Option<String>,
    trace_writes: u64,
    ended: bool,
    record: bool,
}

fn item(n: u64) -> Result<u64> {
    ensure!(n > 0 && n < (1 << 46), "invalid entity ID");
    Ok(n)
}
fn position(v: &Value) -> Result<(u16, u16)> {
    let xy = v
        .as_array()
        .filter(|v| v.len() == 2)
        .context("expected [x,y]")?;
    let coord = |v: &Value| {
        v.as_u64()
            .filter(|n| *n < 4096)
            .context("invalid cell")
            .map(|n| n as u16)
    };
    Ok((coord(&xy[0])?, coord(&xy[1])?))
}
fn event(scene: &HeadlessScenario, n: u32, e: ObservedEvent) -> Value {
    let rules = &scene.runtime.resources.rules;
    let kind = vera20k_wasm_ext::event_kind_name(e.kind).unwrap_or(match e.kind {
        vera20k_wasm_ext::triggers::EVENT_PRODUCTION_COMPLETE => "ProductionComplete",
        _ => "Event",
    });
    let warhead = if kind == "TakeDamage" || kind == "FatalDamage" {
        e.id
    } else {
        e.warhead
    };
    let warhead = u32::try_from(warhead)
        .ok()
        .and_then(|i| rules.warhead_at(i))
        .map(|w| w.id.as_str());
    let weapon = u32::try_from(e.weapon)
        .ok()
        .and_then(|i| rules.weapon_at(i))
        .map(|w| w.id.as_str());
    let mut row = json!({"frame":n,"kind":kind,"event":e.kind,"subject":e.subject,"other":e.other,
        "projectile":e.projectile,"cell":e.cell,"id":e.id,"weapon":weapon,"warhead":warhead,
        "value":e.value,"value2":e.value2});
    vera20k_core::sim::gameplay_sdk::notifications::add_observed_fields(&mut row, &e);
    row
}

/// Both public subscription spellings select the one underlying record.
/// SDK callback trace rows keep their separate "sdk" name.
fn event_filter(name: &str) -> &str {
    match name {
        "OnShieldBroken" | "vera.ShieldBroken" => "ShieldBroken",
        other => other,
    }
}

impl Room {
    pub fn open(ws: &Workspace, data: &Path, p: &Value) -> Result<Self> {
        let recipe = Recipe::prepare(ws, data, p)?;
        let record = match p.get("trace") {
            Some(x) => x.as_bool().context("expected boolean trace")?,
            None => true,
        };
        let mut sources = headless_scenario::RuleObservation::default();
        let world = recipe.start_observed(record.then_some(&mut sources))?;
        Ok(Self {
            references: player::SeatReferences::default(),
            task: ws.task.clone(),
            sources,
            recipe,
            world,
            frame: 0,
            commands: BTreeMap::new(),
            marks: BTreeMap::new(),
            events: VecDeque::new(),
            history: probe::History::default(),
            dropped: 0,
            event_hash: [0; 32],
            seen: 0,
            omitted: 0,
            receipt: Vec::new(),
            elapsed_us: 0,
            peak_us: 0,
            failed: None,
            trace_writes: 0,
            ended: false,
            record,
        })
    }
    fn raw_event(&mut self, evt: Value) {
        let mut sha = Sha256::new();
        sha.update(&self.event_hash);
        sha.update(evt.to_string().as_bytes());
        self.event_hash = sha.finalize();
        self.seen += 1;
        self.history_event(&evt);
        if self.events.len() >= EVENTS {
            self.events.pop_front();
            self.dropped += 1;
        }
        self.events.push_back(evt);
    }
    fn tick(&mut self, cmd: &[CommandEnvelope], orders: &[Value]) -> Result<()> {
        ensure!(self.frame < MAX_FRAMES, "frame limit");
        ensure!(
            self.failed.is_none(),
            "simulation ended, restore or start over"
        );
        let mut observed = probe::Capture::default();
        // The ordinary offline queue carries semantic envelopes. A native
        // record listener does not receive them. Match each submitted slot
        // once, even if two orders are identical or a receiver refuses one.
        let mut receipts = vec![None; cmd.len()];
        let mut observe =
            |actual: &CommandEnvelope,
             outcome: Result<(), vera20k_core::sim::command::CommandRefusal>| {
                if let Some((index, _)) = cmd
                    .iter()
                    .enumerate()
                    .find(|(i, c)| receipts[*i].is_none() && *c == actual)
                {
                    receipts[index] = Some(
                        json!({"index":index,"tick":actual.execute_tick,"observed":true,
                    "applied":outcome.is_ok(),"reason":outcome.err().map(|e|format!("{e:?}"))}),
                    );
                }
            };
        let strip = player::strip(self.world.sim());
        let mut effects = FrameEffects::empty().with_production_strip(&strip);
        if !cmd.is_empty() {
            effects = effects.with_local_order_observer(&mut observe);
        }
        if self.record {
            effects = effects.with_event_observer(&mut observed);
        }
        let before = Instant::now();
        ensure!(!self.ended, "match already ended");
        let output = match self.world.runtime.advance_frame(
            cmd,
            SIM_TICK_MS,
            TickLane::Ordinary,
            &mut effects,
        ) {
            Ok(step) => step,
            Err(e) => {
                self.failed = Some(e.to_string());
                bail!("frame failed: {e}")
            }
        };
        if output.network_waiting
            || output.trigger_movie_waiting
            || output.outcome_waiting
            || output.network_failure.is_some()
        {
            self.failed = Some("offline simulation requires a client continuation".to_owned());
            bail!("simulation suspended without committing, see sim.status")
        }
        self.ended = !output.tick.frame_committed;
        let elapsed = before.elapsed().as_micros() as u64;
        self.elapsed_us += elapsed;
        self.peak_us = self.peak_us.max(elapsed);
        self.frame += u32::from(output.tick.frame_committed);
        self.dropped += observed.skipped;
        self.omitted += observed.skipped;
        self.receipt = receipts
            .into_iter()
            .enumerate()
            .map(|(index, v)| {
                v.unwrap_or_else(|| {
                    json!({"index":index,"tick":cmd[index].execute_tick,
                "observed":false,"applied":null,"reason":"no receiver outcome in issue frame"})
                })
            })
            .collect();
        if self.record {
            self.record_events(observed, orders);
        }
        let ext = self.world.sim().ext_modules();
        let disabled = ext.status().into_iter().find_map(|(_, why)| why);
        if let Some(why) = disabled {
            self.failed = Some(why.clone());
            bail!("module suspended on frame {}: {why}", self.frame)
        }
        if let Some(view) = ext.gameplay_view() {
            if view.fault_count() > 0 {
                let why = format!(
                    "plugin fault on frame {}: {:?}",
                    self.frame,
                    view.faults().collect::<Vec<_>>()
                );
                self.failed = Some(why.clone());
                bail!("{why}")
            }
            if self.record {
                let writes = view.trace_writes();
                let delta = writes
                    .checked_sub(self.trace_writes)
                    .context("trace counter reset")?;
                self.trace_writes = writes;
                let messages = view.trace();
                let retained = (messages.len() as u64).min(delta);
                let skipped = delta - retained;
                self.dropped += skipped;
                self.omitted += skipped;
                let new = messages
                    .rev()
                    .take(retained as usize)
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                for text in new.into_iter().rev() {
                    self.raw_event(json!({"frame":self.frame,"kind":"sdk","record":text,
                        "subject":text.split_whitespace().last().and_then(|k|k.parse::<u64>().ok())}));
                }
            }
        }
        if self.record {
            self.history.published(&self.world);
        }
        Ok(())
    }
    fn check_run(&self, n: u32, orders: &[Value]) -> Result<()> {
        ensure!(
            self.failed.is_none(),
            "simulation failed, restore a checkpoint or start over"
        );
        if self.ended {
            ensure!(
                orders.is_empty(),
                "match ended, restore or start another session before submitting orders"
            );
            return Ok(());
        }
        ensure!((1..=MAX_FRAMES - self.frame).contains(&n), "frame limit");
        ensure!(orders.len() <= 32, "at most 32 orders per tick");
        if !orders.is_empty() {
            ensure!(
                self.commands.values().map(|v| v.len()).sum::<usize>() + orders.len() <= MAX_INPUTS,
                "session input limit"
            );
        }
        Ok(())
    }

    pub fn run(&mut self, n: u32, orders: &[Value]) -> Result<Vec<Value>> {
        self.check_run(n, orders)?;
        if self.ended {
            return Ok(Vec::new());
        }
        let cmds = orders
            .iter()
            .map(|v| order(&self.world, &self.recipe.slots, v))
            .collect::<Result<Vec<_>>>()?;
        self.advance(n, orders, &cmds)
    }

    fn advance(
        &mut self,
        n: u32,
        orders: &[Value],
        cmds: &[CommandEnvelope],
    ) -> Result<Vec<Value>> {
        debug_assert_eq!(orders.len(), cmds.len());
        // Replays and assertion runners often advance one tick at a time.
        if self.frame.is_multiple_of(128) {
            self.task.check_cancel()?;
        }
        if !cmds.is_empty() {
            self.commands.insert(self.frame + 1, orders.into());
        }
        self.tick(cmds, orders)?;
        let first_receipts = self.receipt.clone();
        let mut last_progress = Instant::now();
        for advanced in 1..n {
            if self.ended {
                break;
            }
            if advanced.is_multiple_of(128) {
                if last_progress.elapsed().as_millis() >= 245 {
                    self.task
                        .progress("simulation", advanced as usize, n as usize)?;
                    last_progress = Instant::now();
                } else {
                    self.task.check_cancel()?;
                }
            }
            self.tick(&[], &[])?;
        }
        Ok(first_receipts)
    }
    fn rows(&self, filter: &Value) -> Result<Value> {
        let after = number(filter, "after", 0, u64::MAX, 0)?;
        let limit = number(filter, "limit", 1, 2048, 256)? as usize;
        let entity = number(filter, "entity", 0, (1 << 46) - 1, 0)?;
        let sim = self.world.sim();
        let names = sim.interner();
        let mut rows = Vec::new();
        let mut next = None;
        let mut last = 0;
        let ty = filter
            .get("type")
            .map(|x| x.as_str().context("type must be a string"))
            .transpose()?;
        let owner = filter
            .get("owner")
            .map(|x| x.as_str().context("owner must be a string"))
            .transpose()?;
        for (id, e) in sim.entities().iter_sorted() {
            if id <= after || (entity > 0 && entity != id) {
                continue;
            }
            let name = names.resolve(e.type_ref());
            let house = names.resolve(e.owner());
            if ty.is_some_and(|t| t != name) || owner.is_some_and(|t| t != house) {
                continue;
            }
            if rows.len() == limit {
                next = Some(last);
                break;
            }
            last = id;
            rows.push(json!({"id":id,"owner":house,"type":name,"alive":e.is_alive(),"active":e.is_active(),
                "cell":[e.position.rx(),e.position.ry()],"health":e.health.current(),
                "mission":e.mission.current().raw()}));
        }
        let mut shots = Vec::new();
        for (_, q) in sim.projectiles().iter().take(1024) {
            let to = match q.target() {
                ProjectileTarget::Entity(id) => Some(id),
                _ => None,
            };
            let pos = q.position();
            shots.push(json!({"id":q.id(),"source":q.source_id(),"target":to,"position":[pos.x,pos.y,pos.z],
                "warhead":names.resolve(q.payload().warhead),"damage":q.payload().base_damage,
                "weapon":q.payload().installed_weapon().map(|i|names.resolve(i))}));
        }
        let view = sim.ext_modules().gameplay_view();
        let published = |scope| {
            let mut entries = view.into_iter().flat_map(|v| v.fields(scope));
            let fields = entries.by_ref().take(1024).collect::<BTreeMap<_, _>>();
            (view.map(|_| fields), entries.next().is_some())
        };
        let houses = sim
            .houses()
            .order()
            .iter()
            .enumerate()
            .filter_map(|(index, id)| {
                let h = sim.houses().get(id)?;
                let reference = vera20k_core::sim::ext_modules::house_ref(index);
                let (fields, truncated) = published(reference);
                Some(
                    json!({"index":index,"ref":reference,"owner":names.resolve(*id),
                "human":h.is_human(),"defeated":h.is_defeated(),"money":h.economy().credits(),
                "view":fields,"viewTruncated":truncated}),
                )
            })
            .collect::<Vec<_>>();
        let scope = entity as i64;
        let (fields, truncated) = published(scope);
        Ok(
            json!({"entities":rows,"after":next,"houses":houses,"projectiles":shots,
            "projectileCount":sim.projectiles().len(),"scope":scope,"view":fields,"viewTruncated":truncated}),
        )
    }

    pub fn status(&self) -> Value {
        let sim = self.world.sim();
        let metrics = sim
            .ext_modules()
            .gameplay_view()
            .map(|v| v.fields(-1).take(2048).collect::<BTreeMap<_, _>>());
        let rng = sim.rng_views();
        json!({"frame":self.frame,"tick":sim.session().tick(),
            "scenarioCursor":[rng.scenario.index_a,rng.scenario.index_b],"binaryFrame":sim.session().binary_frame(),"paused":true,"error":self.failed,"ended":self.ended,"score":sim.terminal_score_snapshot(),
            "map":self.recipe.map,"mapDigest":self.recipe.map_digest,"seed":self.recipe.seed,
            "revision":self.recipe.revision,"recording":self.record,"eventsOmitted":self.omitted,"eventHash":digest_hex(self.event_hash),"hash":format!("{:016x}",sim.state_hash()),
            "entities":sim.entities().values().len(),"projectiles":sim.projectiles().len(),
            "checkpoints":self.marks.keys().collect::<Vec<_>>(),"plugins":self.recipe.slots,"profile":metrics,
            "timing":{"simulationUs":self.elapsed_us,"peakFrameUs":self.peak_us},"lastReceipts":self.receipt})
    }
    fn mark(&mut self, key: &str) -> Result<Value> {
        ensure!(
            self.failed.is_none(),
            "cannot checkpoint a failed simulation"
        );
        content::name(key)?;
        ensure!(
            !self.marks.contains_key(key) && self.marks.len() < CHECKPOINTS,
            "checkpoint exists or limit reached"
        );
        let subjects = self.rows(&json!({"limit":2048}))?;
        let hash = self.world.sim().state_hash();
        self.marks.insert(
            key.into(),
            Mark {
                references: self.references.clone(),
                frame: self.frame,
                hash,
                commands: self.commands.clone(),
                subjects,
                metrics: self.status(),
            },
        );
        Ok(
            json!({"name":key,"frame":self.frame,"hash":format!("{hash:016x}"),"method":"verified replay"}),
        )
    }
    fn restore(&mut self, key: &str) -> Result<Value> {
        let mark = self.marks.get(key).context("missing checkpoint")?.clone();
        // Never deserialize a foreign world or duplicate resource ownership.
        // Replay the pinned mod/map and commands in a fresh simulation. Verify
        // BEFORE swapping; a diverging branch can't destroy the live one.
        let mut sources = headless_scenario::RuleObservation::default();
        let fresh = self
            .recipe
            .start_observed(self.record.then_some(&mut sources))?;
        let original = std::mem::replace(&mut self.world, fresh);
        let original_frame = std::mem::take(&mut self.frame);
        let originally_ended = std::mem::take(&mut self.ended);
        let events = std::mem::take(&mut self.events);
        let observations = std::mem::take(&mut self.history);
        let trace = std::mem::take(&mut self.trace_writes);
        let receipt = std::mem::take(&mut self.receipt);
        let failed = self.failed.take();
        let dropped = std::mem::take(&mut self.dropped);
        let history = (
            std::mem::take(&mut self.seen),
            std::mem::take(&mut self.event_hash),
            std::mem::take(&mut self.omitted),
        );
        let peak = std::mem::take(&mut self.peak_us);
        let elapsed = std::mem::take(&mut self.elapsed_us);
        let replay = (|| -> Result<()> {
            // A win/loss consumes the final order but has no committed tick.
            let ending = mark.metrics["ended"] == true;
            for frame in 1..=mark.frame + u32::from(ending) {
                if frame.is_multiple_of(128) {
                    self.task.check_cancel()?;
                }
                let orders = mark
                    .commands
                    .get(&frame)
                    .map(AsRef::as_ref)
                    .unwrap_or_default();
                let cmds = orders
                    .iter()
                    .map(|v| order(&self.world, &self.recipe.slots, v))
                    .collect::<Result<Vec<_>>>()?;
                self.tick(&cmds, orders)?;
            }
            ensure!(
                self.ended == ending
                    && self.frame == mark.frame
                    && self.world.sim().state_hash() == mark.hash,
                "checkpoint hash mismatch"
            );
            ensure!(
                mark.metrics["eventHash"] == digest_hex(self.event_hash)
                    && mark.metrics["eventsOmitted"] == self.omitted,
                "checkpoint event mismatch"
            );
            ensure!(
                self.rows(&json!({"limit":2048}))? == mark.subjects,
                "checkpoint entity mismatch"
            );
            Ok(())
        })();
        if let Err(e) = replay {
            self.world = original;
            self.frame = original_frame;
            self.ended = originally_ended;
            self.events = events;
            self.history = observations;
            self.trace_writes = trace;
            self.receipt = receipt;
            self.failed = failed;
            self.dropped = dropped;
            (self.seen, self.event_hash, self.omitted) = history;
            self.elapsed_us = elapsed;
            self.peak_us = peak;
            return Err(e);
        }
        self.sources = sources;
        self.commands = mark.commands;
        self.references.restore(mark.references);
        Ok(self.status())
    }
    fn difference(&self, key: &str) -> Result<Value> {
        let mark = self.marks.get(key).context("missing checkpoint")?;
        let current = self.rows(&json!({"limit":2048}))?;
        fn keyed(v: &Value) -> BTreeMap<u64, &Value> {
            v["entities"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| (row["id"].as_u64().unwrap(), row))
                .collect()
        }
        let a = keyed(&mark.subjects);
        let b = keyed(&current);
        let ids = a.keys().chain(b.keys()).collect::<BTreeSet<_>>();
        let changes = ids
            .into_iter()
            .filter(|k| a.get(k) != b.get(k))
            .map(|id| json!({"id":id,"before":a.get(id),"after":b.get(id)}))
            .collect::<Vec<_>>();
        let now = self.status();
        Ok(
            json!({"checkpoint":key,"equal":mark.hash==self.world.sim().state_hash(),
            "from":mark.metrics,"to":now,"changed":changes,
            "truncated":!current["after"].is_null() || !mark.subjects["after"].is_null(),
            "houseChanges":(current["houses"]!=mark.subjects["houses"]).then(||json!([mark.subjects["houses"],current["houses"]]))}),
        )
    }
    pub(super) fn events(&self, p: &Value) -> Result<Value> {
        let after = number(p, "after", 0, MAX_FRAMES.into(), 0)?;
        let limit = number(p, "limit", 1, EVENTS as u64, 128)? as usize;
        let subject = number(p, "entity", 0, (1 << 46) - 1, 0)?;
        let kind = p
            .get("kind")
            .map(|s| s.as_str().context("expected event name"))
            .transpose()?
            .map(event_filter);
        let mut events = self
            .events
            .iter()
            .rev()
            .filter(|e| {
                (p.get("after").is_none() || e["frame"].as_u64().is_some_and(|f| f > after))
                    && kind.is_none_or(|k| e["kind"] == k)
                    && (subject == 0 || e["subject"] == subject || e["other"] == subject)
            })
            .take(limit + 1)
            .collect::<Vec<_>>();
        let limited = events.len() > limit;
        events.truncate(limit);
        events.reverse();
        Ok(
            json!({"frame":self.frame,"events":events,"limited":limited,"dropped":self.dropped,"enabled":self.record,"streamHash":digest_hex(self.event_hash),"observed":self.seen,"omitted":self.omitted,"evicted":self.dropped-self.omitted}),
        )
    }
    pub fn verdict(&self) -> Result<Value> {
        let case = self
            .recipe
            .case
            .as_ref()
            .context("no scenario in this match")?;
        let prefix = format!("{}:trial.", case.plugin);
        let view = self
            .world
            .sim()
            .ext_modules()
            .gameplay_view()
            .context("missing SDK observations")?;
        let samples: BTreeMap<_, _> = view
            .fields(0)
            .filter_map(|(k, n)| k.strip_prefix(&prefix).map(|k| (k, n)))
            .collect();
        let samples = json!(samples);
        let (actions, assertions, passed) = case.verdict(&samples);
        let ok = self.failed.is_none()
            && passed
            && samples["frame"].as_u64() == Some(u64::from(case.frames));
        Ok(
            json!({"ok":ok,"observedFrame":samples["frame"],"requestedFrame":case.frames,
            "actions":actions,"assertions":assertions,"state":self.status(),"capturesSkipped":case.captures}),
        )
    }
    pub fn complete(&mut self) -> Result<Value> {
        let end = self.recipe.case.as_ref().context("no scenario")?.frames;
        if self.frame < end {
            self.run(end - self.frame, &[])?;
        }
        let mut verdict = self.verdict()?;
        // The probe counts actual on_frame calls. Don't paper over a missing sample.
        for _ in 0..2 {
            if self.ended || verdict["observedFrame"].as_u64() == Some(u64::from(end)) {
                break;
            }
            self.tick(&[], &[])?;
            verdict = self.verdict()?;
        }
        Ok(verdict)
    }
}

impl Service {
    pub(super) fn room(&self) -> Result<&Room> {
        self.world
            .as_deref()
            .context("start an offline simulation with sim.open or player.open")
    }
    fn room_mut(&mut self) -> Result<&mut Room> {
        self.world
            .as_deref_mut()
            .context("start an offline simulation with sim.open or player.open")
    }
    pub(super) fn sim(&mut self, method: &str, p: &Value) -> Result<Value> {
        if method == "record" {
            return self.room()?.record_inputs();
        }
        if method == "replay" {
            let data = data_dir(&self.ws, self.data.as_deref())?;
            let replay = Box::new(Room::replay_inputs(&self.ws, &data, &p["record"])?);
            let status = replay.status();
            self.world = Some(replay);
            return Ok(json!({"ok":true,"verified":true,"state":status}));
        }
        if method == "player.open" {
            let mut setup = p.clone();
            if setup.get("battle").is_none() {
                setup["battle"] = json!({});
            }
            let data = data_dir(&self.ws, self.data.as_deref())?;
            let mut scene = Box::new(Room::open(&self.ws, &data, &setup)?);
            let result = scene.seat_call("player.observe", &json!({}))?;
            self.world = Some(scene);
            return Ok(result);
        }
        if method == "open" || method == "test" {
            let data = data_dir(&self.ws, self.data.as_deref())?;
            let mut scene = Box::new(Room::open(&self.ws, &data, p)?);
            if method == "test" {
                return scene.complete();
            }
            let result = scene.status();
            self.world = Some(scene);
            return Ok(result);
        }
        if method == "close" {
            return Ok(json!({"closed":self.world.take().is_some()}));
        }
        let room = self.room_mut()?;
        if method.starts_with("player.") {
            return room.seat_call(method, p);
        }
        match method {
            "step" => {
                let n = number(p, "frames", 1, 10000, 1)? as u32;
                let orders = p
                    .get("orders")
                    .map(|v| v.as_array().context("expected orders array"))
                    .transpose()?
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let before = room.frame;
                let first = room.run(n, orders)?;
                let mut v = room.status();
                v["firstReceipts"] = json!(first);
                v["advanced"] = json!(room.frame - before);
                v["requested"] = json!(n);
                Ok(v)
            }
            "query" => room.rows(p),
            "events" => room.events(p),
            "checkpoint" => room.mark(field(p, "name")?),
            "restore" => room.restore(field(p, "name")?),
            "diff" => room.difference(field(p, "name")?),
            "verdict" => room.verdict(),
            _ => bail!("unknown simulation request"),
        }
    }
}

pub(super) fn player_description() -> Value {
    player::describe()
}

pub(super) fn describe() -> Value {
    json!({"clock":"explicit frames, paused between requests. sim.step orders enter the next normal command frame.",
        "world":"one private project and map snapshot per process. No UI, network, audio, file saves or production state.",
        "setup":["sim.open with map+seed or a scenario (project file name including .json or a full scenario object)","sim.step then sim.query","sim.checkpoint then sim.step and sim.diff","sim.restore verifies re-simulation","sim.record returns a portable input record (may include draft source). Pass it as record to sim.replay on the same project revision.","sim.close"],
        "limits":{"frames":MAX_FRAMES,"step":10000,"checkpoints":CHECKPOINTS,"ordersPerTick":32,"orders":MAX_INPUTS,"events":EVENTS},
        "allOrders":player::describe()["orders"],"player":"Use player.describe for restricted vision and battle controls.",
        "orders":[{"op":"move","actor":1,"cell":[50,55]},{"op":"attack","actor":1,"target":2},
            {"op":"attackMove","actor":1,"cell":[40,41]},{"op":"stop","actor":1},{"op":"guard","actor":1},
            {"op":"command","plugin":"lab.arc","name":"arc","actor":1,"target":2}],
        "notes":["ended stops on the first uncommitted terminal frame. advanced counts committed ticks.", "command uses presentation packet encoding; optional target OR cell, optional int32 arg",
            "firstReceipts lists issue-frame outcomes in zero-based input order. observed=false means no receiver outcome. For a command packet, applied does not prove the plugin accepted the ability. Check its events and state.",
            "read actor IDs from sim.query, never from array indexes",
              "sim.query view contains global or selected actor fields. Each houses[] row includes its ref and published view (including any SDK scores). Each view is limited to 1024 keys. Check viewTruncated.",
            "scenario actions use the ordinary Studio trial probe and do not simulate clicks",
            "sim.test returns ok=false for missing samples, checks or actions. Use trial.run for actual pixels."]})
}

#[cfg(test)]
mod notification_tests {
    use super::*;

    #[test]
    fn shield_names_filter_one_record_and_unpacked_fields_preserve_precision() {
        use vera20k_wasm_ext::triggers::{EVENT_SHIELD_BROKEN, ShieldBreakReason};
        let event = ObservedEvent {
            raised_binary_frame: 37,
            kind: EVENT_SHIELD_BROKEN,
            subject: 25,
            other: 0,
            value: 19,
            value2: ShieldBreakReason::Damage.pack_damage(19, i32::MAX),
            id: ShieldBreakReason::Damage as i32,
            projectile: 0,
            weapon: -1,
            warhead: -1,
            cell: None,
        };
        let name = vera20k_wasm_ext::event_kind_name(event.kind).unwrap();
        for filter in ["OnShieldBroken", "vera.ShieldBroken", "ShieldBroken"] {
            assert_eq!(event_filter(filter), name);
        }
        assert_eq!(event_filter("sdk"), "sdk");
        let mut row = json!({"kind":name,"value2":event.value2});
        vera20k_core::sim::gameplay_sdk::notifications::add_observed_fields(&mut row, &event);
        assert_eq!(row["raisedBinaryFrame"], 37);
        assert_eq!(row["hpBefore"], 19);
        assert_eq!(row["absorbed"], 19);
        assert_eq!(row["overflow"], i32::MAX);
        assert_eq!(row["reason"], 0);
        assert_eq!(row["value2"], event.value2);

        let mut unrelated = json!({});
        let hit = ObservedEvent {
            kind: vera20k_wasm_ext::triggers::EVENT_TAKE_DAMAGE,
            ..event
        };
        vera20k_core::sim::gameplay_sdk::notifications::add_observed_fields(&mut unrelated, &hit);
        assert_eq!(unrelated, json!({}));
    }
}
