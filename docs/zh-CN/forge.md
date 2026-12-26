# Oreo Forge · AI 玩法开发

Forge 是独立工坊里的一组本地开发接口。一个进程绑定一个项目，有一个可暂停的离线模拟世界。多个工具能接力编辑、验证、查错和打包。正常启动游戏或工坊不会开放端口。工坊窗口仍使用 Slint，点击「试玩」或按 F5 后选地图。

## 第一次运行

准备配套的 `OreoStudio.exe` 和 `Oreo.exe`。把 [AegisLab](../../examples/gameplay/AegisLab) 与 [EngineLab](../../examples/gameplay/EngineLab) 复制到两者同级的 `Mods` 文件夹，把 [forge.ps1](../../tools/forge.ps1) 放在程序旁边。在 `config.toml` 的 `[paths]` 中指定本机的 `ra2_dir`。仅查询 SDK、编辑、静态检查和打包不需要游戏进程。运行真实模拟、读取战区素材和图形测试需要游戏数据。

以下命令在程序目录运行。`AegisLab` 是棱镜重坦对战，`EngineLab` 是电弧、技能和行为树实验场。

```powershell
.\forge.ps1 start -Project AegisLab
.\forge.ps1 call system.describe -Project AegisLab
.\forge.ps1 call engine.describe '{"section":"signatures","key":"Ability.cast"}'
.\forge.ps1 call sim.open '{"scenario":"01-reflect.json"}'
.\forge.ps1 call sim.step '{"frames":27}'
.\forge.ps1 call sim.query
.\forge.ps1 call sim.checkpoint '{"name":"incoming"}'
.\forge.ps1 call sim.step '{"frames":10}'
.\forge.ps1 call sim.diff '{"name":"incoming"}'
.\forge.ps1 call sim.restore '{"name":"incoming"}'
.\forge.ps1 call sim.close
.\forge.ps1 stop
```

- 默认项目是 `AegisLab`。可用 `-HomeDir` 指定安装目录。`status` 显示进程号、项目和暂停的世界。`start` 会复用该项目已有的服务。退出调用脚本不影响服务，`stop` 关闭它。没有开机自启、系统服务注册或远程监听。
- 端口由系统分配，服务只绑定 `127.0.0.1`。每次启动生成随机凭据，启动器通过一次性命名管道接收，使用当前 Windows 用户的 DPAPI 保存在 `StudioOutput/Sessions`。不要分享此目录或把它打进包。它授权操作整个当前项目。在同一账户内只运行可信工具和项目。
- 可传 `-RequestFile params.json` 输入 UTF-8 参数对象。脚本只将 JSON 响应写到标准输出。读取 `error`、`result.ok` 和 `saved`，不要只判断进程是否有响应。语法错误、版本冲突或验收失败都会产生非零退出码。
- 服务按到达顺序串行处理。图形测试进行中，后续调用会排队。超时后先用 `project.history`、`project.index` 或 `sim.status` 核对进度。不要盲目重发写操作。多个独立任务应使用不同项目副本或独立 `--serve` 进程。

## 给 AI 的最短路径

1. 调用 `system.describe` 获取当前方法、参数和受支持的临时工程操作。用 `engine.describe` 获取分区列表，按 `section` 和 `key` 逐项读取。查询一次具体定义通常比一次性加载 `all` 更省上下文。
2. 用 `project.index` 保存强版本号 `revision`，再查询目标、依赖和用例。调用 `edit.describe` 取得结构化操作。先做 `project.plan`，检查 `files`、`impact`、`candidate` 和联机影响。
3. 用 `project.verify` 在隔离工程跑全部场景。失败后用 `project.probe` 在同一候选版本上读对象、缩减、步进或渲染。自动化不要通过改弱断言让测试通过。
4. 用 `project.apply` 提交同一批 `edits`，同时传入 `base`、`candidate` 和 `verify:true`。保留响应里的 `transaction.undo` 与 `transaction.revision`。回滚只接受对应版本，不覆盖其他进程的新修改。若回滚的是一次修复，`project.undo` 会逐字节还原修复前的内容。`valid=false` 和 `diagnostic` 表明原版本仍有错误，不能直接打包。
5. 用 `test.parity` 对照图形实测，用 `pack.build` 生成发布内容，再用 `pack.verify` 和 `pack.play` 验证。联机规则有变化时，两端都需要拿到相同的引擎和玩法内容。用[本机双端验证工具](../../tools/lua_sync/README.md)单独检查同步。

