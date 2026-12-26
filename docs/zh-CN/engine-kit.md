# Oreo 引擎开发手册

需要由 AI 主导开发时，先看 [Forge 本地服务与七阶段工作流](forge.md)。

面向要制作玩法、编写插件或让 AI 执行回归测试的作者。示例使用独立工坊和配套桌面引擎。基础目录、插件清单、界面绑定等约定见[玩法 SDK](gameplay-sdk.md)。批量编辑和草稿流程见[工坊自动化](gameplay-studio-ai.md)。

## 先跑一局

1. 将 [EngineLab](../../examples/gameplay/EngineLab) 和 [ScaleTest](../../examples/gameplay/ScaleTest) 分别放到游戏目录的 `Mods` 下。检查 `config.toml` 中的 `ra2_dir` 是否指向自己的游戏资源。两个程序放在同一目录。
2. 在 `OreoStudio.exe` 中打开 EngineLab。按 **F5** 选择 `sample/breakwater.map`。选中黄色天启，点连锁电弧，再点下方的第一辆靶车。观察电量、电芯、三个受击点和充能恢复。**F12** 打开游戏内调试面板，**F9** 翻页。
3. 回到工坊按 **F7**，点击单项或运行全部场景。F7 对当前草稿做隔离测试，不保存，也不导出。项目中每个 `Scenarios/*.json` 自己指定地图。试玩与测试都使用独立单机目录。
4. 将 `Plugins/Capacitor/game.json` 中 Arc 的 `cost.attributes.charge` 从 30 改成 31，再运行电弧场景。原断言会捕获电量变化。核对报告里的预期、实际、帧号与截图，撤销后复跑。

### 选择扩展位置

| 要做的事 | 入口 | 谁决定最终结果 |
|---|---|---|
| 给某些单位加额外状态、标签和属性 | `game.json` 与 `Entity`、`Tags`、`Attributes` | 模拟端保存自定义数据，内建生命、位置等由引擎维护 |
| 给玩家和电脑提供相同的技能 | `effects`、`abilities`、`behaviors`、`timelines` | 模拟端统一校验、付费、选目标和结算 |
| 做游戏内面板 | `ui.json`、`ui.lua` | 本地展示和收集意图，命令由模拟端核实 |
| 自动核对效果 | `Scenarios/*.json` 或标准输入 | 工坊读取真实模拟观测值并比较，帧图来自游戏渲染结果 |

## 第一阶段　实体、组件与原型

同一原生对象可以被多个插件使用。各插件私有的组件、标签、属性、技能和行为树互相隔离。对象引用是完整的引擎 ID，不能把数组位置当成对象 ID。自定义组件数据放在 Rust 端，按 ID 有序访问。引擎内建属性按需读取。

```json
{
  "components": {
    "Battery": {"cycles": 0, "level": {"min": 0, "max": 100, "initial": 30}}
  },
  "tags": ["Charged", "Jammed"],
  "attributes": {"speed": {"min": 1000, "initial": 10000, "max": 20000}},
  "statBindings": {"speed": "SpeedMultiplier"},
  "archetypes": {
    "Relay": {
      "type": "APOC", "components": {"Battery": {"level": 90}},
      "tags": ["Charged"], "attributes": {"speed": 10000}
    }
  }
}
```

- 每个插件可在数据文件定义 128 种组件，每种 1 至 16 个有界整数字段。简写数值为初始值。默认范围为正负十亿。每个插件最多 32,768 行、131,072 个数值。整个模拟模块合计最多 65,536 行、262,144 个数值。行数包括标签计数和运行时标记。
- 插件最多定义 64 种原型。`type` 可约束对象类型，使用 `spawn` 时必须填写。`auto:true` 会分批匹配开局对象并订阅新生对象，最多 16 个自动类型，每种类型限一个自动原型。一个插件内，同一单位只装配一次原型。已有同名组件会阻止装配。
- `abilities` 和 `behavior` 可以直接写入原型。完整示例见 [Capacitor 数据](../../examples/gameplay/EngineLab/Plugins/Capacitor/game.json)。
- 内建只读组件包括 `Health`、`Transform`、`Controller`、`Movement`、`Targeting`、`Armor` 和 `Veterancy`。例如 `Entity.get(id,"Health")` 的字段是 `Health` 和 `Strength`。对象死亡后读取返回 `nil`。后台分批回收残留记录，`Entity.stats()` 的行数可能短暂包含待回收的对象。

