//! Regression results never rewrite expectations. Accepted baselines are
//! addressed by their digest, kept outside both the mod and exports.
use super::*;
use content::Image;
use scenario::Trial;
use simulation::Room;

fn check(case: &Value) -> Result<Trial> {
    Trial::parse(&serde_json::to_vec(case)?)
}

pub(super) fn load_case(img: &Image, source: &Value) -> Result<Value> {
    let actual = if let Some(name) = source.as_str() {
        serde_json::from_str(&img.text(&format!("Scenarios/{}", content::name(name)?))?)?
    } else {
        source.clone()
    };
    check(&actual)?;
    Ok(actual)
}

pub(super) fn evaluate(
    ws: &Workspace,
    data: &Path,
    scenario: &Value,
    draft: Option<&Value>,
) -> Result<Value> {
    let mut params = json!({"scenario":scenario});
    if let Some(d) = draft {
        params["draft"] = d.clone();
    }
    let mut scene = Room::open(ws, data, &params)?;
    let mut result = scene.complete()?;
    result["observedEvents"] = scene.events(&json!({"limit":256}))?;
    Ok(result)
}

/// Derive negative cases from a successful cast. Each case has an independent
/// reason and positive liveness check. Keep the authored prefix and omit later
/// actions so a failure is attributable to this edge.
fn generate(img: &Image, p: &Value) -> Result<Value> {
    let src = load_case(img, &p["scenario"])?;
    let actions = src["actions"].as_array().context("need cast action")?;
    // trial.lua indexes actions in file order but dispatches by frame.
    // A stable sort preserves the order of actions that share a frame.
    let mut scheduled: Vec<_> = (0..actions.len()).collect();
    scheduled.sort_by_key(|&index| actions[index]["frame"].as_u64());
    let i = if let Some(k) = p.get("action") {
        usize::try_from(k.as_u64().context("action is a zero-based index")?)?
    } else {
        scheduled
            .iter()
            .copied()
            .find(|&index| actions[index]["op"] == "cast" && actions[index]["expect"] != false)
            .context("need a successful cast action")?
    };
    let act = actions.get(i).context("invalid action index")?;
    ensure!(
        act["op"] == "cast" && act["expect"] != false,
        "expected a successful cast"
    );
    let definitions = img.json(field(&src, "plugin")?, "data")?;
    let ability = field(act, "name")?;
    let skill = &definitions["abilities"][ability];
    ensure!(skill.is_object(), "unknown ability");
    let actor = field(act, "actor")?;
    let tick = &act["frame"];
    let mut generated = Vec::new();
    let mut variant = |title: &str,
                       prep: Vec<Value>,
                       reason: &str,
                       mut cast: Value,
                       extra: Vec<Value>|
     -> Result<()> {
        let mut v = src.clone();
        v["title"] = json!(title);
        v["frames"] = tick.clone();
        v["captures"] = json!([]);
        if let Some(obj) = v.as_object_mut() {
            obj.remove("visual");
        }
        let mut seq: Vec<_> = scheduled
            .iter()
            .take_while(|&&index| index != i)
            .map(|&index| actions[index].clone())
            .collect();
        seq.extend(prep);
        cast["expect"] = json!(false);
        cast["reason"] = json!(reason);
        seq.push(cast);
        v["actions"] = json!(seq);
        let mut checks = vec![json!({"frame":tick,"actor":actor,"metric":"alive","value":1})];
        checks.extend(extra);
        v["assertions"] = json!(checks);
        check(&v)?;
        generated.push(v);
        Ok(())
    };
    let on_cooldown = skill["cooldown"].as_u64().unwrap_or(0) > 0;
    let winding = skill["castTime"].as_u64().unwrap_or(0) > 0 || skill["mode"] == "channel";
    let depleted =
        skill["charges"].as_u64().unwrap_or(1) == 1 && skill["recharge"].as_u64().unwrap_or(0) > 0;
    if on_cooldown || winding || depleted {
        let reason = if winding {
            "busy"
        } else if on_cooldown {
            "cooldown"
        } else {
            "charges"
        };
        variant(
            "double input",
            vec![act.clone()],
            reason,
            act.clone(),
            vec![],
        )?;
    }
    variant(
        "revoked",
        vec![json!({"frame":tick,"actor":actor,"op":"revoke","name":ability})],
        "not_granted",
        act.clone(),
        vec![json!({"frame":tick,"actor":actor,"metric":"granted","name":ability,"value":0})],
    )?;
    if skill["target"] == "unit" {
        let mut missing = act.clone();
        missing.as_object_mut().unwrap().remove("target");
        variant("missing unit", vec![], "unit", missing, vec![])?;
        if matches!(
            skill["relation"].as_str(),
            None | Some("enemy" | "ally" | "neutral")
        ) {
            let mut friendly = act.clone();
            friendly["target"] = json!(actor);
            variant("self as hostile target", vec![], "unit", friendly, vec![])?;
        }
    }
    if let Some(tags) = skill["blocked"].as_array() {
        for tag in tags.iter().take(4) {
            variant(
                "blocked actor",
                vec![json!({"frame":tick,"actor":actor,"op":"tag","name":tag})],
                "tags",
                act.clone(),
                vec![
                    json!({"frame":tick,"actor":actor,"metric":"tag","name":tag,"op":"gt","value":0}),
                ],
            )?;
        }
    }
    if let Some(attrs) = skill["cost"]["attributes"].as_object() {
        for (key, _) in attrs
            .iter()
            .filter(|(_, cost)| cost.as_i64().unwrap_or(0) > 0)
            .take(4)
        {
            let min = definitions["attributes"][key]["min"].as_i64().unwrap_or(0);
            variant(
                "insufficient attribute",
                vec![json!({"frame":tick,"actor":actor,"op":"attribute","name":key,"value":min})],
                "attribute",
                act.clone(),
                vec![
                    json!({"frame":tick,"actor":actor,"metric":"attributeBase","name":key,"value":min}),
                ],
            )?;
        }
    }
    Ok(json!({"sourceAction":i,"cases":generated,"saved":false}))
}

