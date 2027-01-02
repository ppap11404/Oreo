# Oreo Lua 联机同步诊断

## 日常联机

每位玩家使用相同的引擎、模组和地图。加载 rules.lua 时，引擎在 ra2.log 中标出前 8 处需要检查的 pairs 或 next，带源码行号。注释、字符串和 ipairs 会跳过。提示只表明遍历顺序没有保证，收集键后排序的代码也可能被提醒。别名、动态调用以及已经打包的 WASM 不做静态分析。警告不改变脚本执行结果。

遍历结果会影响随机数调用、目标选择或状态修改时，先按稳定的数字 ID 排序。例如：

```lua
local ids = {}
for id in pairs(targets) do ids[#ids+1] = id end
table.sort(ids)
for _, id in ipairs(ids) do apply(id, targets[id]) end
```

## 护盾结算验证

使用本目录的 `SyncCheck.map` 运行 `stress` 并附加 `--shield`。脚本只修改测试副本，可与 `--studio` 和 `--ui-difference` 一起运行。两端分别校验基地车初始护盾 100、生命 500，受到 60、70 点伤害后依次变为 40/500 和 0/470。双方各收到一次破盾，发生帧、受击者和伤害来源一致才算成功。结果写入 `report.json` 的 `shield` 字段。

## 收集一次对局

诊断仅在桌面客户端显式开启，平时不生成日志。每个进程设置环境变量 `OREO_LUA_SYNC_LOG` 为独立的新文件路径，父目录需存在。已存在的文件不会覆盖。每次采集使用新进程和新文件。以 PowerShell 为例，在用于启动客户端的终端中执行

```powershell
$env:OREO_LUA_SYNC_LOG = "$env:TEMP\Oreo-$([guid]::NewGuid()).jsonl"
$env:OREO_LUA_SYNC_LOG
```

随后从同一终端启动游戏或大厅，完成一场联机。采集后可关闭该终端。单机没有联机校验帧。日志逐帧读取模块的所有 64 KiB 内存页并写入摘要，有额外的 CPU 和磁盘开销。原联机校验、消息格式、随机数流均保持原样。文件只保留摘要、计数及事件标识，不写出 Lua 源码或原始内存。

## 比对

使用 Python 3.10 或更高版本，无需额外依赖。

```powershell
python tools/lua_sync/lua_sync.py compare host.jsonl guest.jsonl
```

对比同一场对局，报告第一个观测到差异的校验帧。Mod 是模组，Map 是地图。若同一帧有多项差异，报告其中一项作为排查起点。帧末摘要不能证明具体哪条语句是根因。

| 字段 | 含义 |
| --- | --- |
| module_identity | 加载顺序或模块 SHA-256 不同 |
| event、events、event_order | 事件数、内容或投递顺序。每帧每模块记录前 16 条的类型、键、主体、产生帧和摘要，完整序列另计摘要 |
| draws、random_order、rng | 抽取次数、随机调用范围与结果的顺序摘要、模块随机流状态摘要 |
| globals、memory.page | WASM 全局变量摘要或第一个不一致的内存页，页号从 0 开始 |
| ops、budget、disabled | 当前帧计费操作数、帧预算和是否停用 |
| before | 加入扩展模块摘要前的对局校验值，包含脚本对世界状态的影响 |
| digests、checksum | 扩展模块及共享状态的轮换校验摘要、完整对局校验值 |

退出码 0 表示本次检查通过。差异、模块停用或运行未完成返回非零。两端都提前截断到同一帧的文件仅能验证已有区间。

## 自动双开

在仓库根目录执行以下命令。将路径换成对应的引擎、已有游戏数据目录、支持两个出生点的多人地图文件和输出目录。测试包中的引擎位于 Game，示例使用解压后的目录结构。保留 Oreo 的运行库，可将更新包的 Game/Oreo.exe 放入已有的测试客户端。

```powershell
python tools/lua_sync/lua_sync.py stress --exe Game/Oreo.exe --data D:/GameData --map D:/Maps/spawnmap.ini --out ../results/Oreo/Net --frames 1800 --seed 1215
```

测试需要 Windows、Vulkan、两个可用的本机 UDP 端口和足够的显存。`--exe` 指定要复制的引擎。脚本始终从固定的 `Host/Oreo.exe` 和 `Guest/Oreo.exe` 启动，工作目录分别为 Host 和 Guest。在源码仓库运行时，默认放在仓库父目录的 `GameTest/Oreo` 下。独立开发包默认放在引擎目录的 `GameTest/Oreo` 下。可以用 `--runtime` 指定两端共用的固定父目录，后续各轮沿用同一位置。