```lua
local function activate(id)
    local ok, why = Entity.apply(id, "Relay")
    if not ok then return false, why end
    local row = Entity.get(id, "Battery")
    Entity.set(id, "Battery", {cycles = row.cycles + 1})
    Tags.add(id, "Jammed", "radio", 30)
    return true
end
```

| 接口 | 语义 |
|---|---|
| `Entity.define(name, fields)` | 注册期定义组件。需要在原型中引用的组件直接放到数据文件中 |
| `Entity.spawn(archetype, owner, cell, mission)` | 创建真实对象，成功返回对象和 0，部署失败返回空值与状态码。默认任务为 5 |
| `Entity.apply(id, name)`、`archetype(id)`、`alive(id)` | 应用原型、查看原型、检查存活。失败时留意 `dead`、`type`、`exists`、`conflict` 和 `quota` 等原因 |
| `Entity.add(id, name, values)`、`set`、`remove`、`has`、`get` | 新增、局部更新、删除、判断、读取。`get` 返回副本。`set` 要求已存在该组件 |
| `Tags.add(id, name, source, duration)`、`Tags.remove(id, name, source)` | 来源默认 `base`。同一来源刷新期限，不重复计数。不同来源分别计数，最多 64 个。不传时长一直保留到移除 |
| `Tags.has`、`count`、`matches(id, required, blocked)` | 检查存在、来源数、全部必需标签和任一禁用标签。标签变化会发出 `OnTagChanged` |

### 将属性绑定到游戏数值

`statBindings` 仅接受单位属性。速度、护甲、射速、火力和射程倍率分别为 `SpeedMultiplier`、`ArmorMultiplier`、`ROFMultiplier`、`FirepowerMultiplier`、`WeaponRangeMultiplier`。10000 表示 1 倍，允许 1 到 100000。`WeaponRangeExtra` 使用世界距离单位，256 为一格，允许 −131072 到 131072。每种绑定在插件内只能用一次。

属性先叠加 `flat`，再按基点叠加 `percent`，最后加 `final` 并钳制在上下限内。示例中的 `drive` 初始值为 10000，叠加 `percent=5000` 后得到 15000。每个绑定拥有自己的原生修饰器，属性还原时只撤销自己创建的修饰器。引擎只读决策期间发生的属性变动，在普通模拟帧再提交绑定。

### 批量读写

```lua
local function visit(after)
    local ids, nextPage = Entity.query({"Battery", "#Charged"}, after, 64)
    if #ids > 0 then
        local values = Entity.column(ids, "Battery", "level")
        for i, n in ipairs(values) do
            if n == false then return false, "missing" end
            if n < 100 then values[i] = n + 1 end
        end
        local ok, why = Entity.setColumn(ids, "Battery", "level", values)
        if not ok then return false, why end
    end
    return true, nextPage
end
```

从游标 0 开始。单页最多检查 256 个对象，按至多 16 个自定义组件及标签取交集。空页仍可能有下一页，**只有游标回到 0 才表示结束**。长列表建议每帧处理一页。`column` 最多读 256 项，找不到该字段的对象用 `false` 占位。`setColumn` 单次 1 至 128 项，先检查重复对象、存活、范围和组件存在，再整批写入。列值为 0 时也有效。

按位置和关系筛选可用 `Entity.scan(options, fields)`，返回行数组、下一页游标、状态码。选项同 `vera.find`，每行有 `ref` 和请求的内建属性。例如 `Entity.scan({type="APOC",limit=64},{"Health","Cell"})`。若只需 ID，直接调用 `vera.find`。

## 第二阶段　技能、目标和效果

把技能与原型组合，或对存活对象调用 `Ability.grant(id, name)`。`command` 会自动注册同名玩家命令，不应再手写一次。涉及指令时仍由引擎标明发送者，核对所有权、控制对象和目标合法性。AI、脚本和玩家指令最终都进入同一套施法检查。