pub(super) fn first_failure(v: &Value) -> Option<Value> {
    let mut first = None;
    let mut tick = u64::MAX;
    for (group, what) in [("actions", "action"), ("assertions", "assertion")] {
        for item in v[group].as_array()? {
            let time = item[what]["frame"].as_u64().unwrap_or(u64::MAX);
            if time < tick
                && item["passed"] == false
                && !item["actual"].is_null()
                && (group != "assertions" || item["observed"] == true)
            {
                first = Some(
                    json!({"group":group,"condition":item[what],"actual":item["actual"],"reason":item["reason"]}),
                );
                tick = time;
            }
        }
    }
    first
}

fn shrink(ws: &Workspace, data: &Path, p: &Value, img: &Image) -> Result<Value> {
    let mut case = load_case(img, &p["scenario"])?;
    let draft = p.get("draft");
    let limit = number(p, "attempts", 1, 64, 16)?;
    let start = evaluate(ws, data, &case, draft)?;
    let signature = first_failure(&start)
        .context("need a reproducible failing action or observed assertion")?;
    let mut runs = 0;
    let mut discarded = 0;
    let measure = |v: &Value| {
        json!({"frames":v["frames"],"actors":v["actors"].as_object().map_or(0,|a|a.len()),
        "actions":v["actions"].as_array().map_or(0,Vec::len),"assertions":v["assertions"].as_array().unwrap().len()})
    };
    let before = measure(&case);
    let predicate = |candidate: &Value, runs: &mut u64| -> bool {
        if *runs >= limit || check(candidate).is_err() {
            return false;
        }
        *runs += 1;
        evaluate(ws, data, candidate, draft)
            .is_ok_and(|v| first_failure(&v).as_ref() == Some(&signature))
    };
    let mut shorter = case.clone();
    shorter["captures"] = json!([]);
    shorter.as_object_mut().unwrap().remove("visual");
    let end = signature["condition"]["frame"].as_u64().unwrap();
    shorter["frames"] = json!(end);
    for key in ["actions", "assertions"] {
        if let Some(seq) = shorter[key].as_array_mut() {
            seq.retain(|a| a["frame"].as_u64().unwrap() <= end);
        }
    }
    if signature["group"] == "assertions" {
        shorter["assertions"] = json!([signature["condition"]]);
    }
    if predicate(&shorter, &mut runs) {
        case = shorter;
    }
    // Chunk reduction first, then individual commands. Never trade one
    // exception for a different failure or for an unobserved sample.
    let mut stride = case["actions"].as_array().map_or(0, Vec::len);
    while stride > 0 && runs < limit {
        let mut i = 0;
        while i < case["actions"].as_array().unwrap().len() && runs < limit {
            let mut v = case.clone();
            let steps = v["actions"].as_array_mut().unwrap();
            let to = (i + stride).min(steps.len());
            steps.drain(i..to);
            if predicate(&v, &mut runs) {
                case = v;
            } else {
                i += stride;
                discarded += 1;
            }
        }
        stride = if stride == 1 { 0 } else { stride.div_ceil(2) };
    }
    let names: Vec<_> = case["actors"]
        .as_object()
        .context("missing actors")?
        .keys()
        .cloned()
        .collect();
    for name in names {
        if runs >= limit {
            break;
        }
        let mut v = case.clone();
        v["actors"].as_object_mut().unwrap().remove(&name);
        if predicate(&v, &mut runs) {
            case = v;
        }
    }
    let verified = evaluate(ws, data, &case, draft)?;
    ensure!(
        first_failure(&verified).as_ref() == Some(&signature),
        "unstable failure, refusing reduced result"
    );
    ensure!(
        Image::read(ws)?.revision() == img.revision(),
        "conflict: project changed while minimizing"
    );
    Ok(
        json!({"failure":signature,"attempts":runs,"limit":limit,"discarded":discarded,
        "before":before,"after":measure(&case),"verified":true,"scenario":case,"saved":false}),
    )
}

