"""Look up Oreo Forge extension points before changing native code.

No game, network, or third-party packages required. Only an explicitly selected
Studio executable is run. Never apply edits or execute a test on the given mod.
"""
from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
# These are search hints. Only entries in the selected inventory are returned.
# Paths are relative to the source checkout, never to a particular developer's PC.
TOPICS = {
    "capability": (
        r"能力(?:目录|检索|来源|清单|注册|定义|冲突)|规则(?:层|来源|冲突|覆盖)|同层冲突|覆盖关系|护盾|shield|capabilit(?:y|ies)",
        "methods.engine.describe methods.project.index",
        "用 engine.describe {section: capabilities, key: 能力ID} 查字段和别名。"
        "用 project.index 检查所选模式与地图的来源、行号、冲突和覆盖顺序。"
        "缺少实时目录时用当前 Studio 核实，勿从字段名推断行为。",
        "docs/zh-CN/forge-first.md",
    ),
    "superweapon": (
        r"超级武器|超武|核弹|闪电风暴|超时空|super[ _-]?weapons?|chrono(sphere|fold)|lightning[ _-]?storm|stormfront",
        "events.OnSuperWeapon events.vera.SuperWeaponLaunched signatures.Events.on "
        "signatures.Plugin.data signatures.vera.try_lookup signatures.vera.cell_xy "
        "signatures.Timeline.play events.OnTimelineKey timelineKeys.light",
        "先区分监听已有发射和自定义施法。检查触发次数、所属方、目标格与取消。"
        "发射后的通知不提供逐雷接触位置、高度或传送途中状态。别为播放特效再次发射或结算伤害。",
        "docs/zh-CN/forge-first.md",
    ),
    "activation": (
        r"充能|就绪|主动发射|触发超武|charge|recharge|launchsuperweapon",
        "signatures.vera.action actions.LaunchSuperWeapon actions.SuperWeaponSetCharge actions.SuperWeaponSetRecharge",
        "会修改模拟状态。确认执行权限、唯一结算方和拒绝路径，已有发射的表现回调不要调用这些动作。",
        "docs/zh-CN/gameplay-sdk.md",
    ),
    "projectile": (
        r"弹道|弹体|炮弹|轰炸|炮击|拦截|防空弹|反射弹|projectile|barrage|intercept|airburst",
        "events.OnProjectileUpdate events.OnDetonate signatures.vera.action signatures.vera.try_lookup "
        "actions.CreateProjectile actions.FireWeapon actions.DetonateWeapon",
        "先区分实体武器开火、创建飞行弹和直接引爆。用当前工坊核实 CreateProjectile 参数、发射者和伤害归属。"
        "已有弹体通过 OnProjectileUpdate 控制，避免二次结算。拦截接触计数会使用 Data1。",
        "docs/zh-CN/forge-projectile-flight.md",
    ),
    "ability": (
        r"技能|冷却|连锁|护盾|被动|(?<!超级)(?<!超)武器|弹头|伤害|特性|abilit(y|ies)|(?<![A-Za-z])weapons?(?![A-Za-z])|damage|shield|buff",
        "signatures.Ability.cast signatures.Ability.canCast signatures.Effect.apply "
        "signatures.Targets.select signatures.Timeline.play events.OnAbilityCast "
        "events.AfterFire events.OnDetonate events.BeforeDamage "
        "events.OnShieldBroken events.vera.ShieldBroken",
        "在插件数据中组合技能、目标、消耗和效果，逻辑脚本验证指令。覆盖合法目标、拒绝和冷却。",
        "examples/gameplay/AegisLab/README.md",
    ),
    "visual": (
        r"特效|动画|表现|粒子|激光|闪电|电弧|落雷|预警|闪光|渲染|缩放|着色|模型|光照|shader|visual|vfx|animation|lightning|laser|model",
        "signatures.Timeline.play timelineKeys.anim timelineKeys.bolt timelineKeys.light "
        "timelineKeys.particle timelineKeys.scale signatures.vera.model_frame "
        "signatures.vera.draw_model_frame methods.trial.run methods.visual.inspect methods.visual.compare",
        "先查时间轴、素材和模型接口。核实锚点、权限和可见性，bolt 需要施法者。对照同帧画面和模拟行为。",
        "docs/zh-CN/forge-visual.md",
    ),
    "map": (
        r"地图|地形|水面|植被|树木|地表|斜坡|地貌|悬崖|场景|terrain|landscape|landform|vegetation|(?<![A-Za-z])maps?(?![A-Za-z])",
        "methods.map.describe methods.map.search methods.map.patch methods.map.decorate "
        "methods.map.surface methods.map.playability",
        "先预览配方、局部编辑和地表参数，验证通行、出生点及试玩结果。",
        "docs/zh-CN/forge-cartography.md",
    ),
    "story": (
        r"战役|关卡|剧情|对白|任务|过场|campaign|dialogue|story|mission",
        "methods.flow.describe methods.flow.status methods.flow.play methods.pack.inputs "
        "signatures.Mode.finish signatures.UI.callouts signatures.UI.scene",
        "把关卡、对话、目标和进度放在项目内。分别验证分支、失败和胜利。",
        "docs/zh-CN/forge-story.md",
    ),
    "ui": (
        r"面板|按钮|界面|热键|菜单|hud|(?<![A-Za-z])ui(?![A-Za-z])|button|panel|hotkey",
        "signatures.UI.on signatures.UI.set signatures.UI.send signatures.Commands.register "
        "methods.acceptance.run methods.test.parity methods.pack.inputs",
        "玩法界面只提交请求，模拟端重新校验。验证真实点击或快捷键路径。工坊自身和启动器 UI 由各自宿主管理。",
        "docs/zh-CN/forge-acceptance.md",
    ),
    "unit": (
        r"单位|步兵|载具|建筑|行为树|索敌|寻路|经济|资源|胜负|(?<![A-Za-z])ai(?![A-Za-z])|unit|behaviou?r|building|economy",
        "signatures.Entity.apply signatures.Entity.query signatures.AI.start signatures.AI.register "
        "signatures.Resources.pay signatures.Mode.finish events.OnBirth events.OnKill methods.sim.step",
        "先核对规则数据、组件和行为树。只把需要运行时判断的部分放在逻辑脚本。",
        "docs/zh-CN/engine-kit.md",
    ),
    "assets": (
        r"素材|贴图|纹理|美术|资产|asset|texture|(?<![A-Za-z])(shp|vxl|glb)(?![A-Za-z])",
        "methods.asset.describe methods.asset.plan methods.asset.inspect methods.visual.asset methods.asset.audit",
        "先核对素材配方和项目引用，再查看成品表现。",
        "docs/zh-CN/forge-assets.md",
    ),
}
GENERAL = "methods.catalog.query methods.project.plan methods.project.verify methods.test.parity methods.pack.verify"
DISCOVERY = ("system.describe", "engine.describe", "project.index", "edit.describe")
BARE_NAMES = ("methods", "signatures", "events", "actions", "timelineKeys", "behaviorNodes", "widgets", "properties", "capabilities")


