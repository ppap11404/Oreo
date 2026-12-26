use super::*;

fn disconnect(nodes: &mut [Value], id: &str) {
    for n in nodes {
        if let Some(ch) = n.get_mut("children").and_then(Value::as_array_mut) {
            ch.retain(|v| v != id);
        }
    }
}
fn attach(t: &mut Value, a: usize, b: usize) -> Result<()> {
    let nodes = arr(&t["nodes"]);
    let parent = nodes.get(a).context("父节点不存在")?;
    let child = nodes.get(b).context("子节点不存在")?;
    let id = s(&child["id"]).to_string();
    ensure!(
        a != b && child["id"] != t["root"],
        "不能连接自身或行为树的根节点"
    );
    let children = parent["children"]
        .as_array()
        .context("这个节点没有子分支")?;
    if children.contains(&child["id"]) {
        return Ok(());
    }
    ensure!(
        children.len()
            < if matches!(s(&parent["kind"]), "not" | "cooldown") {
                1
            } else {
                24
            },
        "该节点没有空余分支"
    );
    let mut cur = Some(parent);
    let mut seen = BTreeSet::new();
    while let Some(n) = cur {
        ensure!(seen.insert(s(&n["id"])) && n["id"] != id, "连线会形成循环");
        cur = nodes
            .iter()
            .find(|q| arr(&q["children"]).contains(&n["id"]));
    }
    let v = t["nodes"].as_array_mut().unwrap();
    disconnect(v, &id);
    v[a]["children"].as_array_mut().unwrap().push(json!(id));
    Ok(())
}
pub(crate) fn places(t: &Value, stored: &Value) -> Value {
    let nodes = arr(&t["nodes"]);
    let mut out = json!({});
    let mut x = 0;
    fn visit(i: usize, y: i32, n: &[Value], x: &mut i32, out: &mut Value) -> Option<i32> {
        let id = s(&n[i]["id"]);
        if out.get(id).is_some() || y > 128 {
            return None;
        }
        out[id] = json!(null);
        let sub = arr(&n[i]["children"])
            .iter()
            .filter_map(|v| n.iter().position(|q| q["id"] == *v))
            .filter_map(|j| visit(j, y + 1, n, x, out))
            .collect::<Vec<_>>();
        let col = if sub.is_empty() {
            *x += 230;
            *x - 230
        } else {
            (sub[0] + sub[sub.len() - 1]) / 2
        };
        out[id] = json!([col, y * 154]);
        Some(col)
    }
    let first = nodes.iter().position(|n| n["id"] == t["root"]);
    for i in first.into_iter().chain(0..nodes.len()) {
        visit(i, 0, nodes, &mut x, &mut out);
    }
    for n in nodes {
        let id = s(&n["id"]);
        if arr(&stored[id]).len() == 2
            && arr(&stored[id])
                .iter()
                .all(|v| v.as_f64().is_some_and(|k| k.abs() <= 100000.))
        {
            out[id] = stored[id].clone();
        }
    }
    out
}
pub(crate) fn number(v: &Value) -> f32 {
    v.as_f64().unwrap_or(0.).clamp(-100000., 100000.) as f32
}
pub(crate) fn rect(v: &Value) -> (f32, f32, f32, f32) {
    let a = if v["kind"] == "world" {
        "center"
    } else {
        s(&v["anchor"])
    };
    let (x, y, w, h) = (
        number(&v["x"]),
        number(&v["y"]),
        number(&v["w"]).clamp(1., 4096.),
        number(&v["h"]).clamp(1., 4096.),
    );
    let left = if a.ends_with("right") {
        1096. - w - x
    } else if matches!(a, "top" | "bottom" | "center") {
        ((1096. - w) / 2.).floor() + x
    } else {
        x
    };
    let top = if a.starts_with("bottom") {
        720. - h - y
    } else if a == "center" {
        ((720. - h) / 2.).floor() + y
    } else {
        y
    };
    (left, top, w, h)
}
pub(crate) fn scaled_rect(v: &Value, width: i32, height: i32) -> (f32, f32, f32, f32) {
    let ratio = (width * 1000 / 1096)
        .min(height * 1000 / 720)
        .clamp(780, 1500);
    let world = v["kind"] == "world";
    let scale = |n: &str| {
        let value = number(&v[n]) as i32;
        if world { value } else { value * ratio / 1000 }
    };
    let (w, h) = (scale("w").max(1), scale("h").max(1));
    let (x, y) = (scale("x"), scale("y"));
    let anchor = if world { "center" } else { s(&v["anchor"]) };
    let left = if anchor.ends_with("right") {
        width - w - x
    } else if matches!(anchor, "top" | "bottom" | "center") {
        (width - w) / 2 + x
    } else {
        x
    };
    let top = if anchor.starts_with("bottom") {
        height - h - y
    } else if anchor == "center" {
        (height - h) / 2 + y
    } else {
        y
    };
    (left as f32, top as f32, w as f32, h as f32)
}
pub(crate) fn spec(tab: i32, key: &str) -> (&'static str, &'static str, &'static str) {
    match key {
        "id" => (
            "标识",
            "在当前集合内唯一。用英文字母开头，允许数字、点、下划线和连字符。重命名后请检查脚本引用。",
            "",
        ),
        "frames" => (
            "持续帧数",
            "单位为模拟帧。冷却从子节点成功时开始，等待从进入节点时开始。",
            "",
        ),
        "duration" => (
            "时长 · 帧",
            "总长度以模拟帧计，时间轴范围 1 到 36000，关键帧不能超出末尾。",
            "",
        ),
        "at" => (
            "触发帧",
            "从 0 开始计时，同一帧按关键帧数组中的顺序执行。",
            "",
        ),
        "radius" => (
            "半径 · 格",
            "以单位为中心的搜索或判定距离。半径越大，纳入候选的单位越多。",
            "",
        ),
        "percent" => ("生命阈值 · %", "当前生命比例严格低于此值时返回成功。", ""),
        "point" => (
            "目的地",
            "home 为初始位置，goal 为脚本指定地点，target 为当前目标。",
            "home|goal|target",
        ),
        "size" => (
            "闪光强度",
            "选择小、中、大三个闪光等级。",
            "small|medium|large",
        ),
        "anchor" if tab == 2 => (
            "定位锚点",
            "坐标相对于战术界面。右侧从右向左计，底部从下向上计。",
            "top-left|top|top-right|center|bottom-left|bottom|bottom-right",
        ),
        "anchor" => (
            "作用位置",
            "选择发起单位、受击单位或目标格作为效果中心。",
            "actor|target|cell",
        ),
        "name" => (
            "名称",
            "脚本事件、时间轴或已注册函数的标识。使用与定义相同的拼写。",
            "",
        ),
        "x" => ("水平偏移 X", "逻辑像素。锚点在右侧时正数向左偏移。", ""),
        "y" => ("垂直偏移 Y", "逻辑像素。锚点在底部时正数向上偏移。", ""),
        "w" => (
            "宽度",
            "控件宽度，单位为逻辑像素。也可拖动控件右下角调整。",
            "",
        ),
        "h" => (
            "高度",
            "控件高度，单位为逻辑像素。也可拖动控件右下角调整。",
            "",
        ),
        "text" => ("显示文字", "控件上显示的内容。{value} 代表绑定值。", ""),
        "bind" => (
            "数据绑定",
            "读取当前单位或玩家状态，例如 health 或 house.resource.energy。",
            "",
        ),
        "command" => (
            "指令标识",
            "填写模拟脚本用 Commands.register 注册的名称。",
            "",
        ),
        "maximum" => ("数值上限", "进度条满值对应的数据键。最大值应大于零。", ""),
        "hidden" => (
            "隐藏",
            "在游戏中隐藏控件。可用图层列表重新选中。",
            "false|true",
        ),
        "color" => (
            "前景颜色",
            "十六进制颜色，格式为 #RRGGBB 或 #RRGGBBAA。",
            "",
        ),
        "background" => (
            "背景颜色",
            "使用 #RRGGBBAA 设置底色，最后两位表示不透明度。",
            "",
        ),
        "asset" | "image" => (
            "素材标识",
            "填写当前模组或原版素材中的有效标识或图片文件名。",
            "",
        ),
        "from" => ("起始值", "缩放和不透明度以百分数计，旋转以角度计。", ""),
        "to" => ("结束值", "效果结束时达到的缩放比例、角度或透明度。", ""),
        "value" => ("事件数值", "传入 OnTimelineKey 回调的数值。", ""),
        "victory" => (
            "胜负条件",
            "engine 使用引擎规则，score 按积分，survive 按时间，lastTeam 按最后队伍，script 由脚本决定。",
            "engine|score|survive|lastTeam|script",
        ),
        "scoreLimit" => ("目标分数", "积分达到此值时获胜，仅对积分模式生效。", ""),
        "vision" => (
            "视野",
            "沿用地图、战争迷雾、黑幕探索或全图可见。",
            "map|fog|shroud|revealed",
        ),
        "respawnFrames" => (
            "英雄复活帧数",
            "英雄阵亡到复活之间的模拟帧数。0 表示不自动复活。",
            "",
        ),
        "sharedVision" => (
            "共享视野",
            "选择是否让队友共享视野。沿用地图时不强制覆盖。",
            "auto|true|false",
        ),
        "scope" => (
            "作用范围",
            "值属于单个单位、一个玩家或所有人共享。",
            "unit|house|global",
        ),
        "initial" => ("初始值", "创建时赋予的数值。应落在下限与上限之间。", ""),
        "min" => ("下限", "不能低于该值。", ""),
        "max" => ("上限", "收入或恢复后不会超过该值。", ""),
        "regen" => ("恢复量", "每个周期增加的属性数值。", ""),
        "income" => ("周期收入", "每个周期增加的资源数量。", ""),
        "period" => ("周期 · 帧", "两次增减之间的模拟帧数。", ""),
        "baseBuilding" => ("基地建设", "允许玩家建造建筑。", "true|false"),
        "production" => ("单位生产", "允许玩家生产战斗单位。", "true|false"),
        "harvest" => ("采集资源", "控制矿车等单位是否可以采集。", "true|false"),
        "autoJoin" => ("自动加入", "让对局中的玩家自动加入此模式。", "true|false"),
        "cooperative" => ("玩家合作", "让参与者以合作方式进行对局。", "true|false"),
        "heroOnly" => (
            "仅控制英雄",
            "先用 Mode.hero 绑定单位再开启，防止失去控制权。",
            "true|false",
        ),
        "followCamera" => ("镜头跟随", "开启后镜头跟随当前英雄。", "true|false"),
        "items" => ("列表项", "使用 JSON 文字数组，如 [\"一\", \"二\"]。", ""),
        "columns" => ("列数", "每行可容纳的物品数量。", ""),
        "rows" => ("行数", "同时显示的行数。", ""),
        "drag" => ("允许拖动", "是否允许在网格中拖放项目。", "true|false"),
        _ => (
            "",
            "该字段直接写入玩法定义。请按原有数据类型编辑，按 Enter 应用。",
            "",
        ),
    }
}
pub(crate) fn human(v: &str) -> &str {
    match v {
        "auto" => "沿用地图",
        "true" => "开启",
        "false" => "关闭",
        "engine" => "引擎结算",
        "score" => "队伍积分",
        "survive" => "生存计时",
        "lastTeam" => "最后存活队伍",
        "script" => "脚本决定",
        "map" => "沿用地图",
        "fog" => "战争迷雾",
        "shroud" => "黑幕探索",
        "revealed" => "全图可见",
        "top-left" => "左上",
        "top" => "顶端居中",
        "top-right" => "右上",
        "center" => "中心",
        "bottom-left" => "左下",
        "bottom" => "底端居中",
        "bottom-right" => "右下",
        "unit" => "单位",
        "house" => "玩家",
        "global" => "全局",
        "home" => "起始位置",
        "goal" => "任务地点",
        "target" => "当前目标",
        "cell" => "目标格",
        "actor" => "发起单位",
        "small" => "小",
        "medium" => "中",
        "large" => "大",
        _ => v,
    }
}

