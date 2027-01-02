//! Offline developer interface shared by one-shot calls and resident sessions.
//! Binding, executable selection and project selection are startup-only.
use super::*;
use vera20k_core::util::sha256::{Sha256, digest_hex, sha256_hex};
mod acceptance;
mod assets;
mod blind;
mod catalog;
pub(super) mod content;
mod contract;
pub(crate) mod desktop;
mod director;
pub(crate) mod flow;
mod fx;
mod index;
pub(crate) mod jobs;
mod journal;
pub(super) mod map_choice;
mod maps;
mod pack;
mod pipeline;
mod provenance;
pub(super) use pack::map_bytes as package_map;
pub(crate) use pack::{Build as Package, unpack};
mod quality;
mod regression;
mod sessions;
mod simulation;
mod transaction;
pub(super) use transaction::lock as write_lock;
mod transport;
pub(super) mod visual;
pub(crate) use transport::{Entry, run};

struct Service {
    ws: Workspace,
    data: Option<PathBuf>,
    world: Option<Box<simulation::Room>>,
    packages: pack::Cache,
    verified_assets: assets::Verified,
    sessions: BTreeMap<String, sessions::Session>,
    done: bool,
    persistent: bool,
    guest: Option<blind::Guest>,
}

impl Service {
    fn new(ws: Workspace, data: Option<PathBuf>) -> Self {
        Self {
            ws,
            data,
            world: None,
            packages: pack::Cache::default(),
            verified_assets: assets::Verified::default(),
            sessions: BTreeMap::new(),
            done: false,
            persistent: false,
            guest: None,
        }
    }
}

fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .with_context(|| format!("expected string {k}"))
}

fn object(v: &Value, keys: &str) -> Result<()> {
    let args = v.as_object().context("params must be an object")?;
    for name in args.keys() {
        ensure!(
            keys.split_whitespace()
                .any(|k| k.trim_end_matches('?') == name),
            "unknown argument {name}"
        );
    }
    for name in keys.split_whitespace().filter(|n| !n.ends_with('?')) {
        ensure!(args.contains_key(name), "missing argument {name}");
    }
    Ok(())
}

fn number(v: &Value, key: &str, min: u64, max: u64, default: u64) -> Result<u64> {
    let n = match v.get(key) {
        Some(n) => n
            .as_u64()
            .with_context(|| format!("invalid integer {key}"))?,
        None => default,
    };
    ensure!((min..=max).contains(&n), "{key} must be in {min}..={max}");
    Ok(n)
}

fn optional_json(args: &Value, key: &str) -> Result<Option<Vec<u8>>> {
    args.get(key)
        .map(serde_json::to_vec)
        .transpose()
        .map_err(Into::into)
}

// One inventory drives both dispatch and the advertised surface. Required
// fields are checked before any handler sees them. Never expose a shell,
// arbitrary editor paths, raw workspace dispatch, or network input injection.
macro_rules! routes {
    ($service:ident,$params:ident; $( $name:literal, $keys:literal, $kind:literal, $doc:literal => $handler:expr; )*)=>{
        pub(crate) fn interface()->Value {
            let mut methods=serde_json::Map::new();
            $(
                let fields: &str=$keys;
                methods.insert($name.to_owned(),json!({
                    "required":fields.split_whitespace().filter(|k| !k.ends_with('?')).collect::<Vec<_>>(),
                    "optional":fields.split_whitespace().filter_map(|k| k.strip_suffix('?')).collect::<Vec<_>>(),
                    "access":$kind,"description":$doc
                }));
            )*
            json!({"version":1,"protocol":"JSON-RPC 2.0","stdio":"--serve","loopback":"--listen 0","once":"--rpc -",
                "framing":"UTF-8, one JSON object per line. On TCP include the startup token in each request, one request per connection.",
                "maxBytes":transport::LIMIT_BYTES,"methods":methods,"probeMethods":pipeline::PROBES,
                "example":{"jsonrpc":"2.0","id":1,"method":"engine.describe","params":{"section":"components"}}})
        }
        impl Service {
            fn call(&mut self, method:&str,$params:&Value)->Result<Value>{
                let $service=self;
                if $service.ws.package.is_some() && !matches!(method, "flow.status" | "flow.slots" | "flow.describe" | "flow.change" | "flow.play" | "system.shutdown") {
                    bail!("a standalone campaign exposes only flow operations")
                }
                match method {
                    $($name=>{object($params,$keys)?; $handler},)*
                    _=> bail!("unknown method"),
                }
            }
        }
    }
}

