# Oreo 玩法 SDK 1.0

需要由 AI 主导开发时，先看 [Forge 本地服务与七阶段工作流](forge.md)。

组件、原型、技能、批量调度和场景回归见 [Oreo 引擎开发手册](engine-kit.md)。可从电弧试验场开始，按 F5 试玩，或按 F7 测试当前草稿。

这份手册适用于 Oreo 桌面版和独立工坊。示例为防守关卡「防波堤」。玩法代码、数据和界面都放在模组目录里。更换行为树、效果时序、计分规则、界面或技能逻辑都不需要重编译 Oreo。

## 十分钟走通一遍

1. 在测试包中双击 `Start-Game.cmd`。本机已设置独立的游戏数据路径。换机器时，把 `config.toml` 中的 `ra2_dir` 改成自己的《尤里的复仇》游戏数据目录，Windows 路径使用正斜杠。请关闭其他正常运行的 Oreo 实例。
2. 在十字路口选中天启。点「过载」补满护盾，并在 135 个模拟帧内把炮击威力从 280 提到 420。点「炮击」后点地面，右键取消瞄准。可在敌人接近路口时瞄准其前进方向。中继站受损后可以点「抢修」。击破 12 辆敌车获胜，失去中继站判负。天启被摧毁后会在家附近重建，记得重新选中。
3. 双击 `OreoStudio.exe` 或 `Start-Editor.cmd`。在原生窗口左上方选择项目，点击「当前插件」下的名称选择 `breakwater.relay`。鼠标停留在工具、节点或字段名上可查看用途。
4. 在「时间轴」里选 `salvo`，把 `impact` 事件从第 10 帧拖到第 16 帧，按空格看顺序。示意画面用来判断落点与时序，真正的动画、伤害、视野和遮挡请在游戏内核对。
5. 按 `Ctrl+Enter` 校验，按 `Ctrl+S` 保存。若已经释放过炮击，先退出对局，再在工坊点试玩。逻辑热更会检查已发生的历史，改变过去结果时会保留原规则并提示重新开局。
6. 在「界面」拖动左下技能面板中的按钮，保存后在单机里按 `F12`、`F6`。无需重开就能看到新布局。面板背景和按钮是独立图层。单机 `F12`、`F8` 暂停后，用 `F10` 看逐帧效果。
7. 点击导出。把生成的 ZIP 解压到另一套 Oreo 的 `Mods/新目录名/` 下，确保 `mod.ini` 直接位于该目录中。导出包只包含这个模组，运行仍需要带 SDK 的 Oreo 和游戏数据。

### 命令行

在游戏目录运行下列命令。通过工坊试玩只需把仓库的 `examples/gameplay/Breakwater` 复制到 `Mods/Breakwater`。仅在直接使用引擎 `-SPAWN` 命令时，先把 `src/bin/gameplay_studio/offline.ini` 复制到独立测试目录的 `spawn.ini`，把示例地图复制为同一目录的 `spawnmap.ini`。仅在独立测试目录使用这套单机启动文件。

```bat
Oreo.exe --sdk-check Mods/Breakwater
Oreo.exe --mod Breakwater -SPAWN -WIN
OreoStudio.exe --mod Mods/Breakwater --game Oreo.exe
OreoStudio.exe --mod Mods/MyMode --new --game Oreo.exe
OreoStudio.exe --mod Mods/MyMode --export
```

- `--new` 建立一个带能量、脉冲按钮和示例行为树的起点，目标目录已经存在时拒绝覆盖。默认对局按引擎规则结算。
- `--mod` 在工坊里是目录路径，在游戏里使用模组目录名。工坊优先识别同目录的 Oreo，省略 `--game` 也可以编辑、校验和导出。`--no-open` 仅打印本机链接。旧启动脚本仍可传入 `--demo`。
- 双击 `OreoStudio.exe` 打开编辑器。点击「试玩」或按 F5 后搜索并选择地图，点击地图行直接进入独立单机对局。试玩局使用临时目录和静音设置，无需准备联机启动文件。普通遭遇战地图需有 0、1 号出生点。
- [AI 自动化操作手册](gameplay-studio-ai.md) 提供命令、JSON 草稿格式和可运行的 Python 示例。`--run` 在保存和导出前先校验并试玩草稿。
- `--sdk-check` 不需要进入地图。检查清单、依赖、脚本语法、控制项、图结构、数据取值、同名快捷键、部分 INI 和声明的松散资源。不会替你调用每个模拟回调，也不会验证游戏库里的每一个动画名或证明一局游戏可以通关。
- 工坊默认直接运行 Slint 桌面界面，不使用浏览器或网络端口。`--no-open`、`--web` 保留原有本地网页调试用途。不要分享调试链接。保存和导出会校验，出现版本冲突时请先复制未保存的源码，再从磁盘重新读取。备份和 ZIP 在 `StudioOutput`。
- 从仓库根目录执行 `python -m tools.cargo_run -- build --locked --profile fast -p oreo-studio`，将 `oreo-studio.exe` 重命名为 `OreoStudio.exe`。需要单独构建配套引擎时，执行 `python -m tools.cargo_run -- build --locked --profile fast -p vera20k --no-default-features --bin vera20k`。把引擎命名为 `Oreo.exe`。工坊的 Slint 界面、线框图标和组件说明已编入程序。