def read_json(path):
    return json.loads(path.read_bytes())


def source_inventory(root):
    """Read the editor's own tables. Never infer supported actions from ABI names."""
    forge = root / "src/bin/gameplay_studio/forge"
    sdk = read_json(forge / "bindings.json")
    for kind, key, name, _, description, fields, *_ in read_json(root / "studio/src/catalog.json"):
        section = ("behaviorNodes", "timelineKeys", "widgets")[kind]
        sdk.setdefault(section, {})[key] = dict(name=name, description=description, exampleFields=fields)
    # Route declarations drive both the RPC dispatcher and system.describe.
    routes = re.findall(r'^\s*"([\w.]+)"\s*,\s*"([^"]*)"\s*,\s*"(\w+)"\s*,\s*"([^"]*)"\s*=>',
                        (forge / "mod.rs").read_text(encoding="utf-8"), re.MULTILINE)
    methods = {k: dict(args=args, access=access, description=desc) for k, args, access, desc in routes}
    return sdk, methods


def rpc(studio, project, method, *, index_params=None):
    if method not in DISCOVERY:
        raise ValueError("Only discovery calls are allowed")
    params = {"section": "all"} if method == "engine.describe" else {}
    if index_params:
        if method != "project.index" or set(index_params) - {"mode", "map"}:
            raise ValueError("Only project.index accepts managed rule-layer selectors")
        params = index_params
    request = dict(jsonrpc="2.0", id=1, method=method, params=params)
    fallback = "Project not verified. For offline lookup replace --studio and --project with --sdk-dir <Game/Forge/docs>."
    try:
        result = subprocess.run(
            [str(studio), "--mod", str(project), "--rpc", "-"],
            input=json.dumps(request).encode(), capture_output=True, cwd=studio.parent, timeout=30,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )
    except subprocess.TimeoutExpired as error:
        raise ValueError(f"{method} timed out after {error.timeout}s. {fallback}") from error
    except OSError as error:
        raise ValueError(f"{method} could not start Studio (OS error {error.errno}). {fallback}") from error
    if not result.stdout:
        raise ValueError(f"{method} failed, Studio exit {result.returncode}, no reply. {fallback}")
    try:
        reply = json.loads(result.stdout)
    except ValueError as error:
        raise ValueError(f"{method} did not return JSON. {fallback}") from error
    # A failure before Workspace::open returns the CLI error envelope, not
    # JSON-RPC. Never echo messages that may contain mod text or private paths.
    if isinstance(reply, dict) and reply.get("ok") is False and "jsonrpc" not in reply:
        reason = ("no enabled gameplay plugin" if "没有启用的玩法插件" in str(reply.get("error"))
                  else "check the mod and plugin manifests")
        raise ValueError(f"{method} failed during Studio startup (exit {result.returncode}), {reason}. {fallback}")
    if isinstance(reply, dict) and isinstance(reply.get("error"), dict):
        code = reply["error"].get("code")
        raise ValueError(f"{method} RPC error {code if isinstance(code, int) else 'unknown'}. {fallback}")
    if (result.returncode or not isinstance(reply, dict) or reply.get("id") != 1
            or reply.get("jsonrpc") != "2.0" or "error" in reply
            or not isinstance(reply.get("result"), dict) or reply["result"].get("ok") is False):
        raise ValueError(f"Invalid {method} reply, Studio exit {result.returncode}. {fallback}")
    return reply["result"]


