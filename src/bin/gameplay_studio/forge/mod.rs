//! Offline developer interface shared by one-shot calls and resident sessions.
//! Binding, executable selection and project selection are startup-only.
use super::*;
use vera20k_core::util::sha256::{Sha256, digest_hex, sha256_hex};
pub(super) mod content;
mod contract;
mod index;
mod maps;
mod pack;
mod pipeline;
pub(crate) use pack::unpack;
mod regression;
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
    done: bool,
}

impl Service {
    fn new(ws: Workspace, data: Option<PathBuf>) -> Self {
        Self {
            ws,
            data,
            world: None,
            packages: pack::Cache::default(),
            done: false,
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
                match method {
                    $($name=>{object($params,$keys)?; $handler},)*
                    _=> bail!("unknown method"),
                }
            }
        }
    }
}

routes! {s,p;
    "system.describe","","read","Methods, arguments and framing" => Ok(interface());
    "system.status","","read","Active project, current Studio revision and runtime availability" => {
        let doc=Document::read(&s.ws.root)?;
        let sim=s.world.as_ref().map(|w|w.status());
        Ok(json!({"project":s.ws.name,"revision":doc.revision,"revisionScope":"studio document, use project.index for transactions",
            "studio":s.ws.game.is_some(),"dataConfigured":simulation::data_dir(&s.ws,s.data.as_deref()).is_ok(),
            "simulation":sim,"pid":std::process::id()}))
    };
    "system.shutdown","","control","Finish the current request and close this service" => {s.done=true;Ok(json!({"stopping":true}))};
    "engine.describe","section? key?","read","Live SDK contract. Omit section for an index or use all." => contract::describe(&s.ws,p);
    "project.inspect","","read","Read the Studio document, including full source roles" => s.ws.dispatch("/api/open",b"{}");
    "project.check","draft?","read","Validate current data or unsaved Studio draft" => {
        let mut draft=p.get("draft").cloned().unwrap_or(Value::Null);
        if p.get("draft").is_none() {draft=json!({"revision":Document::read(&s.ws.root)?.revision,"edits":[]});}
        s.ws.dispatch("/api/check",&serde_json::to_vec(&draft)?)
    };
    "map.list","","read","List trusted map IDs" => s.ws.map_list();
    "trial.play","map frames?","test","Muted isolated match with the saved project" => s.ws.play_test(field(p,"map")?,number(p,"frames",1,3600,180)? as u32);
    "trial.run","scenario draft?","test","Render a scenario object or project filename (including .json) and return its trial ID" => pipeline::render(s,p);
    "trial.suite","draft?","test","Run the project's scenarios against disk or an isolated draft" => s.ws.run_suite(optional_json(p,"draft")?.as_deref());
    "project.export","","build","Validate and export the current project ZIP" => Ok(json!({"archive":pretty(&s.ws.export()?)}));

    "project.index","target?","read","Strong revision, managed files, references and impacted scenarios" => transaction::inventory(&s.ws,p);
    "edit.describe","","read","Structured patch grammar, limits and example" => Ok(transaction::describe());
    "project.plan","base edits","read","Apply changes in memory, compile and analyze all references in isolation" => pipeline::proposal(&s.ws,s.data.as_deref(),p,false,false);
    "project.probe","base edits candidate method params?","test","Run a read or test method on a plan without saving. See probeMethods. sim.open replaces the paused simulation." => pipeline::probe(s,p);
    "project.apply","base edits candidate verify? baseline?","write","Commit a checked plan with before-images. verify=true requires the entire staged suite to pass." => {
        let verify=match p.get("verify"){None=>false,Some(v)=>v.as_bool().context("verify must be a boolean")?};
        pipeline::proposal(&s.ws,s.data.as_deref(),p,true,verify)
    };
    "project.undo","base undo","write","Revert one unchanged transaction by its journal ID" => transaction::undo(&s.ws,p);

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

    "map.describe","","read","Terrain recipe, validation constraints and examples" => Ok(maps::describe());
    "map.generate","spec","read","Compile an isometric map. To commit, use op map in project.plan" => {
        use base64::Engine as _;
        let dir=resolve_terrain(&s.ws,s.data.as_deref())?;
        let (bytes,report)=maps::generate_with_data(&p["spec"],dir.as_deref())?;
        Ok(json!({"bytes":bytes.len(),"sha256":sha256_hex(&bytes),"base64":base64::engine::general_purpose::STANDARD.encode(&bytes),"report":report}))
    };
    "map.analyze","map? base64?","read","Re-read and check an actual map by ID or payload" => {
        use base64::Engine as _;
        ensure!(p.get("map").is_some()!=p.get("base64").is_some(),"choose map ID or payload");
        let bytes=if p.get("map").is_some(){s.ws.map_bytes(field(p,"map")?)?}else{base64::engine::general_purpose::STANDARD.decode(field(p,"base64")?)?};
        let dir=resolve_terrain(&s.ws,s.data.as_deref())?;
        maps::analyze_with_data(&bytes,dir.as_deref())
    };

    "test.generate","scenario action?","read","Derive observable boundary cases" => regression::run(s,"generate",p);
    "test.suite","draft?","test","Headless acceptance suite, with isolated replay" => regression::run(s,"suite",p);
    "test.accept","base","build","Seal a passing suite under an immutable identity" => regression::run(s,"accept",p);
    "test.compare","baseline draft?","test","Compare traces and assertions with a sealed suite" => regression::run(s,"compare",p);
    "test.minimize","scenario draft? attempts?","test","Reduce a failing test preserving its failure" => regression::run(s,"minimize",p);

    "visual.describe","","read","Available GPU, HUD and asset probes" => Ok(visual::describe());
    "visual.inspect","trial frame layer? point? rect? entity?","read","Inspect a captured frame" => visual::inspect(&s.ws.output()?,p);
    "visual.compare","trial frame other otherFrame? layer? rect? tolerance?","read","Compare rendered layers" => visual::compare(&s.ws.output()?,p);
    "visual.asset","file seam? palette? frame?","read","Inspect an asset in this project" => visual::asset(&s.ws,p);

    "pack.build","base","build","Compile gameplay, UI and assets to a checked .oreopak" => pack::run(s,"build",p);
    "pack.verify","id","read","Read every chunk, digest and both runtime records" => pack::run(s,"verify",p);
    "pack.diff","id other","read","Classify changes between two immutable packages" => pack::run(s,"diff",p);
    "pack.extract","id","build","Create an isolated ready-to-use mod in StudioOutput" => pack::run(s,"extract",p);
    "pack.play","id map frames?","test","Launch a compiled package in an isolated muted match" => pack::run(s,"play",p);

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
