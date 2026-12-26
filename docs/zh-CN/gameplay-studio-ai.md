# 用 AI 操作 Oreo 玩法工坊

需要由 AI 主导开发时，先看 [Forge 本地服务与七阶段工作流](forge.md)。

把这份说明和项目目录交给能执行本地命令的 AI。所有命令都在工坊所在目录执行。工坊本身不连接模型服务，也不上传源码。

## 推荐操作

1. 用 `OreoStudio.exe --describe --json` 读取接口约定。新项目使用 `OreoStudio.exe --mod Mods/MyMode --new --json`，已有项目使用 `--inspect --json`。输出中包含版本号 `revision`、各插件标识、运行入口和完整文本。
2. 根据用户需求编辑 `plugins[].sources`。只提交需要修改的角色，`text` 必须包含该文件的完整 UTF-8 文本。模拟逻辑用 `simulation`，界面脚本用 `presentation`，玩法数据和控件用 `data`、`layout`，节点排版用 `editor`。以实际返回的键为准。新增插件、修改清单、引入贴图或制作新地图时先在磁盘完成，再重新读取项目。
3. 用 `--check --draft draft.json` 预检，修正错误后用 `--maps` 获取可信地图 ID。`project/` 来自模组地图目录，`game/` 来自游戏地图目录，`sample/` 是工坊内置测试图。自制遭遇战地图可放入 `Mods/MyMode/Maps`，需有 0、1 号出生点。地图可能携带脚本，只使用可信来源。
4. 若项目包含 `Scenarios`，使用 `--suite --draft draft.json --json` 进行不保存的真实对局测试。可用 `--scenario 文件名 --draft draft.json --json` 单测。查看 `--describe` 的 `scenario` 部分获取格式，或复制[电弧示例](engine-kit.md)。若要通过标准输入传入场景，使用 `--scenario -` 并另传草稿路径。两个输入不可同时占用标准输入。退出码非零、`ok=false` 或任意缺失观测均需检查。
5. 用 `--run 地图ID --draft draft.json --frames 180 --json` 校验草稿并启动后台静音试玩。游戏在临时目录里使用草稿副本。工坊检查退出状态、实际帧数、SDK 插件与 HUD 加载记录、运行中模块中止和脚本报错，成功后备份原文件、写入修改、导出 ZIP。`ok` 为假或进程退出码非零时先读错误原因，不要直接覆盖磁盘版本。若在保存后导出失败，重新读取再单独导出。多人同时编辑时，版本冲突必须重新读取并合并。
6. 核对 `preview.report`、`preview.plugins_loaded`、`preview.script_errors`、`backup` 和 `archive`。试玩只覆盖指定地图实际执行过的帧，技能点击、胜负条件、视觉效果和多人同步仍需针对性验证。

## 可直接复用的 Python 示例

以下示例只新建 `Mods/PulseDemo`。目录存在时会停止，避免覆盖原项目。需要配套的 `Oreo.exe` 和可用的游戏数据。

```python
import json
import subprocess

def studio(*args, draft=None):
    cmd = ["./OreoStudio.exe", "--mod", "Mods/PulseDemo", "--json", *args]
    data = None if draft is None else json.dumps(draft, ensure_ascii=False).encode("utf-8")
    proc = subprocess.run(cmd, input=data, capture_output=True)
    reply = json.loads(proc.stdout)
    if proc.returncode or not reply.get("ok"):
        raise RuntimeError(reply)
    return reply

project = studio("--new")
plugin = project["plugins"][0]
layout = json.loads(plugin["sources"]["layout"])
button = next(w for w in layout if w["id"] == "pulse")
button["text"] = "能量脉冲    {value}"
draft = {"revision": project["revision"], "edits": [{
    "folder": plugin["folder"], "role": "layout",
    "text": json.dumps(layout, ensure_ascii=False, indent=2)
}]}
studio("--check", "--draft", "-", draft=draft)
assert "sample/breakwater.map" in studio("--maps")["maps"]
result = studio("--run", "sample/breakwater.map", "--frames", "180",
                "--draft", "-", draft=draft)
print(result["preview"], result["archive"])
```

## 分步控制

| 命令 | 作用 |
|---|---|
| `--inspect` | 读取插件内容和当前版本 |
| `--check` | 校验磁盘项目，追加 `--draft 文件` 校验草稿 |
| `--apply --draft 文件` | 校验、备份并写入，无需启动游戏 |
| `--maps` | 列出可选择的地图 ID，启动时再解析所选地图 |
| `--play 地图ID --frames 180` | 仅后台试玩磁盘项目，返回实测报告 |
| `--export` | 校验并导出磁盘项目 |
| `--run 地图ID --draft 文件` | 一次完成草稿校验、后台试玩、保存和导出 |

统一追加 `--json`，每次只输出一个 JSON 对象。`--draft -` 从标准输入接收 UTF-8 JSON。请求上限 16 MiB，单个角色上限 256 KiB，最多 160 项编辑。`--frames` 可设 1 至 3600，默认 180。按需用 `--game 路径` 指定与项目的 `Mods` 同级的引擎程序。独立工坊不含游戏数据。工坊和引擎请放在原版素材目录以外，用 config.toml 的 ra2_dir 指向素材目录，确保试玩配置不会重定向到日常存档目录。

工坊双击后优先打开旁边的 `Mods/Breakwater`，否则打开或创建 `Mods/MyMode`。界面点「试玩」或按 F5 后先选图，点地图立即进入单机对局。关闭选图窗口不会启动游戏。普通地图采用一名电脑对手、基地车和 10000 初始资金，示例图使用预设单位。试玩使用独立静音配置，联机文件保持原样。工坊中保存的脚本可在当前试玩局按 F12 后用 F5 或 F6 重载。外部修改后重新启动试玩。建议先退出试玩，再关闭工坊，避免留下 `StudioOutput/Play-*` 临时目录。
