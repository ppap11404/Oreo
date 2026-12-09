<img src="docs/images/new-conscirpt-hero-image.png" alt="VERA20K 项目横幅" width="100%">

**简体中文** · [English](README.md)

# vera2mod20k

这是 [YuriPlanet/vera20k](https://github.com/YuriPlanet/vera20k) 的个人 Fork。上游以 Rust 重写《红色警戒 2：尤里的复仇》的游戏引擎。本仓库在该引擎基础上维护适合模组开发和测试的改动。运行需要自行准备正版游戏文件，仓库和引擎发布包都不包含原版素材。

## 下载与运行

1. 通过 Steam 或 EA app 安装《尤里的复仇》。
2. 从本仓库的 [Releases](https://github.com/ppap11404/vera2mod20k/releases) 下载并解压 Windows x64 预发布包。
3. 把 `config.toml.example` 复制为 `config.toml`，将 `[paths]` 下的 `ra2_dir` 指向正版游戏目录，然后运行 `vera20k.exe`。

```toml
[paths]
ra2_dir = "D:/Games/Red Alert 2"
```

Releases 提供对应标签的构建。下文所述功能以本仓库 `main` 为准，需要最新改动时可从源码构建。上游的官方安装包和帮助另见 [上游 Releases](https://github.com/YuriPlanet/vera20k/releases) 与 [VERA20K 帮助](https://vera20k.org/zh/help)。

## 当前功能

继承上游的遭遇战、局域网及在线对战基础。战役和扩展兼容仍在完善。联机测试时，各方应使用同一版本的引擎与模组数据。

- **地形和美术。** 地表图像可用 DDS 替换。动态地形支持精灵图和逐帧序列，图片精灵支持半透明。Windows 预发布包另附独立的 VXL 查看器。[素材与本地开发说明](docs/zh-CN/local-dev.md)
- **战场渲染。** 水面、激光折射、云影和索引泛光使用 WGSL，也可加载自定义 WGSL 着色器。Windows 默认优先尝试 Vulkan，再回退到 DirectX 12 和 OpenGL。[战场特效配置](docs/zh-CN/reshade-wgsl.md)
- **模组兼容。** 引擎默认开启已实现的 Ares、Phobos、Kratos 和 NPatch 兼容逻辑。各扩展的功能支持程度以文档和实际测试为准。[Ares 兼容说明](docs/zh-CN/ares.md) · [Phobos 兼容说明](docs/zh-CN/phobos.md)
- **游戏体验。** 支持离线单人遭遇战与观察者。观察者默认可用滚轮缩放，局内可在 ESC 的游戏控制页切换性能统计。桌面分辨率选择自动时，启动默认采用 2560×1440，显示器不足时采用 1920×1080。

## 从源码构建

Windows 需要 Git、通过 rustup 安装的稳定版 Rust、Python 3.12 或更新版本，以及 Visual Studio 的 C++ 构建工具和 Windows SDK。在 PowerShell 中执行：

```powershell
git clone https://github.com/ppap11404/vera2mod20k.git
cd vera2mod20k
Copy-Item config.toml.example config.toml
# 先编辑 config.toml，将 ra2_dir 改成你的《尤里的复仇》安装目录。
python -m tools.cargo_run -- build --locked --profile fast -p vera20k --bin vera20k
$game = python -m tools.cargo_run --resolve vera20k --profile fast
& $game
```

构建目录、增量缓存与测试命令见 [工具文档](tools/README.md)。

## 模组、地图与客户端

- 原版游戏文件放在 `ra2_dir`。VERA20K 的用户目录存放 `VERA.INI`、`Mods` 和 `Maps`。需要将用户文件放在配置所在目录时，可在 `[paths]` 下设置 `settings_dir = "."`。
- 将 `.map`、`.mpr` 或 `.yrm` 地图放入用户目录的 `Maps`。模组放在 `Mods` 的独立子目录。引擎可直接读取原版 MIX 资源，并叠加选中的模组文件。[模组制作指南](docs/zh-CN/modding.md) · [Wasm 模块指南](docs/zh-CN/wasm-modules/guide.md)
- 外部客户端可通过 `-SPAWN` 传入对局配置。[启动接口](docs/zh-CN/spawn.md) · [仓库附带的 CnCNet 单人适配](integrations/cncnet/README.md)
- 游戏内文字由语言文件管理。想补充或修改译文，可参照 [游戏文字翻译指南](src/i18n/README.md)。

## 项目结构与反馈

模拟负责游戏规则与状态，渲染负责把地形和单位画到屏幕上，应用层负责输入、界面、音频和平台接入。修改规则或渲染时，分别验证模拟结果和画面表现。[引擎架构图](docs/images/architecture.png)

本 Fork 的问题请在 [Issues](https://github.com/ppap11404/vera2mod20k/issues) 反馈。提交复现时请注明引擎版本或提交号、地图或模组、复现步骤和相关日志。

项目说明参考自 [上游 README](https://github.com/YuriPlanet/vera20k/blob/main/README.md)。引擎代码及社区贡献归原作者，授权和第三方文件信息见 [GPLv3](LICENSE-GPL)、[项目授权说明](LEGAL.md) 与 [第三方许可证](LICENSES)。