### 进程接口

```text
OreoStudio.exe --mod Mods/EngineLab --game Oreo.exe --serve
OreoStudio.exe --mod Mods/EngineLab --data D:/LocalGame --rpc request.json
OreoStudio.exe --mod Mods/EngineLab --game Oreo.exe --listen 0
OreoStudio.exe --describe --json
```

- `--serve` 使用标准输入输出。每行一个 UTF-8 JSON-RPC 2.0 对象，参数用具名对象，使用整数或字符串 `id` 取得响应。请求上限 16 MiB。请求顶层的字段名必须唯一。不传 `id` 的通知不会收到业务结果。一个请求只做一个操作。
- `--rpc FILE` 是单次请求，文件内容是完整请求对象，`-` 表示标准输入。`--data` 指向本机游戏数据，适用于无窗口工作流。`--game` 选择同级游戏程序，图形实测和无头对照必须选择相同数据目录。
- `--listen 0` 首行握手含明文 `token`，须由受信任的父进程私下接收。后续每次新建一个回环 TCP 连接，把 `token` 放在请求顶层。Windows 通常直接使用 `forge.ps1`，它处理凭据和连接。启动时会短暂运行一个隐藏的 PowerShell 进程，由它私下接收工坊握手。调用方可以捕获输出，命令返回后工坊继续运行。同一项目并发启动会复用同一个服务。
- 调试时，`-32601` 表示方法不存在，`-32602` 表示参数结构错误，`-32009` 表示内容或写入冲突，`-32001` 表示凭据不匹配，其他项目错误带具体原因。`result.ok=false` 可以包含有效的失败证据。

```json
{"jsonrpc":"2.0","id":1,"method":"project.index","params":{"target":"lab.arc/abilities/Arc"}}
```

## 七个阶段

### 1. 查询接口与运行限制

`engine.describe` 提供引擎动作、属性、事件、Lua 签名、可用阶段、权限、预算、组件、技能和示例。`section=project` 提供当前项目的定义。`signatures` 的 `params` 按位置排列。`optional` 表示可以省略。遇到 `nilPlaceholder` 需为中间参数保留位置。`requiredWhen` 描述指定模式下的条件，`returns` 给出返回顺序。使用 `eventSelectors`、`queryOptions` 和 `commandOptions` 核对订阅、查询与指令选项。`read-or-initialize` 表示首次读取可能建立对象状态或安排计时器。动态回调、目标关系和实际行动结果仍要在模拟中验证。新增 Lua API 后在仓库运行 `python -m tools.forge_schema`，用 `--check` 验证同步。

### 2. 查询依赖、规划、写入和撤销

`project.index` 列出受管文件、SHA-256、结构化对象和引用边。给 `target` 传 `lab.arc/abilities/Arc` 可查定义、`uses`、`usedBy` 及影响到的用例。查询 `lab.arc/@manifest` 能读取版本约束，并沿插件依赖查到其他插件的场景。传 `Scenarios/arc.json` 取得原始场景对象，传 `mod.ini` 读取文本。`project.inspect` 读取完整插件源。它的短版本号供旧工坊草稿使用，事务以 `project.index.revision` 为准。地图、素材和验收文件都会影响强版本号。

每次最多 160 条操作。`set` 修改已有值，`create` 创建新键，`append` 追加数组，`remove` 删除已有字段。`source` 写入插件 Lua 角色，`plugin` 创建插件，`ini` 更新限定的 INI，`asset` 和 `map` 增加或替换资源，替换时给出旧文件的 `expected` 摘要。`scenario` 只能新增用例。字段路径按 `/` 分段，数组从零开始。动态 Lua 依赖可能无法静态定位，影响清单只用于导航。

下面用 `EngineLab` 演示一次有意失败的候选，耗电从 30 增到 37。测试仍期望第 20 帧剩余 70。候选实际为 63，可直接缩减，无需写盘。

```python
# call(method, params) 返回 JSON-RPC 响应中的 result
base = call("project.index", {})["revision"]
edits = [{"op":"set", "target":"lab.arc/abilities/Arc",
          "path":"/cost/attributes/charge", "expected":30, "value":37}]
proposal = dict(base=base, edits=edits)
candidate = call("project.plan", proposal)["candidate"]
report = call("project.verify", proposal)
if not report["ok"]:
    reduced = call("project.probe", dict(
        proposal, candidate=candidate, method="test.minimize",
        params={"scenario":"arc.json", "attempts":16}))["result"]
    print(reduced["failure"], reduced["scenario"])
else:
    saved = call("project.apply", dict(proposal, candidate=candidate, verify=True))
    if saved["saved"]:
        tx = saved["transaction"]
        call("project.undo", {"base":tx["revision"], "undo":tx["undo"]})
```