## 一、项目结构与插件依赖

```text
Mods/Breakwater/
  mod.ini
  Maps/breakwater.map
  Plugins/
    Plating/
      plugin.toml
      game.json
      logic.lua
    Relay/
      plugin.toml
      game.json
      logic.lua
      ui.json
      ui.lua
```

`Plating` 管理护盾和伤害拦截。`Relay` 调用其公开接口，管理防守波次、计分、重生、资源、命令和界面。文件夹名用于整理，插件间引用始终用清单中的 `id`。下面是一份可替换命名的清单。

```toml
[plugin]
id = "breakwater.relay"
api = "1.0"
version = "1.0.0"
enabled = true
budget = 120000
conflicts = []

[dependencies]
"pilot.plating" = "^1.0"

[runtime]
simulation = "logic.lua"
presentation = "ui.lua"
data = "game.json"
layout = "ui.json"

[settings]
difficulty = 2
allowHints = true
```

- `api` 需要完全匹配。`version` 和依赖使用语义版本。先装载依赖，同时就绪的插件按标识排序。缺依赖、禁用依赖、版本不匹配、重名、声明冲突或依赖环都会报错。含点号的 TOML 依赖名要加引号。
- 最多 32 个启用插件。标识以英文字母开始，可用字母、数字、下划线、点和连字符，最多 48 字节。插件标识只用小写，不能含连续的点或以点结尾。清单最多 16 KiB，入口文件单个最多 256 KiB，启用插件的入口文件总量最多 1 MiB。组合后的模拟源码也有 1 MiB 上限，框架和转义会占空间。
- `runtime` 可按需选择入口，至少声明一个。各入口分别用独立的文件，`studio.json` 保留给编辑器的节点位置。路径在插件内，分隔符用 `/`，至多三段，禁止软链接和目录联接。`settings` 是扁平的整数、布尔或短字符串。`game.json` 为对象，数据值使用布尔、整数、字符串、数组和对象。没有值时省略字段。极大整数用源码页编辑，图形工具会拒绝可能丢失精度的重新排版。
- 桌面端使用静态 Lua。玩法插件与模组根目录 `rules.lua` 可以并存，后者在组合包中排在最后。地图自己的模块保留独立槽位。无需添加 `KratosWasm` 标签。本 SDK 不需要实验技能分支。
- 模拟插件各有自己的全局表和 API 副本。按依赖顺序运行顶层代码及 `on_load()`，模式启动后运行 `on_start(tick)`，再收到 `on_frame(tick)`。`Mode.finish` 结算时倒序调用 `on_stop(winner)`。强制关进程等路径不保证有清理回调。
- `Plugin.id`、`Plugin.version`、`Plugin.api` 和 `Plugin.settings` 提供元数据。`Plugin.data("defense")` 读取项目数据的副本。`Plugin.log(text)` 写日志，`Plugin.trace(name, ref)` 记入调试面板。`Plugin.provide(name, fn)` 发布函数，`Plugin.require(id)` 访问已声明的直接依赖。接口接收一个参数并返回一个结果，多个值放在表里。只传普通数据，禁止函数、元表和循环结构。

```lua
-- Plating/logic.lua
Plugin.provide("charge", function(actor)
    return Attributes.set(actor, "shield", 120)
end)

-- Relay/logic.lua
local armor = Plugin.require("pilot.plating")
Commands.register("charge", {cooldown=154}, function(e)
    local actor = Mode.actor(e.sender)
    if not actor or not Resources.pay(e.sender, {energy=24}) then return false end
    armor.charge(actor)
    Attributes.modify(actor, "power", "surge", "percent", 5000, 135)
end)
```

上面的代码演示依赖调用。完整实现还有存活判断和效果时间轴，见示例工程。插件有独立命名空间，共用一个确定性的模拟模块和全局资源限制。严重脚本错误可能使这个模拟模块停用。不要把插件隔离理解为各自的独立游戏进程。

## 二、事件、属性、计时与状态

时间都用模拟帧。游戏速度改变时，现实中的秒数随之变化。模拟脚本不读取客户端帧率、本机时间、窗口选择或鼠标。`pairs` 按数字键在前、字符串键在后排序。随机选择要用引擎提供的同步随机源。

### 事件

