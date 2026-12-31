//! Foreground, individually addressable, paused worlds. A candidate never
//! borrows another session's world, files or draft. The caller may export a
//! replay checkpoint to reopen the session in a different server process.
use super::*;
use content::Image;
const SLOTS: usize = 6;

pub(super) struct Session {
    service: Box<Service>,
    _hold: tempfile::TempDir,
    plan: Value,
    revision: String,
    label: String,
    restricted: bool,
    serial: u64,
}

pub(super) fn id() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| anyhow!("local ID generator unavailable"))?;
    Ok(format!("{:032x}", u128::from_le_bytes(bytes)))
}

pub(super) fn label(p: &Value) -> Result<String> {
    let text = match p.get("label") {
        Some(v) => v.as_str().context("label must be a string")?,
        None => "",
    };
    ensure!(
        text.chars().count() <= 96 && !text.chars().any(char::is_control),
        "invalid label"
    );
    Ok(text.into())
}

pub(super) fn snapshot(ws: &Workspace, data: Option<&Path>, p: &Value) -> Result<Image> {
    if p.get("edits").is_some() {
        let (_, img, _) = transaction::proposal(ws, data, p)?;
        ensure!(
            img.revision() == field(p, "candidate")?,
            "conflict: candidate differs, repeat project.plan"
        );
        Ok(img)
    } else {
        ensure!(p.get("candidate").is_none(), "candidate requires edits");
        transaction::snapshot(ws, field(p, "base")?)
    }
}

fn info(key: &str, s: &Session) -> Value {
    json!({"id":key,"label":s.label,"base":s.plan["base"],"revision":s.revision,"playerOnly":s.restricted,
        "serial":s.serial,"hasWorld":s.service.world.is_some()})
}
// A frozen session or worker has exactly one source identity. Inline
// drafts (including replay setup) would invalidate that identity.
pub(super) fn check_isolated(params: &Value) -> Result<()> {
    ensure!(params.is_object(), "expected isolated method parameters");
    ensure!(
        params.get("draft").is_none() && params.pointer("/record/setup/draft").is_none(),
        "use top-level edits and candidate instead of an inline draft"
    );
    Ok(())
}

fn open(host: &mut Service, p: &Value, record: Option<&Value>) -> Result<Value> {
    ensure!(
        host.sessions.len() < SLOTS,
        "at most {SLOTS} active sessions; close an unused one"
    );
    object(p, "base label? edits? candidate? playerOnly?")?;
    let label = label(p)?;
    let restricted = p
        .get("playerOnly")
        .map(|v| v.as_bool().context("playerOnly must be boolean"))
        .transpose()?
        .unwrap_or(false);
    let image = snapshot(&host.ws, host.data.as_deref(), p)?;
    let revision = image.revision();
    let (hold, ws) = image.isolated(&host.ws)?;
    transaction::snapshot(&host.ws, field(p, "base")?)?;
    let mut service = Box::new(Service::new(ws, host.data.clone()));
    if let Some(record) = record {
        ensure!(
            !restricted,
            "player-only sessions cannot import a debug replay"
        );
        let replay = json!({"record":record});
        check_isolated(&replay)?;
        service.call("sim.replay", &replay)?;
    }
    let key = id()?;
    let sandbox = Session {
        service,
        _hold: hold,
        plan: p.clone(),
        revision,
        label,
        restricted,
        serial: 0,
    };
    let result = info(&key, &sandbox);
    host.sessions.insert(key, sandbox);
    Ok(result)
}
fn allowed(method: &str, player_only: bool) -> bool {
    if method.starts_with("player.") || method == "sim.close" {
        return true;
    }
    if player_only {
        return false;
    }
    method.starts_with("sim.")
        || matches!(
            method,
            "project.index"
                | "project.check"
                | "engine.describe"
                | "catalog.query"
                | "catalog.describe"
                | "map.list"
                | "map.analyze"
                | "acceptance.list"
                | "visual.asset"
        )
}

