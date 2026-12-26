#![cfg(not(target_arch = "wasm32"))]
slint::slint! { #[edition = "1.19"] export { Editor, StartupError, Item, Field, Tile, Link } from "editor.slint"; }
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    time::Duration,
};
mod graph;
mod present;
type Host = Box<dyn FnMut(&str, Value) -> Result<Value>>;
type Catalog = Vec<(i32, String, String, String, String, Value, i32)>;
type Edit = (usize, String, String);
struct Studio {
    host: Host,
    base: Value,
    project: Value,
    catalog: Catalog,
    plugin: usize,
    tab: i32,
    doc: String,
    role: String,
    selected: usize,
    section: String,
    map: String,
    undo: Vec<Vec<Edit>>,
    redo: Vec<Vec<Edit>>,
    pending: BTreeMap<String, String>,
    dialog: String,
    options: Vec<Item>,
    wire: Option<usize>,
    frame: i32,
    repeat: bool,
    snap: bool,
    visible: bool,
    typing: bool,
    running: bool,
    zoom: f32,
    preview: bool,
    viewport: (i32, i32),
}
fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn arr(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn trial_detail(r: &Value) -> String {
    if let Some(err) = r["error"]
        .as_str()
        .or(r["preview"]["script_errors"][0].as_str())
        .or(r["preview"]["report"]["reason"]
            .as_str()
            .filter(|s| !s.is_empty()))
    {
        return err.to_owned();
    }
    if let Some(q) = arr(&r["actions"]).iter().find(|q| q["passed"] != true) {
        let a = &q["action"];
        return format!(
            "第 {} 帧    {} {} {}    预期 {} {}    实际 {} {}",
            a["frame"],
            s(&a["actor"]),
            s(&a["op"]),
            s(&a["name"]),
            a["expect"].as_bool().unwrap_or(true),
            s(&a["reason"]),
            q["actual"],
            s(&q["reason"])
        );
    }
    if let Some(q) = arr(&r["assertions"]).iter().find(|q| q["passed"] != true) {
        let a = &q["assertion"];
        let address = ["actor", "metric", "name", "field"]
            .into_iter()
            .filter_map(|k| a[k].as_str())
            .collect::<Vec<_>>()
            .join(".");
        return format!(
            "第 {} 帧    {address}    预期 {} {}    实际 {}",
            a["frame"],
            s(&a["op"]),
            a["value"],
            q["actual"]
        );
    }
    if let Some(pic) = arr(&r["captures"]).iter().find(|q| q["captured"] != true) {
        return format!("没有收到第 {} 帧的截图", pic["frame"]);
    }
    format!(
        "{} 帧    ·    {} 个动作    ·    {} 张截图",
        r["frames"],
        arr(&r["actions"]).len(),
        arr(&r["captures"]).len()
    )
}
fn model<T: 'static + Clone>(v: Vec<T>) -> ModelRc<T> {
    Rc::new(VecModel::from(v)).into()
}
fn item(k: &str, name: &str, g: &str, tip: &str) -> Item {
    Item {
        key: k.into(),
        title: name.into(),
        glyph: g.into(),
        tip: tip.into(),
        ..Default::default()
    }
}
fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap() + "\n"
}
fn valid(name: &str) -> bool {
    name.len() <= 48
        && name.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}