`Events.on(name, fn, options)` 返回可交给 `Events.off(handle)` 的订阅号。取消订阅会释放回调。在只读决策中取消决策监听会立即停止后续分发，原生句柄在下一次可写帧释放。在当前通知中取消后续处理器会跳过它，新加的处理器从下一次通知起生效，包括嵌套发送。对引擎事件尽量用 `{target=单位引用}`、`{type="MTNK"}` 或适当的弹体类型筛选，按目标销毁时机解绑。普通通知在事实发生后送达，决策在引擎应用结果之前调用。

| 类别 | 事件 | 用法 |
| --- | --- | --- |
| 决策 | `BeforeDamage`、`BeforeDeath`、`BeforeFire`、`BeforeRetaliate`、`BeforeDeploy`、`IdleMission` | 用 `e.previous` 接续前一个处理器，`e.native` 是基础结果。返回 `nil` 保持结果。伤害返回整数，其他事件遵循各自的引擎值域 |
| 命令与生产 | `BeforeOrder`、`BeforeProduction`、`ProductionAllowed`、`BeforeDefeat` | 规则拦截。`BeforeDefeat` 由模式结算也会订阅，避免多个插件互相覆盖 |
| 弹体 | `OnProjectileUpdate` | 可[返回飞行控制表](native-combat.md)指定候选位置、速度、数据、目标和引爆。按 `projectile` 类型过滤。`e.source` 和 `e.target` 为当前来源与目标。`e.canReflect` 为真时返回 `"reflect"` 会让原弹体沿直线飞向拦截时的发射者位置。伤害归拦截者，保留弹头、射程、引信与碰撞。每发限一次，`e.reflected` 表示已经折返。反射仅支持对准存活敌对实体的普通飞行弹体，双方均须在场，排除垂直弹、核弹和非伤害弹。参见 [AegisLab](../../examples/gameplay/AegisLab) |
| 模拟通知 | `AfterDamage`、`OnShieldBroken`、`OnKill`、`AfterFire`、`OnBirth`、`OnOrder`、`OnOrderRefused`、`OnProductionComplete`、`OnOwnershipChanged`、`OnDetonate`、`OnTargetChanged`、`OnPromotion`、`OnDeploy`、`OnSuperWeapon` | 按对应底层事件读取 `subject`、`frame` 等字段 |
| 区域 | `OnEnterArea`、`OnLeaveArea` | 传入 `area`，可选 `interval` 和 `frames`，复用 `vera.watch_area` 的查询定义。注册时复制筛选条件，采样消耗所属插件的执行预算 |
| SDK 通知 | `OnAttributeChanged`、`OnResourceChanged`、`OnScoreChanged`、`OnCommandRejected`、`OnRespawn`、`OnMatchEnd`、`OnBehaviorStep`、`OnTimelineKey`、`OnTimelineFinished` | 通常只通知所属插件。结束事件会发给所有插件。决策期间的 SDK 通知延后处理 |

`OnShieldBroken` 在引擎把护盾从正值扣至破盾状态后，按每次转换向每个匹配的订阅发送一次只读快照。使用 `{target=对象引用}` 或 `{type="MTNK"}` 筛选护盾持有者。回调返回值不会改变本次结算。护盾已破时继续受击不会重复通知，恢复后再次破盾会重新通知。

```lua
local breaks, passedDamage = 0, 0
local handle = Events.on("OnShieldBroken", function(e)
    breaks = breaks + 1
    passedDamage = passedDamage + e.overflow
end, {type="MTNK"})
```

| 字段 | 含义 |
| --- | --- |
| `subject`、`other` | 护盾持有者和触发来源。没有来源时 `other` 为 0 |
| `frame`、`hpBefore` | 发生破盾的逻辑帧和本次结算前的护盾点数 |
| `absorbed` | 普通伤害实际消耗的护盾点数，强制破盾和自耗时为 0 |
| `overflow` | 转交给机体的非负伤害，包含直接穿透部分和剩余伤害。机体后续可能继续减免 |
| `reason` | `0` 普通伤害，`1` 强制破盾，`2` 护盾自耗 |

工坊可用 `engine.describe` 的 `events.OnShieldBroken` 检查字段。`sim.events` 和 `provenance.trace` 的 `kind` 参数接受 `ShieldBroken`、`OnShieldBroken` 或 `vera.ShieldBroken`，三者都查询同一个底层事件。自定义属性和 `Events.emit` 消息由插件自行维护。

`Events.emit("shieldDown", {actor=id})` 发布自定义消息。`Events.listen("pilot.plating", "shieldDown", function(e) ... end)` 只允许监听自身或声明过的直接依赖。跨插件传递的是副本。

```lua
local handle = Events.on("BeforeDamage", function(e)
    if e.previous <= 0 then return end
    local available = Attributes.get(actor, "shield")
    local used = available < e.previous and available or e.previous
    if used > 0 then
        Attributes.add(actor, "shield", -used)
        return e.previous - used
    end
end, {target=actor})
```

