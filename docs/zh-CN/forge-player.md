# Forge 玩家接口

`player.*` 让策略程序坐在一名离线人类玩家的席位上。对手由引擎控制，基地车、科技前提、队列扣款、战争迷雾、路径、武器冷却和胜负都使用实际模拟。发令进入下一帧的普通命令接收流程。工坊可以在同一局进行调试、回滚和重放。

## 先跑一局

从源码根目录执行以下命令。`--studio` 指向本次构建的工坊，`--data` 是游戏数据目录。测试只启动工坊的标准输入输出服务，无窗口、无音频，不需要联网。

```powershell
python -m tools.forge_examples.player --studio D:\Oreo\OreoStudio.exe --data D:\RA2 --verbose --artifacts D:\Results\PlayerDemo
```

`--artifacts` 使用一个新目录，写入 `Mods/Practice` 工程、`practice.record.json`、`orders.record.json` 和 `report.json`。省略时使用临时目录，进程退出后删除临时工程。`--quick` 仅验证视野、经济、生产、编队和短重放。

[示例程序](../../tools/forge_examples/player.py) 生成三张不同用途的地图。

* `Practice.map` 是一局有矿的两人遭遇战。双方出生点来自地图公开简报，不预置单位和建筑。策略从一辆盟军基地车开始，建造电厂、兵营、矿厂，组织采矿并训练步兵。部队向公开出生点推进，看到目标后按距离部署和收起，战斗至引擎判定胜利。未获得视野时不使用敌方 ID。
* `Orders.map` 单独预置受损建筑、步兵、载具和可占领目标，验证维修、出售、主工厂、占领、搭载、驻军、撤离、爆破、回收基地车、空降、超时空传送和投降。这个场景不计入遭遇战的战果。
* `Visibility.map` 检查可见格上的伪装车辆不会暴露，另验证零资金时允许下单但无法免费完工。

自动化脚本里，`Pilot` 的决策输入只来自 `player.*`。外围测试代码单独使用调试接口做反向断言，例如拿真实的未发现目标 ID 测试拒绝结果、验证回滚和重放。测试脚本固定了地图、对手、规则 ID 和种子，作为引擎回归样例使用。

## 最小控制循环

使用同一个长驻 `--serve` 进程或[本地开发服务](forge.md)。单次 `--rpc` 调用无法在退出后保留对局。下面的例子使用刚才保留的工程，每次下单都先预检。

```python
from pathlib import Path
from tools.forge_examples.workflow import connect

project = Path(r"D:\Results\PlayerDemo\Mods\Practice")
studio = Path(r"D:\Oreo\OreoStudio.exe")
data = Path(r"D:\RA2")

with connect(studio, data, project) as call:
    call("player.open", {
        "map": "project/Practice.map",
        "seed": 487,
        "battle": {"country": "America", "opponent": "Russia", "difficulty": "easy"}
    })

    def issue(order, frames=1):
        pre = call("player.check", {"orders": [order]})
        assert pre["ok"], pre["checks"]
        state = call("player.step", {"orders": [order], "frames": frames})
        assert state["ok"], state["firstReceipts"]
        return state

    state = call("player.step", {"frames": 2})
    mcv = next(e for e in state["entities"]
               if e["relation"] == "self" and e["type"] == "AMCV")
    state = issue({"op": "deploy", "actor": mcv["id"]}, 80)
    assert any(x["type"] == "GAPOWR" and x["allowed"] for x in state["catalog"])

    state = issue({"op": "produce", "type": "GAPOWR"})
    for _ in range(80):
        if state["ended"] or any(x["readyToPlace"] for x in state["queue"]):
            break
        state = call("player.step", {"frames": 20})
    assert not state["ended"] and any(x["readyToPlace"] for x in state["queue"])
    sites = call("player.placeOptions", {"type": "GAPOWR", "near": mcv["cell"]})
    assert sites["placements"]
    site = sites["placements"][0]["cell"]
    state = issue({"op": "place", "type": "GAPOWR", "cell": site}, 60)
    print(state["credits"], state["power"], state["catalog"])
```

## 会话和视野

| 方法 | 参数 | 含义 |
| --- | --- | --- |
| `player.describe` | 无 | 读取操作词表、参数和边界 |
| `player.open` | `map`，可选 `seed battle base draft trace` | 建立私有对局，返回第 0 帧观察结果。成功后替换当前模拟世界 |
| `player.observe` | 可选 `actor type relation after limit area catalog` | 读取当前玩家观察，无时间推进 |
| `player.check` | `orders` | 在同一个暂停状态下逐条检查 1 到 32 个动作 |
| `player.placeOptions` | `type`，可选 `near radius limit` | 对已完工建筑按距参考点的距离搜索可用基座 |
| `player.step` | 可选 `frames orders` | 第一帧下发动作，推进至指定帧数或终局，返回新观察和接收结果 |