fn unique(base: &str, used: impl Fn(&str) -> bool) -> String {
    let base = base.chars().take(40).collect::<String>();
    if !used(&base) {
        return base;
    }
    (2..)
        .map(|i| format!("{base}{i}"))
        .find(|k| !used(k))
        .unwrap()
}
impl Studio {
    fn new(mut host: Host) -> Result<Self> {
        let base = host("open", json!({}))?;
        let mut a = Self {
            host,
            project: base.clone(),
            base,
            catalog: serde_json::from_str(include_str!("catalog.json"))?,
            plugin: 0,
            tab: 0,
            selected: 0,
            doc: String::new(),
            role: "data".into(),
            section: "mode".into(),
            map: String::new(),
            undo: vec![],
            redo: vec![],
            pending: BTreeMap::new(),
            dialog: String::new(),
            options: vec![],
            wire: None,
            frame: 0,
            repeat: true,
            snap: true,
            visible: false,
            typing: false,
            running: false,
            zoom: 1.,
            preview: false,
            viewport: (1096, 720),
        };
        a.plugin = arr(&a.project["plugins"])
            .iter()
            .position(|p| s(&p["sources"]["data"]).contains("\"behaviors\""))
            .unwrap_or(0);
        a.reset();
        Ok(a)
    }
    fn p(&self) -> &Value {
        &self.project["plugins"][self.plugin]
    }
    fn source(&self, role: &str) -> &str {
        if role == "manifest" {
            s(&self.p()["manifest"])
        } else {
            s(&self.p()["sources"][role])
        }
    }
    fn parse(&self, role: &str) -> Result<Value> {
        let txt = self.source(role);
        ensure!(
            !txt.is_empty(),
            "插件未提供 {role}，请在 plugin.toml 中声明对应文件。"
        );
        let v: Value = serde_json::from_str(txt)
            .with_context(|| format!("{role} 格式错误，请在源码中修正"))?;
        ensure!(
            if role == "layout" {
                v.is_array()
            } else {
                v.is_object()
            },
            "{role} 的数据类型无效"
        );
        Ok(v)
    }
    fn kind(&self) -> &'static str {
        if self.tab == 0 {
            "behaviors"
        } else {
            "timelines"
        }
    }
    fn reset(&mut self) {
        self.wire = None;
        self.selected = 0;
        self.zoom = 1.;
        self.frame = 0;
        self.preview = false;
        if self.tab <= 1 {
            let data = self.parse("data").unwrap_or_default();
            let obj = &data[self.kind()];
            if obj.get(&self.doc).is_none() {
                self.doc = obj
                    .as_object()
                    .and_then(|o| o.keys().next().cloned())
                    .unwrap_or_default();
            }
            if self.tab == 0 {
                let t = &obj[&self.doc];
                self.selected = arr(&t["nodes"])
                    .iter()
                    .position(|n| n["id"] == t["root"])
                    .unwrap_or(0);
            }
        }
        if self.tab == 3 {
            self.section = "mode".into();
        }
        if self.tab == 4 && self.source(&self.role).is_empty() {
            self.role = "simulation".into();
        }
    }
    fn draft(&self) -> Value {
        let mut edits = vec![];
        for (i, p) in arr(&self.project["plugins"]).iter().enumerate() {
            if let Some(src) = p["sources"].as_object() {
                for (role, text) in src {
                    if self.base["plugins"][i]["sources"][role] != *text {
                        edits.push(json!({"folder":p["folder"],"role":role,"text":text}));
                    }
                }
            }
        }
        json!({"revision":self.base["revision"],"edits":edits})
    }
    fn swap(&mut self, group: Vec<Edit>) -> Vec<Edit> {
        group
            .into_iter()
            .map(|(i, k, v)| {
                let cur = &mut self.project["plugins"][i]["sources"][&k];
                let prior = std::mem::replace(cur, Value::String(v));
                (i, k, s(&prior).to_owned())
            })
            .collect()
    }
    fn update(&mut self, changes: Vec<(&str, String)>) -> Result<()> {
        let mut group = vec![];
        for (k, v) in changes {
            ensure!(
                self.p()["sources"][k].is_string(),
                "该插件没有声明 {k} 文件"
            );
            if self.source(k) != v {
                group.push((self.plugin, k.to_string(), v));
            }
        }
        if group.is_empty() {
            return Ok(());
        }
        let old = self.swap(group);
        if !self.typing {
            self.undo.push(old);
        }
        self.redo.clear();
        while self.undo.len() > 80
            || (self.undo.len() > 1
                && self.undo.iter().flatten().map(|a| a.2.len()).sum::<usize>() > 12 << 20)
        {
            self.undo.remove(0);
        }
        Ok(())
    }
    fn modal(
        &mut self,
        w: &Editor,
        mode: &str,
        key: &str,
        title: &str,
        body: &str,
        btn: &str,
        entries: Vec<Item>,
    ) {
        self.dialog = key.into();
        w.set_trial_list(key == "trial");
        self.options = entries;
        w.set_options(model(self.options.clone()));
        w.set_alert("".into());
        w.set_dialog_title(title.into());
        w.set_prompt(body.into());
        w.set_confirm(btn.into());
        w.set_answer("".into());
        w.set_dialog(mode.into());
        if mode == "list" || mode == "text" {
            w.invoke_focus_input();
        }
    }
    fn message(&mut self, w: &Editor, title: &str, body: &str) {
        self.modal(w, "info", "ok", title, body, "知道了", vec![]);
    }
    fn close(&mut self, w: &Editor) {
        self.dialog.clear();
        w.set_dialog("".into());
        w.invoke_focus_workspace();
        w.set_alert("".into());
    }
    fn filter(&self, w: &Editor, q: &str) -> Vec<Item> {
        let q = q.to_lowercase();
        let options: Vec<Item> = self
            .options
            .iter()
            .filter(|r| {
                q.is_empty()
                    || format!("{} {} {}", r.key, r.title, r.sub)
                        .to_lowercase()
                        .contains(&q)
            })
            .cloned()
            .collect();
        w.set_options(model(options.clone()));
        options
    }
    fn maps(&mut self) -> Result<Vec<Item>> {
        let maps = (self.host)("maps", json!({}))?;
        Ok(arr(&maps["maps"])
            .iter()
            .map(|v| {
                let id = s(v);
                let (kind, name) = id.split_once('/').unwrap_or(("", id));
                let mut a = item(id, name, "map", id);
                a.sub = match kind {
                    "game" => "游戏地图",
                    "project" => "项目地图",
                    _ => "内置示例",
                }
                .into();
                a.active = self.map == id;
                a
            })
            .collect())
    }
    fn save(&mut self, w: &Editor) -> Result<()> {
        let d = self.draft();
        let res = (self.host)("save", d)?;
        self.base = res["project"].clone();
        self.project = self.base.clone();
        w.set_feedback(res["warning"].as_str().unwrap_or("已保存并通过校验").into());
        Ok(())
    }
    fn start(&mut self, w: &Editor, map: &str) -> Result<()> {
        ensure!(!self.running, "已有正在进行的试玩，请先结束这局。");
        (self.host)("play", json!({"revision":self.base["revision"],"map":map}))?;
        self.running = true;
        self.map = map.to_owned();
        w.set_running(true);
        w.set_feedback(format!("试玩中    /    {map}").into());
        Ok(())
    }

    fn act(&mut self, w: &Editor, k: &str, v: &str) -> Result<()> {
        self.typing = false;
        if k == "cancel" {
            if self.dialog.is_empty() {
                self.wire = None;
                self.preview = false;
                self.pending.clear();
                self.show(w)?;
            } else {
                self.close(w);
            }
            return Ok(());
        }
        if k == "filter" {
            self.palette(w)?;
            return Ok(());
        }
        if k == "search" {
            self.filter(w, v);
            return Ok(());
        }
        if k == "confirm" || k == "pick" {
            let id = self.dialog.clone();
            if k == "confirm" && w.get_dialog() == "list" {
                if w.get_confirm() == "新建项目" {
                    self.modal(
                        w,
                        "text",
                        "new",
                        "新建项目",
                        "在 Mods 下创建独立项目。不会覆盖同名目录。",
                        "创建",
                        vec![],
                    );
                    return Ok(());
                }
                if let Some(first) = self.filter(w, v).first() {
                    return self.act(w, "pick", &first.key);
                }
                bail!("没有匹配项");
            }
            match id.as_str() {
                "ok" => {}
                "quit" => {
                    self.pending.clear();
                    w.hide()?;
                    slint::quit_event_loop()?;
                    return Ok(());
                }
                "switch" | "new" => {
                    let p = (self.host)(&id, json!(v.trim()))?;
                    self.project = p.clone();
                    self.base = p;
                    self.plugin = 0;
                    self.undo.clear();
                    self.redo.clear();
                    self.tab = 0;
                    self.doc.clear();
                    self.reset();
                    w.set_feedback("已打开项目".into());
                    w.set_query("".into());
                    w.invoke_reset_pan();
                }
                "trial" => {
                    ensure!(!self.running, "请先等待当前对局结束");
                    let draft = self.draft();
                    (self.host)("run-scenario", json!({"name":v,"draft":draft}))?;
                    self.running = true;
                    w.set_running(true);
                    let name = if v == "*" { "全部场景" } else { v };
                    w.set_feedback(
                        format!("正在后台测试    /    {name}    ·    保留当前草稿").into(),
                    );
                }
                "plugins" => {
                    self.plugin = v.parse()?;
                    self.doc.clear();
                    self.reset();
                    w.set_query("".into());
                    w.invoke_reset_pan();
                }
                "doc" => {
                    self.close(w);
                    if let Some(val) = v.strip_prefix("doc/") {
                        self.doc = val.into();
                        self.reset();
                        w.invoke_reset_pan();
                        return self.show(w);
                    } else {
                        return self.act(w, v, "");
                    }
                }
                "map" => {
                    self.start(w, v)?;
                }
                "newdoc" | "clonedoc" | "newdef" => {
                    self.edit(&id, v.trim())?;
                    self.frame = 0;
                    w.invoke_reset_pan();
                }
                "removedoc" | "removemode" => {
                    self.edit(&id, "")?;
                }
                "reload" => {
                    let p = (self.host)("open", json!({}))?;
                    self.project = p.clone();
                    self.base = p;
                    self.plugin = 0;
                    self.undo.clear();
                    self.redo.clear();
                    self.reset();
                    w.set_feedback("已从磁盘重新加载".into());
                }
                "resolution" if v == "custom" => {
                    self.modal(w,"text","resolution","自定义战术界面","输入屏幕宽、高、侧栏宽、底栏高（像素），以空格分隔。例如 1920 1080 168 32。","预览",vec![]);
                    return Ok(());
                }
                "resolution" => {
                    let args = v
                        .split_whitespace()
                        .map(str::parse::<i32>)
                        .collect::<Result<Vec<_>, _>>()?;
                    ensure!(
                        args.len() == 4
                            && args.iter().all(|p| (0..=16384).contains(p))
                            && args[0] - args[2] >= 320
                            && args[1] - args[3] >= 200,
                        "请输入有效的四项尺寸。"
                    );
                    self.viewport = (args[0] - args[2], args[1] - args[3]);
                    self.preview = true;
                    self.zoom = 1.;
                    w.invoke_reset_pan();
                }
                id if id.starts_with("after/") => {
                    self.save(w)?;
                    self.close(w);
                    return self.act(w, &id[6..], "");
                }
                id if id.starts_with("option/") => {
                    self.pending.insert(id[7..].into(), v.into());
                    self.commit_fields()?;
                }
                _ => {}
            }
            self.close(w);
            return self.show(w);
        }
        self.commit_fields()?;
        if ["play", "export", "map-play", "projects"].contains(&k) && self.base != self.project {
            self.modal(
                w,
                "message",
                &format!("after/{k}"),
                "先保存当前更改",
                "此操作需要使用磁盘上的项目。继续将先校验并备份所有修改。关闭弹窗可以继续编辑。",
                "保存并继续",
                vec![],
            );
            return Ok(());
        }
        let mut rows = vec![];
        match k {
            "help" => {
                self.message(w,"工坊指南","行为树    点左侧节点添加，拖动卡片排版。点父节点底部的 + 再点子节点建立连线。用滚轮缩放，拖动空白处平移。\n\n时间轴    点轨道定位，再点左侧类型添加关键帧。界面控件可以拖动并在右下角调整尺寸。\n\n字段    输入后按 Enter 应用。悬停查看设置说明，Esc 取消连接或关闭弹窗。\n\nCtrl + S 保存　Ctrl + Z / Y 撤销与恢复　F5 选图试玩　F7 场景测试\nAI 自动化    OreoStudio.exe --describe --json");
                return Ok(());
            }
            "projects" => {
                ensure!(!self.running, "请先结束试玩");
                let p = (self.host)("projects", Value::Null)?;
                for n in arr(&p) {
                    rows.push(Item {
                        active: *n == self.project["name"],
                        ..item(s(n), s(n), "folder", "打开此项目及其已启用的插件。")
                    });
                }
                self.modal(w, "list", "switch", "选择玩法项目", "", "新建项目", rows);
                return Ok(());
            }
            "plugins" => {
                for (i, p) in arr(&self.project["plugins"]).iter().enumerate() {
                    rows.push(Item {
                        active: self.plugin == i,
                        sub: s(&p["version"]).into(),
                        ..item(&i.to_string(), s(&p["id"]), "cube", s(&p["folder"]))
                    });
                }
                self.modal(w, "list", "plugins", "切换插件", "", "打开", rows);
                return Ok(());
            }
            "doc" if self.tab < 2 => {
                if let Some(defs) = self.parse("data")?[self.kind()].as_object() {
                    for n in defs.keys() {
                        rows.push(Item {
                            active: n == &self.doc,
                            ..item(&format!("doc/{n}"), n, "file", "切换到此定义。")
                        });
                    }
                }
                for (k, title, icon) in [
                    ("newdoc", "新建", "plus"),
                    ("clonedoc", "复制当前定义", "copy"),
                    ("removedoc", "删除当前定义", "trash"),
                ] {
                    add_row(&mut rows, k, title, icon);
                }
                self.modal(w, "list", "doc", "管理定义", "", "选择", rows);
                return Ok(());
            }
            "newdoc" | "clonedoc" | "newdef" => {
                self.modal(
                    w,
                    "text",
                    k,
                    "定义标识",
                    "用英文字母开头，可包含数字、点、下划线和连字符。用于 Lua 脚本引用。",
                    "确定",
                    vec![],
                );
                return Ok(());
            }
            "reload" | "removedoc" | "removemode" => {
                self.modal(
                    w,
                    "message",
                    k,
                    "确认操作",
                    if k == "reload" {
                        "放弃当前未保存的更改并读取磁盘上的所有插件？"
                    } else {
                        "移除当前定义？对应脚本中的引用需要另行更新。"
                    },
                    "确定",
                    vec![],
                );
                return Ok(());
            }
            "option" => {
                let (title, tip, opts) = graph::spec(self.tab, v);
                for name in opts.split('|') {
                    rows.push(Item {
                        sub: name.into(),
                        ..item(name, graph::human(name), "right", tip)
                    });
                }
                self.modal(w, "list", &format!("option/{v}"), title, "", "选择", rows);
                return Ok(());
            }
            "check" => {
                let d = self.draft();
                let r = (self.host)("check", d)?;
                self.message(w, "校验通过", s(&r["report"]));
                w.set_feedback("已检查项目，未写入磁盘".into());
                return Ok(());
            }
            "save" => {
                self.save(w)?;
            }
            "export" => {
                let d = self.draft();
                let r = (self.host)("export", d)?;
                self.message(w, "已导出玩法包", s(&r["archive"]));
                return Ok(());
            }
            "scenarios" => {
                ensure!(
                    self.project["playable"] == true,
                    "请把工坊放在 Oreo.exe 旁边，并从 Mods 打开项目。"
                );
                ensure!(!self.running, "已有对局正在运行。");
                let list = (self.host)("scenarios", json!({}))?;
                let mut entries = vec![];
                for v in arr(&list) {
                    let name = s(&v["name"]);
                    let mut option = item(name, s(&v["title"]), "check", s(&v["hint"]));
                    option.sub = s(&v["detail"]).into();
                    entries.push(option);
                }
                if entries.is_empty() {
                    self.message(
                        w,
                        "暂无测试场景",
                        "在项目中添加 Scenarios/*.json。可参考 EngineLab 示例项目。",
                    );
                    return Ok(());
                }
                if entries.len() > 1 {
                    let mut suite = item(
                        "*",
                        "运行全部场景",
                        "play",
                        "逐个启动单机测试。每个场景独立开局，结束后汇总断言、截图和失败详情。",
                    );
                    suite.sub = format!("共 {} 个场景", entries.len()).into();
                    entries.insert(0, suite);
                }
                self.modal(
                    w,
                    "list",
                    "trial",
                    "选择自动测试场景",
                    "",
                    "运行首项",
                    entries,
                );
                w.set_alert("静音后台运行  ·  测试当前草稿  ·  不保存修改".into());
                return Ok(());
            }
            "play" => {
                ensure!(
                    self.project["playable"] == true,
                    "请把 OreoStudio.exe 放在 Oreo.exe 旁，并在 Mods 下打开项目。"
                );
                ensure!(!self.running, "已有试玩正在运行。请先结束该对局。");
                let maps = self.maps()?;
                self.modal(w, "list", "map", "选择地图，直接试玩", "", "试玩首项", maps);
                w.set_alert("单机对局  ·  一名电脑对手  ·  请使用可信地图".into());
                return Ok(());
            }
            "map-play" => {
                self.start(w, &self.map.clone())?;
            }
            "tab" | "doc" | "source" => {
                if k != "tab" {
                    self.role = if self.tab == 2 { "layout" } else { "data" }.to_string();
                }
                self.tab = if k == "tab" { v.parse()? } else { 4 };
                w.set_query("".into());
                w.set_playing(false);
                w.invoke_reset_pan();
                self.reset();
            }
            "undo" | "redo" => {
                let undo = k == "undo";
                if let Some(edits) = if undo {
                    self.undo.pop()
                } else {
                    self.redo.pop()
                } {
                    let rev = self.swap(edits);
                    if undo {
                        self.redo.push(rev)
                    } else {
                        self.undo.push(rev)
                    }
                    self.reset();
                    w.set_feedback(if undo { "已撤销" } else { "已恢复" }.into());
                }
            }
            "item" => match self.tab {
                0..=2 => {
                    self.edit("add", v)?;
                    w.invoke_reset_pan();
                }
                3 => {
                    self.section = v.into();
                    self.selected = 0;
                }
                4 => self.role = v.into(),
                _ => self.map = v.into(),
            },
            "wire" | "link" => {
                let i = if k == "link" {
                    self.selected
                } else {
                    v.parse()?
                };
                self.wire = if self.wire == Some(i) { None } else { Some(i) };
            }
            "choose" | "detail" => {
                self.selected = v.parse()?;
                if self.tab == 2 && self.preview {
                    self.preview = false;
                    self.zoom = 1.;
                    w.invoke_reset_pan();
                }
                if self.tab == 0 && self.wire.is_some() {
                    self.edit("connect", "")?;
                }
                if self.tab == 1 {
                    self.frame = graph::number(&self.current(&self.parse("data")?)["at"]) as i32;
                }
            }
            "toggle" => {
                if w.get_duration() > 0 {
                    if self.frame >= w.get_duration() {
                        self.frame = 0;
                    }
                    w.set_playing(!w.get_playing());
                }
            }
            "loop" => self.repeat = !self.repeat,
            "stop" => {
                self.frame = 0;
                w.set_playing(false);
            }
            "resolution" => {
                for (name, value) in [
                    ("设计尺寸", "1096 720 0 0"),
                    ("1024 × 768", "1024 768 168 32"),
                    ("1280 × 720", "1280 720 168 32"),
                    ("1600 × 900", "1600 900 168 32"),
                    ("1920 × 1080", "1920 1080 168 32"),
                    ("2560 × 1440", "2560 1440 168 32"),
                    ("自定义尺寸和侧栏", "custom"),
                ] {
                    add_row(&mut rows, value, name, "ui");
                }
                self.modal(w, "list", "resolution", "多尺寸预览", "", "预览", rows);
                w.set_alert("标准屏幕预设扣除 168 像素侧栏、32 像素底栏。".into());
                return Ok(());
            }
            "nudge" if self.tab == 2 && !self.preview => {
                let (dx, dy) = match v {
                    "up" => (0., -1.),
                    "down" => (0., 1.),
                    "left" => (-1., 0.),
                    _ => (1., 0.),
                };
                let prev = self.snap;
                self.snap = false;
                let result = self.modify("drag", "", dx, dy, BTreeMap::new());
                self.snap = prev;
                result?;
            }
            "preview" => {
                self.preview = !self.preview;
                self.zoom = 1.;
                w.invoke_reset_pan();
            }
            "snap" => self.snap = !self.snap,
            "hidden" => self.visible = !self.visible,
            "format" => {
                let text = pretty(&self.parse(&self.role)?);
                self.update(vec![(&self.role.clone(), text)])?;
            }
            "in" | "out" | "fit" => {
                self.zoom = match k {
                    "in" => self.zoom * 1.15,
                    "out" => self.zoom / 1.15,
                    _ => 1.0,
                }
                .clamp(0.2, 6.0);
                w.set_zoom(self.zoom);
                return Ok(());
            }
            "commit" | "refresh" => {}
            _ => {
                self.edit(k, v)?;
            }
        }
        if self.base != self.project {
            w.set_feedback("已更改    ·    Ctrl + S 校验并保存全部插件".into());
        }
        self.show(w)
    }
    fn poll(&mut self, w: &Editor) -> Result<()> {
        if !self.running {
            return Ok(());
        }
        let v = (self.host)("status", Value::Null);
        if v.as_ref().is_ok_and(|r| r["running"] == true) {
            return Ok(());
        }
        self.running = false;
        w.set_running(false);
        let r = v?;
        if r["protocol"] == 1 && r["cases"].is_array() {
            let summary = format!("场景测试    ·    {} / {} 通过", r["passed"], r["total"]);
            let mut lines = Vec::new();
            for row in arr(&r["cases"]) {
                let name = row["title"].as_str().unwrap_or(s(&row["name"]));
                if row["ok"] == true {
                    lines.push(format!(
                        "通过    {name}    ·    {} 项断言    ·    {} 张截图",
                        arr(&row["assertions"]).len(),
                        arr(&row["captures"]).len()
                    ));
                } else {
                    lines.push(format!(
                        "失败    {name}\n{}\n{}",
                        trial_detail(row),
                        s(&row["report"])
                    ));
                }
            }
            lines.push(format!("\n汇总报告\n{}", s(&r["report"])));
            w.set_feedback(summary.clone().into());
            if self.dialog.is_empty() {
                self.message(w, &summary, &lines.join("\n"));
            }
            return Ok(());
        }
        if r["protocol"] == 1 && r["assertions"].is_array() {
            let checks = arr(&r["assertions"]);
            let failed = checks.iter().filter(|q| q["passed"] != true).count();
            let title = if r["ok"] == true {
                "场景测试通过"
            } else {
                "场景测试未通过"
            };
            let detail = trial_detail(&r);
            let summary = format!(
                "{title}    ·    {} / {} 项断言",
                checks.len() - failed,
                checks.len()
            );
            w.set_feedback(summary.clone().into());
            if self.dialog.is_empty() {
                self.message(w, &summary, &format!("{detail}\n{}", s(&r["report"])));
            }
            return Ok(());
        }
        if r["ok"] != true {
            bail!(
                "{}",
                r["script_errors"][0]
                    .as_str()
                    .or(r["report"]["reason"].as_str())
                    .unwrap_or("对局未正常启动，请检查地图、素材和插件。")
            )
        }
        let v = &r["report"];
        let name = match s(&v["result"]) {
            "won" => "胜利",
            "lost" => "战败",
            "draw" => "平局",
            _ => "试玩结束",
        };
        w.set_feedback(
            format!("{name}    /    {} 帧    ·    {}", v["frames"], s(&r["map"])).into(),
        );
        Ok(())
    }
    fn error(&mut self, w: &Editor, e: anyhow::Error) {
        w.set_feedback(format!("{e:#}").into());
        if self.dialog.is_empty() {
            self.message(w, "请检查此项", &format!("{e:#}"))
        } else {
            w.set_alert(format!("{e:#}").into());
        }
    }
}
fn add_row(rows: &mut Vec<Item>, k: &str, t: &str, g: &str) {
    rows.push(item(k, t, g, t));
}
pub fn show_startup_error(message: &str) -> Result<()> {
    let window = StartupError::new()?;
    window.set_message(message.into());
    let weak = window.as_weak();
    window.on_dismiss(move || {
        if let Some(dialog) = weak.upgrade() {
            let _ = dialog.hide();
        }
    });
    window.run()?;
    Ok(())
}