def snapshot(directory):
    return read_json(directory / "engine-sdk.json"), read_json(directory / "forge-api.json")["methods"]



def capability_report(report, paths):
    """Expose locations from the snapshot, never rule values, Lua or free-form error messages."""
    if (not isinstance(report, dict) or not isinstance(report.get("valid"), bool)
            or not isinstance(report.get("coverage"), dict)
            or not all(isinstance(report.get(k), list) for k in ("definitions", "diagnostics"))):
        raise ValueError("Malformed project.index capability report")
    coverage = report["coverage"]
    if (not isinstance(coverage.get("complete"), bool)
            or not all(isinstance(coverage.get(k), list) for k in ("layers", "gaps"))):
        raise ValueError("Malformed project.index capability coverage")

    def label(value):
        # Structural keys are user-controlled as well. Never print control characters.
        return value if isinstance(value, str) and len(value) <= 512 and value.isprintable() else "?"

    known = {name.casefold(): label(name) for name in paths}
    layers = []
    for entry in coverage["layers"]:
        path = known.get(label(entry.get("path")).casefold(), "?")
        if "reference" in entry:
            known.setdefault(label(entry["reference"]).casefold(), path)
        layers.append(dict(path=path, kind=label(entry.get("kind"))))
    gaps = [dict(reason=label(entry.get("reason")),
                 path=known.get(label(entry.get("path")).casefold(), "?"))
            for entry in coverage["gaps"]]

    def source(point):
        line = point.get("line")
        return dict(path=known.get(label(point.get("path")).casefold(), "?"),
                    line=line if type(line) is int and line >= 0 else 0,
                    section=label(point.get("section")), field=label(point.get("field")))

    def group(key):
        result = []
        for row in report[key]:
            if not isinstance(row.get("sources"), list):
                raise ValueError("Missing project.index capability sources")
            item = dict(id=label(row.get("id")), sources=[source(s) for s in row["sources"]])
            if key == "definitions":
                item.update(section=label(row.get("section")), field=label(row.get("field")))
            else:
                item["code"] = label(row.get("code"))
            result.append(item)
        return result

    return dict(valid=report["valid"], complete=coverage["complete"], layers=layers, gaps=gaps,
                definitions=group("definitions"), diagnostics=group("diagnostics"),
                scope="仅托管项目内选定的静态规则。未计入游戏安装目录、归档、脚本、未注册字段和未选的模式或地图。"
                      "来源按读取顺序排列，无冲突时最后一项生效。有效性针对筛选前的全部已检查层。")