地图使用 `map.list` 返回的 ID，需要出生点 0 和 1。玩家位于 0，电脑位于 1。`battle` 提供以下选项，默认开启黑幕和战争迷雾。

| 配置 | 默认值 | 可选值 |
| --- | --- | --- |
| `country`、`opponent` | `America`、`Yuri` | `America`、`Korea`、`France`、`Germany`、`GreatBritain`、`Libya`、`Iraq`、`Cuba`、`Russia`、`Yuri` |
| `difficulty` | `normal` | `easy`、`normal`、`hard` |
| `credits` | 10000 | 0 至 100000 |
| `unitCount` | 0 | 0 至 10 |
| `techLevel` | 10 | 1 至 10 |
| `shortGame`、`mcvRedeploy`、`superWeapons`、`fogOfWar` | `true` | 布尔值 |

工坊内置样例地图使用预置单位，默认关闭基地和快速游戏，初始资金为 0。独立发展的策略应选择正常遭遇战地图。`trace:false` 可以关闭调试事件收集，仍保留指令和最终状态核验。长局建议使用此设置。

`entities` 仅包含己方在场单位和当前可见对象，附带 `id`、`type`、`owner`、`category`、`relation`、`cell`、`health`、`strength`。己方对象另有 `control`，建筑另有 `building`。对象编号可能在部署、转化、死亡后失效，要从新观察中重新取得。`groups` 的索引是键盘数字，不需要再换算。

对象编号仅在当前房间的玩家视角有效。观察、分组、下令和分页都使用同一套编号。只向已可见的对象分配编号，未探明的卡车数量不会改变己方基地车的编号。模拟调试接口使用独立编号。玩家结果不返回项目摘要。通过检查点回退后，检查点内的编号仍指向原对象，此后才出现的编号会作废。下令时引擎仍会检查对象是否存活、可见和归属正确。

* `relation` 可选 `self`、`ally`、`enemy`、`neutral`。`actor` 筛选单个实体，`type` 筛选规则 ID。`limit` 默认 256，最多 1024。返回的 `after` 非空时，把它放入同一查询的下页参数。分页间保持暂停。
* `area:[x,y,width,height]` 使用原生地图格坐标，面积不超过 4096。它同时筛选实体锚点并返回 `cells`。未知格省略，已探索且当前看不到的格仅返回 `cell` 与 `visible:false`。可见格可提供地表、高度、坡面、覆盖物及 `ore.density`。`terrain.blocked` 是地表属性，各单位能否到达仍取决于移动和寻路规则。
* `credits`、`power`、`queue`、`catalog`、`superWeapons` 和 `view` 对应己方经济、生产、超武和插件向本阵营发布的字段。`catalog:false` 可省略可造列表。`viewTruncated` 表示仅保留前 1024 个发布字段。
* 未发现、被遮蔽或伪装中的敌方 ID 不用于下单，按不可见目标处理。不会返回敌方生产队列、钱包、其他阵营 HUD、全局事件或全局状态哈希。战败时也不会把观战者视野交给策略。
* `player.*` 负责观察和命令约束。持有完整 Forge 凭据的程序还可以调用 `sim.*`、改项目或读取地图。做公平评测时由可信宿主选择地图、插件、阵营和种子，开局后仅向策略转发 `player.observe`、`player.check`、`player.placeOptions` 和 `player.step`。模组脚本自行发布的 HUD 内容也应由宿主审查。

## 可发出的指令

每个动作都有 `op`。`actor` 必须是本玩家在场实体的 ID，`target` 必须能看到，`cell` 是 `[x,y]`。`type` 使用规则 ID，不使用界面翻译名。