原生事件在 `on_start` 或之后注册。弹体回调中，`e.projectile` 为当前弹体，`e.source`、`e.target` 可能为空。需要反射时先检查 `e.canReflect`。只在首个处理器明确返回 `"reflect"` 时折返，后续处理器收到的 `e.canReflect` 已经为假。下一次该弹体回调的 `e.reflected` 为真。决策期只修改插件状态，需要的动画和视觉反馈留到下一帧提交。

```lua
function on_start()
    Events.on("OnProjectileUpdate", function(e)
        if e.canReflect and Tags.has(e.target, "Reflecting") then
            return "reflect"
        end
    end, {projectile="Cannon"})
end
```

### 属性与计时

```json
{
  "attributes": {
    "shield": {"scope":"unit","min":0,"initial":120,"max":120,"regen":2,"period":15},
    "power": {"scope":"unit","min":1,"initial":280,"max":600}
  }
}
```

- `Attributes.define(name, def)` 可以在 Lua 里声明。`unit` 传单位引用，`house` 传所属方引用，`global` 传 0。第一次读取创建实例。`get(ref,name)` 读结果，`base` 读基础值，`set` 和 `add` 改基础值，`inspect` 返回来源明细。
- `Attributes.modify(ref,name,source,kind,value,duration)` 给每个来源保留一条修正，再次设置同名来源会替换。`duration` 可省略，存在时为正的有效帧数。`remove(ref,name,source)` 移除指定来源，`clear(ref)` 清理该引用在此插件的所有属性。
- 结算先加 `flat`，再乘以 `(10000 + percent) / 10000` 并向下取整，然后加 `final`，最后限制在最小值和最大值之间。百分比用基点，`5000` 表示增加 50%。自动恢复只改变基础值，达到边界后停止安排计时器。属性本身不会凭名字修改原有武器，需要在伤害或施法逻辑中使用它。
- `Timer.after(delay, fn)` 和 `Timer.every(period, fn)` 成功时返回编号。回调接收编号和实际执行帧，周期回调返回 `false` 即停止。`Timer.remaining(id)` 查看剩余帧数，`Timer.cancel(id)` 只能取消本插件的脚本任务。每个插件的脚本任务、规则任务和时间轴分别排队。通常按到期帧和创建顺序执行，过载时为规则任务和其他插件预留预算，余下任务延后。脚本队列已满时返回 `nil,"quota"`。用 `Timer.stats()` 查看本插件的独立名额、占用和迟到情况，详见[调度和计时器](engine-kit.md)。行为树使用单独的 Rust 调度队列。
- `State.set(key, value)`、`State.get(key, default)`、`State.snapshot()`、`State.restore(table)` 管理本插件的普通数据。它们不负责客户端界面本地状态。新存档会带本局模拟源码和运行所需记录。读档从这些记录恢复，测试覆盖了新档后续帧，未测试旧版本存档。

## 三、界面与同步命令

工坊的「界面」页使用 1096 × 720 设计坐标。点击画布上方的展开箭头可切换窗口尺寸，输入自定义侧栏宽度和底栏高度，查看战场里的实际控件矩形。标准侧栏占 168 像素，底栏占 32 像素。1280 × 720 下战场为 1112 × 688，控件缩放为 95.5%。1024 × 768 下战场为 856 × 736，控件缩放为 78.1%。引擎使用宽高比例中的较小值，按千分位截断，最低 78%，最高 150%。点击眼睛图标返回编辑。线框视图用于核对布局，实际贴图、颜色和动态绑定请在试玩中确认。

右侧将越界控件排在前面。悬停查看坐标和尺寸，点击控件名返回设计视图调整对应图层。预览使用当前插件的线框布局，忽略动态显示条件。Lua 逻辑、等待重生等运行状态、字体、图片和单位位置请在游戏里确认。

`ui.json` 是有序数组，后面的图层靠前。`ui.lua` 在独立的界面解释器中运行。模拟脚本用 `View.set("wave", wave)` 或 `View.set("energy", amount, house)` 发布整数，传 `nil` 删除。真实状态的修改统一进入模拟端。

更新插件时请用当前工坊从项目源码重新构建 `Gameplay.ogc` 和 HUD。旧版使用 `global.name` 存放对象编号的标注，应把发布端改成 `View.object("name", unit)`，绑定端改成 `global.@name`。保留普通数值绑定供分数等标量使用。

命令需要指定单位时优先使用 `actor` 和 `target`。若直接将当前选择作为 `UI.send` 或 `player.step` 的 `arg` 传递，命令的数值范围须覆盖 1 到 2147483647。带窄范围的参数只接收普通整数，例如技能序号。引擎会在转换对象句柄前拒绝不匹配的请求。自动效果的 `sdk.fx.N` 序号仅供完整诊断使用。普通界面用 `unit.attr.power` 或 `unit.stacks.Boost` 等聚合字段。

