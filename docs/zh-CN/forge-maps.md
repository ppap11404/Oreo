# Forge 地图构建与检查

地图配方是版本化 JSON。Studio 读取配方，将地块、出生点、建筑、单位、覆盖物、光照和触发器写成 Oreo 可读的 `.map`，再用引擎的 `MapFile` 重新读取，检查出生点、资源分布、通路与预览。服务收到配方时不会启动游戏。

| 示例 | 用途 | 数据要求 |
| --- | --- | --- |
| [双人靶场](../../examples/forge/maps/range.json) | 固定人机出生点，预置 APOC、兵营和电厂。可改光照做白天与夜间两次对照 | 平地配方可离线构建 |
| [双桥海峡](../../examples/forge/maps/straits.json) | 八个出生点、两座低桥、两处高台和油井、坡地、道路、树林、宝石矿和定时光照 | 需要 `--data` |
| [种子地图](../../examples/forge/maps/random.json) | 使用引擎随机地图生成器并检查生成结果 | 需要 `--data` |

## 一次生成

下例从仓库根目录运行，`OREO_STUDIO` 指向工作台程序，`OREO_MOD` 指向现有工程目录，`OREO_DATA` 可指向拥有地图素材和规则的游戏数据目录。未指定 `--data` 时，关联了游戏的工作台使用该游戏配置中的数据目录。

```python
import base64
import hashlib
import json
import os
from pathlib import Path
import subprocess

args = [os.environ["OREO_STUDIO"], "--mod", os.environ["OREO_MOD"]]
if os.environ.get("OREO_DATA"):
    args.extend(["--data", os.environ["OREO_DATA"]])

def call(method, **params):
    req = {"jsonrpc": "2.0", "id": 1, "method": method, "params": params}
    run = subprocess.run(args + ["--rpc", "-"], input=json.dumps(req).encode(),
                         stdout=subprocess.PIPE, check=True)
    reply = json.loads(run.stdout)
    if "error" in reply:
        raise RuntimeError(reply["error"])
    return reply["result"]

spec = json.loads(Path("examples/forge/maps/range.json").read_text(encoding="utf-8"))
result = call("map.generate", spec=spec)
payload = base64.b64decode(result["base64"], validate=True)
assert hashlib.sha256(payload).hexdigest() == result["sha256"]
report = call("map.analyze", base64=result["base64"])
assert report["ok"] and report["sha256"] == result["sha256"]
Path("Range.map").write_bytes(payload)
Path("Range.png").write_bytes(base64.b64decode(report["preview"]["pngBase64"]))
print(report["starts"], report["routes"])
```

`map.describe` 不带参数，列出当前契约和示例。常驻进程用 `--serve`，标准输入、输出每行一条 JSON-RPC 2.0 消息。`map.generate` 的结果中 `report` 是带配方约束的校验。`map.analyze` 直接返回报告，传 `map` 填 `map.list` 返回的 ID，或传 `base64` 填完整地图内容，两者只能选一项。重新分析时使用默认约束，原配方约束不写进地图。

## 写入工程

`map.generate` 不改工程。先运行 `project.index` 取工程版本，再用同一批编辑依次规划和应用。下例在工程中新增 `Maps/Range.map`。替换时要从工程索引取旧地图的 `sha256` 填入编辑的 `expected` 字段。版本冲突后重新读取索引和变更，避免覆盖其他工作。

```python
index = call("project.index")
edit = {"op": "map", "name": "Range", "spec": spec}
batch = {"base": index["revision"], "edits": [edit]}
plan = call("project.plan", **batch)
print(plan["files"], plan["check"])
# 审阅通过后执行。
saved = call("project.apply", candidate=plan["candidate"], **batch)
assert saved["saved"]
assert call("map.analyze", map="project/Range.map")["sha256"] == result["sha256"]
```

## 用同一个常驻进程试玩

`sim.open`、`sim.step` 和 `sim.query` 需要同一个服务进程。下面接续上文，打开已保存的靶场，确认玩家坦克和电脑兵营都实际入场。示例使用 `--serve`，无头模拟需要游戏数据。原有的单次 `--rpc` 适合互不依赖的构建和检查。