pub fn open(host: impl FnMut(&str, Value) -> Result<Value> + 'static) -> Result<()> {
    let (window, _poll) = create(host)?;
    window.run()?;
    Ok(())
}

fn create(
    host: impl FnMut(&str, Value) -> Result<Value> + 'static,
) -> Result<(Editor, slint::Timer)> {
    let window = Editor::new()?;
    let mut studio = Studio::new(Box::new(host))?;
    studio.show(&window)?;
    window.set_feedback("就绪    ·    将鼠标悬停在选项上查看说明".into());
    let state = Rc::new(RefCell::new(studio));
    // Callbacks only hold a weak window reference. Programmatic field updates
    // can re-enter the bindings while we are still presenting the current edit.
    macro_rules! handle {
        ($method:ident, |$a:ident, $w:ident $(, $v:ident)*| $body:block) => {{
            let weak = window.as_weak();
            let shared = state.clone();
            window.$method(move |$($v),*| {
                let Some($w) = weak.upgrade() else { return };
                let Ok(mut inner) = shared.try_borrow_mut() else { return };
                let $a = &mut *inner;
                let result: Result<()> = (|| $body)();
                if let Err(error) = result {
                    $a.error(&$w, error);
                }
            });
        }};
    }
    handle!(on_act, |a, w, k, v| { a.act(&w, &k, &v) });
    handle!(on_set_field, |a, w, k, v| {
        a.pending.insert(k.to_string(), v.to_string());
        w.set_dirty(true);
        w.set_feedback("按 Enter 应用修改，按 Esc 取消".into());
        Ok(())
    });
    handle!(on_change_source, |a, w, txt| {
        let role = a.role.clone();
        a.update(vec![(&role, txt.to_string())])?;
        a.typing = true;
        w.set_dirty(a.base != a.project);
        w.set_can_undo(true);
        Ok(())
    });
    handle!(on_drop_card, |a, w, i, x, y| {
        a.commit_fields()?;
        a.selected = if i < 0 { (-1 - i) as usize } else { i as usize };
        a.modify(
            if i < 0 { "size" } else { "drag" },
            "",
            x,
            y,
            BTreeMap::new(),
        )?;
        a.show(&w)
    });
    handle!(on_seek, |a, w, i| {
        a.frame = i;
        w.set_frame(i);
        w.set_note(format!("第 {i} 帧    /    {} 帧", w.get_duration()).into());
        Ok(())
    });
    handle!(on_tick, |a, w| {
        if a.frame >= w.get_duration() {
            if a.repeat {
                a.frame = 0;
            } else {
                w.set_playing(false);
            }
        } else {
            a.frame += 1;
        }
        w.set_frame(a.frame);
        w.set_note(format!("第 {} 帧    /    {} 帧", a.frame, w.get_duration()).into());
        Ok(())
    });
    let weak = window.as_weak();
    let shared = state.clone();
    window.window().on_close_requested(move || {
        if let Some(w) = weak.upgrade() {
            if w.get_dirty() {
                if let Ok(mut a) = shared.try_borrow_mut() {
                    a.modal(
                        &w,
                        "message",
                        "quit",
                        "尚未保存",
                        "关闭将丢弃所有未保存的改动。点右上角的关闭按钮返回编辑器。",
                        "放弃并退出",
                        vec![],
                    );
                }
                return slint::CloseRequestResponse::KeepWindowShown;
            }
        }
        slint::CloseRequestResponse::HideWindow
    });
    let weak = window.as_weak();
    let poll = slint::Timer::default();
    poll.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(800),
        move || {
            if let Some(w) = weak.upgrade() {
                if let Ok(mut a) = state.try_borrow_mut() {
                    if let Err(e) = a.poll(&w) {
                        a.error(&w, e);
                    }
                }
            }
        },
    );
    Ok((window, poll))
}

#[cfg(test)]
mod tests;