```json
{
  "effects": {
    "Shock": {"kind":"damage","warhead":"AP","value":42},
    "Mark": {"kind":"tag","duration":48,"tags":["Ionized"]}
  },
  "abilities": {
    "Arc": {
      "command":"arc","target":"unit","relation":"enemy",
      "shape":"chain","range":16,"radius":4,"limit":3,"falloff":7000,
      "blocked":["Jammed"],"charges":2,"recharge":60,
      "cooldown":20,"castTime":5,"effects":["Shock","Mark"]
    }
  }
}
```

### 生命周期

1. 通过 `Ability.canCast(id, name, target)` 预判。`Ability.cast` 在接受时返回 `true, castId`，拒绝时返回 `false, reason`。常见原因有 `not_granted`、`busy`、`cooldown`、`charges`、`tags`、`range`、`empty` 和 `attribute.属性名`。`Targets.select` 可单独预览目标列表与瞄准格。
2. 接受后扣除费用并开始冷却。`cost` 可组合 `money`、`ammo`、`resources` 和 `attributes`。前两项为整数，后两项为名称到数量的表。扣属性时按基础值与下限检查，临时增益不能拿来充当消耗品。余额不足或没有合法目标时不扣费。已被接受的技能随后中断，不自动退费。
3. `castTime` 是前摇帧数。`active` 在前摇后结算一次。`channel` 在前摇后立即结算第一次，然后按 `period` 继续，时间达到 `duration` 时结束，不在终点补一次。每次结算前复核施法者、所属方、标签与目标。`passive` 由 `AfterFire`、`AfterDamage` 或 `OnOrder` 触发，目标为自己，不配置 `command`，同帧同一技能最多触发一次。
4. `Ability.cancel` 结束本次施法，`revoke` 同时移除技能。`Ability.state` 提供 `charges`、`capacity`、`remaining`、`recharge` 和 `casting`。多次充能共用顺序补充队列，冷却与下一格充能独立计算。
5. 监听 `OnAbilityCast`、`OnAbilityPulse`、`OnAbilityEnd`、`OnAbilityRejected`、`OnChargeRestored`。释放和脉冲事件都带 `subject`、`name`、`id`、`frame`，脉冲事件可读取 `targets` 和 `pulse`。普通命令在进入技能检查前被拒绝时，查看 `OnCommandRejected`。

### 目标形状

`target` 可选 `self`、`unit` 或 `cell`。非自身目标的 `range` 为 1 至 128 格。`relation` 可选 `own`、`ally`、`friendly`、`enemy`、`neutral` 或 `any`。`friendly` 包含自己和盟友。`required` 与 `blocked` 检查施法者，`targetRequired` 与 `targetBlocked` 过滤受击对象。

| 形状 | 几何与顺序 |
|---|---|
| `single` | 自身或单个单位 |
| `chain` | 先命中指向的单位。再从上一目标出发，搜索 `radius` 内最近的未命中对象，最多 12 个。`falloff` 为每跳保留的伤害或治疗比例，7000 表示保留 70% |
| `circle` | 以瞄准格为圆心，`radius` 为半径，1 至 64 格 |
| `line` | 起点到瞄准格之间，`width` 是中心线两侧分别容许的距离，1 至 32 格 |
| `cone` | 以施法者为顶点，沿瞄准方向，`angle` 为整个扇形的角度。可选 30、45、60、90、120 或 180 |

几何计算使用格心和整数。相同距离按稳定对象 ID 排序。区域技能最多取 32 个目标，每次脉冲最多 64 次效果应用。技能选取和 AI 索敌均最多处理 4 页候选，每页 128 个。第 4 页填满时再探查 1 个候选。恰好 512 个且已读完仍可选取，出现第 513 个或无法确认已读完时，技能返回 `dense`，AI 清空本次目标，避免只看前面几页就选错最近目标。

索敌、单体施法、范围技能和连锁跳转都以施法单位为视点。玩家单位沿用所属玩家的可见区域。电脑单位按自身有效视野检查目标，视野之外的敌人即便在施法距离内也不会入选。

### 效果、叠加与表现