```python
with subprocess.Popen(args + ["--serve"], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as p:
    def session(method, **params):
        req = {"jsonrpc": "2.0", "id": 1, "method": method, "params": params}
        p.stdin.write(json.dumps(req).encode() + b"\n")
        p.stdin.flush()
        reply = json.loads(p.stdout.readline())
        if "error" in reply:
            raise RuntimeError(reply["error"])
        return reply["result"]

    loaded = session("sim.open", map="project/Range.map", seed=1920)
    assert loaded["mapDigest"] == result["sha256"]
    view = session("sim.query")
    player = next(h["owner"] for h in view["houses"] if h["human"])
    tank = next(e for e in view["entities"] if e["type"] == "APOC" and e["owner"] == player)
    target = next(e for e in view["entities"] if e["type"] == "NAHAND" and e["owner"] != player)
    assert tank["cell"] == [50, 50] and target["cell"] == [65, 43]
    print(session("sim.step", frames=120)["hash"])
    session("sim.close")
```

工坊的默认无头对局使用出生点 0 和 1，按地图本体做静态检查时则遍历全部出生点。要验证其他位置的实际开局，可以另存配方，调换 `starts` 中的坐标，再重新生成并运行。地图预置对象还会受模组规则、玩家设置和游戏数据版本影响。

## 配方

`version` 固定为 1。`name` 是显示名称，最多 96 个 UTF-8 字节，不能包含控制字符或 `;[]=`。`theater` 默认 `TEMPERATE`，也接受 `SNOW`、`URBAN`、`DESERT`、`NEWURBAN`。`seed` 是 0 至 65535 的整数。未知字段会被拒绝。

### 平面布局

`size` 写可玩区域的宽高，各为 32 至 224。`players` 为 2 至 30。`starts` 按槽位列出对应数量的出生点，省略时按菱形环自动布点。每处出生点要留出同高度、没有占用的 5×5 平地。两个出生点至少有一个坐标相差 6 格。

坐标 `[rx,ry]` 是引擎地图格。`rect` 写 `[rx,ry,宽,高]`，两条边沿游戏格轴延伸。`size=[W,H]` 会生成 `Size=0,0,W+4,H+12`、`LocalSize=2,5,W,H`。平地可玩范围满足 `W+14 < rx+ry <= W+16+2H` 且 `|rx-ry| < W`。高地和斜坡还要过引擎的高度边界判定。`size=[48,48]` 的地图上，`[74,49]` 是合法出生点。

`terrain` 和 `roads` 各最多 128 条，要求有真实游戏数据。绘制顺序为地形、道路、出生点、对象、自定义矿区、自动矿区。不能相互叠盖，低桥按专门规则覆盖水面。地图边缘要为岸线、悬崖、坡道留出空间。

| 地形 `kind` | 参数和约束 |
| --- | --- |
| `green`、`rough`、`sand`、`pave` | `rect`。从当前战区读取相应底图并应用引擎地面过渡。战区缺图时会失败。 |
| `water` | `rect` 至少 5×5。最外圈是滩涂，矩形外再占一格岸线。 |
| `hill` | `rect`、`levels`。高度 1 至 4，每边最少 `2*levels+2` 格，通过共享顶点生成坡块。 |
| `plateau` | `rect` 至少 12×12，抬高四级。`ramps` 选择不重复的 `N`、`E`、`S`、`W`，至少一侧，依次对应减小 y、增大 x、增大 y、减小 x。每条坡道预留八格开口和两格外延。 |
| `template` | `at`、`tile`、`level`。按战区平铺索引放置完整 TMP 模板，保留空洞和子地块高度。基础层 0 至 12，合成最高 14。自定义拼接应额外检查相邻地块接缝。 |

`pave`、`rough` 等地块名称代表战区的材质组。它们的实际移动类别取自 TMP，随战区变化。需要可通车道路时用 `roads`。道路写 `{"from":[102,111],"to":[170,111],"bridge":true}`。两端是道路中线，沿一个轴铺设，宽三格。跨水需要 `bridge=true`，只能经过一片连续水域，三条车道要同时进出两岸，两头须各有陆地桥头和至少一段引道。低桥保留水面模板，在覆盖物包中写桥身和两端。

### 对象与环境