给界面传递单位或建筑时，用 `View.object("escort", unit, house)`，然后在同一插件中绑定 `house.@escort`。省略第三个参数时绑定 `global.@escort`，以单位为作用域时绑定 `unit.@escort`。传入 `nil` 撤销发布。玩家只会获得当前可见对象的本地句柄，目标离开视野后该字段返回 `0`。普通 `View.set` 按原样发布数值，请勿用来公开引擎内部对象编号。

`UI.callouts` 的 `bind` 使用 `global.@name`。从 `UI.onChange` 取得的对象句柄可以直接传给 `camera.follow`、特效的 `follow` 或 `target` 和标注的 `object`。目标失去视野时，跟随镜头退回预设路径点。`UI.send` 的参数可以是普通有符号 32 位整数，或当前可见对象的句柄。客户端会在发出指令前再次验证句柄，模拟端仍接收原来的整数参数。界面切换视角后需要重新读取。`unit.casting.<技能名>` 在受限界面只表示是否正在施法，`0` 为空闲，`1` 为施法中。模拟脚本仍可读取完整施法记录。

```json
[
  {"kind":"bar","id":"energy","anchor":"bottom-left","x":24,"y":80,"w":180,"h":10,
   "bind":"house.resource.energy","maximum":"house.limit.energy","color":"#62E6D0"},
  {"kind":"button","id":"charge","anchor":"bottom-left","x":24,"y":30,"w":180,"h":42,
   "text":"过载  24","command":"charge","enable_if":"house.canCharge","tooltip":"充满护盾"},
  {"kind":"cooldown","id":"chargeCd","anchor":"bottom-left","x":24,"y":22,"w":180,"h":5,
   "command":"charge"}
]
```

| 内容 | 接口或字段 |
| --- | --- |
| 控件 | `panel`、`label`、`button`、`bar`、`cooldown`、`image`、`list`、`grid`、`world` |
| 定位 | `x/y/w/h` 以战术视口为基准。`anchor` 可选 `top-left`、`top-right`、`bottom-left`、`bottom-right`、`top`、`bottom`、`center`。右侧和底部偏移为向内距离。`world` 跟随当前选中的单位 |
| 数值 | `bind`、`maximum`、`show_if`、`enable_if`。绑定可为 `frame`、`selection`、`health`、`strength` 或本插件的 `unit.*`、`house.*`、`global.*`。未绑定时用 `value` 和 `max` |
| 文本 | `{value}`、`{max}`、`{unit}`、`{frame}` 和 `{remaining}`。最后一项把绑定的到期帧减去当前帧，结果最小为 0，可绑定 `house.respawn` |
| 样式 | `color` 和 `background` 用 `#RRGGBB` 或 `#RRGGBBAA`。`pulse` 是本地亮度变化的半周期，单位为毫秒。`tooltip` 悬停提示，`hidden` 隐藏，`disabled` 禁用，面板可用 `pass_through` 允许点透 |
| 输入 | `command`、`arg`、`hotkey`，游戏已绑定的快捷键优先。列表和网格使用 `items`、`rows`、`columns`。同一控件拖放使用 `drag` 和 `drop` |
| 界面脚本 | `UI.create(def)`、`UI.set(id, field, value)`、`UI.bind(id, binding)`、`UI.on(id, fn)`。点击回调获得 `widget/index/value/selection/house/frame`。需要提交命令时返回 `UI.send(name, arg)`。本地开关说明面板无需发送命令 |

```lua
Commands.register("salvo", {
    actor=true, target="cell", range=17, cooldown=90,
    min=0, max=0
}, function(e)
    if not Resources.pay(e.sender, {energy=35}) then return false end
    Timeline.play("salvo", {actor=e.actor, owner=e.sender, cell=e.cell,
        damage=Attributes.get(e.actor, "power")})
end)
```

`target` 取 `none/cell/unit`。指定 `actor=true` 时需要先选单位，可用 `type` 限定类型。单位目标的 `relation` 可选 `own/ally/friendly/enemy/neutral/any`。`range` 按格计算，参数 `arg` 必须在声明的整数范围内。模拟端从同步输入取得发送方，重新检查归属、目标存活、关系、单位可见性、坐标、范围和冷却。格子指令可指向未揭开的区域，若玩法禁止盲射，需额外提供 `validate=function(e) ... end`。处理函数返回 `false` 不开始冷却，但不会回滚已经做过的扣款或动作，先验证再提交。绑定单位的冷却属于单位，其他冷却属于发令方。

## 四、玩法模式与资源