每个插件允许各 128 个技能和效果定义。`effects` 数组按顺序处理。`Effect.apply(name, source, target)` 对瞬时效果返回 0，对持续效果返回正数句柄，失败返回 `nil, reason`。使用 `Effect.inspect(handle)`、`remove(handle)`、`count(target,name)` 和 `dispel(target,name)` 管理。监听 `OnEffectApplied` 与 `OnEffectRemoved`。

| 类型 | 关键字段 |
|---|---|
| `damage`、`heal` | `value`，伤害还需 `warhead`。可用 `scale.attribute` 与 `scale.factor` 按施法者属性计算额外数值，系数按万分比。实际伤害还受弹头和护甲影响 |
| `attribute` | `attribute` 和带正负号的 `value`，立即改变基础值 |
| `modifier` | `attribute`、`operation`、`value`、`duration`，可附带 `tags` |
| `tag` | `tags`、`duration`，仅移除本次授予的来源 |
| `periodic` | `duration`、`period`、`effects`。一个周期后第一次执行。到期帧恰好是周期边界时仍执行最后一次。子效果限伤害、治疗和属性变化 |
| `dispel` | `effect` 指向要清除的持续效果 |
| `cue` | `cue` 指向时间轴，仅触发表现 |

持续效果的 `policy` 可选 `refresh`、`ignore`、`stack`。默认刷新，叠加时用 `maxStacks` 限制至多 16 层，到上限替换最早一层。每层有独立来源和定时器。

技能的 `cue` 在施放时执行，`linkCue` 在每次命中前执行，`endCue` 在结束时执行。链式技能逐段传递 `actor` 和 `target`，在扣血前发出连接请求。`bolt` 使用引擎的三维端点绘制电流，`light` 请求局部闪光。两种表现都不会附带额外伤害。资源错误可从 `OnTimelineKey` 的 `status` 和调试事件页定位。单个插件的 128 条时间轴已满或本插件的内部计时器名额用完时，技能自动触发的附加表现会跳过，`skippedCues` 记录次数。直接调用 `Timeline.play` 仍须遵守实例上限。

## 第三阶段　AI、负载与故障处理

```json
{
  "aiScheduler": {"maxAgents": 512, "steps": 32, "operations": 125000}
}
```

行为树与黑板留在插件，按到期帧排序的调度队列在 Rust 中。首次运行按单位 ID 错开，同一到期帧按 ID 排序。达到单帧限额后，未轮到的单位留在队列里，下一帧优先处理。使用 `AI.start(id, tree, seed)`、`stop(id)` 控制单个单位。`startMany(ids, tree, seed)` 和 `stopMany(ids)` 一次最多处理 256 个引用，返回成功数量。死亡和换阵营会终止该单位原有调度。

| 参数 | 范围 | 默认值 | 用途 |
|---|---|---|---|
| `maxAgents` | 1 至 4096 | 4096 | 插件内活跃执行者上限 |
| `steps` | 1 至 256 | 32 | 每帧最多求值的单位数 |
| `operations` | 1000 至 250000 | 125000 | 调度器在两个单位之间判断是否应让出剩余预算。一次求值可能越过此线，插件本身还受总限额约束 |

`AI.stats()` 的 `active`、`steps`、`total` 分别表示活跃数、本帧步数、累计步数。`lag` 是当前最旧待处理任务的迟到帧数。`late` 是迟到后才执行的累计次数，`peakLag` 是已执行任务中的最大迟到帧数。用 [ScaleTest](../../examples/gameplay/ScaleTest) 检查逐车覆盖率，再在目标玩法中测实际寻路、战斗和渲染。