impl Studio {
    pub(crate) fn current<'a>(&self, d: &'a Value) -> &'a Value {
        match self.tab {
            0 => &d["behaviors"][&self.doc]["nodes"][self.selected],
            1 => &d["timelines"][&self.doc]["keys"][self.selected],
            2 => &d[self.selected],
            _ if self.section == "mode" => &d["mode"],
            _ => d[&self.section]
                .as_object()
                .and_then(|v| v.values().nth(self.selected))
                .unwrap_or(&Value::Null),
        }
    }
    pub(crate) fn commit_fields(&mut self) -> Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let updates = self.pending.clone();
        self.modify("patch", "", 0., 0., updates)?;
        self.pending.clear();
        Ok(())
    }
    pub(crate) fn edit(&mut self, k: &str, v: &str) -> Result<()> {
        self.modify(k, v, 0., 0., BTreeMap::new())
    }
    pub(crate) fn modify(
        &mut self,
        k: &str,
        arg: &str,
        dx: f32,
        dy: f32,
        updates: BTreeMap<String, String>,
    ) -> Result<()> {
        let tab = self.tab;
        ensure!(tab <= 3, "请在可视化编辑页操作");
        let role = if tab == 2 { "layout" } else { "data" };
        let mut d = self.parse(role)?;
        let mut editor = self.parse("editor")?;
        let old = d.clone();
        let old_editor = editor.clone();
        let mut doc = self.doc.clone();
        let mut index = self.selected;
        let group = self.kind();
        let section = &self.section;
        let defs = if tab < 2 { group } else { section };
        if matches!(
            k,
            "newdoc" | "clonedoc" | "removedoc" | "newdef" | "newmode" | "removemode"
        ) {
            ensure!(d[defs].is_null() || d[defs].is_object(), "数据结构错误");
            match k {
                "newmode" => d["mode"] = json!({"id":"defense","victory":"engine"}),
                "removemode" => {
                    d.as_object_mut().unwrap().remove("mode");
                }
                "removedoc" => {
                    let id = if tab < 2 {
                        doc.clone()
                    } else {
                        d[defs]
                            .as_object()
                            .and_then(|o| o.keys().nth(index))
                            .context("请先选择定义")?
                            .clone()
                    };
                    d[defs].as_object_mut().context("找不到定义")?.remove(&id);
                    if tab == 0 {
                        if let Some(p) = editor.get_mut("trees").and_then(Value::as_object_mut) {
                            p.remove(&id);
                        }
                    }
                    doc = d[defs]
                        .as_object()
                        .and_then(|o| o.keys().next())
                        .cloned()
                        .unwrap_or_default();
                    index = 0;
                }
                _ => {
                    ensure!(
                        valid(arg) && d[defs].get(arg).is_none(),
                        "请输入未使用的英文标识，首字符为字母，最多 48 位。"
                    );
                    let val = if k == "clonedoc" {
                        ensure!(d[group][&doc].is_object(), "请选择要复制的定义");
                        d[group][&doc].clone()
                    } else if tab == 0 {
                        json!({"root":"root","nodes":[{"id":"root","kind":"selector","children":[]}]})
                    } else if tab == 1 {
                        json!({"duration":45,"keys":[{"at":0,"kind":"light","anchor":"cell","size":"small"}]})
                    } else if defs == "resources" {
                        json!({"initial":50,"max":100,"income":1,"period":15})
                    } else {
                        json!({"initial":50,"min":0,"max":100,"scope":"unit","regen":1,"period":15})
                    };
                    d[defs][arg] = val;
                    if tab < 2 {
                        doc = arg.into();
                        index = 0;
                    } else {
                        index = d[defs]
                            .as_object()
                            .unwrap()
                            .keys()
                            .position(|key| key == arg)
                            .unwrap_or(0);
                    }
                }
            }
        } else {
            let mut field_name = String::new();
            if tab == 3 && section != "mode" {
                field_name = d[section]
                    .as_object()
                    .and_then(|o| o.keys().nth(index))
                    .cloned()
                    .context("请先创建定义")?;
            }
            if tab < 2 {
                ensure!(d[group][&doc].is_object(), "请先点上方加号创建定义")
            }
            if tab == 0 {
                ensure!(
                    editor["trees"].is_null() || editor["trees"].is_object(),
                    "studio.json 中的 trees 需要是对象"
                );
            }
            if tab == 0 && k == "connect" {
                attach(
                    &mut d[group][&doc],
                    self.wire.context("没有选择父节点")?,
                    index,
                )?;
            } else if tab == 0 && k == "arrange" {
                editor["trees"][&doc] = places(&d[group][&doc], &Value::Null);
            } else if k == "patch" {
                let mut current = self.current(&d).clone();
                let mut rename = None;
                for (key, val) in updates {
                    if key == "@duration" {
                        let du = val.parse::<i64>()?;
                        ensure!((1..=36000).contains(&du), "时间轴长度范围为 1 到 36000 帧");
                        d[group][&doc]["duration"] = json!(du);
                        continue;
                    }
                    if key == "@name" {
                        ensure!(
                            valid(&val) && d[section].get(&val).is_none(),
                            "名称重复或不合法"
                        );
                        rename = Some(val);
                        continue;
                    }
                    ensure!(current.is_object(), "请先选择条目");
                    if key == "id" {
                        ensure!(valid(&val), "请输入英文标识，首字符为字母，最多 48 位");
                        let list = if tab == 2 {
                            arr(&d)
                        } else {
                            arr(&d[group][&doc]["nodes"])
                        };
                        ensure!(
                            !list
                                .iter()
                                .enumerate()
                                .any(|(i, n)| i != index && n["id"] == val),
                            "标识已被使用"
                        );
                        if tab == 0 {
                            let id = s(&current["id"]).to_owned();
                            let tree = &mut d[group][&doc];
                            if tree["root"] == id {
                                tree["root"] = json!(val);
                            }
                            for n in tree["nodes"].as_array_mut().context("节点列表错误")? {
                                if let Some(children) =
                                    n.get_mut("children").and_then(Value::as_array_mut)
                                {
                                    for c in children {
                                        if *c == id {
                                            *c = json!(val)
                                        }
                                    }
                                }
                            }
                            if let Some(map) = editor
                                .get_mut("trees")
                                .and_then(|t| t.get_mut(&doc))
                                .and_then(Value::as_object_mut)
                            {
                                if let Some(p) = map.remove(&id) {
                                    map.insert(val.clone(), p);
                                }
                            }
                        }
                    }
                    if key == "sharedVision" && val == "auto" {
                        current.as_object_mut().unwrap().remove(&key);
                        continue;
                    }
                    current[&key] = if current[&key].is_boolean()
                        || matches!(val.as_str(), "false" | "true")
                            && spec(tab, &key).2.contains("true")
                    {
                        json!(val.parse::<bool>()?)
                    } else if current[&key].is_i64()
                        || current[&key].is_u64()
                        || matches!(
                            key.as_str(),
                            "x" | "y"
                                | "w"
                                | "h"
                                | "at"
                                | "frames"
                                | "respawnFrames"
                                | "duration"
                                | "scoreLimit"
                                | "columns"
                                | "rows"
                                | "pulse"
                        )
                    {
                        json!(
                            val.trim()
                                .parse::<i64>()
                                .with_context(|| format!("{key} 需要整数"))?
                        )
                    } else if current[&key].is_number()
                        || current[&key].is_array()
                        || current[&key].is_object()
                    {
                        serde_json::from_str(&val)?
                    } else {
                        json!(val)
                    };
                    if key == "victory" {
                        if val == "score" && current["scoreLimit"].is_null() {
                            current["scoreLimit"] = json!(20);
                        }
                        if val == "survive" && current["duration"].is_null() {
                            current["duration"] = json!(1800);
                        }
                    }
                }
                if current.is_object() {
                    match tab {
                        0 => d[group][&doc]["nodes"][index] = current,
                        1 => d[group][&doc]["keys"][index] = current,
                        2 => d[index] = current,
                        _ if section == "mode" => d[section] = current,
                        _ => {
                            let key = rename.unwrap_or(field_name.clone());
                            let map = d[section].as_object_mut().context("无效的定义")?;
                            map.remove(&field_name);
                            map.insert(key.clone(), current);
                            index = map.keys().position(|n| *n == key).unwrap_or_default();
                        }
                    }
                }
            } else if tab == 0 {
                let tree = &mut d[group][&doc];
                let nodes = arr(&tree["nodes"]);
                ensure!(
                    nodes.len() <= 128
                        && nodes.iter().all(|n| n.is_object() && n["id"].is_string()),
                    "行为树节点无效"
                );
                let id = s(&nodes.get(index).unwrap_or(&Value::Null)["id"]).to_owned();
                let parent = nodes
                    .iter()
                    .position(|v| arr(&v["children"]).iter().any(|x| x == &id));
                match k {
                    "drag" => {
                        ensure!(!id.is_empty(), "请选择节点");
                        let mut pos = places(tree, &editor["trees"][&doc]);
                        pos[&id] = json!([
                            (number(&pos[&id][0]) + dx).round() as i32,
                            (number(&pos[&id][1]) + dy).round() as i32
                        ]);
                        editor["trees"][&doc] = pos;
                    }
                    "add" | "copy" => {
                        ensure!(nodes.len() < 128, "达到 128 个节点的上限");
                        let mut n = if k == "copy" {
                            nodes.get(index).cloned().context("请先选择节点")?
                        } else {
                            let mut n = self
                                .catalog
                                .iter()
                                .find(|r| r.0 == tab && r.1 == arg)
                                .context("未知节点")?
                                .5
                                .clone();
                            n["kind"] = json!(arg);
                            if matches!(arg, "cast" | "canCast") {
                                let ability = old["abilities"]
                                    .as_object()
                                    .and_then(|defs| {
                                        defs.iter()
                                            .find(|(_, v)| v["mode"] != "passive")
                                            .map(|(k, _)| k)
                                    })
                                    .context("请先在玩法数据的 abilities 中定义主动或持续技能。")?;
                                n["name"] = json!(ability);
                            }
                            if arg == "play" {
                                n["name"] = json!(
                                    old["timelines"]
                                        .as_object()
                                        .and_then(|o| o.keys().next())
                                        .map(String::as_str)
                                        .unwrap_or("pulse")
                                );
                            }
                            n
                        };
                        if n["children"].is_array() {
                            n["children"] = json!([]);
                        }
                        n["id"] = json!(unique(s(&n["kind"]), |q| nodes
                            .iter()
                            .any(|v| v["id"] == q)));
                        let par = self.wire.or_else(|| {
                            if k != "copy"
                                && nodes.get(index).is_some_and(|n| n["children"].is_array())
                            {
                                Some(index)
                            } else {
                                parent
                            }
                        });
                        index = nodes.len();
                        tree["nodes"]
                            .as_array_mut()
                            .context("缺少节点列表")?
                            .push(n);
                        if index == 0 {
                            tree["root"] = tree["nodes"][0]["id"].clone();
                        } else if let Some(i) = par {
                            attach(tree, i, index)?;
                        }
                        let new_id = s(&tree["nodes"][index]["id"]);
                        if editor["trees"][&doc].is_object() {
                            let mut pos = places(tree, &editor["trees"][&doc]);
                            let mut x = number(&pos[new_id][0]);
                            let y = number(&pos[new_id][1]);
                            while pos.as_object().unwrap().iter().any(|(key, p)| {
                                key != new_id
                                    && (number(&p[0]) - x).abs() < 196.
                                    && (number(&p[1]) - y).abs() < 80.
                            }) {
                                x += 230.;
                            }
                            pos[new_id] = json!([x as i32, y as i32]);
                            editor["trees"][&doc] = pos;
                        }
                    }
                    "delete" | "detach" | "root" => {
                        ensure!(!id.is_empty(), "请选择节点");
                        ensure!(k != "delete" || tree["root"] != id, "请先把其他节点设为根");
                        let nodes = tree["nodes"].as_array_mut().context("缺少节点列表")?;
                        disconnect(nodes, &id);
                        if k == "delete" {
                            nodes.remove(index);
                            index = 0;
                            if let Some(m) = editor
                                .get_mut("trees")
                                .and_then(|t| t.get_mut(&doc))
                                .and_then(Value::as_object_mut)
                            {
                                m.remove(&id);
                            }
                        }
                        if k == "root" {
                            tree["root"] = json!(id);
                        }
                    }
                    "up" | "down" => {
                        let i = parent.context("根节点没有上级")?;
                        let ch = tree["nodes"][i]["children"].as_array_mut().unwrap();
                        let pos = ch.iter().position(|v| v == &id).unwrap();
                        let dest = if k == "up" {
                            pos.saturating_sub(1)
                        } else {
                            (pos + 1).min(ch.len() - 1)
                        };
                        ch.swap(pos, dest);
                    }
                    _ => bail!("无法执行该操作"),
                }
            } else if tab == 1 || tab == 2 {
                let duration = number(&d["timelines"][&doc]["duration"]).max(1.) as i32;
                let list = if tab == 2 {
                    &mut d
                } else {
                    &mut d[group][&doc]["keys"]
                }
                .as_array_mut()
                .context("数据应为列表")?;
                ensure!(list.iter().all(Value::is_object), "列表含有格式错误的条目");
                match k {
                    "add" | "copy" => {
                        ensure!(list.len() < 256, "已达到 256 项的上限");
                        let mut v = if k == "copy" {
                            list.get(index).cloned().context("请先选择条目")?
                        } else {
                            let mut n = self
                                .catalog
                                .iter()
                                .find(|r| r.0 == tab && r.1 == arg)
                                .context("未知类型")?
                                .5
                                .clone();
                            n["kind"] = json!(arg);
                            n
                        };
                        if tab == 2 {
                            v["id"] = json!(unique(s(&v["kind"]), |name| list
                                .iter()
                                .any(|x| x["id"] == name)));
                            for (coord, offset) in [("x", 50), ("y", 140)] {
                                v[coord] = if k == "copy" {
                                    json!(number(&v[coord]) as i32 + 16)
                                } else if v[coord].is_null() {
                                    json!(offset + (list.len() % 9) * 15)
                                } else {
                                    v[coord].clone()
                                };
                            }
                        } else {
                            if v["anchor"].is_null() {
                                v["anchor"] = json!("cell");
                            }
                            let frame = self
                                .frame
                                .min(duration - i32::from(v["frames"].is_number()));
                            v["at"] = json!(frame);
                            if v["frames"].is_number() {
                                v["frames"] =
                                    json!((number(&v["frames"]) as i32).min(duration - frame));
                            }
                        }
                        index = list.len();
                        list.push(v);
                    }
                    "delete" => {
                        ensure!(index < list.len(), "请先选择条目");
                        list.remove(index);
                        index = index.min(list.len().saturating_sub(1));
                    }
                    "up" | "down" => {
                        ensure!(index < list.len(), "请先选择条目");
                        let next = if k == "down" {
                            index.saturating_sub(1)
                        } else {
                            (index + 1).min(list.len() - 1)
                        };
                        list.swap(index, next);
                        index = next;
                    }
                    "hide" | "drag" | "size" => {
                        let v = list.get_mut(index).context("请选择条目")?;
                        if k == "hide" {
                            v["hidden"] = json!(v["hidden"] != true);
                        } else if tab == 1 {
                            let f = (number(&v["at"]) + dx * duration as f32 / 620.).round() as i32;
                            self.frame =
                                f.clamp(0, (duration - number(&v["frames"]) as i32).max(0));
                            v["at"] = json!(self.frame);
                        } else {
                            let (mut x, mut y, w, h) = rect(v);
                            let snap = |n: f32| {
                                if self.snap {
                                    (n / 4.).round() * 4.
                                } else {
                                    n.round()
                                }
                            };
                            if k == "size" {
                                v["w"] = json!(snap(w + dx).clamp(1., 4096.) as i32);
                                v["h"] = json!(snap(h + dy).clamp(1., 4096.) as i32);
                            } else {
                                x = snap(x + dx);
                                y = snap(y + dy);
                            }
                            v["x"] = json!(0);
                            v["y"] = json!(0);
                            let (l, t, ..) = rect(v);
                            let a = s(&v["anchor"]);
                            let right = a.ends_with("right");
                            let bottom = a.starts_with("bottom");
                            v["x"] = json!((if right { l - x } else { x - l }).round() as i32);
                            v["y"] = json!((if bottom { t - y } else { y - t }).round() as i32);
                        }
                    }
                    _ => bail!("无法执行该操作"),
                }
            }
        }
        let mut updates = vec![];
        if old != d {
            updates.push((role, pretty(&d)));
        }
        if old_editor != editor {
            updates.push(("editor", pretty(&editor)));
        }
        self.update(updates)?;
        self.doc = doc;
        self.selected = index;
        self.wire = None;
        Ok(())
    }
}