pub(super) fn dispatch(host: &mut Service, op: &str, p: &Value) -> Result<Value> {
    match op {
        "open" => return open(host, p, None),
        "list" => {
            return Ok(
                json!({"limit":SLOTS,"sessions":host.sessions.iter().map(|(id,s)|info(id,s)).collect::<Vec<_>>()}),
            );
        }
        "resume" => {
            let ck = field(p, "checkpoint")?;
            ensure!(
                ck.len() == 64 && ck.bytes().all(|x| x.is_ascii_hexdigit()),
                "bad checkpoint"
            );
            let dir = transaction::folder(&transaction::home(&host.ws)?, "sessions")?;
            let data = read_bounded(&dir.join(format!("{ck}.json")), 32 << 20)?;
            ensure!(sha256_hex(&data) == ck, "checkpoint content changed");
            let v: Value = serde_json::from_slice(&data)?;
            return open(host, &v["plan"], v.get("record").filter(|v| !v.is_null()));
        }
        _ => {}
    }
    let key = field(p, "id")?;
    let s = host.sessions.get_mut(key).context("unknown session ID")?;
    if let Some(serial) = p.get("serial") {
        ensure!(
            serial.as_u64() == Some(s.serial),
            "conflict: stale session, inspect session.list"
        )
    }
    if op == "close" {
        host.sessions.remove(key);
        return Ok(json!({"closed":true}));
    }
    if op == "save" {
        ensure!(
            !s.restricted,
            "debug checkpoint export disabled in player-only sessions"
        );
        let record = if s.service.world.is_some() {
            s.service.call("sim.record", &json!({}))?
        } else {
            Value::Null
        };
        let raw = serde_json::to_vec(&json!({"plan":s.plan,"record":record}))?;
        ensure!(raw.len() <= 32 << 20, "checkpoint exceeds 32 MiB");
        let digest = sha256_hex(&raw);
        let dir = transaction::folder(&transaction::home(&host.ws)?, "sessions")?;
        let leaf = format!("{digest}.json");
        let mut file = tempfile::NamedTempFile::new_in(&dir)?;
        file.write_all(&raw)?;
        file.as_file().sync_all()?;
        if let Err(e) = file.persist_noclobber(dir.join(&leaf)) {
            ensure!(
                read_bounded(&dir.join(&leaf), 32 << 20)? == raw,
                "checkpoint write failed: {e}"
            );
        }
        return Ok(json!({"checkpoint":digest,"revision":s.revision,"bytes":raw.len()}));
    }
    let method = field(p, "method")?;
    ensure!(
        allowed(method, s.restricted),
        "session only supports isolated simulator and inspection methods"
    );
    let params = p.get("params").cloned().unwrap_or_else(|| json!({}));
    check_isolated(&params)?;
    // Once handed to the simulator, a rejected call may have made partial
    // progress. Consume its sequence number even when no response arrived.
    s.serial += 1;
    let result = s.service.call(method, &params).with_context(|| {
        format!(
            "session {key} now at serial {}, inspect session.list",
            s.serial
        )
    })?;
    // Setup and list are for the trusted author. A session.call envelope
    // may be passed straight through to a restricted player.
    let mut reply = json!({"id":key,"serial":s.serial,"ok":result["ok"]!=false,"result":result});
    if !s.restricted {
        reply["revision"] = json!(s.revision);
    }
    Ok(reply)
}

/// An opt-in three-way check. All inputs must validate individually on the
/// same base. Replaying each pair in BOTH orders catches shifted list indexes,
/// cross-object renames and different labels referring to the same file.
pub(super) fn combine(s: &Service, p: &Value) -> Result<Value> {
    let base = field(p, "base")?;
    let plans = p["plans"].as_array().context("expected plans")?;
    ensure!((2..=6).contains(&plans.len()), "supply 2..6 plans");
    let mut all = Vec::new();
    let mut sets = Vec::new();
    let mut ids = BTreeSet::new();
    for plan in plans {
        object(plan, "edits candidate base? label?")?;
        ensure!(
            plan.get("base").is_none_or(|v| v == base),
            "conflict: different bases"
        );
        let mut bound = plan.clone();
        bound["base"] = json!(base);
        let revision = snapshot(&s.ws, s.data.as_deref(), &bound)?.revision();
        ensure!(ids.insert(revision), "duplicate candidate");
        let edits = plan["edits"].as_array().context("invalid edits")?;
        ensure!(all.len() + edits.len() <= 160, "combined edit limit is 160");
        all.extend_from_slice(edits);
        sets.push(edits);
    }
    let plan = |edits: &[Value]| {
        transaction::proposal(
            &s.ws,
            s.data.as_deref(),
            &json!({"base":base,"edits":edits}),
        )
        .map(|(_, _, report)| report)
    };
    let mut conflicts = Vec::new();
    for i in 0..sets.len() {
        for j in i + 1..sets.len() {
            let a = plan(&[sets[i].as_slice(), sets[j].as_slice()].concat());
            let b = plan(&[sets[j].as_slice(), sets[i].as_slice()].concat());
            let reason = match (a, b) {
                (Ok(a), Ok(b)) if a["candidate"] == b["candidate"] => continue,
                (Ok(_), Ok(_)) => "edits depend on application order".to_owned(),
                (Err(e), _) | (_, Err(e)) => format!("{e:#}"),
            };
            conflicts.push(json!({"left":i,"right":j,"reason":reason}));
        }
    }
    if !conflicts.is_empty() {
        return Ok(json!({"ok":false,"saved":false,"base":base,"conflicts":conflicts}));
    }
    let mut report = plan(&all)?;
    let rev = plan(
        &sets
            .iter()
            .rev()
            .flat_map(|edits| edits.iter().cloned())
            .collect::<Vec<_>>(),
    )?;
    ensure!(
        report["candidate"] == rev["candidate"],
        "conflict: group order changes the result"
    );
    report["edits"] = json!(all);
    report["ok"] = json!(true);
    report["verified"] = json!(false);
    Ok(report)
}