- `findEnemy` 可附加 `tag`，仅在可见敌人中寻找。`hasTag` 检查自己。`canCast` 和 `cast` 的 `name` 引用主动或持续技能。单位目标取黑板 `target`，格子目标优先取目标单位所在格，再取 `goal`。示例树 `AutoArc` 可以直接在工坊行为树页检查。
- 同一模拟调用内的局部查询可复用 8 × 8 格的空间网格。小规模对象、全地图、已有所属方索引的查询走原有查询路径。会改变成员或坐标的操作清除网格，仍由模拟层检查实际坐标、可见性和关系。行为树选择最近目标不依赖本地镜头。
- `Timer` 的脚本任务和 SDK 规则任务独立计数。每类最多 4096 个，按加载的插件数等分并向下取整，每个插件每类最多 2048 个。特效时间轴另有每个插件 128 条的上限，一条时间轴只挂一个待处理关键帧。行为树也使用单独队列。
- `Timer.after` 和 `Timer.every` 名额不足时返回 `nil,"quota"`。单次回调开始前释放名额，周期回调保留名额，直至取消或返回 `false`。`Timer.cancel` 与 `Timer.remaining` 只能访问本插件的脚本计时器。待处理的过期任务剩余时间为 0。规则任务用尽会触发插件错误，应按需降低负载。
- 正常负载时先按到期帧，再按创建顺序执行。若定时任务已经消耗了本轮剩余操作预算的约三分之一，调度器会优先处理规则任务，并给本帧还没执行过脚本计时器的插件各留一次机会。大约用到一半时停止派发，余下的任务保留到下一帧。检查发生在回调之间，单个回调仍受插件和模拟总预算约束。周期任务按实际执行帧安排下一次。调度只使用同步操作计数。
- `Timer.stats()` 的 `user`、`internal`、`timelines` 分别表示脚本、规则、待触发时间轴任务数。`limit` 为脚本和规则各自的上限，`available` 为脚本剩余名额，`peak` 是三类同时在用的峰值，`rejected` 是脚本满额拒绝数。`lag` 表示当前最旧任务迟到的帧数，`late` 和 `peakLag` 分别表示已迟到执行的累计任务数和最大迟到帧数。场景可用 `{"frame":20,"metric":"timers","name":"peakLag","value":0}` 检查任务是否按时执行。

### 出错时会发生什么

```toml
[plugin]
id = "my.rules"
version = "1.0.0"
api = "1.0"
budget = 180000
critical = false
```

`budget` 是模拟阶段同一插件每帧累计的操作限额，默认 250000，允许 1000 到 500000。启动回调有更大的额度，最高按配置的八倍计算。还受整个虚拟机、父回调剩余额度和其他插件预留量的约束。`ops` 是近期平均每帧开销，`maxFrame` 是已记录的最高帧开销，`peak` 是单次调用峰值。操作数和机器毫秒数不能互换。

跨插件调用按实际执行的插件分别计费。低预算调用方等待依赖返回期间不消耗自己的操作额度，同一插件嵌套进入时仍共享本帧剩余额度。

普通插件运行时回调报错或超出预算，会停用该插件及声明依赖它的消费者，撤下命令、显示字段、计时器和相关修饰器，未受影响的插件可以继续执行。通过 `vera.modify`、`vera.action("Modify", ...)` 或 `vera.apply_many(..., "Modify", ...)` 创建的修饰器都归创建它们的插件管理，可以使用 `vera.unmodify` 主动撤销。只读决策期间的引擎句柄清理延后到正常帧。`disabled` 的 1、2、3 分别表示运行错误、超出预算、依赖停止。`failedAt` 标出帧号。工坊会把含停用插件的测试判为失败。

定义玩法模式的插件和 `critical=true` 的插件出错会停止整个玩法模拟模块。加载失败、虚拟机内存耗尽、宿主错误和总预算耗尽也可能影响整个模块。所有插件共享一个模拟虚拟机。停用后不会回滚此前已结算的伤害、扣费或生成的单位。影响胜负或经济的必需插件应标为关键插件。

## 第四阶段　按实际对局做回归

在工坊目录执行下列命令。`--describe` 的 `scenario` 提供动作、指标、参数上限、拒绝原因和可运行示例。`--scenario -` 可以从标准输入接收完整 JSON。

```powershell
.\OreoStudio.exe --describe --json
.\OreoStudio.exe --mod Mods/EngineLab --scenario Mods/EngineLab/Scenarios/arc.json --json
.\OreoStudio.exe --mod Mods/EngineLab --suite --json
.\OreoStudio.exe --mod Mods/ScaleTest --suite --json
```