一个项目最多一个插件声明 `mode`。该插件拥有 `Mode`，其他插件仍可使用各自的 `Resources`、`Events` 和 `Attributes`。下面是防守示例的核心配置。

```json
{
  "mode": {
    "id":"breakwater","victory":"score","scoreLimit":12,
    "vision":"revealed","sharedVision":true,"cooperative":true,
    "heroOnly":true,"followCamera":false,"respawnFrames":135,
    "baseBuilding":false,"production":false,"harvest":false
  },
  "resources": {
    "energy":{"initial":80,"max":100,"income":4,"period":15}
  }
}
```

| 目标 | 做法 |
| --- | --- |
| 参与者与队伍 | 默认加入人类玩家，`cooperative=true` 将他们放在同一计分队。使用 `autoJoin=false` 后，由 `Mode.join(house, team)` 明确分队。`Mode.team(house)` 查队号。计分队与地图外交、视野同盟独立。用 `Mode.eliminate(house)` 淘汰后，清除其英雄和复活计时，拒绝其后续 SDK 技能命令。原生单位留场与否由玩法另行处理 |
| 计分 | `Mode.award(house, delta)` 增减分数。`Mode.score(house)` 和 `Mode.teamScore(team)` 分别读个人及队伍分数 |
| 结算 | `engine` 使用默认判定。`score` 按队伍总分达到 `scoreLimit`，`lastTeam` 由 `Mode.eliminate(house)` 淘汰到剩一队。`survive` 到 `duration` 帧时由首个仍存活的参与者所在队胜出，适合单队合作防守。多队计时排名宜用 `script`，由 `Mode.finish(winnerHouse)` 决定胜方。传 `nil` 表示所有参与者失败 |
| 视野 | `vision` 支持 `map`、`fog`、`shroud` 和 `revealed`，`sharedVision` 可省略。地图初始化前生效，变更后重开 |
| 车灯 | `Mode.headlight(house, unit)` 将常亮车灯绑定到该玩家的一辆己方体素载具。仅在本地绘制这辆车时生效，跟随车体实际位置和朝向。省略 `unit` 或传 `nil` 关灯。这个接口不改变视野、侦测或控制权，玩法规则由脚本自行处理。单次闪光仍用 `vera.light`。 |
| 英雄 | `Mode.hero(house, actor, homeCell)` 指定单位和可选复活点，`Mode.actor(house)` 读当前引用。`heroOnly` 限制玩家指挥范围。`followCamera` 跟随本地玩家的受控对象。`respawnFrames` 为正时，死亡或失去所有权后在家附近尝试同型号重建，占用时每 15 帧重试。新对象有新引用，在 `OnRespawn` 重新绑定加成和订阅 |
| 生成 | `Mode.spawn(house, "MTNK", cell, mission)` 返回引擎创建结果和状态，先检查有效引用再交给行为树。地形、格子占用和类型会影响结果 |
| 建造与经济 | `baseBuilding`、`production`、`harvest` 设为 `false` 可限制相应的常规控制路径。地图脚本仍能按玩法规则创建对象 |
| 资源 | `Resources.define(name, def)`、`open(house)`、`get(house,name)`、`add(house,name,delta)`、`canPay(house,cost)`、`pay(house,cost)`、`transfer(from,to,name,amount)`。`cost` 形如 `{energy=35, ore=2}`，全部足额才扣账。资源上限和收入由本插件管理，独立于原有资金 |

自动提供的 HUD 字段包括 `house.active`、`house.score`、`house.teamScore`、`house.team`、`house.hero`、`house.respawn`、`house.resource.energy`、`house.limit.energy`、`global.deadline` 和 `unit.attr.power`。绑定在所属插件内解析。跨插件数据请显式读取公开接口，再用 `View.set` 发布给自己的界面。

### 控制低木桥

