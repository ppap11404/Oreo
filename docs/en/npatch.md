# NPatch compatibility

Every new game enables the implemented NPatch features, including the NPExt fixes. Legacy `[VERA] NPatch=` launch and `[General] NPatch=` rules values are ignored for new games. Loaded saves use their recorded rules.

## Features

The feature paths are on [NPatch features and NPExt fixes](npatch-features.md),
which also covers extra sides without Ares and indexes the NPExt bug-fix chains by behavior.

- `VehicleParachute=` chooses the canopy for airdropped non-infantry.
- `AIPlanningCount=`, `AIBuildLimit=`, `EnableAIBuildLimitation=` and
  `DisableParallelAIQueues=` cover AI planning, production limits and queues.
- `[Sides]`, `SideGateOne/Two`, `OverlayWalls` and `PlayableCountries` cover
  extra sides without Ares.
- The NPExt bug-fix chains are indexed by behavior, from Rules reads to
  scenario lifetime.

## Original project and authors

VERA20K implements the documented behavior in Rust. It neither loads nor patches
`gamemd.exe`, and it does not redistribute NPatch binaries.

NPatch (NewPatch) is a RockPatch-based YR platform created by **CnCVK (VK)**,
a former RockPatch developer. The project has several editions:

- **NPatch 1.00** - the original release, published by CnCVK.
- **NPatch Extended (NPExt)** - released by **LH_Mouse** in January 2011 as an extension
  of NPatch SE/AE; its manual is NPExt #169 (2011), and it thanks pd and CnCVK. It is newer
  than the original NPatch but older than NPSE 2.0. VERA's legacy
  `EnableAIBuildLimitation` path cites the NPExt `ext173` reader
  (`0xC2D132`, gate `0xC2CF67`).
- **NPatch Special Edition (NPSE)** - installer #0020 on CnCVK's NPatch
  download page. The **NPSE 2.0 #359** manual and changelog are authored by
  **lydjjlyd**; its latest entry is dated 2026-07-07.
- **NPatch Autumn Edition (NPAE)** - installer #0011 on the same page.

The NPSE 2.0 manual credits its testers **我爱二次元**, **蓝天白云fd**,
**好人先昇**, **行少** and **凌敏SHOS**. That manual and its release are the
source for the `0xC3xxxx` addresses cited above.

简体中文：[扩展支持与原作者](../zh-CN/credits.md)。

## Cross-extension compatibility

Ares, Phobos and NPatch can be used together. New games enable the implemented extensions.

Every implemented feature must keep working when Ares plays or the other capabilities are
compiled in. A chain
may depend on another **capability's own** state (for example a Phobos key that only a Phobos type
reads), but it must not assume the other features are absent, and it must not re-own state another
capability already owns. When two extensions touch the same native site, one of them wins by native
precedence and the other keeps its own owner — the Phobos radiation activation replacing the retail
one, with the retail substitution kept for builds that lack the capability, is the pattern to
follow.

There is one vocabulary for extra sides: the Ares per-Side section (`[Fourth]`, `[Fifth]`,
...). NPatch turns on that reader for sides 3 and later when Ares is off, but defines no
parallel `[General] Fourth*`, `[AI] FourthBaseDefenses=`, EVAMD `Fourth=` or `FourthLoad`
set. Ares and NPatch therefore cannot disagree field by field: both read the same key, and
the stock initialized value is the only fallback.

The build capability is recorded per combination: a save from one combination cannot load in
another, so a mixed build never reads a save written by a single-extension build. NPatch left
that matrix when it became a per-game switch: every build carries it, and a game with NPatch
keys differs from a stock game through its rules digest, not through the build stamp. A save
written by a build that still had the `npatch` feature names that capability and is refused by
the current build, which names the mismatch.