| 操作 | 其他字段 | 使用说明 |
| --- | --- | --- |
| `select` | `actors` | 替换当前选择，空数组清空 |
| `group`、`recall` | `group`，编组另给 `actors` | 数字键 0 至 9，每组最多 256 个不重复 ID。编组与召回分开步进 |
| `move`、`attackMove` | `actor cell` | 移动、攻击移动。允许探索的单位可向未知地面行进 |
| `attack` | `actor target` | 攻击可见敌对目标。在射程外可接单并接近目标 |
| `forceFire` | `actor cell` | 对可见地格强制开火 |
| `stop`、`guard`、`scatter` | `actor` | 停止、区域警戒、分散 |
| `deploy`、`undeploy` | `actor` | 展开基地车、切换可部署单位状态、把符合条件的建筑收回移动形态 |
| `harvest` | `actor cell` | 矿车采集可见资源格 |
| `enter`、`unload` | `actor`，进入另给 `target` | 搭载、进入可用设施、卸载乘员或撤出驻军 |
| `capture`、`garrison`、`sabotage` | `actor target` | 工程师或间谍动作、驻军、C4 爆破。`capture` 的预检 `advice.action` 区分占领、伤害、维修和潜入 |
| `produce`、`pause`、`cancel` | `type`，取消可选 `all:true` | 每条生产一个，暂停后同类型 `produce` 恢复。取消默认一份 |
| `place` | `type cell` | 已完工建筑的基座原点 |
| `rally`、`primary` | `actor`，集结另给 `cell` | 设置集结点、切换主工厂 |
| `repair`、`sell` | `actor` | 切换建筑维修、出售建筑 |
| `super` | `type cell` | 发射已充能超武。无目标能力可省略 `cell`。两段式能力先指定源点，下一次用 `nextSuper` 返回的类型指定目的地 |
| `cancelSuper` | 无 | 取消已付费的两段式超武选择，仅在 `canCancelSuper` 为真时有效 |
| `command` | `plugin name`，可选 `actor target cell arg` | 走插件面板消息编码，`target` 和 `cell` 二选一，`arg` 可传有符号 32 位整数或本局当前可见的玩家对象句柄 |
| `surrender` | 无 | 当前离线玩家投降 |

### 生产与放置

`catalog[].allowed` 和 `reason` 对应当前可见生产选项。查询暂时没有出现在侧栏的类型时，直接调用 `player.check`。资金不足时引擎仍允许入队并按生产进度扣款，`advice.warning` 会提示 `InsufficientFunds`。停工后优先补充收入。队列中的 `progress/steps` 是实际生产步骤，`state` 可为 `Queued`、`Building`、`Paused`、`Done`。

移动单位完工后按工厂的正常出厂流程交付。出口堵塞时可能需要先移走附近单位。建筑要等 `readyToPlace:true`，再调用 `player.placeOptions`。默认以己方建造厂为参考点，若没有则使用另一栋己方建筑。搜索半径默认 9，最大 16。默认返回至多 16 处，最大 128 处。`exhausted:false` 表示达到结果上限提前停止。每个候选基座都经过场景边界、视野和引擎放置检查。后续帧里占地可能变化，实际放置仍要检查回执。

### 失败和恢复

`player.check` 返回 `ok` 与 `checks[]`。每项有 `index`、`allowed`，失败时另有 `code` 和 `reason`。未找到和当前不可见的目标统一返回 `UnavailableTarget`，越权或不可操纵的主体返回 `UnavailableActor` 或 `NotControllable`。生产前提未满足可见 `Prerequisite`、`NoFactory`，无效放置可见 `NotReady`、`UnseenFoundation`、`Blocked` 等。

批内预检基于同一时刻，不预测前一条动作的后果。依赖关系应拆成多次步进。`player.step` 有任意预检失败时整批不发送，`submitted:false`、`advanced:0`。预检通过后按原顺序下发，仍可能出现以下情况。

- 同一帧的队列竞争、目标阵亡或被移除可能导致部分动作在接收时失败。检查 `firstReceipts[].applied` 和 `reason`。`IllegalTarget` 或 `Gone` 时重新观察和选目标，避免重复提交已执行的指令。
- `observed:false` 表明没有捕获到本次接收结果。消息已送达也不能证明脚本技能生效，需读取相应资源、冷却、HUD 或单位变化。
- `frames` 每次为 1 至 10000，单局最多 100000 帧和 8192 条动作。终局可能提前结束请求，读取 `advanced`、`ended` 和 `result`，结果是 `Victory` 或 `Defeat`。`pendingResult` 表示引擎仍在处理结算。

可信测试宿主可用 `sim.checkpoint` 和 `sim.restore` 做分支回归，使用 `sim.record` 和 `sim.replay` 检查同一工程版本、地图、种子及输入能否复现。所有调用共用一个模拟世界，`sim.close` 可结束会话。回放会重建房间，只重放模拟输入。此前的查询次数和可见顺序不保存在录像中，因此需重新观察并获取新房间的对象编号。示例会检查模拟摘要、全部可见属性、编组顺序与界面引用关系。保存的记录包含开局参数和输入，可能包含草稿源代码。只向授权人员共享。