首次运行时，两端目录应为空或尚未创建。工具先取得目录锁，检查两端的归属标记、占用及前次遗留文件，再更新两份程序和运行资源。碰到未知文件或其他测试占用会停止。两个隐藏进程只通过 `127.0.0.1` 直连。启动前各自写入静音的 `RA2MD.ini`、`VERA.INI` 和 `spawn.ini`。普通启动保留原单实例限制。需要额外的 WASM 时，使用内嵌规则或 UI 模块的地图。

- 房主与客机分处不同出生点，分别请求 1024×768 和 1280×720、1 和 4 个 Rayon 线程、不同的刷新、VXL 破碎和光照选项。实际 FPS 受驱动和隐藏窗口影响。
- 脚本每帧从引擎取 12 个整数，交错订阅 4 个定时器，每隔 20 帧查询两方单位，应用限时速度修正并发送分玩家旋转通知。
- --frames 是开始发出离开指令的逻辑帧。客户端可能继续运行若干帧，工具比较直至最后一条记录。双方正常退出、达到目标、确有随机调用和事件且记录相同才通过。可用 --timeout 调节进程总超时秒数。
- `--mismatch` 在普通模式下给客机的脚本增加一行注释，在玩法模式下把客机 Warmup 技能的电量消耗从 10 改为 11。要求房主和客机各自停在第 0 帧，双方都以退出码 1 明确报告规则文件差异，并且未生成联机帧日志。单端拒绝、一般错误、断线和超时不算通过。
- 每一轮结果在 `--out` 下的独立目录。`runtime.json` 记录引擎摘要和固定路径，`startup` 保留启动前的配置，`processes.json` 记录进程和退出码，`report.json` 汇总结果。进程退出后，双方的本机日志、地图和测试模组归档到 `host` 和 `guest`，可再次用 compare 比对其中的 `sync.jsonl`。分享时只取所需诊断文件。

不需要联网服务器或旧存档。回环直连不覆盖跨机器、互联网延迟、丢包和真实隧道。

## 玩法 SDK 双客户端

`--gameplay` 会同时加载 `NetworkLab` 插件和模组的 `rules.lua`。测试地图可以另带自己的 WASM。正常运行时，工具还会检查两边的时间轴、组件、施法、拒绝重复施法、充能恢复及 AI 调度计数。任一插件在中途被停用，即使双方完全一致也判失败。下面三条命令在仓库根目录运行，请按本机情况替换引擎、数据和双人地图路径。

```powershell
python tools/lua_sync/lua_sync.py stress --exe Game/Oreo.exe --data D:/GameData --map D:/Maps/spawnmap.ini --out ../results/Oreo/Net --frames 1600 --seed 1215 --gameplay
python tools/lua_sync/lua_sync.py stress --exe Game/Oreo.exe --data D:/GameData --map D:/Maps/spawnmap.ini --out ../results/Oreo/Net --frames 1600 --seed 1215 --gameplay --ui-difference
python tools/lua_sync/lua_sync.py stress --exe Game/Oreo.exe --data D:/GameData --map D:/Maps/spawnmap.ini --out ../results/Oreo/Net --frames 100 --seed 1215 --gameplay --mismatch
```

- 第一轮比对相同内容，第二轮改变客机界面脚本和布局。两者都应得到 `equal`。
- 第三轮让客机 Warmup 技能多消耗一点电量，应在第 0 帧得到 `rejected`。`--ui-difference` 只与 `--gameplay` 配合，和 `--mismatch` 互斥。
- 普通游戏包无需探针目录或诊断环境变量。执行测试请从相同版本源码中使用工具和配套的 `NetworkLab` 目录。单机示例的 `spawnmap.ini` 不作为这里的双人测试地图。

### 真实界面指令回归

Windows 下可以用 `--hud-clicks` 让两个静音的隐藏测试客户端各点击 3 次不同位置的测试按钮。它已包含 `--gameplay --ui-difference`。使用至少 360 个模拟帧，建议 1600 帧以上。测试使用标准侧栏和底栏。

```powershell
python tools/lua_sync/lua_sync.py stress --exe Game/Oreo.exe --data D:/GameData --map D:/Maps/spawnmap.ini --out ../results/Oreo/Net --frames 1650 --seed 1215 --hud-clicks
```

