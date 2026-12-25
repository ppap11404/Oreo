use super::*;
use graph::{human, number, places, rect, spec};
const FILES: [(&str, &str, &str); 6] = [
    (
        "data",
        "玩法数据",
        "行为树、时间轴、对局规则和资源定义共用一个 JSON 文件。",
    ),
    (
        "layout",
        "界面布局",
        "数组末尾的控件位于上层。数据会同步到可视化界面。",
    ),
    (
        "simulation",
        "模拟逻辑",
        "Lua 规则在模拟线程执行，所有玩家必须得到相同结果。",
    ),
    (
        "presentation",
        "界面逻辑",
        "本机 Lua 负责展示和提交指令。不要在此直接修改对局状态。",
    ),
    (
        "editor",
        "编辑器排版",
        "行为树的排版坐标，仅保存在本地，不会随玩法导出。",
    ),
    (
        "manifest",
        "插件清单",
        "只读。入口、依赖及权限的变更请直接编辑 plugin.toml，随后重新加载项目。",
    ),
];
fn field(tab: i32, k: &str, v: &Value) -> Field {
    let (title, tip, opts) = spec(tab, k);
    let val = v
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string());
    Field {
        key: k.into(),
        title: if title.is_empty() { k } else { title }.into(),
        tip: tip.into(),
        val: if opts.is_empty() {
            val.as_str()
        } else {
            human(&val)
        }
        .into(),
        choice: !opts.is_empty(),
    }
}
fn add(to: &mut Vec<Item>, k: &str, title: &str, glyph: &str, tip: &str) {
    to.push(item(k, title, glyph, tip));
}
impl Studio {
    pub(crate) fn tabs(&self) -> Vec<Item> {
        [
            (
                "行为树",
                "tree",
                "组织单位如何判断战况、寻找目标并执行动作。拖动卡片排版，点输出端口建立连线。",
            ),
            (
                "时间轴",
                "timeline",
                "在指定模拟帧触发动画、模型变化或脚本事件。播放只预览时间位置。",
            ),
            (
                "界面",
                "ui",
                "在 1096 × 720 战术参考画布上放置控件。拖动改变坐标，右下角调整尺寸。",
            ),
            (
                "规则",
                "mode",
                "调整胜负条件、视野与生产权限，定义独立资源及单位属性。",
            ),
            (
                "源码",
                "code",
                "编辑当前插件的 Lua、玩法 JSON 和界面定义。保存前检查全部插件。",
            ),
            (
                "地图",
                "map",
                "查看游戏、项目和示例地图，选择并直接试玩。已预留地图编辑工具的位置。",
            ),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (n, g, t))| Item {
            active: i == self.tab as usize,
            ..item(&i.to_string(), n, g, t)
        })
        .collect()
    }
    fn entry(&self, k: &str) -> (&str, &str, &str) {
        self.catalog
            .iter()
            .find(|v| v.0 == self.tab && v.1 == k)
            .map(|v| (v.2.as_str(), v.3.as_str(), v.4.as_str()))
            .unwrap_or(("自定义", "code", "在源码页检查该条目的设置。"))
    }
    pub(crate) fn palette(&mut self, w: &Editor) -> Result<()> {
        let q = w.get_query().to_lowercase();
        let mut rows = vec![];
        match self.tab {
            0..=2 => {
                let mut last = -1;
                for (tab, k, n, g, t, _, cat) in &self.catalog {
                    if *tab != self.tab || !format!("{k} {n}").to_lowercase().contains(&q) {
                        continue;
                    }
                    if *cat != last && self.tab == 0 {
                        last = *cat;
                        add(
                            &mut rows,
                            "",
                            ["流程控制", "条件判断", "单位行动", "扩展"][*cat as usize],
                            "",
                            "",
                        );
                    }
                    add(
                        &mut rows,
                        k,
                        n,
                        g,
                        &format!(
                            "{t}  点击添加到当前{}。",
                            ["行为树", "时间轴", "界面"][self.tab as usize]
                        ),
                    );
                }
            }
            3 => {
                for (k, title, g) in [
                    ("mode", "对局规则", "mode"),
                    ("resources", "资源系统", "layers"),
                    ("attributes", "自定义属性", "list"),
                ] {
                    rows.push(Item {
                        active: self.section == k,
                        ..item(
                            k,
                            title,
                            g,
                            "点击在中央编辑。不同的定义使用独立的英文标识。",
                        )
                    });
                }
            }
            4 => {
                for (role, title, help) in FILES {
                    if self.p()["sources"][role].is_string() || role == "manifest" {
                        let name =
                            self.p()["names"][role]
                                .as_str()
                                .unwrap_or(if role == "manifest" {
                                    "plugin.toml"
                                } else {
                                    "studio.json"
                                });
                        rows.push(Item {
                            active: role == self.role,
                            sub: name.into(),
                            ..item(role, title, "file", help)
                        });
                    }
                }
            }
            _ => {
                rows = self.maps()?;
                if self.map.is_empty() {
                    self.map = rows.first().map(|r| r.key.to_string()).unwrap_or_default();
                }
                for r in &mut rows {
                    r.active = r.key == self.map.as_str();
                }
            }
        }
        if self.tab >= 3 {
            rows.retain(|r| {
                format!("{} {} {}", r.title, r.key, r.sub)
                    .to_lowercase()
                    .contains(&q)
            });
        }
        w.set_items(model(rows));
        Ok(())
    }
    pub(crate) fn show(&mut self, w: &Editor) -> Result<()> {
        w.set_tab(self.tab);
        w.set_tabs(model(self.tabs()));
        w.set_project(s(&self.project["name"]).into());
        w.set_plugin(s(&self.p()["id"]).into());
        w.set_caption(
            [
                "节点库",
                "关键帧",
                "控件库",
                "规则分类",
                "项目文件",
                "地图库",
            ][self.tab as usize]
                .into(),
        );
        w.set_wire(self.wire.map(|i| i.to_string()).unwrap_or_default().into());
        w.set_zoom(self.zoom);
        w.set_preview(self.preview);
        w.set_frame(self.frame);
        w.set_can_undo(!self.undo.is_empty());
        w.set_can_redo(!self.redo.is_empty());
        w.set_dirty(self.project != self.base || !self.pending.is_empty());
        w.set_problem("".into());
        w.set_duration(0);
        w.set_note("".into());
        w.set_detail("".into());
        w.set_sub("".into());
        w.set_description("".into());
        w.set_span_x(700.);
        w.set_span_y(490.);
        self.palette(w)?;
        let mut tools = vec![];
        let mut actions = vec![];
        let mut details = vec![];
        let mut fields = vec![];
        let mut tiles = vec![];
        let mut links = vec![];
        let tab = self.tab;
        if tab <= 1 {
            w.set_doc(
                format!(
                    "{}    ⌄",
                    if self.doc.is_empty() {
                        "新建定义"
                    } else {
                        &self.doc
                    }
                )
                .into(),
            );
            add(
                &mut tools,
                "newdoc",
                "",
                "plus",
                "创建新的行为树或时间轴。标识用于脚本引用。",
            );
            if tab == 0 {
                add(
                    &mut tools,
                    "arrange",
                    "",
                    "layout",
                    "自动排列节点，保留从左到右的执行顺序。只修改排版文件。",
                );
            } else {
                add(
                    &mut tools,
                    "toggle",
                    "",
                    if w.get_playing() { "pause" } else { "play" },
                    "播放或暂停时间指针。仅展示触发时间，实际效果请点击试玩。",
                );
                add(&mut tools, "stop", "", "stop", "回到第 0 帧。");
                tools.push(Item {
                    active: self.repeat,
                    ..item("loop", "", "loop", "切换是否循环播放。")
                });
            }
        } else if tab == 2 {
            w.set_doc("界面布局".into());
            for (k, g, t, flag) in [
                ("snap", "grid", "拖动时对齐到 4 像素网格。", self.snap),
                (
                    "hidden",
                    "layers",
                    "显示隐藏控件的半透明轮廓。",
                    self.visible,
                ),
                (
                    "resolution",
                    "expand",
                    "多尺寸预览。按实际战术区宽高缩放控件，预览不会改变项目坐标。",
                    false,
                ),
                (
                    "preview",
                    "eye",
                    "切换无编辑边框的布局预览。实际颜色与绑定效果以试玩为准。",
                    self.preview,
                ),
            ] {
                tools.push(Item {
                    active: flag,
                    ..item(k, "", g, t)
                });
            }
        } else if tab == 4 {
            let (_, title, desc) = FILES.iter().find(|x| x.0 == self.role).unwrap_or(&FILES[0]);
            w.set_doc((*title).into());
            w.set_detail((*title).into());
            w.set_sub(format!("{} bytes    /    UTF-8", self.source(&self.role).len()).into());
            w.set_description((*desc).into());
            w.set_read_only(self.role == "manifest");
            w.set_source(self.source(&self.role).into());
            if ["editor", "data", "layout"].contains(&self.role.as_str()) {
                add(
                    &mut actions,
                    "format",
                    "格式化 JSON",
                    "layout",
                    "只改变缩进和字段排列。格式错误时会提供行列位置。",
                );
            }
            add(
                &mut actions,
                "check",
                "检查全部文件",
                "check",
                "检查当前草稿，不写入磁盘。",
            );
            add(
                &mut actions,
                "reload",
                "重新读取项目",
                "refresh",
                "从磁盘加载所有插件，放弃本次未保存的更改。",
            );
        } else if tab == 5 {
            w.set_doc("地图工作区".into());
            w.set_detail(self.map.split('/').next_back().unwrap_or("选择地图").into());
            w.set_sub(self.map.as_str().into());
            w.set_description(
                "从左侧选择地图。项目文件放在 Mods 下当前项目的 Maps 目录，需有 0 和 1 号出生点。"
                    .into(),
            );
            add(
                &mut actions,
                "refresh",
                "刷新地图列表",
                "refresh",
                "重新扫描项目与游戏目录，包括子文件夹中的 MAP、MPR 和 YRM。",
            );
        }
        if tab < 4 {
            let result = (|| -> Result<()> {
                let data = self.parse(if tab == 2 { "layout" } else { "data" })?;
                let cur = self.current(&data);
                if tab < 3 {
                    let name = cur["kind"].as_str().unwrap_or("label");
                    if cur.is_object() {
                        let (title, _, desc) = self.entry(name);
                        w.set_detail(title.into());
                        w.set_description(desc.into());
                        w.set_sub(format!("{}    /    {:02}", name, self.selected + 1).into());
                        let mut attrs = cur.clone();
                        if tab == 2 {
                            for (k, val) in [
                                ("x", json!(0)),
                                ("y", json!(0)),
                                ("hidden", json!(false)),
                                ("anchor", json!("top-left")),
                                ("text", json!("")),
                                ("bind", json!("")),
                                ("color", json!("")),
                                ("background", json!("")),
                            ] {
                                if k == "anchor" && name == "world" {
                                    continue;
                                }
                                if attrs[k].is_null() {
                                    attrs[k] = val;
                                }
                            }
                        }
                        let map = attrs.as_object().unwrap();
                        for k in [
                            "id",
                            "at",
                            "name",
                            "text",
                            "anchor",
                            "x",
                            "y",
                            "w",
                            "h",
                            "radius",
                            "percent",
                            "frames",
                            "asset",
                            "size",
                            "point",
                            "from",
                            "to",
                            "value",
                            "bind",
                            "command",
                            "maximum",
                            "image",
                            "rows",
                            "columns",
                            "items",
                            "drag",
                            "color",
                            "background",
                            "hidden",
                        ] {
                            if let Some(val) = map.get(k) {
                                fields.push(field(tab, k, val));
                            }
                        }
                        for (k, v) in map {
                            if k != "kind"
                                && k != "children"
                                && !fields.iter().any(|f| f.key == k.as_str())
                            {
                                fields.push(field(tab, k, v));
                            }
                        }
                    } else {
                        w.set_detail("未选择条目".into());
                        w.set_description("选择左侧组件添加，或点击画布中的条目查看属性。".into());
                    }
                }
                match tab {
                    0 => {
                        let t = &data["behaviors"][&self.doc];
                        let nodes = arr(&t["nodes"]);
                        ensure!(
                            nodes.len() <= 128
                                && nodes.iter().all(|n| n["id"].is_string()
                                    && n["kind"].is_string()
                                    && arr(&n["children"]).len() <= 24),
                            "节点格式异常"
                        );
                        let editor = self.parse("editor")?;
                        let pos = places(t, &editor["trees"][&self.doc]);
                        let xy = |id: &Value| {
                            let p = &pos[s(id)];
                            (number(&p[0]), number(&p[1]))
                        };
                        let (mut x0, mut y0, mut x1, mut y1) =
                            (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
                        for n in nodes {
                            let (x, y) = xy(&n["id"]);
                            x0 = x0.min(x);
                            y0 = y0.min(y);
                            x1 = x1.max(x);
                            y1 = y1.max(y);
                        }
                        if !nodes.is_empty() {
                            w.set_span_x(x1 - x0 + 192.);
                            w.set_span_y(y1 - y0 + 78.);
                        }
                        for (i, n) in nodes.iter().enumerate() {
                            let (x, y) = xy(&n["id"]);
                            let (title, glyph, tip) = self.entry(s(&n["kind"]));
                            let kids = arr(&n["children"]);
                            let sub = if n["children"].is_array() {
                                format!("{}   /   {} 分支", s(&n["id"]), kids.len())
                            } else if !n["radius"].is_null() {
                                format!("{}   /   {} 格", s(&n["id"]), n["radius"])
                            } else {
                                s(&n["id"]).to_owned()
                            };
                            tiles.push(Tile {
                                id: i as i32,
                                name: title.into(),
                                sub: sub.into(),
                                glyph: glyph.into(),
                                tip: tip.into(),
                                x: x - x0,
                                y: y - y0,
                                w: 192.,
                                h: 78.,
                                selected: i == self.selected,
                                group: n["children"].is_array(),
                                start: n["id"] == t["root"],
                                ghost: false,
                            });
                            for (j, id) in kids.iter().enumerate() {
                                if let Some(c) = nodes.iter().position(|kid| kid["id"] == *id) {
                                    let (cx, cy) = xy(id);
                                    links.push(Link {
                                        sx: x - x0 + 96.,
                                        sy: y - y0 + 78.,
                                        ex: cx - x0 + 96.,
                                        ey: cy - y0,
                                        selected: i == self.selected || c == self.selected,
                                    });
                                    if self.selected == i {
                                        let (nm, ic, desc) = self.entry(s(&nodes[c]["kind"]));
                                        add(
                                            &mut details,
                                            &c.to_string(),
                                            &format!("{:02}    {}    {}", j + 1, nm, s(id)),
                                            ic,
                                            desc,
                                        );
                                    }
                                }
                            }
                        }
                        w.set_note(
                            format!("{} 个节点    /    {} 条连线", tiles.len(), links.len()).into(),
                        );
                        if cur["children"].is_array() {
                            add(
                                &mut actions,
                                "link",
                                "连接子节点",
                                "link",
                                "然后点击另一节点完成连接，按 Esc 取消。",
                            );
                        }
                        if cur["id"] != t["root"] && cur.is_object() {
                            for (k, n, g, t) in [
                                (
                                    "root",
                                    "设为根节点",
                                    "tree",
                                    "切换行为树的执行入口。原有根节点需要手动接回。",
                                ),
                                (
                                    "detach",
                                    "断开上级",
                                    "disconnect",
                                    "移除输入连线，保留当前节点及所有子分支。",
                                ),
                                ("up", "提前执行", "up", "在父节点下向前移动一位。"),
                                ("down", "延后执行", "down", "在父节点下向后移动一位。"),
                            ] {
                                add(&mut actions, k, n, g, t);
                            }
                        }
                    }
                    1 => {
                        let t = &data["timelines"][&self.doc];
                        let du = number(&t["duration"]) as i32;
                        if !t.is_null() {
                            ensure!(
                                (1..=36000).contains(&du),
                                "时间轴长度必须在 1 到 36000 帧之间"
                            );
                        }
                        self.frame = self.frame.clamp(0, du);
                        w.set_frame(self.frame);
                        w.set_duration(du);
                        w.set_span_x(770.);
                        let list = arr(&t["keys"]);
                        ensure!(list.len() <= 256, "关键帧过多");
                        w.set_span_y((list.len() as f32 * 48. + 28.).max(245.));
                        if du > 0 {
                            fields.insert(
                                0,
                                Field {
                                    key: "@duration".into(),
                                    ..field(tab, "duration", &t["duration"])
                                },
                            );
                        }
                        for (i, key) in list.iter().enumerate() {
                            let (nm, g, tip) = self.entry(s(&key["kind"]));
                            let length = number(&key["frames"]);
                            let frame = number(&key["at"]);
                            tiles.push(Tile {
                                id: i as i32,
                                name: nm.into(),
                                sub: format!("{}", frame).into(),
                                glyph: g.into(),
                                tip: tip.into(),
                                x: 110. + 620. * frame / du.max(1) as f32,
                                y: 15. + 48. * i as f32,
                                w: (620. * length / du.max(1) as f32).max(28.),
                                h: 32.,
                                selected: i == self.selected,
                                ..Default::default()
                            });
                            add(
                                &mut details,
                                &i.to_string(),
                                &format!("第 {frame} 帧    {nm}"),
                                g,
                                tip,
                            );
                        }
                        w.set_note(format!("第 {} 帧    /    {} 帧", self.frame, du).into());
                    }
                    2 => {
                        let (vw, vh) = if self.preview {
                            self.viewport
                        } else {
                            (1096, 720)
                        };
                        w.set_span_x(vw as f32);
                        w.set_span_y(vh as f32);
                        ensure!(arr(&data).len() <= 512, "控件过多");
                        for (i, node) in arr(&data).iter().enumerate() {
                            let (x, y, width, height) = if self.preview {
                                graph::scaled_rect(node, vw, vh)
                            } else {
                                rect(node)
                            };
                            let (name, ic, tip) =
                                self.entry(node["kind"].as_str().unwrap_or("label"));
                            let hidden = node["hidden"] == true;
                            let id = s(&node["id"]);
                            let outside = self.preview
                                && !hidden
                                && (x < 0.
                                    || y < 0.
                                    || x + width > vw as f32
                                    || y + height > vh as f32);
                            let mut layer = item(
                                &i.to_string(),
                                &format!("{id}    {name}"),
                                if hidden { "eye" } else { ic },
                                tip,
                            );
                            layer.active = self.selected == i;
                            if outside {
                                layer.title = format!("越界    {id}").into();
                                layer.sub = "overflow".into();
                                layer.tip = format!("控件超出 {vw} × {vh} 战术区。位置 ({x}, {y})，大小 {width} × {height}。点击返回设计尺寸调整锚点或偏移。").into();
                            }
                            details.push(layer);
                            if hidden && (!self.visible || self.preview) {
                                continue;
                            }
                            tiles.push(Tile {
                                id: i as i32,
                                x,
                                y,
                                w: width,
                                h: height,
                                glyph: s(&node["kind"]).into(),
                                sub: id.into(),
                                name: node["text"]
                                    .as_str()
                                    .unwrap_or(if ic == "panel" { "" } else { id })
                                    .into(),
                                tip: tip.into(),
                                selected: i == self.selected,
                                ghost: hidden,
                                ..Default::default()
                            });
                        }
                        details.reverse();
                        if self.preview {
                            details.sort_by_key(|row| row.sub != "overflow");
                            let count = details.iter().filter(|row| row.sub == "overflow").count();
                            w.set_note(format!("{vw} × {vh}    /    {count} 个越界").into());
                        } else {
                            w.set_note(
                                format!(
                                    "{} 个控件    /    {}对齐",
                                    arr(&data).len(),
                                    if self.snap { "4 px " } else { "自由" }
                                )
                                .into(),
                            );
                        }
                        if cur.is_object() && !self.preview {
                            for (k, n, g, t) in [
                                ("hide", "切换可见性", "eye", "控制此控件在游戏中的显示。"),
                                ("up", "上移一层", "up", "置于后一个控件前方。"),
                                ("down", "下移一层", "down", "移到前一个控件后方。"),
                            ] {
                                add(&mut actions, k, n, g, t);
                            }
                        }
                    }
                    _ => {
                        let mode = self.section == "mode";
                        let obj = &data[&self.section];
                        w.set_doc(
                            match self.section.as_str() {
                                "mode" => "对局规则",
                                "resources" => "资源系统",
                                _ => "自定义属性",
                            }
                            .into(),
                        );
                        w.set_detail(w.get_doc());
                        w.set_sub(self.section.as_str().into());
                        w.set_description(if mode{"配置玩家权限与获胜条件。计时按模拟帧计算，0 帧复活表示禁用自动复活。"}else{"点击右侧定义切换编辑对象。更改标识后需要手动更新脚本和界面绑定。"}.into());
                        if mode {
                            if cur.is_null() {
                                add(
                                    &mut actions,
                                    "newmode",
                                    "创建规则",
                                    "plus",
                                    "以引擎默认结算规则开始。",
                                );
                            } else {
                                for k in [
                                    "id",
                                    "victory",
                                    "scoreLimit",
                                    "duration",
                                    "vision",
                                    "sharedVision",
                                    "respawnFrames",
                                    "baseBuilding",
                                    "production",
                                    "harvest",
                                    "autoJoin",
                                    "cooperative",
                                    "heroOnly",
                                    "followCamera",
                                ] {
                                    let default = match k {
                                        "victory" => json!("engine"),
                                        "vision" => json!("map"),
                                        "sharedVision" => json!("auto"),
                                        "respawnFrames" => json!(0),
                                        "baseBuilding" | "production" | "harvest" | "autoJoin" => {
                                            json!(true)
                                        }
                                        "cooperative" | "heroOnly" | "followCamera" => json!(false),
                                        _ => Value::Null,
                                    };
                                    if let Some(v) = cur
                                        .get(k)
                                        .or_else(|| (!default.is_null()).then_some(&default))
                                    {
                                        fields.push(field(tab, k, v));
                                    }
                                }
                                add(
                                    &mut actions,
                                    "removemode",
                                    "移除模式设置",
                                    "trash",
                                    "将从玩法数据中移除整个 mode 对象。",
                                );
                            }
                        } else {
                            add(
                                &mut actions,
                                "newdef",
                                "添加定义",
                                "plus",
                                "输入供脚本引用的标识。",
                            );
                            if let Some(defs) = obj.as_object() {
                                for (i, (name, v)) in defs.iter().enumerate() {
                                    details.push(Item {
                                        active: i == self.selected,
                                        ..item(
                                            &i.to_string(),
                                            name,
                                            "layers",
                                            "载入这项定义的参数。",
                                        )
                                    });
                                    if self.selected == i {
                                        fields.push(Field {
                                            key: "@name".into(),
                                            ..field(tab, "id", &json!(name))
                                        });
                                        if let Some(dict) = v.as_object() {
                                            for (k, v) in dict {
                                                fields.push(field(tab, k, v));
                                            }
                                        }
                                        add(
                                            &mut actions,
                                            "removedoc",
                                            "删除当前定义",
                                            "trash",
                                            "删除前应检查脚本和界面的引用。",
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
                if tab < 3 && cur.is_object() {
                    add(
                        &mut actions,
                        "copy",
                        "复制所选项",
                        "copy",
                        "创建独立副本。行为节点只复制自身的参数，不复制子分支。Ctrl + D",
                    );
                    if tab != 0 || cur["id"] != data["behaviors"][&self.doc]["root"] {
                        add(
                            &mut actions,
                            "delete",
                            "删除所选项",
                            "trash",
                            "删除所选条目。若误操作可使用 Ctrl + Z 撤销。",
                        );
                    }
                }
                Ok(())
            })();
            if let Err(e) = result {
                w.set_problem(format!("{e:#}").into());
            }
            add(
                &mut tools,
                "source",
                "",
                "code",
                "在源码中查看并编辑当前定义。",
            );
        }
        w.set_tools(model(tools));
        w.set_details(model(details));
        w.set_actions(model(actions));
        w.set_fields(model(fields));
        w.set_tiles(model(tiles));
        w.set_links(model(links));
        Ok(())
    }
}
