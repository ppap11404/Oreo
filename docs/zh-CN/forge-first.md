# 用工坊开发 Oreo 玩法

接到一个玩法需求时，先找**玩家实际加载的项目**。确认目标是单张地图、一个 Mod、整套战役，还是所有项目共用的引擎能力。优先交付可以独立启用、调整、验证和移除的项目内容。已有的原生特效只能说明之前的实现方式。

## 查当前版本

在仓库根目录用 Python 运行。第一条无需编译、游戏数据或网络。第二条用明确指定的可信程序查询项目，第三条适用于只有安装包清单的环境。

```powershell
python -m tools.forge_first "超级武器 延迟落雷 特效"
python -m tools.forge_first "OnSuperWeapon" --studio "$Game/OreoStudio.exe" --project "$Game/Mods/EngineLab" --json
python -m tools.forge_first "map.decorate" --sdk-dir "$Game/Forge/docs"
```

`$Game` 指向本机游戏目录。替换示例项目名后再验证自己的功能。若安装目录 `Forge/tools` 已带此工具，也可在 `Forge` 下运行第一条命令，工具会自动读取旁边的 `docs` 清单。命令仅查询，不执行项目玩法、不写工程、不启动对局。

输出的 `source` 可取 `source`（仓库静态表）、`snapshot`（安装时导出）或 `studio`（实际工坊）。静态表没有运行时按支持条件筛选的动作。候选项只是线索，`unverified` 表示需要继续核实。用带分类的名字查询特定接口，例如 `events.OnSuperWeapon`。查询失败不能证明缺少能力。

- **只有 INI 的 Mod**。若没有 `Plugins/<name>/plugin.toml`，工具标记 `needs-plugin`，优先读指定安装旁的接口清单，否则查源码。此时没有项目版本号。先看 `mod.ini` 的文件映射和被引用的 INI。规则就能完成时无需创建插件。需要脚本时只在隔离副本加入启用的插件，再查实际工坊。空目录和全部停用的插件都不足以让工坊打开项目。
- **已有工坊项目**。在 JSON 中检查 `project.status` 是否为 `inspected`。用 `project.roles` 定位每个插件的实际文件，再与 `project.files` 核对。预留的 `editor` 路径可能还不存在。工坊只索引它管理的文件，例如 `mod.ini` 引用的自定义规则文件可能还在索引之外。不要假设工坊校验或回滚会覆盖这些文件。