鼠标消息仅发给当前测试启动的两个进程，不移动桌面指针。两个界面分别通过 `UI.send` 提交 11 和 22 两种参数，模拟规则按发送方扣除 2 点资源。报告里的 `inputs.records` 依次列出发送方引用、参数、模拟帧、该方累计次数、扣款前余额和扣款后余额。双方记录必须完全相同，且每种参数各出现 3 次。缺少任何一方、同一玩家冒领全部指令、重复扣费和冷却间隔不够都判失败。实际执行帧受机器负载影响。请在仓库中执行 `python -m unittest tools.lua_sync.test_sync` 复核比较器。

### 错开两端启动

附带的 `SyncCheck.map` 从示例 Breakwater 派生，移除了任务专用的单位和建筑，适合直接启动双人自测。`--start-gap-ms` 将第二个进程延迟 0 到 5000 毫秒启动。加上 `--guest-first` 可先启动客机。`startup.order` 记录启动顺序，结果始终按房主、客机排列。

```powershell
python tools/lua_sync/lua_sync.py stress --exe Game/Oreo.exe --data D:/GameData --map tools/lua_sync/SyncCheck.map --out ../results/Oreo/Net --frames 100 --gameplay --mismatch --guest-first --start-gap-ms 2300
```

故意让技能费用不一致时，只有两端都在第 0 帧明确报出规则不同，且都没开始写模拟记录，才算 `rejected`。单方拒绝、超时或普通断线均算测试失败。双方校验通过的对局仍可用相同参数检查错时启动。

### 编译包和反弹盾

加上 `--studio` 会为两端分别调用同版工坊的 `project.index`、`pack.build` 和 `pack.extract`，默认选择 NetworkLab。测试只部署解包得到的 `mod.ini`、`Gameplay.ogc` 和 `Interface.ogc`。构建记录、可编辑副本和包保留在本轮的 `build` 下。测试还核对每个运行文件的摘要、对局实际加载的 Mod 摘要和双方 HUD 加载记录。

```powershell
$probe = @('tools/lua_sync/lua_sync.py', 'stress', '--exe', 'Game/Oreo.exe', '--data', 'D:/GameData', '--map', 'tools/lua_sync/SyncCheck.map', '--out', '../results/Oreo/Net', '--studio', 'Game/OreoStudio.exe', '--seed', '1215')
python @probe --hud-clicks --frames 1650
python @probe --mismatch --frames 100
python @probe --aegis examples/gameplay/AegisLab --ui-difference --frames 240
python @probe --aegis examples/gameplay/AegisLab --mismatch --frames 100
```

- `--ui-difference` 或 `--hud-clicks` 要求只有 `Interface.ogc` 不同，两端的规则和对局输入摘要须一致。`--mismatch` 要求只有 `Gameplay.ogc` 不同，两端须明确拒绝。结果见 `compiled.changed` 和 `compiled.packages`。
- `--aegis` 改用 AegisLab 示例的 Prism 插件。脚本只在副本内追加测试时序，让一方重坦开盾，另一方犀牛发射实弹。第 52 帧核对折返决策、返程确认和闪光各一次，普通吸收值为零，发射方掉血且重坦生命不变。两端的明细在 `aegis.host` 和 `aegis.guest`。`--mismatch` 将客机 Mirror 能量消耗增加一点。去掉 `--studio` 可测试松散源。六次双向点击专用于 NetworkLab。

### 开发包自测

Windows 上的开发包可以直接运行 `Run-Network-Tests.cmd`。也可以在源码仓库执行 `python -B tools/lua_sync/local_suite.py --game D:/Game`，其中目录包含开发版 `Oreo.exe` 和 `config.toml`。使用 Python 3.10 或更新版本，无需第三方库。Python 3.10 下请按包内模板将 `[paths]` 的 `ra2_dir` 写成双引号包裹、正斜杠分隔的绝对路径。

默认依次验证相同 SDK 规则、不同界面下的真实双向点击、房主先启动时拒绝不同规则、客机先启动时拒绝不同规则。加 `--studio Game/OreoStudio.exe` 对整套测试使用编译包，加 `--aegis examples/gameplay/AegisLab` 额外验证反弹及费用差异。`--data` 可以直接指定已有游戏数据目录。

`--out` 指定归档父目录。默认在源码仓库父目录的 `results/<仓库名>/Net` 下，独立开发包默认使用 `StudioOutput`。每次生成 `Network-*/report.json`，各子目录保留双方的日志、配置和逐帧记录。只通过本机回环通信，不连接联机大厅或公网隧道。
