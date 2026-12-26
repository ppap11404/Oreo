//! Offline trial format. Validate all references up front, instrument a copy,
//! compare in the editor. No generated source or actions enter an export.
use super::*;
use serde::Serialize;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Trial {
    version: u32,
    // An editor caption never affects the simulated script or its budget.
    #[serde(default, skip_serializing)]
    title: Option<String>,
    pub(super) map: String,
    pub(super) plugin: String,
    #[serde(default = "default_seed")]
    pub(super) seed: u32,
    pub(super) frames: u32,
    #[serde(default)]
    pub(super) captures: Vec<u32>,
    #[serde(default, skip_serializing)]
    pub(super) visual: bool,
    actors: BTreeMap<String, Actor>,
    #[serde(default)]
    actions: Vec<Action>,
    assertions: Vec<Check>,
}
fn default_seed() -> u32 {
    1592590337
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Actor {
    owner: String,
    #[serde(rename = "type")]
    kind: Option<String>,
    archetype: Option<String>,
    at: Option<[u16; 2]>,
    index: Option<u16>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Action {
    frame: u32,
    actor: String,
    op: String,
    name: Option<String>,
    field: Option<String>,
    target: Option<String>,
    cell: Option<[u16; 2]>,
    duration: Option<u32>,
    value: Option<i32>,
    expect: Option<bool>,
    reason: Option<String>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Check {
    frame: u32,
    actor: Option<String>,
    metric: String,
    name: Option<String>,
    field: Option<String>,
    #[serde(default = "eq")]
    op: String,
    value: i32,
}
fn eq() -> String {
    "eq".to_owned()
}

fn ident(s: &str) -> bool {
    (1..=48).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.bytes()
            .all(|v| v.is_ascii_alphanumeric() || matches!(v, b'_' | b'.' | b'-'))
}
fn named(name: &Option<String>, yes: bool) -> bool {
    name.is_some() == yes && name.as_deref().is_none_or(ident)
}
fn valid_cell(xy: Option<[u16; 2]>) -> bool {
    xy.is_none_or(|[x, y]| x < 4096 && y < 4096)
}

const REASONS: &[&str] = &[
    "not_granted",
    "actor",
    "passive",
    "busy",
    "cooldown",
    "charges",
    "tags",
    "owner",
    "ammo",
    "money",
    "resources",
    "attribute",
    "payment",
    "unit",
    "cell",
    "range",
    "direction",
    "target_tags",
    "query",
    "dense",
    "empty",
];

impl Trial {
    pub(super) fn parse(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() <= 128 * 1024, "测试定义超过 128 KiB");
        let plan: Self =
            serde_json::from_slice(bytes.strip_prefix(&[239, 187, 191]).unwrap_or(bytes))?;
        ensure!(
            plan.version == 1 && ident(&plan.plugin),
            "需要 version=1 和有效插件 ID"
        );
        if let Some(t) = &plan.title {
            ensure!(
                !t.trim().is_empty() && t.chars().count() <= 64 && !t.chars().any(char::is_control),
                "场景标题需要 1 到 64 个可显示字符"
            );
        }
        ensure!(
            !plan.map.is_empty() && plan.map.len() <= 512,
            "需要 --maps 返回的地图 ID"
        );
        ensure!(
            (1..=3598).contains(&plan.frames) && (1..=i32::MAX as u32).contains(&plan.seed),
            "frames 取值 1 到 3598，seed 取正 32 位整数"
        );
        ensure!(
            plan.actors.len() <= 32
                && plan.actions.len() <= 256
                && (1..=256).contains(&plan.assertions.len()),
            "最多 32 个对象、256 个动作，需要 1 到 256 项断言"
        );
        let valid = |n| (1..=plan.frames).contains(&n);
        ensure!(
            !plan.visual || (1..=4).contains(&plan.captures.len()),
            "visual requires 1..4 captures"
        );
        let unique: BTreeSet<_> = plan.captures.iter().copied().collect();
        ensure!(
            unique.len() == plan.captures.len()
                && unique.len() <= 12
                && unique.into_iter().all(valid),
            "最多 12 个互不重复的截图帧，且须在测试内"
        );
        for (id, a) in &plan.actors {
            ensure!(
                ident(id)
                    && matches!(a.owner.as_str(), "human" | "enemy")
                    && a.kind.as_deref().is_none_or(ident)
                    && a.archetype.as_deref().is_none_or(ident)
                    && valid_cell(a.at),
                "对象 {id} 的名称、阵营、类型或格子无效"
            );
            if a.at.is_some() {
                ensure!(
                    a.index.is_none() && (a.kind.is_some() ^ a.archetype.is_some()),
                    "生成 {id} 时请指定 type 或 archetype 其中一项"
                );
            } else {
                ensure!(
                    (1..=256).contains(&a.index.unwrap_or(1)),
                    "{id} 的 index 应为 1 到 256"
                );
            }
        }
        let mut work = BTreeMap::<u32, usize>::new();
        for (i, a) in plan.actions.iter().enumerate() {
            let n = i + 1;
            ensure!(
                valid(a.frame)
                    && plan.actors.contains_key(&a.actor)
                    && a.target
                        .as_ref()
                        .is_none_or(|id| plan.actors.contains_key(id))
                    && valid_cell(a.cell),
                "动作 {n} 帧号、对象或格子错误"
            );
            *work.entry(a.frame).or_default() += 1;
            let op = a.op.as_str();
            let args = match op {
                "cast" | "effect" | "tag" | "untag" | "dispel" | "grant" | "cancel" | "revoke"
                | "ai" => "name",
                "damage" | "attribute" => "value name",
                "component" => "value name field",
                "heal" => "value",
                "move" | "attack" | "teleport" | "stopAI" => "",
                _ => bail!("动作 {n} 未知操作 {op}"),
            };
            ensure!(
                named(&a.name, args.contains("name"))
                    && named(&a.field, args.contains("field"))
                    && (a.value.is_some() == args.contains("value")),
                "动作 {n} 的 {op} 参数错误，需要 [{args}]"
            );
            ensure!(
                a.duration
                    .is_none_or(|d| op == "tag" && (1..=1000000).contains(&d))
                    && a.value.is_none_or(|v| match op {
                        "heal" | "damage" => (1..=1000000000).contains(&v),
                        _ => (-1000000000..=1000000000).contains(&v),
                    }),
                "动作 {n} 时长或数值无效"
            );
            let pointing = match op {
                "cast" => a.target.is_none() || a.cell.is_none(),
                "effect" => a.cell.is_none(),
                "attack" | "damage" => a.target.is_some() && a.cell.is_none(),
                "move" | "teleport" => a.target.is_none() && a.cell.is_some(),
                _ => a.target.is_none() && a.cell.is_none(),
            };
            ensure!(pointing, "动作 {n} 目标错误");
            if let Some(reason) = &a.reason {
                ensure!(
                    op == "cast" && a.expect == Some(false) && REASONS.contains(&reason.as_str()),
                    "动作 {n} 的 reason 仅限预期失败的 cast，取值请查 --describe"
                );
            }
        }
        for (i, q) in plan.assertions.iter().enumerate() {
            let n = i + 1;
            ensure!(
                valid(q.frame) && matches!(q.op.as_str(), "eq" | "ne" | "gt" | "ge" | "lt" | "le"),
                "断言 {n} 帧号或比较符错误"
            );
            *work.entry(q.frame).or_default() += 1;
            let metric = q.metric.as_str();
            let global = matches!(metric, "ai" | "entities" | "timers");
            let simple = matches!(
                metric,
                "alive" | "health" | "lostHealth" | "money" | "x" | "y"
            );
            ensure!(
                simple
                    || global
                    || matches!(
                        metric,
                        "event"
                            | "attribute"
                            | "component"
                            | "effect"
                            | "tag"
                            | "resource"
                            | "granted"
                            | "casting"
                            | "cooldown"
                            | "charges"
                            | "capacity"
                            | "recharge"
                    ),
                "断言 {n} 未知指标 {metric}"
            );
            ensure!(
                (q.actor.is_none() == global)
                    && q.actor.as_ref().is_none_or(|a| plan.actors.contains_key(a))
                    && named(&q.name, !simple)
                    && named(&q.field, metric == "component"),
                "断言 {n} 缺失或多余对象、名称或字段"
            );
            if metric == "event" {
                ensure!(
                    q.name
                        .as_deref()
                        .is_some_and(|value| value.split_once('.').is_some_and(
                            |(event, id)| matches!(
                                event,
                                "OnAbilityCast"
                                    | "OnAbilityPulse"
                                    | "OnAbilityEnd"
                                    | "OnAbilityRejected"
                                    | "OnEffectApplied"
                                    | "OnEffectRemoved"
                            ) && ident(id)
                        )),
                    "断言 {n} 未知事件或缺少事件名后的定义 ID"
                );
            }
            if global {
                let k = q.name.as_deref().unwrap();
                ensure!(
                    if metric == "ai" {
                        matches!(k, "active" | "steps" | "lag" | "late" | "peakLag" | "total")
                    } else if metric == "timers" {
                        matches!(
                            k,
                            "user"
                                | "internal"
                                | "timelines"
                                | "limit"
                                | "available"
                                | "peak"
                                | "rejected"
                                | "lag"
                                | "late"
                                | "peakLag"
                        )
                    } else {
                        matches!(k, "entities" | "rows" | "words")
                    },
                    "断言 {n} 未知统计字段"
                );
            }
        }
        ensure!(
            work.values().all(|&n| n <= 32),
            "单帧最多 32 项测试操作和断言"
        );
        Ok(plan)
    }

    // Check static definitions before injecting the observer. A typo in
    // "OnAbilityCast.X" or "granted X" must not pass a zero assertion.
    // Read the draft's actual bytes, not Document.plugins' pre-edit view.
    pub(super) fn validate_names(&self, doc: &Document) -> Result<()> {
        let plugin = doc
            .plugins
            .iter()
            .find(|p| p["id"] == self.plugin)
            .context("project has no such enabled plugin")?;
        let folder = plugin["folder"].as_str().context("missing plugin folder")?;
        let data = match doc.roles.get(&(folder.into(), "data".into())) {
            None => Value::Null,
            Some(path) => serde_json::from_str(&normalized(
                doc.files
                    .get(path)
                    .context("missing gameplay definitions")?,
            )?)?,
        };
        let require = |group: &str, name: &str, path: &str| -> Result<()> {
            ensure!(
                data[group].get(name).is_some_and(|v| !v.is_null()),
                "{path}: undefined {}/{group}/{name}",
                self.plugin
            );
            Ok(())
        };
        for (id, a) in &self.actors {
            if let Some(name) = &a.archetype {
                require("archetypes", name, &format!("/actors/{id}/archetype"))?;
            }
        }
        for (i, a) in self.actions.iter().enumerate() {
            let group = match a.op.as_str() {
                "cast" | "cancel" | "revoke" | "grant" => "abilities",
                "effect" | "dispel" => "effects",
                "ai" => "behaviors",
                _ => continue,
            };
            require(
                group,
                a.name.as_deref().context("missing name")?,
                &format!("/actions/{i}/name"),
            )?;
        }
        for (i, q) in self.assertions.iter().enumerate() {
            let Some(name) = q.name.as_deref() else {
                continue;
            };
            let (group, key) = match q.metric.as_str() {
                "event" => {
                    let (event, id) = name.split_once('.').context("event id required")?;
                    (
                        if event.starts_with("OnEffect") {
                            "effects"
                        } else {
                            "abilities"
                        },
                        id,
                    )
                }
                "granted" | "casting" | "cooldown" | "charges" | "capacity" | "recharge" => {
                    ("abilities", name)
                }
                "effect" => ("effects", name),
                _ => continue, // Other names may be defined at run time in Lua.
            };
            require(group, key, &format!("/assertions/{i}/name"))?;
        }
        Ok(())
    }

    pub(super) fn instrument(&self, doc: &mut Document) -> Result<()> {
        self.validate_names(doc)?;
        let plugin = doc
            .plugins
            .iter()
            .find(|p| p["id"] == self.plugin)
            .context("项目没有启用该插件")?;
        let role = (
            plugin["folder"].as_str().unwrap().to_owned(),
            "simulation".to_owned(),
        );
        let rel = doc
            .roles
            .get(&role)
            .context("场景测试需要 simulation 入口")?;
        let source = doc.files.get_mut(rel).context("缺少模拟脚本")?;
        let mut lua = format!(
            "local function run_project(...)\n{}\nend\nrun_project()\ndo\nlocal case=",
            normalized(source)?
        );
        vera20k_core::sim::gameplay_sdk::lua_value(&serde_json::to_value(self)?, &mut lua);
        lua.push('\n');
        lua.push_str("local reasons=");
        vera20k_core::sim::gameplay_sdk::lua_value(&serde_json::to_value(REASONS)?, &mut lua);
        lua.push('\n');
        lua.push_str(&include_str!("trial.lua").replace("\r\n", "\n"));
        lua.push_str("\nend\n");
        ensure!(lua.len() <= LIMIT, "模拟脚本加测试定义超过 256 KiB");
        *source = lua.into_bytes();
        Ok(())
    }

    pub(super) fn verdict(&self, samples: &Value) -> (Value, Value, bool) {
        let mut success = samples["frame"].as_u64() == Some(self.frames as u64);
        let actions: Vec<_> = self
            .actions
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let actual = samples[format!("a{}", i + 1)].as_i64().map(|v| v != 0);
                let reason = samples[format!("r{}", i + 1)]
                    .as_u64()
                    .and_then(|v| usize::try_from(v).ok())
                    .and_then(|i| i.checked_sub(1))
                    .and_then(|i| REASONS.get(i).copied());
                let passed = actual == Some(a.expect.unwrap_or(true))
                    && a.reason.as_deref().is_none_or(|r| Some(r) == reason);
                success &= passed;
                json!({"index":i+1,"action":a,"actual":actual,"reason":reason,"passed":passed})
            })
            .collect();
        let checks:Vec<_>=self.assertions.iter().enumerate().map(|(i,q)|{
            let actual=samples[format!("q{}",i+1)].as_i64();
            let expected=i64::from(q.value);
            let observed=samples[format!("t{}",i+1)].as_u64()==Some(q.frame as u64);
            let passed=observed && actual.is_some_and(|n|match q.op.as_str(){
                "eq"=>n==expected,"ne"=>n!=expected,"lt"=>n<expected,"le"=>n<=expected,
                "gt"=>n>expected,"ge"=>n>=expected,_=>false
            });
            success &= passed;
            json!({"index":i+1,"assertion":q,"observed":observed,"actual":actual,"passed":passed})
        }).collect();
        (Value::Array(actions), Value::Array(checks), success)
    }
}