- `objects` 最多 2048 项，每项需要 `kind`、`at`、`type`。类型为 `unit`、`infantry`、`aircraft`、`building`、`tree`、`ship` 或 `shipyard`。`ship` 和 `shipyard` 需要水面。`owner` 默认为 `Neutral`，也支持 `computer` 及非建筑对象的 `human`。引擎预置对象按阵营名称处理，同一类型有多个玩家时会取第一个匹配者。直接用数字槽位或给建筑指定 `human` 会被拒绝，单机加载会跳过这些对象。`facing` 为 0 至 255，`health` 为 1 至 256，其中 256 表示满血。`tree` 没有归属、朝向和血量。
- 建筑和船厂用 `footprint:[宽,高]` 描述完整占地，每边 1 至 32。有游戏数据时读取规则和美术 INI 的 `Image`、`Foundation`，显式尺寸必须与查到的尺寸一致。查不到尺寸时必须提供。非矩形建筑以外接矩形保守占位。占地会写入 `[ForgeFootprints]`，便于离线检查。还须在模组中确认对象 ID、阵营和出场规则。
- 若要指定建筑给某个出生点，使用 `{"kind":"building","type":"GAPOWR","at":[38,56],"footprint":[2,2],"transferToSlot":0}`。建筑或船厂以中立身份加载，使用零秒时间事件过户给实际占用该出生点的玩家。槽位从 0 开始，空槽没有可接收的玩家。每个目标槽位只生成一组独立标签与时间动作，未选中该选项的建筑保持原有归属。引擎会在正常事件调度中逐批执行过户。多槽位可能分布在不同帧，编写验收时请检查目标建筑的实际归属再下达后续命令。
- `homeOre` 默认开启，每处出生点放一块半径 3、密度 10 的普通矿。`deposits` 最多 128 项，写 `at`、`radius`、`density` 和可选 `gems:true`，半径和密度范围均为 1 至 12。矿区须完全落在空闲平地。
- `lighting` 要求 `ambient`、`red`、`green`、`blue`，可加 `ground` 和 `level`，均为 0 至 2。靶场夜间对照可用 `{"ambient":0.45,"red":0.62,"green":0.75,"blue":1.0}`，其他布局不动。
- `triggers` 最多 64 项，支持 `{"action":"revealAll","after":3}` 和 `{"action":"setAmbient","after":120,"percent":95}`。`after` 是模拟秒，0 至 65535，`percent` 范围为 0 至 200。生成一次性触发器、标签、时间事件和动作。

### 随机生成

`random` 由引擎 RMG 接管出生点、基础地形、道路和矿。需要游戏数据，支持 2 至 8 人。不能同时指定 `size`、`starts`、`terrain`、`roads` 或 `homeOre`。`mapType` 范围 0 至 4，`size` 和 `resources` 为 0 至 3，`hills`、`water`、`vegetation` 为 0 至 100。`fair` 可选，打开后允许引擎选择更均衡的种子和矿量。选定种子后用同一版本游戏数据复现。

## 报告和限制

静态检查使用四邻接轮式通路，高差依照坡面公共边处理。建筑占地、树木、未知覆盖物和不完整低桥会阻断路径，可移动单位不作永久障碍。无数据时只支持平地，未知建筑按锚点计入并报告警告。缺格且使用 `Fill=Water` 的外部地图依赖运行时随机抽取模板，静态检查会拒绝推断。新建的水面、海岸和道路会用真实 TMP 的地表分类校验。地图数据上限为 8 MiB。

| `constraints` | 检查方式 |
| --- | --- |
| `minBaseCells` | 出生点附近 19×19 范围中同高度、可达、可建造的平地格数。报告另列完全空闲的 3×3 位置数，允许重叠。 |
| `minOre` | 24 步内能到达的矿量，单格为密度，宝石翻倍。各出生点分别计算，共享矿区可能同时计入。 |
| `maxOreSpread` | 各出生点矿量最大值与最小值之差。 |
| `minRoutes` | 默认 1，允许 0 至 4。对每对出生点求最短路线，排除已用路线的内部格后继续找替代路线，达到指定条数即停。结果是保守下界。岛图允许填 0。地图、玩家数和路线数同时过大时，服务会拒绝超出计算预算的请求，可以降低 `minRoutes` 再针对关口指定 `paths`。 |
| `paths` | 最多 32 对独立检查点。用 `from`、`to` 指定端点，`sea:true` 选水路，`maxSteps` 限制步数。报告给出最短步数、经过的低桥格数和坡格数。双桥示例把两座桥的上限都设为两端直线距离，防止绕道误判。 |
| `sharedSea` | 每个出生点 22 格曼哈顿距离内都存在同一相连水域的 3×3 空位。该检查不保证能实际建造特定船厂。 |

`preview.pngBase64` 是按读回数据绘制的 PNG 示意图，白点标出生点，金色为普通矿，紫色为宝石，蓝色为水域，棕色为低桥。`preview.starts` 提供对应像素坐标。地图自身包含无标记预览图和供大厅定位的出生点头信息。昼夜效果、贴图和真实行动耗时需要在游戏里验证。