在模拟阶段可以读取格子的 `BridgeState` 并执行 `DestroyBridge`、`RepairBridge`。只处理三格宽普通低木桥，指定中线桥身或断口。请先检查返回状态。[《断桥撤离》](../../examples/gameplay/Crossing/README.md#脚本桥梁接口)给出 Lua 调用、WASM 动作号和边界条件。

## 五、调试与联机

### 对局里查看问题

| 按键 | 功能 |
| --- | --- |
| `F12` | 单机打开或关闭调试面板。调试器自己暂停的对局，关闭面板时恢复 |
| `F9` | 在选中对象、资源与模式、性能、事件记录四页之间切换 |
| `PgUp / PgDn` | 翻阅当前页，事件页保留近期 64 条记录 |
| `F8` | 面板打开时暂停或继续。不会接管已有的菜单、剧情或网络暂停 |
| `F10` | 调试器暂停时推进一个模拟帧 |
| `F6` | 重新创建界面，模拟不变。会重置界面脚本的本地临时状态 |
| `F5` | 读取候选模拟代码与界面。在隔离状态中核对已执行的历史，成功后整体替换。指令尚在瞄准、插件顺序变化、历史不再一致或校验失败时保留旧版本 |

改动依赖、模式初始化、地图或早已执行的伤害判定时，重新开局最可靠。调试快捷键不用于联网对局和回放。性能页显示的界面耗时属于本机，逻辑预算以操作数计，两者不能直接换算。模拟帧内同一插件多个回调共享 `budget`，默认 250000，可设置 1000 到 500000。启动回调可使用较大额度。整个模块另有限额。详见[调度与故障处理](engine-kit.md)。尽量用定时器、按对象订阅和有限半径查询，避免让每个对象逐帧扫描整张地图。

### 联机约定

- 双方使用同一引擎和模拟规则。客户端只发送操作意图。选择、面板开关、提示、动画预览和性能采样在本地完成。
- 进入联机时锁定本次校验到的模拟模块字节。修改模拟入口或玩法数据会导致规则不匹配。只调整已声明的 `presentation`、`layout` 或编辑器 `studio.json` 可以保留不同界面。新增一个插件、改清单或任意改资源仍可能影响联机校验。完整文件检查依然覆盖这些本地文件。
- 散装工程中，`Scenarios/<文件名>.json` 和 `Acceptance/<SDK 标识>.json` 属于工坊保留的测试路径。只有已启用插件的一级 v1 测试文档可从联机模组摘要中排除。嵌套路径、非测试文件、其他扩展名和编译包旁额外放入的文件仍参与比对。将实际游戏资源放在运行时支持的资源位置。详细规则见[工坊内容目录](forge-catalog.md)。
- 本机可用 `tools/lua_sync/lua_sync.py` 的 `stress --gameplay` 进行双进程直连。`--ui-difference` 让客机采用不同界面。使用 `--hud-clicks` 还会在两个隐藏窗口中分别点击三次，核对发送方、执行帧和扣款。`--mismatch` 让客机的资源规则不同，应在模拟开始前拒绝。参见仓库 `tools/lua_sync/README.md`。
- 本机双进程验证覆盖直连和模拟校验，公网隧道、网络丢包、跨机器差异仍需单独实测。调试时先看双方 `logs/ra2.log` 中的插件顺序、具体报错和启动结果，再比对相同帧的记录。

## 六、行为树、特效时间轴与工坊

### 行为树

工坊的「行为树」页从左侧添加节点，点击父节点下方的加号再点击子节点完成连接。右栏列出执行顺序，选中子节点后可调整先后或断开上级。按 `F` 适应画布。移动节点只改 `studio.json`，调整分支顺序才会改动执行逻辑。

```json
{
  "behaviors": {
    "assault": {
      "root":"choose","interval":15,
      "nodes":[
        {"id":"choose","kind":"selector","children":["engage","advance"]},
        {"id":"engage","kind":"sequence","children":["look","fire"]},
        {"id":"look","kind":"findEnemy","radius":7},
        {"id":"fire","kind":"attack"},
        {"id":"advance","kind":"move","point":"goal"}
      ]
    }
  }
}
```

```lua
-- 放在拥有敌方控制权的模式插件中，opponent 和 relay 来自地图。
assert(vera.set(opponent, "ControlDomains", 1 | 2) == 0)
local tank = Mode.spawn(opponent, "MTNK", vera.cell(53, 38))
if tank and tank > 0 then
    AI.start(tank, "assault", {goal=vera.get(relay, "Cell")})
end
```

`ControlDomains` 的 1 和 2 分别接管电脑生产和部队调度。只在希望接管整方时设置，写入会替换模组对该方的已有声明。一般单位行为树不自动夺取整个阵营。玩家或其他模块不能被这段示例强行接管。

| 节点 | 含义 |
| --- | --- |
| `selector`、`sequence` | 选择第一个成功或仍在执行的分支。顺序节点从未完成的步骤继续。分支顺序由 `children` 决定 |
| `not`、`cooldown`、`wait` | 单子节点取反，成功后阻止重复执行，或等待指定帧数。等待在下一个求值点完成 |
| `healthBelow`、`findEnemy`、`hasTarget`、`inRange` | 看生命百分比，搜索可见敌人，检查目标存活，判断距离。搜索最多读 4 页，每页至多 128 个候选，仍未读完时放弃本次获取。按格子距离选近，同距取较小引用。`findEnemy` 还可设置 `tag`。电脑搜索使用执行者的视野并检查隐身等规则 |
| `hasTag`、`canCast`、`cast` | `name` 为施法者标签或技能名。检查标签、判断能否释放、通过统一技能接口释放。行为树可使用主动或持续技能 |
| `move`、`attackMove`、`attack`、`guard`、`hunt` | 下达移动、攻击移动、攻击当前目标、警戒和主动索敌任务。移动点可选 `home`、`goal`、`target`。下令成功只说明任务已接受 |
| `play`、`condition`、`action` | 播放指定时间轴，或按 `name` 调用已注册 Lua 条件或动作 |

`AI.start(actor, tree, seed)` 为该插件内的一个单位启动一棵树。`AI.board(actor)` 返回该单位的黑板，含 `actor`、`owner`、`home`、`goal`、`target` 和自定义字段。`AI.stop(actor)` 停止调度。单位死亡或转手会停止。用 `AI.register(name, function(board, frame) ... end)` 在顶层或 `on_load` 注册扩展节点，返回布尔值或 `AI.success`、`AI.failure`、`AI.running`。`OnBehaviorStep` 提供 `subject`、`tree`、`node`、`status`、`target`、`frame`。行为树按单位分摊第一次求值时间，之后按 `interval` 求值。

每个插件最多 32 棵树，最多 4096 个活跃执行者。可用 `aiScheduler` 限制并发量、每帧求值单位数和操作量。每棵树最多 128 个节点、深度 24 层。保存前必须连接好所有节点，不允许环、重复子节点或孤立分支。每个选择或顺序节点最多 24 个子节点。`interval` 默认 15 帧。

### 时间轴

在「时间轴」中切换定义，点击或拖动轨道空白处定位，拖动关键帧块调整时间。空格控制播放，按约每秒 15 帧预览。`at` 和 `duration` 使用模拟帧，同一帧按 `keys` 数组顺序执行。

```json
{
  "timelines": {
    "salvo": {
      "duration":45,
      "keys":[
        {"at":0,"kind":"light","size":"small","anchor":"cell"},
        {"at":9,"kind":"anim","asset":"EXPLOLRG","anchor":"cell"},
        {"at":10,"kind":"event","name":"impact","value":3},
        {"at":13,"kind":"light","size":"medium","anchor":"cell"}
      ]
    }
  }
}
```

- `Timeline.play(name, context)` 返回实例号。`context` 可含 `actor`、`target`、`cell`、`owner`、`viewer` 和伤害等自定义值。`cell` 锚定固定地点，`actor` 或 `target` 在触发关键帧时重新取单位位置。`Timeline.elapsed(id)` 返回已过帧数，`Timeline.stop(id)` 取消后续关键帧并释放已记录的变换。已经产生的伤害和动画不会回滚。
- `anim`、`particle`、`voxel` 使用游戏资源标识 `asset`。`light` 的 `size` 可选 `small/medium/large`。`bolt` 从 `actor` 向给定目标绘制电流，必须提供两个不重合的端点。二者都不会附加伤害。`scale`、`rotate`、`alpha` 使用单位锚点、`frames`、`from` 和 `to`。`afterimage` 使用单位锚点、`frames` 和 `from`。变换时段不能超过整条时间轴。
- `event` 是命名触发点。`OnTimelineKey` 接收 `timeline/id/index/at/frame/kind/name/value/subject/cell/context/status`。状态 0 表示接口成功。示例在 `impact` 查询落点附近敌人并调用伤害接口，爆炸画面和判定时刻可以分开调整。自然结束时有 `OnTimelineFinished`。
- 每个插件最多 64 条定义和 128 个同时播放的实例。每条最多 36000 帧、256 个关键帧，每帧最多 32 个关键帧。

### 编辑与发布

「规则」修改胜利方式、视野、控制、资源和属性。「源码」直接修改声明的 Lua 和 JSON。清单在工坊里只读，调整依赖或新增入口请在磁盘编辑后重新打开。`Ctrl+D` 复制当前控件，方向键微调，`Ctrl+Z` 撤销、`Ctrl+Y` 重做。项目各插件一起保存。点击试玩和导出时如有更改，工坊会先询问是否保存。

「地图」页显示游戏地图、项目地图和示例地图。搜索后选中一项，点击「试玩这张地图」。地图工作区目前为后续的地形与物件编辑预留。

导出包括已声明的运行时入口、相关 INI、根目录 `rules.lua`、`Maps` 下的地图、布局中列出的图像以及 `game.json` 的 `files` 列表。用 Lua 动态创建的控件、声音、贴图等依赖请显式写到 `files` 中，例如 `"files":["icon.png","custom.vxl","custom.hva"]`。资源使用模组根目录下的松散文件名。其他任意目录、工程备份、节点坐标、存档和程序文件不会作为模组导出。对自定义资源，校验通过后仍应实际解压并开局。

继续查阅仓库中的 [Lua 入口](../../wasm-ext/lua/README.md)、[查询与动作](../../wasm-ext/lua/simulation.md)、[模型显示](../../wasm-ext/lua/model-frame.md)、[完整示例](../../examples/gameplay/Breakwater) 和 [联机测试器](../../tools/lua_sync/README.md)。
