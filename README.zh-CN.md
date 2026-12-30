**简体中文** · [English](README.md)

# Oreo

Oreo 是基于 vera2mod20k 的 Mod 开发分支，用于开发和测试《红色警戒 2：尤里的复仇》的模组。它沿用 VERA20K 以 Rust 重写的游戏引擎。[vera2mod20k](https://github.com/ppap11404/vera2mod20k) · [VERA20K 原项目](https://github.com/YuriPlanet/vera20k)

运行 Oreo 需要自行准备正版《尤里的复仇》游戏文件。

## 基于 Oreo 开发游戏

新玩法、超武、战役和特效先从[工坊开发流程](docs/zh-CN/forge-first.md)开始。在仓库根目录运行 `python -m tools.forge_first "超级武器"` 查找接口。具体内容留在项目中，只有确认缺少能力后才扩展引擎的通用接口。

## 玩法 SDK 1.0

此开发分支附带 [防波堤示例](examples/gameplay/Breakwater) 和独立玩法工坊。构建 `vera20k` 与 `oreo-studio` 后，将示例复制到 `Mods/Breakwater`。按 [中文手册](docs/zh-CN/gameplay-sdk.md) 试玩、调整行为树与时间轴、编写 Lua 玩法、单步调试和导出模组。

要制作新玩法，可以先看[引擎开发手册](docs/zh-CN/engine-kit.md)。把 [EngineLab](examples/gameplay/EngineLab) 和 [ScaleTest](examples/gameplay/ScaleTest) 放到游戏目录的 `Mods` 下，在工坊里按 F5 选图试玩，按 F7 验证当前草稿。两个示例分别演示连锁技能和大批量单位调度。自动化工具可以通过[命令行和 JSON](docs/zh-CN/gameplay-studio-ai.md)提交场景、检查真实模拟结果和读取截图。

[Oreo Forge 本地开发服务](docs/zh-CN/forge.md) 支持 AI 查询接口、预演整批修改、运行和重放模拟、缩减失败用例、编译玩法包、生成地图及检查渲染图层。[棱镜重坦试验场](examples/gameplay/AegisLab) 提供弹道反射、护盾、过载、AI 对抗和技能面板的完整示例。

## 可选开发素材

[开发资源下载](https://github.com/ppap11404/Oreo/releases/tag/oreo-dev-assets-617ea0e8)提供以下两个包，日常编译和客户端打包都不需要它们。

- 重新烘焙建筑受光纹理时，运行 python -m tools.dev_extras depth 获取旧版源包。P5 数据和导出方法见 [建筑数据纹理说明](tools/shp_depth/README.md)。普通编译和运行无需源包。
- 使用历史存档样例、专用测试地图、观察工具或 3D 遥测面板时，运行 python -m tools.dev_extras extras。已下载的两个压缩包可用 python -m tools.dev_extras all --from-dir 下载目录 离线恢复。

联机版本校验跳过独立测试模块和更新器测试样例。混合文件中的游戏代码和测试代码仍按整个文件参与校验。

## Oreo 渲染资源和开发快捷键

建筑光照和遮挡数据全部外置。随程序分发 RenderAssets/BuildingDepth/ 下的 361 张 PNG，替换单栋文件后重启即可。没有对应数据的建筑沿用原投影。

[渲染清单](RenderAssets.json) 列出相对路径及 SHA-256。打包时将 runtime 组按原路径放在 Oreo.exe 旁，保留 RenderAssets 与 RenderFilters 两个目录。桌面版从 RenderFilters 加载可选滤镜，从 Core 子目录加载水面、云、雪、激光滤镜、抗锯齿与色觉校正。动画泛光、模型法线及受光计算保留在引擎中。examples 组的月光示例可复制为设置目录下的 oreo-render-preset.json，已有预设请先备份。更新贴图或 WGSL 后同步更新清单，文本哈希使用 LF 换行。

默认开发构建中，战局内按 Ctrl+Shift+F7 打开渲染窗口。按 Ctrl+Shift+F6 编辑布局，点击保存写入当前阵营的布局，再按一次快捷键或按 Esc 取消未保存的修改。布局快捷键需要 dev-overlays。

[客户端配置和打包脚本](https://github.com/ppap11404/blazor-cncnet-client/tree/main/samples/Oreo) 在客户端仓库维护。

## 运行 Oreo

通过 Steam 或 EA app 安装《尤里的复仇》，然后按说明[从源码构建并运行 Oreo](#从源码构建)。在 `config.toml` 的 `[paths]` 下，将 `ra2_dir` 指向游戏安装目录。

```toml
[paths]
ra2_dir = "D:/Games/Red Alert 2"
```

下文所述功能以 Oreo 的 `main` 分支为准。基础项目和上游引擎的发布包及帮助可在相应页面查看。[vera2mod20k 发布包](https://github.com/ppap11404/vera2mod20k/releases) · [VERA20K 发布包](https://github.com/YuriPlanet/vera20k/releases) · [VERA20K 帮助](https://vera20k.org/zh/help)

## 当前功能

[Oreo 功能指南与 vera2mod20k 对比](docs/zh-CN/oreo-features.md) · 默认设置、操作步骤和模组配置示例

Oreo 继承了上游的遭遇战、局域网及在线对战功能。战役和扩展兼容仍在完善。联机测试时，各方应使用同一版本的引擎与模组数据。

- **地形和美术。** 地表图像可用 DDS 替换。动态地形支持精灵图和逐帧序列，图片精灵支持半透明。Oreo 的 Windows 独立 VXL 查看器支持在同一朝向和动画帧下并排比较原版与精细 2x。[素材与本地开发说明](docs/zh-CN/local-dev.md)
- **战场渲染。** 水面、激光折射、云影和索引泛光使用 WGSL，也可加载自定义 WGSL 着色器。Windows 默认优先尝试 Vulkan，再回退到 DirectX 12 和 OpenGL。[战场特效配置](docs/zh-CN/reshade-wgsl.md)
- **模组兼容。** 引擎默认开启已实现的 Ares、Phobos、Kratos 和 NPatch 兼容逻辑。各扩展的功能支持程度以文档和实际测试为准。[Ares 兼容说明](docs/zh-CN/ares.md) · [Phobos 兼容说明](docs/zh-CN/phobos.md)
- **游戏体验。** 支持离线单人遭遇战与观察者。观察者默认可用滚轮缩放，局内可在 ESC 的游戏控制页切换性能统计。桌面分辨率选择自动时，启动默认采用 2560×1440，显示器不足时采用 1920×1080。

## 从源码构建

Windows 需要 Git、通过 rustup 安装的稳定版 Rust、Python 3.12 或更新版本，以及 Visual Studio 的 C++ 构建工具和 Windows SDK。在 PowerShell 中执行：

```powershell
git clone https://github.com/ppap11404/Oreo.git
cd Oreo
Copy-Item config.toml.example config.toml
# 先编辑 config.toml，将 ra2_dir 改成你的《尤里的复仇》安装目录。
python -m tools.cargo_run -- build --locked --profile fast -p vera20k --bin vera20k
$game = python -m tools.cargo_run --resolve vera20k --profile fast
& $game
```

构建目录、增量缓存与测试命令见 [工具文档](tools/README.md)。

## 模组、地图与客户端

- 原版游戏文件放在 `ra2_dir`。VERA20K 的用户目录存放 `VERA.INI`、`Mods` 和 `Maps`。需要将用户文件放在配置所在目录时，可在 `[paths]` 下设置 `settings_dir = "."`。
- 将 `.map`、`.mpr` 或 `.yrm` 地图放入用户目录的 `Maps`。模组放在 `Mods` 的独立子目录。引擎可直接读取原版 MIX 资源，并叠加选中的模组文件。[模组制作指南](docs/zh-CN/modding.md) · [Lua 脚本](wasm-ext/lua/README.md) · [地图 Wasm 模块指南](docs/zh-CN/wasm-modules/guide.md)
- 外部客户端可通过 `-SPAWN` 传入对局配置。[启动接口](docs/zh-CN/spawn.md) · [仓库附带的 CnCNet 单人适配](integrations/cncnet/README.md)
- 游戏内文字由语言文件管理。想补充或修改译文，可参照 [游戏文字翻译指南](src/i18n/README.md)。

## 项目结构与反馈

模拟负责游戏规则与状态，渲染负责把地形和单位画到屏幕上，应用层负责输入、界面、音频和平台接入。修改规则或渲染时，分别验证模拟结果和画面表现。[引擎架构图](docs/images/architecture.png)

反馈 Oreo 的问题时，请附上引擎版本或提交号、地图或模组、复现步骤和相关日志。[Oreo Issues](https://github.com/ppap11404/Oreo/issues)

## 作者署名与许可证

引擎代码及社区贡献保留原作者署名。项目说明参考了原项目文档。[上游 README](https://github.com/YuriPlanet/vera20k/blob/main/README.md)

Oreo 沿用原项目许可证，并保留第三方许可声明。[GPLv3](LICENSE-GPL) · [项目授权说明](LEGAL.md) · [第三方许可证](LICENSES)

Copyright © 2026 Halvor Nikolai Rusten and VERA20K contributors.

本项目包含由 Ares Contributors、Phobos Developers 和 Kratos Authors 开发的软件。