pub(super) fn suite(ws: &Workspace, data: &Path, p: &Value, image: &Image) -> Result<Value> {
    let mut suites = BTreeMap::new();
    let mut successes = 0u64;
    let mut total = 0u64;
    let mut ok = true;
    let base = image.revision();
    for (path, raw) in &image.files {
        let Some(name) = path.strip_prefix("Scenarios/") else {
            continue;
        };
        let case: Value = serde_json::from_str(&normalized(raw)?)?;
        let trial = check(&case)?;
        ensure!(trial.frames <= 3598, "scenario too long");
        total += 1;
        let result = evaluate(ws, data, &case, p.get("draft"));
        match result {
            Ok(v) => {
                ok &= v["ok"] == true;
                if v["ok"] == true {
                    successes += 1
                }
                suites.insert(
                    name.to_owned(),
                    json!({"ok":v["ok"],"frames":v["observedFrame"],
                    "mapDigest":v["state"]["mapDigest"],"hash":v["state"]["hash"],
                    "seed":v["state"]["seed"],"timing":v["state"]["timing"],
                    "actions":v["actions"],"assertions":v["assertions"],
                    "traceHash":v["observedEvents"]["streamHash"], "observed":v["observedEvents"]["observed"],
                    "traceComplete":v["observedEvents"]["omitted"]==0,"eventsEvicted":v["observedEvents"]["evicted"],
                    "eventsDropped":v["observedEvents"]["dropped"]}),
                );
            }
            Err(e) => {
                ok = false;
                suites.insert(
                    name.to_owned(),
                    json!({"ok":false,"error":format!("{e:#}")}),
                );
            }
        }
    }
    ensure!(total != 0, "no acceptance scenarios");
    ensure!(
        Image::read(ws)?.revision() == base,
        "conflict: project changed while running tests"
    );
    Ok(
        json!({"ok":ok,"revision":base,"acceptance":image.acceptance(),"scenarios":suites,
        "passed":successes,"total":total,"draft":p.get("draft").is_some(),"rendered":false}),
    )
}