```json
{
  "version": 1,
  "title": "检查电弧命中与重复点击",
  "plugin": "lab.arc",
  "map": "sample/breakwater.map",
  "seed": 20261226,
  "frames": 36,
  "captures": [25],
  "actors": {
    "pilot": {"owner": "human", "type": "APOC"},
    "lead": {"owner": "enemy", "type": "TRUCKA"}
  },
  "actions": [
    {"frame": 20, "op": "cast", "actor": "pilot", "name": "Arc", "target": "lead"},
    {"frame": 21, "op": "cast", "actor": "pilot", "name": "Arc", "target": "lead", "expect": false, "reason": "busy"}
  ],
  "assertions": [
    {"frame": 20, "actor": "pilot", "metric": "attribute", "name": "charge", "value": 70},
    {"frame": 26, "actor": "lead", "metric": "lostHealth", "op": "gt", "value": 0}
  ]
}
```

- `title` 是可选的工坊显示标题，最多 64 个可显示字符。地图 ID 从 `--maps` 读取。每个文件不超过 128 KiB。每组最多 64 个文件。
- 绑定现有单位时用 `owner`、`type` 和从 1 开始的 `index`。`enemy` 选择找到的第一个存活敌方所属阵营。提供 `at:[x,y]` 时会在指定格创建对象，必须在 `type` 和 `archetype` 中指定一项。一个场景最多绑定 32 个名字。
- 试验帧从第一次 `on_frame` 回调记作 1，最多 3598 帧。在示例的新对局中，`on_frame(0)` 对应场景第 1 帧，脚本帧 10 对应场景第 11 帧。排查计时差一帧时，请先确认计数的起点。
- 同帧先调用项目自身的 `on_frame`，再按顺序执行场景动作，最后取样。最多 256 个动作，1 到 256 项断言，每帧合计不超过 32 项。可指定至多 12 个不重复截图帧。场景动作直接经过模拟接口，验证鼠标点选和网络传输要另做输入测试。
- `expect:false` 检查动作确实被拒绝。`cast` 可再指定 `reason`，避免因错误原因被拒绝也算通过。比较符支持 `eq`、`ne`、`lt`、`le`、`gt`、`ge`。布尔量用 0 和 1。缺失观测不能通过任何比较，包括 `ne`。
- `--scenario` 和 `--suite` 可同时传入 `--draft 文件`。工坊先核对 `revision`，在单机副本加载固定测试脚本。测试场景、临时脚本和报告均不进入导出包。报告写在 `StudioOutput/Trial-*/report.json`，同目录保存测试定义及 PNG。整组另有 `StudioOutput/Suite-*/suite.json`。
- 进程退出码为 0 且 `ok=true` 才算通过。失败先核对 `preview.script_errors`、`preview.probe.faults`、`actions`、`assertions`、`captures`。对局正常退出不代表每项断言都通过。`--run` 是会保存和导出的另一条操作，只有确认草稿通过后再用。

### 截图复查

有截图的离线场景使用已提交帧的单位位置，按固定模拟间隔推进雷达和表现时钟，战术线条有独立的场景随机序列。这样可以重复检查电弧、前摇和移速变化。仅在工坊后台场景启用，普通试玩与联机沿用正常的显示节奏。场景判定依据是观测值和截图是否按时生成。不同硬件、驱动、分辨率、滤镜和资源版本之间不保证像素完全一致。

### 联机检查

同一套规则使用两份独立客户端验证，命令和参数见[本机双端测试说明](../../tools/lua_sync/README.md)。测试会逐帧比对模拟记录、随机数调用、事件、实际命令及费用。界面布局可以不同，修改模拟数据后应在开局前被拒绝。工坊的场景脚本和截图探针只在隔离的后台单机试玩启用，不能用于联机注入。局域回环结果不能证明公网隧道质量。

开发测试包提供 `Run-Network-Tests.cmd`，需要 Windows 和 Python 3.10 或更新版。第一轮在两套布局上各点击三次按钮，之后两轮让客机、房主分别晚启动，故意把一个技能的费用改为不同值。两端都必须在模拟开始前明确拒绝。各轮详情可从 `StudioOutput/Network-*/report.json` 找到。日常使用 F5 试玩、F7 测试无需 Python。