def capability_hits(task, terms, catalog):
    """Look up canonical IDs and field aliases only in the selected Studio registry."""
    tokens = {key.removeprefix("capabilities.") for key in terms}
    if "护盾" in task:
        tokens.add("shield")
    phrases = re.findall(r"[\u3400-\u9fff]{2,}", task)
    exact, related = [], []
    for name, spec in catalog.get("capabilities", {}).items():
        if not isinstance(spec, dict):
            raise ValueError("Invalid capability metadata")
        words = {name.casefold()}
        for field in spec.get("fields", []):
            words.add(field["key"].casefold())
            words.update(alias.casefold() for alias in field.get("aliases", []))
        if tokens & words:
            exact.append("capabilities." + name)
        elif (tokens & {part for part in name.casefold().split(".") if len(part) > 2}
              or any(w in spec.get("summary", "") for w in phrases)):
            related.append("capabilities." + name)
    return exact or related


def project_scope(meta, candidates, enabled):
    # Keep ordinary lookups as small as before. Do not silently turn an
    # unfiltered report's validity into the result of one specific rule check.
    project = dict(meta)
    report = project.pop("capabilityReport", None)
    if enabled and report is not None:
        view = dict(report)
        ids = {k.partition(".")[2] for k in candidates if k.startswith("capabilities.")}
        for key in ("definitions", "diagnostics"):
            rows = report[key]
            view[key + "Total"] = len(rows)
            keep = [r for r in rows if not ids or r["id"] in ids]
            view[key] = keep[:64]
            view[key + "Omitted"] = len(keep) - len(view[key])
        project["capabilityReport"] = view
    return project


def inventory(args):
    meta = {}
    selectors = {name: getattr(args, name) for name in ("map", "mode") if getattr(args, name, None)}
    if selectors and not args.studio:
        raise ValueError("Rule-layer selectors require --studio and --project")
    if args.studio:
        path = args.studio.resolve(strict=True)
        project = args.project.resolve(strict=True)
        if not path.is_file() or not project.is_dir() or (sys.platform == "win32" and path.suffix.lower() != ".exe"):
            raise ValueError("Expected a trusted Studio executable and a mod directory")
        if not any(p.is_file() for p in (project / "Plugins").glob("*/plugin.toml")):
            if not (project / "mod.ini").is_file():
                raise ValueError("Expected a mod directory containing mod.ini or Plugins/<name>/plugin.toml")
            # Document::read needs an enabled plugin. Never create one during discovery.
            bundled = path.parent / "Forge/docs"
            if all((bundled / name).is_file() for name in ("engine-sdk.json", "forge-api.json")):
                sdk, methods = snapshot(bundled)
                mode = "snapshot"
            else:
                sdk, methods = source_inventory(ROOT)
                mode = "source"
            meta = dict(status="needs-plugin", revision=None, edits=[], files=[], roles={},
                        advice="未发现 Plugins/<name>/plugin.toml，未查询实时项目。先检查现有 INI。"
                        "需要脚本时，在隔离副本添加启用的插件后重查。参考 examples/forge/LaunchCue。")
        else:
            methods = rpc(path, project, "system.describe")["methods"]
            if any(methods.get(name, {}).get("access") != "read" for name in DISCOVERY):
                raise ValueError("Studio did not advertise the four read-only discovery methods")
            if selectors and not selectors.keys() <= set(methods["project.index"].get("optional", [])):
                raise ValueError("Studio lacks the requested rule-layer selectors for project.index")
            sdk = rpc(path, project, "engine.describe")
            index = rpc(path, project, "project.index", index_params=selectors)
            edit = rpc(path, project, "edit.describe")
            revision = index["revision"]
            if (not isinstance(revision, str) or not revision or not isinstance(index["files"], list)
                    or not isinstance(edit["operations"], dict) or not edit["operations"]):
                raise ValueError("Expected revision and edit operations")
            meta = dict(status="inspected", revision=revision, edits=sorted(edit["operations"]),
                        roles=index.get("roles", {}),
                        files=[item["path"] for item in index["files"]])
            if "capabilityReport" in index:
                meta["capabilityReport"] = capability_report(index["capabilityReport"], meta["files"])
            elif selectors:
                raise ValueError("Studio did not report the selected rule layers")
            if selectors:
                meta["selectedLayers"] = selectors
            mode = "studio"
    elif args.sdk_dir:
        sdk, methods = snapshot(args.sdk_dir)
        mode = "snapshot"
    elif not (ROOT / "src").exists() and (ROOT / "docs/forge-api.json").is_file():
        # Installed Forge/tools lives beside Forge/docs, without the source checkout.
        sdk, methods = snapshot(ROOT / "docs")
        mode = "snapshot"
    else:
        sdk, methods = source_inventory(ROOT)
        mode = "source"
    if not isinstance(methods, dict) or not set(DISCOVERY) <= methods.keys():
        raise ValueError("Incomplete Forge method catalog")
    if not all(isinstance(sdk.get(k), dict) and sdk[k] for k in ("events", "signatures")):
        raise ValueError("Incomplete Engine SDK catalog")
    if not isinstance(sdk.get("capabilities", {}), dict):
        raise ValueError("Invalid capability catalog")
    # Do not print data or Lua from the target project, or treat it as instructions.
    return mode, {**{k: v for k, v in sdk.items() if k != "project"}, "methods": methods}, meta