没有 Python 时按[进程接口](forge.md#进程接口)直接调用。先查 `system.describe` 的方法和参数，再用 `engine.describe` 按节和键定位签名、阶段、事件选择器与约束。查 `project.index` 拿项目文件、引用和强版本号，再查 `edit.describe` 确定能怎样修改。不要把某个示例的 revision、内置编号或路径写进通用逻辑。

```json
{"jsonrpc":"2.0","id":1,"method":"engine.describe","params":{"section":"events","key":"OnSuperWeapon"}}
```

## 查对局定义和覆盖顺序

先用 `engine.describe` 的 `capabilities` 区段查稳定 ID。`owner` 是负责实现的模块，`authoritative` 表示该策略可能影响对局。`access=definition` 的布尔开关可在项目规则或指定地图的 `[Capabilities]` 中设置。`access=read-only` 表示不能直接写开关，查看 `fields` 了解相应的输入。不要将编译选项或查询结果中的枚举序号写入项目。

```powershell
python -m tools.forge_first "护盾 Shield.Capacity" --studio "$Game/OreoStudio.exe" --project "$Game/Mods/AegisLab" --map "project/range.map" --json
```

需要原始定义和诊断时，用同一工坊进程查询。用 `project.index` 取得当前项目支持的地图 ID。`mode` 可指定项目内的模式 INI，未选的模式和地图不参与预检。

```jsonl
{"jsonrpc":"2.0","id":1,"method":"engine.describe","params":{"section":"capabilities","key":"combat.shield"}}
{"jsonrpc":"2.0","id":2,"method":"project.index","params":{"map":"project/range.map","capability":"combat.shield"}}
```

如果用 `mod.ini` 指定了自定义规则名，还要把该文件、包含文件和模式文件列入插件数据的 `files` 数组。这样工坊才能把它们纳入项目版本、预检和导出。未声明的文件会在覆盖报告中标为 `outside-managed-image`。只声明交付所需的项目文件。

例如在项目根规则中写入以下片段。`Barrier` 是项目自定的护盾名，在单位定义里用 `ShieldType=Barrier` 绑定。`Strength` 只有在已注册的护盾类型节中才是容量别名，普通单位的生命值不变。

```ini
[ShieldTypes]
0=Barrier
[Barrier]
Shield.Capacity=100

[Capabilities]
combat.shield=yes
combat.burst.retain_on_clear=no
```

在选中的地图里写 `[Barrier]` 和 `Shield.Capacity=125` 后，检查 `capabilityReport.definitions` 的最终值和 `sources`。同一层重复写入等价值只结算一次，冲突会拒绝该层并在 `diagnostics` 中返回字段、来源和值。文件行号从 1 开始，合成脚本写入的行号为 0。未设置的开关沿用规则读入得到的默认值。

### 监听破盾

在逻辑插件中用 `Events.on("OnShieldBroken", callback, {target=unit})`。底层 Lua 对应 `vera.ShieldBroken`，同一段逻辑选一个入口即可。事件编号为 1067，`engine.describe` 的 `events` 节列出完整字段。通知在盾量写回后入队，每次盾量从正值降至零，每个匹配的订阅收到一次。回调返回值不会改变结算。恢复正盾量后可以再次破盾。

地图 WASM 订阅只允许使用排队的 `Module` 动作。即使与其他事件组合，携带同步删除、伤害等动作的整条触发器也会在注册时返回 `Unsupported`。这样护盾耗尽后的剩余伤害能先交给单位结算。

| 字段 | 含义 |
| --- | --- |
| `subject`、`other` | 受盾保护的对象、来源对象。没有来源时后者为 0 |
| `hpBefore` | 破盾前一刻的盾量 |
| `raisedBinaryFrame` | 工坊试运行、事件日志和溯源记录中的发生帧，对应 Lua 的 `e.frame`。工坊的 `frame` 仍是已完成步数，回调可在后续步骤投递 |
| `absorbed` | 本次命中耗尽的盾量。强制破盾和自耗为 0 |
| `overflow` | 交给机体的非负伤害，包含直通部分，后续仍受护甲等影响 |
| `reason` | 0 为受击耗尽，1 为强制破盾，2 为持续自耗 |

例如盾量 100、生命 500、无其他减免的单位先后受到 60 和 70 点伤害。第一次命中后余盾 40，第二次命中后余盾 0、生命 470。唯一的通知中 `hpBefore=40`、`absorbed=40`、`overflow=30`。项目可以用它更新表现，无需再对该单位扣血。监听期间若还有其他动作，回调里的实时查询可能看到更晚的状态，判定当次受击请用事件字段。

`combat.shield` 控制护盾是否生效。`combat.shield.warheads` 控制弹头附盾和强制破盾。弹头穿透及吸收比例各自按命中规则计算。

先检查 `valid`，再检查 `coverage.complete` 和 `coverage.gaps`。限定查询 ID 只筛选返回项，其他 ID 的错误也会令该次预检失败。预检只读取工坊管理的静态规则和所选地图，不会运行项目脚本，也不会查找安装目录里的额外文件。要验证实际对局还应使用同一项目和地图运行模拟，核对脚本和对局资源生效后的结果。

## 选实现层

| 需求 | 优先落点 | 验证 |
| --- | --- | --- |
| 修改数值、配置、已有规则 | 项目 INI、地图、资源和数据定义 | 查实际读取值，覆盖默认与修改两组 |
| 单位、技能、经济与胜负 | 插件的组件、技能、效果和行为树，必要时用模拟 Lua | [棱镜重坦](../../examples/gameplay/AegisLab) 的拒绝、消耗和冷却场景 |
| 特效、动画、受光、变换 | 时间轴、素材和已暴露的模型接口 | [EngineLab](../../examples/gameplay/EngineLab) 和[同帧对照](forge-visual.md) |
| 技能面板、提示与快捷键 | 插件布局和表现 Lua，通过命令交给模拟验证 | [实际点击和快捷键](forge-acceptance.md) |
| 地图、树木、任务和战役 | 工坊地图配方、剧情、流程和关卡数据 | [试走](forge-cartography.md)、[试玩和回放](forge-flow.md) |
| 引擎崩溃、错误的遮挡或性能退化 | 在负责该行为的子系统复现和修正 | 原始复现、对照场景、相关回归 |

按 `plugin.toml` 的角色映射找实际文件。玩法名称、素材路径、时序、配色、数值和单图条件由项目持有。模拟拥有玩法状态，表现层只读取允许的信息并发送请求。不要用本地时间、相机、帧率或界面随机值决定伤害、目标和胜负。

## 给已有超武添加分段闪光

可复制的 [LaunchCue 插件和未施放测试](../../examples/forge/LaunchCue) 演示了这条路径。只改 `game.json` 就能更换目标超武和三个闪光的延迟。这个示例使用全局事件，适合全视野测试，正式对局还需验证阵营和迷雾。

1. 区分“原有超武附加表现”和“新建一个可释放技能”。第一种从 `Events.on("OnSuperWeapon", ...)` 开始。事件在发射后到达，提供类型、所属方和目标格，按项目配置筛选。第二种先看 `Ability.cast`、命令校验、消耗和冷却。
2. 用 `Plugin.data` 读配置，在 `on_start` 用 `vera.try_lookup` 解析超武名。按 `e.id` 过滤，用 `e.cell` 和 `e.house` 调用 `Timeline.play`。示例里的 `light` 接受格子。`bolt` 需要施法者，不能假定全局发射事件自带施法单位。核实每个键的锚点和可见性。仅加表现时保持原伤害与随机序列，不在回调里调用 `LaunchSuperWeapon` 或额外落雷动作。
3. 对比未施放、取消、实际施放和修改时序四种情况。核实触发次数、目标、受击记录和画面。若特效使用了有模拟副作用的动作，不能直接称为纯视觉实现。
4. “每一道原生闪电准确击中高桥”还需要逐次接触位置、实际高度和可见性，发射通知本身不提供这些。源点选择、取消、离场和到达也不能由一次发射倒推。先检查当前版本的其他事件与呈现接口。确有缺口时，考虑暴露现有事实或通用绘制能力，不要在脚本内重算随机落点，也不要用新的专属武器名驱动一套固定渲染流程。

## 缺口说明与验收

可以用一段话记在工作记录或 PR 里。写清**玩家需要的行为、查过的接口和证据、已能在工坊完成的部分、确切缺口、拟增加的最小通用能力、采用它的项目及验证结果**。举例，若实际接触高度仅在渲染内部可见，优先考虑供多个效果消费的可见接触点信息。引擎负责深度采样和可见性，项目定义闪光时序与素材。场景切换后没有订阅时不应残留项目效果。

对工坊管理的编辑，用相同的 `base` 和 `edits` 运行 `project.plan` 与 `project.verify`。检查影响范围、结果和候选摘要。没有验收场景时，先在候选中加入 `scenario` 或 `acceptance` 操作。获准写入时再将对应的 `candidate` 传给 `project.apply`，启用 `verify` 并保存撤销信息。按需求追加图形实测、玩家输入、包验证或同步检查。仅验证示例、界面或静态签名时，说明还没有覆盖的实际玩法。

需要扩展 SDK 时，同步修改适用的绑定、描述、文档、项目样例和测试。涉及 Lua 清单的变更运行 `python -m tools.forge_schema --check`。用两组项目参数或第二个使用方证明通用性，同时验证关闭或未安装项目时的默认行为。用户要求底层改动或已定位的引擎缺陷可直接处理，保留对应证据即可。

## 提交前再看一次

在目标仓库根运行 `python -m tools.forge_review`，检查相对 HEAD 的暂存、未暂存和未跟踪新文件。已提交的分支可以指定 `--base <分支起点> --head HEAD`。该命令只对路径组合给本地提示，例如新增超武模块、超武同时改动规则或画面、战斗逻辑新文件、表现层和渲染层同名新模块。不会拦截提交。改在单个既有文件里的数值和字符串可能漏报，同名文件也可能实现通用功能。最终要看实际代码与证据。