impl Workspace {
    pub fn trial_format() -> Value {
        json!({
            "version":1,"save":false,
            "syntax":"--scenario FILE [--draft FILE] --json or --suite [--draft FILE] --json",
            "fields":["version","title","plugin","map","seed","frames","captures","visual","actors","actions","assertions"],
            "title":"Optional editor caption, 1 to 64 characters","limits":{"frames":3598,"actors":32,"captures":12,"visualCaptures":4,"actions":256,"assertions":256,"perFrame":32,"files":64,"bytes":131072},
            "comparisons":["eq","ne","gt","ge","lt","le"],
            "actors":"owner human or enemy, type and optional index to bind. With at:[x,y] supply one type or archetype to spawn.",
            "actions":{"cast":"name, optional target or cell, optional reason with expect:false","grant":"name","cancel":"name","revoke":"name","effect":"name, optional target","dispel":"name","tag":"name, optional duration","untag":"name","attribute":"name, value","component":"name, field, value","ai":"name","stopAI":"","heal":"value","damage":"target, name (warhead), value","move":"cell","attack":"target","teleport":"cell"},
            "castRejections":REASONS,
            "metrics":{"simple":["alive","health","lostHealth","money","x","y"],"named":["attribute","effect","tag","resource","granted","casting","cooldown","charges","capacity","recharge"],"component":"name and field","event":"OnAbilityCast, OnAbilityPulse, OnAbilityRejected, OnAbilityEnd, OnEffectApplied or OnEffectRemoved followed by .ID","global":{"ai":["active","steps","lag","late","peakLag","total"],"entities":["entities","rows","words"],"timers":["user","internal","timelines","limit","available","peak","rejected","lag","late","peakLag"]}},
            "example":{"version":1,"plugin":"lab.arc","map":"sample/breakwater.map","frames":30,"captures":[25],"actors":{"pilot":{"owner":"human","type":"APOC"},"lead":{"owner":"enemy","type":"TRUCKA"}},"actions":[{"frame":20,"actor":"pilot","op":"cast","name":"Arc","target":"lead"},{"frame":21,"actor":"pilot","op":"cast","name":"Arc","target":"lead","expect":false,"reason":"busy"}],"assertions":[{"frame":26,"actor":"lead","metric":"lostHealth","op":"gt","value":0}]},
            "exit":"0 only when all observations, actions, captures and match checks pass. Scenario frames start at 1. Actions precede checks on a frame."
        })
    }