`project.probe` 仅接受 `system.describe.probeMethods` 中的操作。可使用新地图、新插件和新场景。探测时 `sim.open` 或 `sim.replay` 会替换当前离线世界，图形输出保存在原工程的 `StudioOutput`。`project.history` 用于重连后找回撤销凭据。提交前会检查项目版本、获得写锁、记录变更前的文件，按文件替换。写入失败会尝试逆序还原并保留外部修改。中途断电或进程被强杀时，应保留事务目录并按记录核对文件。

### 3. 用真实模拟定位问题

`sim.open` 接受地图 ID 与可选种子，或 `scenario`。场景可以是工程内的文件名（含 `.json`），也可以是完整的场景对象。`sim.test` 跑完一个场景，不替换当前世界。两者都接受可选的项目强版本号 `base`。对象 ID 从 `sim.query` 的 `entities[].id` 读取。`after` 可分页，`entity` 查询特定单位和该作用域发布的字段。`houses[].ref` 是阵营句柄，`houses[].view` 提供该阵营向界面发布的值，可直接验证积分、重生和胜负。每个作用域最多返回 1024 个字段，`viewTruncated` 表示是否截断。

`sim.step` 只在第一帧送入 `orders`，支持移动、攻击、警戒、停止、攻击移动以及经过玩法面板编码的命令。`firstReceipts` 给出发令帧的处理结果。`observed=false` 表明没有看到接收端结果。面板消息送达后还要查询消耗、冷却或事件来判断技能是否成功。自然胜负会提前结束本次步进，读取 `advanced`、`ended` 和 `score`。

`sim.events` 返回最近的已观察事件。`limited` 表示本次查询只返回末尾一段，`evicted` 表示因 4096 条显示缓存上限移出但已经计入摘要的记录。`omitted` 表示读取前已有丢失，这种轨迹不能用于建立基线。`trace:false` 主动关闭记录，使用时只能核对状态。脚本出错时仍可读取现场并恢复此前正常的检查点，不能继续下令、创建检查点或导出重放。`sim.checkpoint` 最多保留 8 个分支点，`sim.restore` 在新模拟里按输入重跑并核对，完成后替换当前世界。运行耗时和实际帧数有关。

若要交给另一个进程，保存 `sim.record` 的结果，再用 `sim.replay` 传入 `{"record": ...}`。记录包括启动参数、命令、版本和预期摘要。可能包含草稿源码，按源码管理。接收端需要相同项目和匹配的游戏数据。模拟器按原输入重跑，拒绝地图、项目或结果不匹配的记录，保留原世界。它不会加载存档、执行系统命令或读取记录指定的外部程序。

### 4. 自动构造测试、对照和缩减

| 方法 | 用途 |
|---|---|
| `test.generate` | 从一次成功施法派生重复输入、撤销授权、目标异常、标签限制和资源不足等适用反例。`action` 是从零开始的原数组索引。省略时选择最早的预期成功施法，先按帧号排序，同帧保留原顺序。返回的每个场景用 `sim.test` 执行 |
| `test.suite` | 在真实模拟中逐个运行 `Scenarios/*.json`，汇总动作、断言、事件摘要、地图和状态哈希 |
| `test.accept` | 给定当前 `base`，仅为通过且轨迹完整的场景组建立只读基线，返回 `baseline` |
| `test.compare` | 核对同一套验收定义。`firstObservedDifference` 是首个不同的显式观察，最终状态或事件摘要也能独立报告差异。测试集合变动需另建基线 |
| `test.minimize` | 保留首个真实失败的操作或断言、实际值和原因，缩短帧数、裁去多余操作及角色，再复跑确认。只返回复现候选，不修改验收用例 |
| `test.sweep` | 同一场景以 1 到 32 个不同的种子重跑，每个种子为 1 至 2147483647 的整数 |
| `test.parity` | 同一案例分别运行无头模拟和静音图形客户端，逐项比较动作及断言，包括拒绝原因 |
| `trial.run` 和 `trial.suite` | 图形运行，输出 `trial`、截图和报告路径。图形批测固定完整工程快照 |

