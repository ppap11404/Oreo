//! Project-wide verification starts from the same immutable image as plan.
//! This is also how an agent can introduce an asset, a generated map, a
//! plugin and its acceptance test in a single verified edit.
use super::*;
use content::Image;

pub(super) fn proposal(
    ws: &Workspace,
    data: Option<&Path>,
    p: &Value,
    save: bool,
    verify: bool,
) -> Result<Value> {
    let (base, next, mut report) = transaction::proposal(ws, data, p)?;
    if save {
        ensure!(
            field(p, "candidate")? == next.revision(),
            "conflict: expected candidate hash differs"
        );
    }
    if verify {
        let dir = simulation::data_dir(ws, data)?;
        let (_tmp, staged) = next.isolated(ws)?;
        let tests = regression::suite(&staged, &dir, &json!({}), &next)?;
        let mut passed = tests["ok"] == true;
        if p.get("baseline").is_some() {
            let compare = regression::compare(ws, field(p, "baseline")?, &next, &tests)?;
            passed &= compare["ok"] == true;
            report["comparison"] = compare;
        }
        report["ok"] = json!(passed);
        report["tests"] = tests;
        transaction::snapshot(ws, &base.revision())?;
        if !passed {
            return Ok(report);
        }
    } else {
        ensure!(
            p.get("baseline").is_none(),
            "a baseline requires verify=true"
        );
    }
    if save {
        report["transaction"] = transaction::commit(ws, &base, &next)?;
        report["saved"] = json!(true);
    }
    Ok(report)
}

/// Only read matching opaque journal entries. Backup payloads are checked by
/// project.undo, including the postimage hash of each destination.
pub(super) fn history(ws: &Workspace, p: &Value) -> Result<Value> {
    let limit = number(p, "limit", 1, 64, 12)? as usize;
    let revision = Image::read(ws)?.revision();
    let dir = transaction::home(ws)?.join("history");
    let mut entries = Vec::new();
    if dir.try_exists()? {
        ensure!(plain(&dir)?.is_dir(), "invalid history");
        for row in fs::read_dir(&dir)?.take(8193) {
            ensure!(entries.len() < 8192, "journal inventory limit");
            let row = row?;
            let Some(key) = row.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if key.len() != 64
                || !key.bytes().all(|v| v.is_ascii_hexdigit())
                || !plain(&row.path())?.is_dir()
            {
                continue;
            }
            let path = row.path().join("journal.json");
            if !path.try_exists()? {
                continue;
            }
            entries.push((plain(&path)?.modified()?, key, path));
        }
    }
    entries.sort_by(|a, b| b.cmp(a));
    let mut journals = Vec::new();
    for (_, key, path) in entries.iter().take(limit) {
        let raw = read_bounded(path, 1 << 20)?;
        if sha256_hex(&raw) != *key {
            journals.push(json!({"undo":key,"invalid":true}));
            continue;
        }
        let meta: Value = serde_json::from_slice(&raw)?;
        let keys = meta["entries"].as_object().context("invalid journal")?;
        journals.push(
            json!({"undo":key,"base":meta["base"],"candidate":meta["next"],"time":meta["time"],
            "matches":meta["project"]==ws.name&&meta["next"]==revision,
            "count":keys.len(),"files":keys.keys().take(24).collect::<Vec<_>>()}),
        )
    }
    Ok(json!({"revision":revision,"journals":journals,"total":entries.len()}))
}

fn failures(left: &Value, right: &Value) -> Result<(usize, Vec<Value>)> {
    let mut n = 0;
    let mut diffs = Vec::new();
    for group in ["actions", "assertions"] {
        let a = left[group]
            .as_array()
            .context("missing headless observations")?;
        let b = right[group]
            .as_array()
            .context("missing desktop observations")?;
        for index in 0..a.len().max(b.len()) {
            if a.get(index) == b.get(index) {
                n += 1;
                continue;
            }
            diffs.push(json!({"group":group,"index":index+1,"headless":a.get(index),"desktop":b.get(index)}));
        }
    }
    Ok((n, diffs))
}

pub(super) fn render(s: &mut Service, p: &Value) -> Result<Value> {
    let image = Image::read(&s.ws)?;
    let revision = image.revision();
    let case = regression::load_case(&image, &p["scenario"])?;
    let mut result = s.ws.run_scenario(
        &serde_json::to_vec(&case)?,
        optional_json(p, "draft")?.as_deref(),
    )?;
    transaction::snapshot(&s.ws, &revision)?;
    result["projectRevision"] = json!(revision);
    Ok(result)
}