def lookup(task, mode, catalog, meta):
    if not task.strip():
        raise ValueError("Expected a task or an API name")
    topics = [k for k, (pattern, *_) in TOPICS.items() if re.search(pattern, task, re.I)]
    terms = {s.casefold(): s for s in re.findall(r"[A-Za-z_]\w*(?:\.[A-Za-z_]\w*)*", task, re.ASCII)}
    candidates = capability_hits(task, terms, catalog)
    if (candidates or "selectedLayers" in meta) and "capability" not in topics:
        topics.append("capability")
    wanted = dict.fromkeys(candidates[:32])
    notes = []
    for key in topics:
        _, hints, advice, path = TOPICS[key]
        if key == "capability" and len(candidates) > 32:
            advice += f" 共匹配 {len(candidates)} 项，显示前 32 项。用完整能力 ID 或字段名缩小范围。"
        notes.append(dict(topic=key, advice=advice, guide=path))
        wanted.update(dict.fromkeys(hints.split()))
    if not topics:
        notes.append(dict(topic="project", advice="先查现有项目、规则和同类示例，尝试最小可验证的项目改动。",
                          guide="docs/zh-CN/forge.md"))
    wanted.update(dict.fromkeys(GENERAL.split()))
    # Also allow explicit API names, including future methods outside the hints.
    matches = {}
    # Qualified names also work for schema fields (ability.castTime etc.).
    # Never expose the per-project data returned by engine.describe(all).
    sections = dict.fromkeys(BARE_NAMES)
    sections.update({k: None for k, v in catalog.items() if k != "project" and isinstance(v, dict)})
    by_section = {section: {name.casefold(): name for name in catalog.get(section, {})}
                  for section in sections}
    for section, names in by_section.items():
        for key, original in terms.items():
            if key.startswith(section.casefold() + "."):
                field = key.split(".", 1)[1]
                # Ability.cast is a real signature, not an absent field of ability.
                if field not in names and any(key in by_section[s] for s in BARE_NAMES):
                    continue
                name = names.get(field, original.split(".", 1)[1])
            elif section in BARE_NAMES and key in names:
                name = names[key]
            else:
                continue
            matches[section + "." + name] = None
    matches.update(wanted)
    hits, unverified = {}, []
    for ref in matches:
        kind, name = ref.split(".", 1)
        value = catalog.get(kind, {}).get(name)
        if value is None:
            unverified.append(ref)
        else:
            hits[ref] = value
    project = project_scope(meta, hits, "capability" in topics)
    return dict(source=mode, methods=len(catalog["methods"]), project=project, topics=notes,
                candidates=hits, unverified=unverified,
                limits="只列候选。源码缺少运行时动作和权限，快照可能过时。未命中不等于不支持。"
                       "请用当前工坊核对参数和上下文，用项目验证行为。",
                decision="优先改项目。若必须改引擎，记录复现、已查接口、确切缺口、最小通用接口和项目侧验收。"
                         "底层故障按复现证据修复。")