`test.generate` 和 `test.minimize` 的范围是可描述的施法边界与可观察失败，不推断每个自定义脚本的设计意图。属性消耗用 `attributeBase` 核对基础值，`attribute` 是应用增益后的显示值。发生脚本异常、未收到观测或渲染层缺失时应先查对应诊断。没有定义场景的项目不能直接使用全量验收。

### 5. 增量打包并在引擎中运行

用 `pack.build` 传入 `base`。`.oreopak` 根据内容做去重和分块压缩，对复用缓存进行校验，返回 `id`、`path`、`cache` 和 `files`。`pack.verify` 按 ID 重新解码清单、数据块、运行记录与摘要。`pack.diff` 的 `id` 与 `other` 指向两个构建，可分别判断规则、显示和模组文件校验是否变化。`sameMatchInputs` 只覆盖编译包文件清单。最终联机还会检查引擎版本、地图与单独解析的依赖。

- `Gameplay.ogc` 保存按依赖排序的规则和 SDK 组合结果。`Interface.ogc` 装载本地 HUD。记录采用版本化二进制容器，内部是经过检查的带标记 Lua 文本，运行时使用引擎自带解释器。不要将它当作源码保密方案。
- 场景、编辑器元数据和插件源目录不会进入编译包。发布内容不会加载来自运行目录的混合脚本。`pack.play` 以 `id`、`map` 和可选 `frames` 进行静音、隐藏窗口的独立试玩。检查 `compiled`、`hud_loaded`、`plugins_loaded` 与 `ok`。短于预期帧数的正常终局会标记 `ended:true`、`framesReached:false`。
- `pack.extract` 生成独立运行目录。分发到另一处时，在已有父目录下给定全新模组名，例如 `OreoStudio.exe --unpack Example.oreopak --mod Mods/ExampleRuntime --json`。打包器不会覆盖已有目录。游戏加载解包后的模组目录。要继续编辑请保留源码工程。
- `project.export` 单独导出可编辑的插件 ZIP。`StudioOutput/Forge` 下的事务、基线和分块缓存只留在本机。

### 6. 生成并检查地图

`map.describe` 内置双人靶场、双桥海峡和随机地图配方。`map.generate` 接受 `spec`，返回 `base64` 地图、摘要与静态分析。`map.analyze` 读取地图 ID 或地图内容。要和测试一起提交，使用 `{"op":"map","name":"arena","spec":...}` 并在场景中指定 `project/arena.map`。静态通路不能保证每个兵种在动态堵路时都能到达。详见[地图配方和约束](forge-maps.md)。

### 7. 画面与素材诊断

在场景对象里指定 `visual:true` 和 1 到 4 个 `captures`。先运行 `trial.run`，再把 `trial` 和帧号交给 `visual.inspect`。可查询像素、裁切区域、建筑表面、深度、模型法线、遮挡、炫光、电流照明和 HUD。`visual.compare` 比较同帧或不同帧的相同图层。`visual.asset` 分析当前项目的素材。图形诊断只在指定的离线采集帧启用，读取过程影响耗时。用普通游戏测性能。详见[视觉诊断](forge-visual.md)。

## 复测命令

从源码仓库根目录运行。Python 只用于工具和示例，游戏和常驻工坊可独立启动。

```powershell
python -m tools.forge_schema --check
python -m tools.forge_smoke D:/Oreo/OreoStudio.exe
python -m tools.forge_examples.workflow --studio D:/Oreo/OreoStudio.exe --data D:/LocalGame
python -m tools.forge_examples.aegis --studio D:/Oreo/OreoStudio.exe --data D:/LocalGame
python -m tools.forge_examples.lighting --studio D:/Oreo/OreoStudio.exe --data D:/LocalGame
```

[完整工作流示例](../../tools/forge_examples/workflow.py) 在临时副本中完成错误复现、生成地图和插件、验收、增量编译、撤销和跨进程重放。[棱镜重坦示例](../../tools/forge_examples/aegis.py) 校验反射、护盾、过载、得分、重生和终局，可额外传 `--graphics` 与工坊生成的 `suite.json` 对照。

[昼夜对照](../../tools/forge_examples/lighting.py) 需要将未修改的 `AegisLab` 置于配套程序旁的 `Mods`。它对照第 30 帧的战场画面、物体和深度，同时在无头与图形环境核对同样的玩法结果。只将报告和截图写入 `StudioOutput`。

更多场景字段与脚本例子见[玩法 SDK](gameplay-sdk.md)、[引擎玩法工具](engine-kit.md)和[工坊自动化](gameplay-studio-ai.md)。