    pub fn run_scenario(&mut self, source: &[u8], draft: Option<&[u8]>) -> Result<Value> {
        let plan = Trial::parse(source)?;
        let mut doc = Document::read(&self.root)?;
        if let Some(bytes) = draft {
            doc.apply(serde_json::from_slice(
                bytes.strip_prefix(&[239, 187, 191]).unwrap_or(bytes),
            )?)?;
        }
        self.staged_check(&doc)?;
        plan.instrument(&mut doc)?;
        self.staged_check(&doc)?;
        let (mut report, tmp) = self.play_trial(&doc, &plan)?;
        let (actions, checks, passed) = plan.verdict(&report["probe"]["samples"]);
        let mut ok = report["ok"] == true && passed;
        let artifacts = tempfile::Builder::new()
            .prefix("Trial-")
            .tempdir_in(self.output()?)?;
        let mut pictures = Vec::new();
        for &frame in &plan.captures {
            let file = format!("frame-{frame:04}.png");
            let source = tmp.path().join(&file);
            if !source.try_exists()? {
                pictures.push(json!({"frame":frame,"captured":false}));
                ok = false;
                continue;
            }
            let png = read_bounded(&source, 16 << 20)?;
            ensure!(
                png.starts_with(b"\x89PNG\r\n\x1a\n") && png.len() >= 24,
                "无效的截图"
            );
            put_file(artifacts.path(), Path::new(&file), &png)?;
            let visual = if plan.visual {
                forge::visual::collect(tmp.path(), artifacts.path(), frame)?
            } else {
                Value::Null
            };
            let u32_at = |k: usize| u32::from_be_bytes(png[k..k + 4].try_into().unwrap());
            pictures.push(json!({"frame":frame,"captured":true,"visual":visual,"width":u32_at(16),"height":u32_at(20),"file":pretty(&artifacts.path().join(file))}));
        }
        if let Some(probe) = report["probe"].as_object_mut() {
            probe.remove("samples");
        }
        let result = json!({"ok":ok,"protocol":1,"title":plan.title,"plugin":plan.plugin,"map":plan.map,"seed":plan.seed,
            "frames":plan.frames,"revision":doc.revision,"draft":draft.is_some(),"saved":false,
            "actions":actions,"assertions":checks,"captures":pictures,"preview":report,
            "trial":artifacts.path().file_name().and_then(|s|s.to_str()),
            "report":pretty(&artifacts.path().join("report.json"))});
        put_file(
            artifacts.path(),
            Path::new("report.json"),
            &serde_json::to_vec_pretty(&result)?,
        )?;
        put_file(artifacts.path(), Path::new("scenario.json"), source)?;
        let _ = artifacts.keep();
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn trial() -> Value {
        json!({"version":1,"plugin":"lab","map":"sample/breakwater.map","frames":12,"captures":[1,12],
           "actors":{"unit":{"owner":"human","type":"MTNK","at":[30,30]}},
           "actions":[{"frame":2,"actor":"unit","op":"cast","name":"Beam","expect":false}],
           "assertions":[{"frame":3,"actor":"unit","metric":"health","op":"gt","value":0}]})
    }
    fn parse(v: Value) -> Result<Trial> {
        Trial::parse(&serde_json::to_vec(&v)?)
    }
    #[test]
    fn gameplay_studio_trial_refuses_invalid_dsl() {
        assert!(parse(trial()).is_ok());
        for (path, value) in [
            ("/frames", json!(0)),
            ("/actions/0/actor", json!("missing")),
            ("/actions/0/op", json!("eval")),
            ("/actions/0/name", json!("x()\nerror()")),
            ("/captures/1", json!(1)),
            ("/captures/1", json!(14)),
            ("/actors/unit/at", json!([-1, 4])),
            ("/assertions/0/metric", json!("typo")),
            ("/assertions/0/frame", json!(13)),
            ("/assertions", json!([])),
        ] {
            let mut v = trial();
            *v.pointer_mut(path).unwrap() = value;
            assert!(parse(v).is_err(), "{path}");
        }
        let mut v = trial();
        v["actions"][0]["code"] = json!("doSomething()");
        assert!(parse(v).is_err());
    }
    #[test]
    fn gameplay_studio_trial_describes_and_checks_rejections() {
        let description = Workspace::trial_format();
        assert!(parse(description["example"].clone()).is_ok());
        let mut v = trial();
        v["actions"][0]["reason"] = json!("busy");
        let t = parse(v.clone()).unwrap();
        let mut samples = json!({"frame":12,"a1":0,"t1":3,"q1":2});
        assert!(!t.verdict(&samples).2);
        samples["r1"] = json!(REASONS.iter().position(|&r| r == "cooldown").unwrap() + 1);
        assert!(!t.verdict(&samples).2);
        samples["r1"] = json!(REASONS.iter().position(|&r| r == "busy").unwrap() + 1);
        assert!(t.verdict(&samples).2);
        v["actions"][0]["expect"] = json!(true);
        assert!(parse(v).is_err());
    }
    #[test]
    fn gameplay_studio_trial_checks_global_timer_fields() {
        let mut plan = trial();
        for key in [
            "user",
            "internal",
            "timelines",
            "limit",
            "available",
            "peak",
            "rejected",
            "lag",
            "late",
            "peakLag",
        ] {
            plan["assertions"] = json!([{"frame":5,"metric":"timers","name":key,"value":1}]);
            assert!(parse(plan.clone()).is_ok());
        }
        plan["assertions"][0]["name"] = json!("unknown");
        assert!(parse(plan).is_err());
    }
    #[test]
    fn gameplay_studio_trial_rejects_missing_frames_and_empty_results() {
        let t = parse(trial()).unwrap();
        let pass = json!({"frame":12,"a1":0,"t1":3,"q1":1});
        assert!(t.verdict(&pass).2);
        for k in ["frame", "a1", "t1", "q1"] {
            let mut v = pass.clone();
            v.as_object_mut().unwrap().remove(k);
            assert!(!t.verdict(&v).2, "missing {k}");
        }
        let mut v = pass;
        v["t1"] = json!(4);
        assert!(!t.verdict(&v).2);
        v["t1"] = json!(3);
        v["q1"] = json!(0);
        assert!(!t.verdict(&v).2);
    }
}

// Only the desktop editor starts a worker. It owns its own Workspace and
// immutable draft. No Slint handle, file lock or borrowed document crosses
// threads. Status polling keeps the editor responsive during GPU readback.
impl Workspace {
    pub(super) fn plans(&self) -> Result<BTreeMap<String, PathBuf>> {
        let mut found = BTreeMap::new();
        let base = Path::new("Scenarios");
        if !check_path(&self.root, base, true)? {
            return Ok(found);
        }
        for (i, entry) in fs::read_dir(self.root.join(base))?.enumerate() {
            ensure!(i < 256, "测试目录条目过多");
            let item = entry?;
            let name = item
                .file_name()
                .into_string()
                .map_err(|_| anyhow!("测试文件名需使用 UTF-8"))?;
            if !name.to_lowercase().ends_with(".json") {
                continue;
            }
            ensure!(
                found.len() < 64 && safe_component(&name) && plain(&item.path())?.is_file(),
                "最多 64 个 JSON 测试文件，不允许目录链接"
            );
            found.insert(name, item.path());
        }
        Ok(found)
    }
    pub(super) fn list_scenarios(&self) -> Result<Value> {
        let mut list = Vec::new();
        for (name, path) in self.plans()? {
            let entry = match read_bounded(&path, 128 << 10).and_then(|data| Trial::parse(&data)) {
                Ok(plan) => json!({"name":name,"title":plan.title.as_deref().unwrap_or(&name),
                    "detail":format!("{} 帧  ·  {} 项断言",plan.frames,plan.assertions.len()),
                    "hint":format!("{}\n{}\n{} 个动作，{} 张截图",name,plan.map,plan.actions.len(),plan.captures.len())}),
                Err(e) => {
                    json!({"name":name,"title":name,"detail":"定义有误","hint":format!("{e:#}")})
                }
            };
            list.push(entry);
        }
        Ok(json!(list))
    }
    pub(super) fn start_scenario(&mut self, body: &[u8]) -> Result<Value> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Request {
            name: String,
            draft: Value,
        }
        let req: Request = serde_json::from_slice(body)?;
        ensure!(self.trial.is_none(), "已有测试正在运行");
        // '*' cannot be a scenario file. An empty or misspelled name
        // must never start a batch by accident.
        let source = if req.name == "*" {
            None
        } else {
            let path = self.plans()?.remove(&req.name).context("测试文件已移动")?;
            Some(read_bounded(&path, 128 << 10)?)
        };
        let draft = serde_json::to_vec(&req.draft)?;
        let mut runner = Workspace::open(&self.root, self.game.as_deref(), false)?;
        self.trial = Some(
            std::thread::Builder::new()
                .name("studio-trial".into())
                .spawn(move || match source {
                    Some(input) => runner.run_scenario(&input, Some(&draft)),
                    None => runner.run_suite(Some(&draft)),
                })?,
        );
        Ok(json!({"started":true,"name":req.name}))
    }
    pub fn run_suite(&mut self, draft: Option<&[u8]>) -> Result<Value> {
        // Run the entire suite on one snapshot. A concurrent change to a map,
        // asset or assertion cannot silently split one report across versions.
        let image = forge::content::Image::read(self)?;
        let id = image.revision();
        let (_dir, mut staged) = image.isolated(self)?;
        drop(image);
        let result = staged.run_frozen_suite(draft, &id)?;
        ensure!(
            forge::content::Image::read(self)?.revision() == id,
            "conflict: project changed during the graphical suite"
        );
        Ok(result)
    }
    fn run_frozen_suite(&mut self, draft: Option<&[u8]>, id: &str) -> Result<Value> {
        let cases = self.plans()?;
        ensure!(
            !cases.is_empty(),
            "请在项目的 Scenarios 文件夹放入 JSON 场景"
        );
        let revision = Document::read(&self.root)?.revision;
        // Snapshot the bounded test definitions before launching the first
        // process. A concurrent edit must not silently select a new test.
        let cases: Vec<_> = cases
            .into_iter()
            .map(|(name, path)| (name, read_bounded(&path, 128 << 10)))
            .collect();
        let mut results = Vec::new();
        let mut passed = 0_usize;
        for (name, source) in cases {
            ensure!(
                Document::read(&self.root)?.revision == revision,
                "测试期间项目已修改，停止本次批量运行"
            );
            let answer = source.and_then(|data| self.run_scenario(&data, draft));
            ensure!(
                Document::read(&self.root)?.revision == revision,
                "测试期间项目已修改，停止本次批量运行"
            );
            let mut row = answer.unwrap_or_else(|e| json!({"ok":false,"error":format!("{e:#}")}));
            if row["ok"] == true {
                passed += 1;
            }
            row["name"] = json!(name);
            results.push(row);
        }
        let dir = tempfile::Builder::new()
            .prefix("Suite-")
            .tempdir_in(self.output()?)?;
        let summary = json!({"ok":results.len()==passed,"protocol":1,"passed":passed,"total":results.len(),
            "saved":false,"revision":revision,"projectRevision":id,"draft":draft.is_some(),"cases":results,
            "report":pretty(&dir.path().join("suite.json"))});
        put_file(
            dir.path(),
            Path::new("suite.json"),
            &serde_json::to_vec_pretty(&summary)?,
        )?;
        let _ = dir.keep();
        Ok(summary)
    }
}
