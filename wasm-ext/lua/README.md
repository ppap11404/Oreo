# VERA20K Lua 对局脚本

[查询、订阅、批处理和地图](simulation.md)

从旧版模组 WASM 或 WASM 封装的 Lua 迁移时，请重新开局。含这类模组运行状态的存档不能由桌面原生加载器恢复。

桌面版 Oreo 静态链接 Lua 5.4.9。把 UTF-8 编码的 `rules.lua` 放在 `Mods/<模组名>/`，和 `mod.ini` 放在一起。上限 1 MiB，不用安装 Lua、DLL 或额外的解释器。[目标当前帧缩放和扭曲](model-frame.md) 所需的显示模块由引擎自动提供。

外部 `rules.wasm` 和 `ui.wasm` 只能随地图挂载。引擎忽略模组目录里的同名文件。原先的第三方模组 WASM 功能需要迁移到地图或改写为 Lua。模组 Lua 和地图 WASM 可在同一局运行，地图模块仍受 `[VeraWasm]` 策略约束。

地图作者仍可运行 `asset wasm-embed Map.map rules.lua MapWithLua.map`，将脚本打包为地图 WASM。地图打包模板和浏览器版沿用 64 KiB 限制。

```lua
local elapsed = 0

function on_start(frame)
    vera.log('Lua match started at frame ' .. frame)
end

function on_frame(frame)
    elapsed = elapsed + 1
    if elapsed == 150 then
        vera.log('Lua has run 150 logic frames')
    end
end
```

`on_start(frame)` 在开局运行一次，`on_frame(frame)` 在模拟帧的扩展阶段运行。可调用 `vera.frame()`、`vera.log(text)`、`vera.random(min, max)`、`vera.lookup(kind, name)`、`vera.get(ref, property)`、`vera.set(ref, property, value)`、`vera.var_get(scope, id)`、`vera.var_set(scope, id, value)` 和 `vera.action(kind, target, params)`。`lookup` 支持 `TechnoType`、`Weapon`、`Warhead`、`Projectile`、`Anim`、`VoxelAnim`、`ParticleSystem`、`SuperWeapon`、`Notify`、`String`、`ModuleEvent`、`Country`、`TeamType`、`Variable`、`Property`、`ActionKind`。`action` 的字段为 `id`、`arg`、`arg2`、`value`、`value2`、`cell`、`house`、`other`、`text`。参数含义见[模拟扩展 API](../../docs/zh-CN/rfcs/0001-wasm-extension-modules-api.md)。返回状态的函数以 `0` 表示成功。

Lua 5.4 解释器在模拟沙箱中使用基础库、`table`、`string` 和 `utf8`。可用的随机数来自 `vera.random`。脚本超出运算预算或发生 Lua 错误时，该模块会按现有对局扩展错误处理退出。存档会携带脚本、Lua 状态和随机数状态。联机玩家需要安装同一游戏构建和同一份 MOD、地图，游戏在开始对局时校验加载的规则模块。

## 桌面版构建与存档

`wasm-ext/build.rs` 用目标平台的 C 编译器构建静态库 `oreo_lua54`。`vendor/` 取自 Lua 5.4.9 的 src 目录，仅保留运行所需的核心、头文件和库，见 [Lua 许可](LICENSE-Lua.txt)。为适应同步模拟，固定散列种子，避免按地址散列对象或向脚本输出地址，禁用文件加载、字节码导出、终结器、手动 GC 和可捕获预算错误的保护调用。string.pack、string.unpack 和 string.packsize 沿用 wasm32 默认格式（小端，l、L、T 和默认字符串长度均为 4 字节，! 无参数时最大对齐为 8），可显式指定字节序和长度。迭代表时仍应显式排序，尤其在进行随机抽取或写入游戏状态之前。

每个模组 Lua 堆上限 16 MiB。新存档记录脚本、事件和宿主返回值。读档只在新 Lua 状态中重放，避免重复执行游戏指令、通知或随机抽取。记录按约 128 KiB 分块压缩，单次记录限制约 16 MiB。累计压缩块达到 64 MiB 或原始记录达到 1 GiB 后，后续调用将按脚本超限处理。耗时随历史调用量增长。高频查询应按需执行并缩小结果集。

## 重建地图打包模板

`rules.wasm` 供地图打包工具和浏览器版使用。使用 [Lua 5.4.9 源码](https://www.lua.org/ftp/) 和支持 WASI 的 Clang 或 Zig 0.13.0，在项目根目录运行 `python wasm-ext/lua/build.py <lua-5.4.9目录> <编译器路径>`。编译器仅供重建模板使用。

[Lua 联机同步诊断、首帧差异定位和双客户端压力测试](../../tools/lua_sync/README.md)