/// Compare observations, including the reason for a rejected cast. The two
/// paths deliberately do not compare frame rates, GPU state or local UI data.
pub(super) fn parity(s: &mut Service, p: &Value) -> Result<Value> {
    let img = Image::read(&s.ws)?;
    let rev = img.revision();
    let case = regression::load_case(&img, &p["scenario"])?;
    let data = simulation::data_dir(&s.ws, s.data.as_deref())?;
    ensure!(
        data == simulation::data_dir(&s.ws, None)?,
        "headless --data and graphical config.toml must select the same game data"
    );
    let run = regression::evaluate(&s.ws, &data, &case, p.get("draft"))?;
    transaction::snapshot(&s.ws, &rev)?;
    let graph = s.ws.run_scenario(
        &serde_json::to_vec(&case)?,
        optional_json(p, "draft")?.as_deref(),
    )?;
    transaction::snapshot(&s.ws, &rev)?;
    let (matched, errors) = failures(&run, &graph)?;
    let ok = run["ok"] == true && graph["ok"] == true && errors.is_empty();
    Ok(
        json!({"ok":ok,"sameObservations":errors.is_empty(),"matched":matched,"differences":errors,
        "revision":rev,"saved":false,"headless":run,"desktop":graph}),
    )
}

pub(super) fn sweep(s: &Service, p: &Value) -> Result<Value> {
    let img = Image::read(&s.ws)?;
    let data = simulation::data_dir(&s.ws, s.data.as_deref())?;
    let mut case = regression::load_case(&img, &p["scenario"])?;
    let seeds = p["seeds"].as_array().context("expected seeds")?;
    ensure!((1..=32).contains(&seeds.len()), "expected 1..32 seeds");
    let mut unique = BTreeSet::new();
    for v in seeds {
        let seed = v.as_u64().context("integer seed required")?;
        ensure!(
            (1..=i32::MAX as u64).contains(&seed) && unique.insert(seed),
            "expected distinct seeds in 1..=2147483647"
        );
    }
    let mut entries = vec![];
    let mut passed = 0usize;
    for v in seeds {
        case["seed"] = v.clone();
        match regression::evaluate(&s.ws, &data, &case, p.get("draft")) {
            Ok(result) => {
                let ok = result["ok"] == true;
                passed += usize::from(ok);
                entries.push(json!({"seed":v,"ok":ok,"hash":result["state"]["hash"],"frames":result["observedFrame"],
                    "timing":result["state"]["timing"],"failure":regression::first_failure(&result)}));
            }
            Err(e) => entries.push(json!({"seed":v,"ok":false,"error":format!("{e:#}")})),
        }
    }
    transaction::snapshot(&s.ws, &img.revision())?;
    Ok(
        json!({"ok":passed==entries.len(),"passed":passed,"total":entries.len(),"cases":entries,"revision":img.revision()}),
    )
}

/// Rebuild a plan using its original base and candidate hashes. No arbitrary
/// nested RPC, writes, packaging or daemon controls can run on a proposal.
pub(super) const PROBES: &[&str] = &[
    "project.index",
    "project.inspect",
    "project.check",
    "engine.describe",
    "map.list",
    "map.analyze",
    "sim.open",
    "sim.replay",
    "sim.test",
    "test.generate",
    "test.suite",
    "test.minimize",
    "test.parity",
    "test.sweep",
    "trial.run",
    "trial.suite",
    "visual.asset",
];
pub(super) fn probe(s: &mut Service, p: &Value) -> Result<Value> {
    let method = field(p, "method")?;
    ensure!(PROBES.contains(&method), "unsupported project probe");
    let params = p.get("params").cloned().unwrap_or_else(|| json!({}));
    ensure!(
        params.get("draft").is_none(),
        "probe takes a single complete candidate, omit draft"
    );
    let (base, next, _) = transaction::proposal(&s.ws, s.data.as_deref(), p)?;
    let candidate = next.revision();
    ensure!(
        candidate == field(p, "candidate")?,
        "conflict: expected candidate hash differs"
    );
    let (_dir, staged) = next.isolated(&s.ws)?;
    let mut runner = Service::new(staged, s.data.clone());
    let report = runner.call(method, &params)?;
    transaction::snapshot(&s.ws, &base.revision())?;
    if matches!(method, "sim.open" | "sim.replay") {
        // Room::open privately pins all inputs needed by restores.
        s.world = runner.world.take();
    }
    Ok(
        json!({"method":method,"candidate":candidate,"base":p["base"],"saved":false,
        "ok":report["ok"]!=false, "result":report}),
    )
}