def explain(data):
    print(f"Oreo Forge | {data['source']} | {data['methods']} methods")
    if data["project"].get("advice"):
        print(data["project"]["advice"])
    elif data["project"]:
        p = data["project"]
        print(f"project.index {p['revision']}  ·  {len(p['files'])} files")
    report = data["project"].get("capabilityReport")
    if report:
        print(report["scope"])
        coverage = "已检查所选静态层" if report["complete"] else "覆盖不完整"
        status = "无冲突报告" if report["valid"] else "有规则诊断"
        print(f"  {coverage}  {status}")
        for gap in report["gaps"]:
            print(f"  {gap['path']}  {gap['reason']}")
        for key, prefix in (("diagnostics", "规则诊断"), ("definitions", "定义来源")):
            for item in report[key]:
                issue = item.get("code")
                category = "同层冲突" if issue == "same-layer-conflict" else prefix
                if issue and issue not in {"same-layer-conflict", "?"}:
                    category += " " + issue
                coords = [f"{s['path']}:{s['line']} [{s['section']}] {s['field']}" for s in item["sources"]]
                print(f"  {category}  {item['id']}  " + " → ".join(coords))
            if report[key + "Omitted"]:
                print(f"  另有 {report[key + 'Omitted']} 条，请通过 project.index 按能力 ID 查询。")
    for hint in data["topics"]:
        print(f"[{hint['topic']}] {hint['advice']}  {hint['guide']}")
    for ref, value in data["candidates"].items():
        if isinstance(value, list):
            detail = ", ".join(map(str, value))
        else:
            detail = " · ".join(str(value[k]) for k in ("phase", "selector", "via", "access", "domain", "name", "summary")
                                if isinstance(value, dict) and k in value)
            if isinstance(value, dict) and isinstance(value.get("signature"), list):
                detail = "(" + ", ".join(map(str, value["signature"])) + ") " + detail
            if ref.startswith("capabilities.") and isinstance(value, dict):
                fields = [f"[{f['section']}] {f['key']}" if f.get("section") else f["key"]
                          for f in value.get("fields", [])]
                if fields:
                    detail += " · " + ", ".join(fields)
            if not detail:
                detail = json.dumps(value, ensure_ascii=False)[:240]
        print(f"  {ref}  {detail}".rstrip())
    if data["unverified"]:
        print("待核实  " + ", ".join(data["unverified"]))
    print(data["limits"])
    print(data["decision"])


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("task", help="Task or exact API name, e.g. 超武 / OnSuperWeapon / map.decorate")
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--studio", type=Path, help="Trusted local OreoStudio executable, requires --project")
    group.add_argument("--sdk-dir", type=Path, help="Offline directory containing engine-sdk.json and forge-api.json")
    parser.add_argument("--project", type=Path, help="Existing mod to inspect, only with --studio")
    parser.add_argument("--mode", help="Managed game mode INI for project.index, with --studio and --project")
    parser.add_argument("--map", help="Managed project/<map> for project.index, with --studio and --project")
    parser.add_argument("--json", action="store_true", help="Include signatures, file paths and plugin roles as JSON")
    args = parser.parse_args(argv)
    if bool(args.studio) != bool(args.project):
        parser.error("Pass --studio and --project together")
    try:
        data = lookup(args.task, *inventory(args))
    except (OSError, subprocess.SubprocessError, KeyError, ValueError, TypeError, AttributeError, IndexError) as error:
        parser.error(str(error))
    if args.json:
        print(json.dumps(data, ensure_ascii=False, indent=2))
    else:
        explain(data)


if __name__ == "__main__":
    if sys.platform == "win32" and not sys.stdout.isatty():
        sys.stdout.reconfigure(encoding="utf-8")
    main()
