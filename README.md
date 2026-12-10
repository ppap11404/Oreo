<img src="docs/images/new-conscirpt-hero-image.png" alt="VERA20K project banner" width="100%">

**English** · [简体中文](README.zh-CN.md)

# vera2mod20k

This is a personal fork of [YuriPlanet/vera20k](https://github.com/YuriPlanet/vera20k), a Rust reimplementation of the Red Alert 2: Yuri’s Revenge game engine. This fork maintains changes for mod development and testing. You need your own legitimate copy of the game. The repository and engine release packages exclude the original game assets.

## Download and run

1. Install Yuri’s Revenge through Steam or the EA app.
2. Download and extract the Windows x64 prerelease from this repository’s [Releases](https://github.com/ppap11404/vera2mod20k/releases).
3. Copy `config.toml.example` to `config.toml`, set `ra2_dir` under `[paths]` to your game installation directory, and run `vera20k.exe`.

```toml
[paths]
ra2_dir = "D:/Games/Red Alert 2"
```

Each release package corresponds to its tag. The features below describe this repository’s `main` branch. Build from source to get the latest changes. See [upstream releases](https://github.com/YuriPlanet/vera20k/releases) and [VERA20K help](https://vera20k.org/help) for official builds and support.

## Current features

The fork inherits the upstream foundation for skirmish, LAN and online matches. Campaigns and extension compatibility are still in development. For multiplayer tests, use the same engine version and mod data on every client.

- **Terrain and artwork.** DDS images can replace terrain surfaces. Animated terrain supports sprite sheets and sequences of individual frames. Image sprites support partial transparency. The Windows prerelease package also includes a standalone VXL viewer. [Assets and local development notes (Chinese)](docs/zh-CN/local-dev.md)
- **Battlefield rendering.** Water, laser refraction, cloud shadows and indexed bloom use WGSL. You can also load custom WGSL shaders. On Windows, the engine tries Vulkan first, then DirectX 12, then OpenGL. [Battlefield effects configuration (Chinese)](docs/zh-CN/reshade-wgsl.md)
- **Mod compatibility.** The engine enables its implemented Ares, Phobos, Kratos and NPatch compatibility features by default. Check the documentation and test your mod to verify which features work. [Ares compatibility](docs/en/ares.md) · [Phobos compatibility](docs/en/phobos.md)
- **Gameplay.** Offline solo skirmish and observer mode are supported. Mouse-wheel zoom is on by default for observers. During a match, toggle performance statistics on the Game Controls page of the Esc menu. With desktop resolution set to Auto, the game starts at 2560×1440, falling back to 1920×1080 if the display cannot accommodate it.

## Build from source

On Windows, install Git, stable Rust through rustup, Python 3.12 or later, and the Visual Studio C++ build tools with the Windows SDK. Run the following in PowerShell.

```powershell
git clone https://github.com/ppap11404/vera2mod20k.git
cd vera2mod20k
Copy-Item config.toml.example config.toml
# Edit config.toml and set ra2_dir to your Yuri’s Revenge installation directory.
python -m tools.cargo_run -- build --locked --profile fast -p vera20k --bin vera20k
$game = python -m tools.cargo_run --resolve vera20k --profile fast
& $game
```

See the [tools documentation](tools/README.md) for build directories, incremental build caches and test commands.

## Mods, maps and clients

- Set `ra2_dir` to the directory containing the original game files. The VERA20K user directory holds `VERA.INI`, `Mods` and `Maps`. Set `settings_dir = "."` under `[paths]` to keep user files alongside the config file.
- Place `.map`, `.mpr` or `.yrm` files in the user directory’s `Maps` folder. Give each mod its own subdirectory under `Mods`. The engine reads original MIX archives directly and loads the selected mod’s files over them. [Modding guide](docs/en/modding.md) · [Wasm module guide](docs/en/wasm-modules/guide.md)
- External clients can pass match settings with `-SPAWN`. [Launch interface](docs/en/spawn.md) · [Bundled CnCNet single-player integration](integrations/cncnet/README.md)
- Language files provide in-game text. See the [translation guide](src/i18n/README.md) to add or edit translations.

## Project structure and feedback

Simulation handles rules and game state. Rendering draws terrain and units on screen. The application layer handles input, UI, audio and platform integration. When changing rules or rendering, verify the simulation results and the visual output separately. [Engine architecture diagram](docs/images/architecture.png)

Report issues with this fork in [Issues](https://github.com/ppap11404/vera2mod20k/issues). Include the engine version or commit, the map or mod, reproduction steps and relevant logs.

This description draws on the [upstream README](https://github.com/YuriPlanet/vera20k/blob/main/README.md). The original authors retain credit for the engine and community contributions. See [GPLv3](LICENSE-GPL), the [legal notice](LEGAL.md) and the [third-party licenses](LICENSES).

Copyright © 2026 Halvor Nikolai Rusten and VERA20K contributors.

This product includes software developed by the Ares Contributors.

This product includes software developed by the Phobos Developers.

This product includes software developed by the Kratos Authors.