routes! {s,p;
    "fx.describe","","read","Discover BattleFX material ABI, budgets, triggers and a ready-to-edit example" => Ok(fx::describe());
    "fx.inspect","shader?","read","Read BattleFX source, declared shaders and hashes in the selected project" => fx::inspect(s,p);
    "fx.profile","effect quality? copies?","read","Estimate BattleFX peak windows, copies, masks and texture memory" => fx::profile(s,p);
    "fx.validate","spec? shaders? atlases? mode?","read","Compile BattleFX and check the project or an in-memory candidate without writing files" => fx::validate(s,p);
    "fx.sample","effect frame? seed? target? subframe? viewport? path? facing?","read","Sample a BattleFX timeline in projected pixels using the player sampler" => fx::sample(s,p);
    "provenance.describe","","read","Observation boundaries, evidence queries, asset binding and undo" => Ok(provenance::describe());
    "provenance.rules","section? key? entity?","read","Inspect the selected sources, staged INI and typed runtime value in the paused simulation" => provenance::rules(s,p);
    "provenance.trace","frame? from? through? entity? cell? kind? limit?","read","Correlate submitted orders, receiver outcomes, damage, SDK events and published state by simulation frame" => provenance::trace(s,p);
    "provenance.frame","trial frame point? entity?","read","Inspect verified render layers, clocks, light and beam visibility in a real game capture" => provenance::frame(s,p);
    "provenance.assets","id? file? target? package? trial? frame? limit?","read","Link source recipes and package payloads to explicit consumers and observed draw calls" => provenance::assets(s,p);
    "provenance.bind","base file target","read","Prepare a checked, reversible binding. Commit with project.apply and revert with project.undo." => provenance::bind(s,p);
    "provenance.capture","package map frame seed? player?","test","Sample a verified compiled package in a muted private match and save a measured visual frame" => provenance::capture(s,p);
    "blind.describe","","read","Visible-only HUD pilot contract, control runs, replay, anonymous evidence and limitations" => Ok(blind::describe());
    "blind.run","id map policy plugin? frames? seed? size? start? interval? markers? focus? destination?","test","Play a compiled package through actual HUD clicks using only visible text" => blind::play(s,p,false);
    "blind.control","id map inputs plugin? frames? seed? size?","test","Run an explicitly authored reference route separately from blind play" => blind::play(s,p,true);
    "blind.open","id map plugin? frames? seed? size? start? interval? markers? focus? destination?","session","Start one hidden game and issue a separate playtester token, with no debug or source access" => blind::open(s,p);
    "blind.observe","","read","Read only the current public screen of the live blind match" => blind::observe(s);
    "blind.act","turn choice? wait?","session","Choose a displayed button or wait on the current public turn" => blind::act(s,p);
    "blind.finish","abort?","session","Collect a finished match or explicitly abort only the private blind match" => blind::finish(s,p);
    "blind.list","limit?","read","Local anonymous blind and control match summaries" => blind::list(s,p);
    "blind.report","id trace?","read","Inspect the sealed playback and post-game diagnostics as coordinator" => blind::report(s,p);
    "blind.replay","id","test","Reissue the recorded public button ordinals and verify the visible journey and game outcome" => blind::replay(s,p);
    "blind.assess","ids route? hints? alternatives?","read","Compare blind and authored journeys on identical content. Test static barriers independently." => blind::assess(s,p);
    "roadmap.describe","","read","Project requirements, milestone and work-group contracts, evidence and handoff" => director::roadmap::run(s,"describe",p);
    "roadmap.create","agent secret reviewer base title goal milestones groups requirements","write","Create a project plan with stable requirement IDs and dependencies" => director::roadmap::run(s,"create",p);
    "roadmap.list","limit?","read","List project plans, coverage and recommended next actions" => director::roadmap::run(s,"list",p);
    "roadmap.status","id","read","Resume from current project objects, applied director work, coverage and evidence" => director::roadmap::run(s,"status",p);
    "roadmap.next","id","read","Compact handoff with the next actionable task and what is missing" => director::roadmap::run(s,"next",p);
    "roadmap.impact","id base changes? edits?","read","Preview requirement revisions or candidate edits and trace unmet dependencies without saving" => director::roadmap::run(s,"impact",p);
    "roadmap.revise","id version agent secret base changes reason","write","Revise requirement contracts by stable ID, preserving history and invalidating dependent evidence" => director::roadmap::run(s,"revise",p);
    "roadmap.start","id version agent secret base group templates? defer? retries? baseline? qualityBaseline?","write","Open one eligible batch through director.create, preserving valid work" => director::roadmap::run(s,"start",p);
    "roadmap.record","id version agent secret base goal evidence","write","Check and record the linked applied director goal on this exact revision" => director::roadmap::run(s,"record",p);
    "roadmap.reaffirm","id version agent secret base requirement goal job evidence reason","write","Independently recheck an unchanged implementation after its dependencies changed, with current full-suite evidence" => director::roadmap::run(s,"reaffirm",p);
    "roadmap.abandon","id version agent secret base goal reason withdraw? goalVersion?","write","Detach stale or rolled back goals, or explicitly withdraw an idle unpublished goal as read-only" => director::roadmap::run(s,"abandon",p);
    "roadmap.retest","id version agent secret base qualityBaseline?","build","Recheck retained work on this revision through an isolated full-suite job without rewriting the project" => director::roadmap::run(s,"retest",p);
    "roadmap.collect","id version agent secret base job","test","Verify the exact retest results, runtime and quality, or acknowledge a failed or interrupted run" => director::roadmap::run(s,"collect",p);
    "repair.describe","","read","Offline failure classification, immutable checks, bounded candidate verification and review" => director::repair::run(s,"describe",p);
    "repair.check","probe package?","test","Inspect one protected simulation, input journey or material binding" => director::repair::probe(s,p);
    "repair.create","agent secret key base title reviewer executor? allow primary related criteria attempts? seconds? minimize? qualityBaseline?","build","Record an immutable scope and reproduce a failure without requiring any client to stay connected" => director::repair::run(s,"create",p);
    "repair.list","limit?","read","Local repair queue and next actions" => director::repair::run(s,"list",p);
    "repair.status","id","read","Failure signatures, job receipts, prior hypotheses, next action and remaining budget" => director::repair::run(s,"status",p);
    "repair.assign","id version agent secret executor","write","Connect one registered implementer to the failed task" => director::repair::run(s,"assign",p);
    "repair.propose","id version agent secret base options","build","Queue scoped alternatives in isolation. First reproduce the failure, then run regressions and package checks" => director::repair::run(s,"propose",p);
    "repair.plan","id candidate","read","Retrieve the exact candidate edits and file deltas for inspection" => director::repair::run(s,"plan",p);
    "repair.resume","id version agent secret","build","Recover the existing attempt after an interruption without merging or submitting twice" => director::repair::run(s,"resume",p);
    "repair.cancel","id version agent secret reason","write","Cancel pending or running attempts, preserving evidence" => director::repair::run(s,"cancel",p);
    "repair.review","id version agent secret candidate evidence checks reason","write","Independently check every requirement and the exact receipts" => director::repair::run(s,"review",p);
    "repair.apply","id version agent secret candidate evidence","write","Explicit coordinator decision, publish exactly the approved bytes under a journal" => director::repair::run(s,"apply",p);
    "repair.rollback","id version agent secret candidate undo","write","Undo only the exact unchanged repair transaction" => director::repair::run(s,"rollback",p);

    "director.describe","","read","Structured work templates, identities, dependencies and acceptance" => director::run(s,"describe",p);
    "director.register","agent secret?","write","Register one local collaborator. Keep the returned secret private." => director::run(s,"register",p);
    "director.create","agent secret reviewer base goal criteria requirements decisions? baseline? retries? autonomous? quality? qualityBaseline?","write","Pin a design, constraints and a generated work plan on the current project" => director::run(s,"create",p);
    "director.list","limit?","read","Project goals, progress, stale versions and next steps" => director::run(s,"list",p);
    "director.context","id","read","Resume with decisions, tasks, owners, dependencies, tests and handoff. No credentials or edit payloads." => director::run(s,"context",p);
    "director.plan","id task?","read","Read the saved task template or exact combined edits for inspection" => director::run(s,"plan",p);
    "director.note","id version agent secret decision","write","Append a design decision before integration" => director::run(s,"note",p);
    "director.claim","id task serial agent secret seconds?","write","Claim one ready task. Keep the returned lease private." => director::run(s,"claim",p);
    "director.renew","id task serial agent secret lease seconds?","write","Renew an active task lease" => director::run(s,"renew",p);
    "director.release","id task serial agent secret lease next to? seconds? base? edits? candidate? checkpoint?","write","Release a task with next action, optional reservation, draft and matching session checkpoint" => director::run(s,"release",p);
    "director.submit","id task serial agent secret lease base candidate edits?","write","Recompute an exact scoped proposal. Never writes the project." => director::run(s,"submit",p);
    "director.reopen","id version agent secret task reason","write","Reopen a task, reset dependent drafts and invalidate prior review and tests" => director::run(s,"reopen",p);
    "director.combine","id version agent secret","write","Validate independent proposals in both orders and seal the combined candidate" => director::run(s,"combine",p);
    "director.session","id candidate task? playerOnly?","session","Open an isolated lab on a submitted task or the whole candidate" => director::run(s,"session",p);
    "director.test","id version agent secret candidate","build","Run required full suites and optional quality checks on the combined draft" => director::run(s,"test",p);
    "director.poll","id job","test","Collect exact receipts, locate failures and advance bounded retries" => director::run(s,"poll",p);
    "director.diagnose","id candidate attempts?","test","Minimize the first failing scenario in isolation" => director::run(s,"diagnose",p);
    "director.review","id version agent secret candidate job evidence checks reason","write","Accept or reject each criterion as the designated independent reviewer" => director::run(s,"review",p);
    "director.apply","id version agent secret candidate evidence","write","Verify review and evidence again. Commit with a pre-recorded undo ID." => director::run(s,"apply",p);
    "director.rollback","id version agent secret candidate undo","write","Restore only the unchanged revision from this goal's own transaction" => director::run(s,"rollback",p);
    "director.recover","id version agent secret","write","Reconcile an interrupted transaction. Never overwrites project content." => director::run(s,"recover",p);

    "system.describe","","read","Methods, arguments and framing" => Ok(interface());
    "system.status","","read","Active project, current Studio revision and runtime availability" => {
        let doc=Document::read(&s.ws.root)?;
        let sim=s.world.as_ref().map(|w|w.status());
        Ok(json!({"project":s.ws.name,"revision":doc.revision,"revisionScope":"studio document, use project.index for transactions",
            "studio":s.ws.game.is_some(),"dataConfigured":simulation::data_dir(&s.ws,s.data.as_deref()).is_ok(),
            "simulation":sim,"pid":std::process::id()}))
    };
    "system.shutdown","","control","Finish the current request and close this service" => {s.done=true;Ok(json!({"stopping":true}))};
    "engine.describe","section? key?","read","Live SDK contract. Omit section for an index, use all or select capabilities by key." => contract::describe(&s.ws,p);
    "project.inspect","","read","Read the Studio document, including full source roles" => s.ws.dispatch("/api/open",b"{}");
    "project.check","draft?","read","Validate current data or unsaved Studio draft" => {
        let mut draft=p.get("draft").cloned().unwrap_or(Value::Null);
        if p.get("draft").is_none() {draft=json!({"revision":Document::read(&s.ws.root)?.revision,"edits":[]});}
        s.ws.dispatch("/api/check",&serde_json::to_vec(&draft)?)
    };
    "map.list","","read","List trusted map IDs, first suggested ID and its declared source" => s.ws.map_list();
    "trial.play","map frames?","test","Muted isolated match with the saved project" => s.ws.play_test(field(p,"map")?,number(p,"frames",1,3600,180)? as u32);
    "trial.run","scenario draft?","test","Render a scenario object or project filename (including .json) and return its trial ID" => pipeline::render(s,p);
    "trial.suite","draft?","test","Run the project's scenarios against disk or an isolated draft" => s.ws.run_suite(optional_json(p,"draft")?.as_deref());
    "project.export","","build","Validate and export the current project ZIP" => Ok(json!({"archive":pretty(&s.ws.export()?)}));

    "project.index","target? capability? mode? map?","read","Strong revision, managed files, references, impacted scenarios and static capabilityReport. Select a capability ID, mode INI or project map for rule provenance." => transaction::inventory(&s.ws,p);
    "edit.describe","","read","Structured patch grammar, limits and example" => Ok(transaction::describe());
    "catalog.describe","","read","Stable content identifiers, field types, units and edit examples" => Ok(catalog::describe());
    "catalog.query","target? kind? plugin? search? after? limit?","read","Find content and inspect typed fields, references and diagnostics" => catalog::query(&s.ws,p);
    "project.plan","base edits","read","Apply changes in memory, compile and analyze all references in isolation" => pipeline::proposal(&s.ws,s.data.as_deref(),p,false,false);
    "project.probe","base edits candidate method params?","test","Run a read or test method on a plan without saving. See probeMethods. sim.open replaces the paused simulation." => pipeline::probe(s,p);
    "project.apply","base edits candidate verify? baseline?","write","Commit a checked plan with before-images. verify=true requires the entire staged suite to pass." => {
        let verify=match p.get("verify"){None=>false,Some(v)=>v.as_bool().context("verify must be a boolean")?};
        pipeline::proposal(&s.ws,s.data.as_deref(),p,true,verify)
    };
    "project.undo","base undo","write","Revert one unchanged transaction by its journal ID" => transaction::undo(&s.ws,p);
    "project.combine","base plans","read","Combine two to six plans from one base only after checking both edit orders" => sessions::combine(s,p);
    "session.open","base label? edits? candidate? playerOnly?","session","Pin a distinct paused lab on the base or an exact candidate" => sessions::dispatch(s,"open",p);
    "session.list","","read","Active lab IDs, revisions and sequence numbers" => sessions::dispatch(s,"list",p);
    "session.call","id method params? serial?","session","Use sim, player or inspection calls on one lab. Optional serial prevents stale use." => sessions::dispatch(s,"call",p);
    "session.save","id serial?","build","Persist an immutable recovery recipe and verified replay, including private draft inputs" => sessions::dispatch(s,"save",p);
    "session.resume","checkpoint","session","Reconstruct a saved lab only if base and replay match" => sessions::dispatch(s,"resume",p);
    "session.close","id serial?","session","Close a single paused lab" => sessions::dispatch(s,"close",p);
    "job.describe","","read","Worker recipes, queue limits, lanes and cancellation" => jobs::run(s,"describe",p);
    "job.submit","base steps label? key? edits? candidate? keepGoing?","build","Submit an immutable background recipe on one revision or candidate" => jobs::run(s,"submit",p);
    "job.list","limit?","read","Recent project jobs from all clients and previous processes" => jobs::run(s,"list",p);
    "job.status","id","read","Worker state, progress and step summaries" => jobs::run(s,"status",p);
    "job.result","id step?","read","Read a checked result. Step index is zero-based." => jobs::run(s,"result",p);
    "job.retry","id key?","build","Retry a terminal job from its original recipe, rejecting a changed base" => jobs::run(s,"retry",p);
    "job.cancel","id","control","Cooperatively stop an isolated job, preserving completed step receipts" => jobs::run(s,"cancel",p);
    "handoff.add","base goal next decision? blocked? author? job?","write","Append a development note with a concrete next action and optional job evidence" => jobs::run(s,"note",p);
    "handoff.list","limit?","read","Read project handoff notes from previous developer sessions" => jobs::run(s,"notes",p);

    "sim.describe","","read","Offline simulation lifecycle, actions and limits" => Ok(simulation::describe());
    "sim.open","map? seed? scenario? draft? trace? base?","session","Load a paused, private match from a map or scenario" => s.sim("open",p);
    "sim.test","scenario draft? trace? base?","test","Run a scenario without rendering. Check result.ok" => s.sim("test",p);
    "sim.status","","read","Current tick, hash and plugin counters" => Ok(s.room()?.status());
    "sim.query","entity? owner? type? after? limit?","read","Inspect units, projectiles, houses and SDK data" => s.sim("query",p);
    "sim.step","frames? orders?","session","Advance simulation and optionally issue player orders on the first frame" => s.sim("step",p);
    "sim.events","entity? after? kind? limit?","read","Recent observed events including committed damage" => s.sim("events",p);
    "sim.checkpoint","name","session","Remember inputs, hash and observations for a branch" => s.sim("checkpoint",p);
    "sim.diff","name","read","Compare a checkpoint against the live simulation" => s.sim("diff",p);
    "sim.restore","name","session","Replay a checkpoint in isolation and verify before replacement" => s.sim("restore",p);
    "sim.verdict","","read","Evaluate the current scenario against collected fields" => s.sim("verdict",p);
    "sim.record","","read","Export validated inputs and expected state for offline reproduction. May contain draft source." => s.sim("record",p);
    "sim.replay","record","session","Recreate a match from sim.record. Replace the active room only on a verified match." => s.sim("replay",p);
    "sim.close","","session","Discard the active private simulation" => s.sim("close",p);

    "player.describe","","read","Player observation, visibility restrictions, native orders and rules" => Ok(simulation::player_description());
    "player.open","map seed? base? draft? trace? battle?","session","Start an isolated player-perspective battle" => s.sim("player.open",p);
    "player.observe","actor? type? relation? after? limit? area? catalog?","read","Observe the local player's battlefield and economy" => s.sim("player.observe",p);
    "player.check","orders","read","Validate local player orders and explain rejection without advancing" => s.sim("player.check",p);
    "player.placeOptions","type near? radius? limit?","read","Inspect build sites from the player's perspective" => s.sim("player.placeOptions",p);
    "player.step","frames? orders?","session","Issue admitted player orders and advance the battle" => s.sim("player.step",p);

    "flow.describe","","read","Game flow, progress, difficulty, equipment and stage contract" => flow::run(&s.ws,"describe",p);
    "flow.slots","","read","Summaries for the three local menu slots. Errors are isolated by slot." => flow::run(&s.ws,"slots",p);
    "flow.status","slot?","read","Campaign menu, current objective, rewards and unlocks" => flow::run(&s.ws,"status",p);
    "flow.change","version action slot? id?","write","Apply a progression decision against the observed version" => flow::run(&s.ws,"change",p);
    "flow.play","version slot? frames? inputs?","test","Play a private muted stage and settle a verified result" => flow::run(&s.ws,"play",p);

    "map.describe","","read","Terrain recipe, validation constraints and examples" => Ok(maps::describe());
    "map.generate","spec","read","Compile an isometric map. To commit, use op map in project.plan" => {
        use base64::Engine as _;
        let dir=resolve_terrain(&s.ws,s.data.as_deref())?;
        let (bytes,report)=maps::generate_with_data(&p["spec"],dir.as_deref())?;
        Ok(json!({"bytes":bytes.len(),"sha256":sha256_hex(&bytes),"base64":base64::engine::general_purpose::STANDARD.encode(&bytes),"report":report}))
    };
    "map.search","name spec attempts? adjustStarts? base?","read","Rank up to eight landform seeds. Optional adjustStarts (0..12 cells) retries cramped starts once without relaxing constraints. Inspect the revision-bound new-map proposal." => maps::search(&s.ws,s.data.as_deref(),p);
    "map.surface","map? spec? name? surface constraints? expected? base? includeBase64?","read","Preview an OreoTerrain-only change. Set surface to null to turn off the material pass." => maps::restyle(&s.ws,s.data.as_deref(),p);
    "map.patch","map? spec? name? region changes seed? constraints? expected? base? includeBase64?","read","Preview a deterministic region edit on a project map or a v1 recipe. Submit the returned edit through project.plan." => maps::revise(&s.ws,s.data.as_deref(),p,false);
    "map.decorate","map? spec? name? region style? count? spacing? seed? constraints? expected? base? includeBase64?","read","Place a deterministic protected grove, verge or sparse scatter and preview the resulting map transaction." => maps::revise(&s.ws,s.data.as_deref(),p,true);
    "map.playability","map checks base? expected? seed? verifyReplay? includeReplay?","test","Run independent headless player orders for movement, mining, naval production or loss of a bridge. Check ok and evidence per case." => simulation::playability(&s.ws,s.data.as_deref(),p);
    "map.analyze","map? base64?","read","Re-read and check an actual map by ID or payload" => {
        use base64::Engine as _;
        ensure!(p.get("map").is_some()!=p.get("base64").is_some(),"choose map ID or payload");
        let bytes=if p.get("map").is_some(){s.ws.map_bytes(field(p,"map")?)?}else{base64::engine::general_purpose::STANDARD.decode(field(p,"base64")?)?};
        let dir=resolve_terrain(&s.ws,s.data.as_deref())?;
        maps::analyze_with_data(&bytes,dir.as_deref())
    };

    "test.generate","scenario action?","read","Derive observable boundary cases" => regression::run(s,"generate",p);
    "acceptance.describe","","read","Player goals, pointing, keys, resolutions and assertions" => Ok(acceptance::describe());
    "acceptance.list","","read","List protected player journeys and affected content" => acceptance::list(&content::Image::read(&s.ws)?);
    "acceptance.run","case base?","test","Run one goal by filename or inline spec using the graphical client's own input path" => acceptance::run(&s.ws,p,true);
    "acceptance.suite","base?","test","Run every protected player journey in isolated muted graphical games" => acceptance::run(&s.ws,p,false);
    "test.suite","draft?","test","Headless acceptance suite, with isolated replay" => regression::run(s,"suite",p);
    "test.accept","base","build","Seal a passing suite under an immutable identity" => regression::run(s,"accept",p);
    "test.compare","baseline draft?","test","Compare traces and assertions with a sealed suite" => regression::run(s,"compare",p);
    "test.minimize","scenario draft? attempts?","test","Reduce a failing test preserving its failure" => regression::run(s,"minimize",p);

    "asset.describe","","read","Local recipes, validation rules, cache and import workflow" => Ok(assets::describe());
    "asset.list","","read","List declared recipes, dependencies and installed output digests" => assets::run(s,"list",p);
    "asset.inspect","id","read","Decode a declared output and inspect its full dependency closure without writing assets" => assets::run(s,"inspect",p);
    "asset.plan","targets?","read","Check recipes, source fingerprints, installed assets and incremental work" => assets::run(s,"plan",p);
    "asset.build","base targets? fingerprint?","build","Verify and cache local assets. Pass returned edits to project.plan, verify and apply." => assets::run(s,"build",p);
    "asset.diagnose","targets?","read","Inspect declared source and output files even if the managed project cannot load" => assets::diagnose(&s.ws,p);
    "asset.audit","","read","Verify all declared outputs against their local recipes and installed content" => assets::run(s,"audit",p);

    "visual.describe","","read","Available GPU, HUD and asset probes" => Ok(visual::describe());
    "visual.inspect","trial frame layer? point? rect? entity?","read","Inspect a captured frame" => visual::inspect(&s.ws.output()?,p);
    "visual.compare","trial frame other otherFrame? layer? rect? tolerance?","read","Compare rendered layers" => visual::compare(&s.ws.output()?,p);
    "visual.asset","file seam? palette? frame?","read","Inspect an asset in this project" => visual::asset(&s.ws,p);

    "quality.describe","","read","Evidence, budgets, package verification, real match outcomes and local client requirements" => quality::dispatch(s,"describe",p);
    "quality.plan","","read","Read the active policy, default settings and suggested isolated job" => quality::dispatch(s,"plan",p);
    "quality.run","id base? baseline?","test","Verify this exact build with an isolated deployment, actual matches and the project policy" => quality::dispatch(s,"run",p);
    "quality.list","limit?","read","Recent reports and revision hints. Revalidate before reuse." => quality::dispatch(s,"list",p);
    "quality.report","receipt","read","Read a content-addressed quality record, including any failed checks" => quality::dispatch(s,"report",p);
    "quality.check","receipt","read","Revalidate all inputs and supporting artifacts for a passing receipt" => quality::dispatch(s,"check",p);
    "quality.compare","before after","read","Attribute runtime, rule, file, image, logic and performance changes between receipts" => quality::dispatch(s,"compare",p);
    "quality.seal","base receipt","build","Wrap an unchanged, play-tested .oreopak and public proof into a checked content-only ZIP. Never upload." => quality::dispatch(s,"seal",p);

    "pack.build","base","build","Compile gameplay, UI and assets to a checked .oreopak" => pack::run(s,"build",p);
    "pack.list","limit?","read","Inventory local packages by modification time without asserting integrity" => pack::run(s,"list",p);
    "pack.inputs","id base? case?","test","Replay published HUD inputs against independent project goals. Does not check simulation state." => pack::run(s,"inputs",p);
    "pack.verify","id","read","Read every chunk, digest and both runtime records" => pack::run(s,"verify",p);
    "pack.diff","id other","read","Classify changes between two immutable packages" => pack::run(s,"diff",p);
    "pack.extract","id","build","Create an isolated ready-to-use mod in StudioOutput" => pack::run(s,"extract",p);
    "pack.play","id map? frames? player?","test","Launch a compiled package in an isolated muted match" => pack::run(s,"play",p);

    "project.verify","base edits baseline?","test","Stage the entire proposed project and run its tests without saving" => pipeline::proposal(&s.ws,s.data.as_deref(),p,false,true);
    "project.history","limit?","read","Recent undo IDs and whether their content is still current" => pipeline::history(&s.ws,p);
    "test.parity","scenario draft?","test","Compare every headless and rendered observation for one case" => pipeline::parity(s,p);
    "test.sweep","scenario seeds draft?","test","Check one case across 1 to 32 distinct seeds" => pipeline::sweep(s,p);
}

fn resolve_terrain(ws: &Workspace, data: Option<&Path>) -> Result<Option<PathBuf>> {
    if ws.game.is_none() && data.is_none() {
        return Ok(None);
    }
    simulation::data_dir(ws, data).map(Some)
}
