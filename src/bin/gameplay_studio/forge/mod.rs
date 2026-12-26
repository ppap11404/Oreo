//! Offline developer interface shared by one-shot calls and resident sessions.
//! Binding, executable selection and project selection are startup-only.
use super::*;
use vera20k_core::util::sha256::{Sha256, digest_hex, sha256_hex};
mod content;
mod contract;
mod index;
mod transaction;
mod transport;
pub(crate) use transport::{Entry, run};

struct Service {
    ws: Workspace,
    data: Option<PathBuf>,
    done: bool,
}

impl Service {
    fn new(ws: Workspace, data: Option<PathBuf>) -> Self {
        Self {
            ws,
            data,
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
                "maxBytes":transport::LIMIT_BYTES,"methods":methods,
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
        Ok(json!({"project":s.ws.name,"revision":doc.revision,"studio":s.ws.game.is_some(),"dataConfigured":s.data.is_some(),"pid":std::process::id()}))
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
    "trial.run","scenario draft?","test","Run a scenario and collect rendered frames, without saving" => s.ws.run_scenario(&serde_json::to_vec(&p["scenario"])?,optional_json(p,"draft")?.as_deref());
    "trial.suite","draft?","test","Run the project's scenarios against disk or an isolated draft" => s.ws.run_suite(optional_json(p,"draft")?.as_deref());
    "project.export","","build","Validate and export the current project ZIP" => Ok(json!({"archive":pretty(&s.ws.export()?)}));

    "project.index","target?","read","Strong revision, managed files, references and impacted scenarios" => transaction::inventory(&s.ws,p);
    "edit.describe","","read","Structured patch grammar, limits and example" => Ok(transaction::describe());
    "project.plan","base edits","read","Apply changes in memory, compile and analyze all references in isolation" => transaction::plan(&s.ws,p,false);
    "project.apply","base edits candidate","write","Commit a checked plan with before-images" => transaction::plan(&s.ws,p,true);
    "project.undo","base undo","write","Revert one unchanged transaction by its journal ID" => transaction::undo(&s.ws,p);
}