fn diff(a: &Value, b: &Value) -> Result<Value> {
    let mut details = Vec::new();
    let mut stable = true;
    let mut first: Option<Value> = None;
    let group = a["scenarios"].as_object().context("invalid baseline")?;
    for (k, base) in group {
        let actual = &b["scenarios"][k];
        let mut mismatches = vec![];
        for (key, obj) in [("assertions", "assertion"), ("actions", "action")] {
            for (i, v) in base[key]
                .as_array()
                .context("invalid test observations")?
                .iter()
                .enumerate()
            {
                let other = &actual[key][i];
                if v == other {
                    continue;
                }
                let row = json!({"scenario":k,"frame":v[obj]["frame"],"group":key,"index":i+1,
                    "expected":v,"observed":other});
                if first
                    .as_ref()
                    .is_none_or(|old| old["frame"].as_u64() > row["frame"].as_u64())
                {
                    first = Some(row.clone());
                }
                if mismatches.len() < 12 {
                    mismatches.push(row);
                }
            }
        }
        let complete = base["traceComplete"] == true && actual["traceComplete"] == true;
        let changed = !complete
            || base["hash"] != actual["hash"]
            || base["traceHash"] != actual["traceHash"]
            || base["mapDigest"] != actual["mapDigest"]
            || !mismatches.is_empty()
            || actual["ok"] != true;
        stable &= !changed;
        details.push(json!({"name":k,"equal":!changed,"before":base["timing"],"after":actual["timing"],
            "sameHash":base["hash"]==actual["hash"],"traceComplete":complete,"sameTrace":complete && base["traceHash"]==actual["traceHash"],
            "sameMap":base["mapDigest"]==actual["mapDigest"],"differences":mismatches,
            "error":actual.get("error")}));
    }
    Ok(
        json!({"ok":b["ok"]==true && stable,"assertionsPassed":b["ok"],"sameSimulation":stable,
        "firstObservedDifference":first,"from":a["revision"],"to":b["revision"],"details":details}),
    )
}

pub(super) fn run(s: &Service, mode: &str, p: &Value) -> Result<Value> {
    let img = Image::read(&s.ws)?;
    if mode == "generate" {
        return generate(&img, p);
    }
    let dir = simulation::data_dir(&s.ws, s.data.as_deref())?;
    if mode == "minimize" {
        return shrink(&s.ws, &dir, p, &img);
    }
    if mode == "suite" {
        return suite(&s.ws, &dir, p, &img);
    }
    let home = transaction::folder(&transaction::home(&s.ws)?, "baselines")?;
    if mode == "accept" {
        ensure!(
            field(p, "base")? == img.revision(),
            "conflict: baseline requires current project"
        );
        let result = suite(&s.ws, &dir, p, &img)?;
        ensure!(
            result["ok"] == true
                && result["scenarios"]
                    .as_object()
                    .is_some_and(|suite| suite.values().all(|v| v["traceComplete"] == true)),
            "refusing to seal failing tests or incomplete streams, inspect test.suite"
        );
        let raw = serde_json::to_vec(&result)?;
        ensure!(raw.len() <= 16 << 20, "baseline exceeds 16 MiB");
        let id = sha256_hex(&raw);
        let dest = home.join(format!("{id}.json"));
        if dest.try_exists()? {
            ensure!(
                read_bounded(&dest, 16 << 20)? == raw,
                "previous baseline changed"
            );
        } else {
            put_file(&home, Path::new(&format!("{id}.json")), &raw)?;
        }
        Ok(
            json!({"baseline":id,"passed":result["passed"],"revision":result["revision"],"acceptance":result["acceptance"]}),
        )
    } else {
        compare(
            &s.ws,
            field(p, "baseline")?,
            &img,
            &suite(&s.ws, &dir, p, &img)?,
        )
    }
}
pub(super) fn compare(ws: &Workspace, id: &str, img: &Image, actual: &Value) -> Result<Value> {
    let home = transaction::folder(&transaction::home(ws)?, "baselines")?;
    ensure!(
        id.len() == 64 && id.bytes().all(|c| c.is_ascii_hexdigit()),
        "invalid baseline"
    );
    let raw = read_bounded(&home.join(format!("{id}.json")), 16 << 20)?;
    ensure!(sha256_hex(&raw) == id, "baseline content changed");
    let base: Value = serde_json::from_slice(&raw)?;
    ensure!(
        base["acceptance"] == img.acceptance(),
        "acceptance scenarios changed, refusing comparison to a different test set"
    );
    diff(&base, actual)
}
