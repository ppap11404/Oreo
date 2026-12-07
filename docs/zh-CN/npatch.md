---
layout: default
title: "NPatch 兼容性"
lang: zh-CN
---

# NPatch 兼容性

*本页由机器初译；术语、代码与路径保持原样，歧义以英文原文为准。*

所有新对局固定启用已实现的 NPatch 功能和 NPExt 修复。旧的启动配置 `[VERA] NPatch=` 和规则配置 `[General] NPatch=` 对新对局不生效。读取存档时采用存档记录的规则。

## 功能

功能路径见 [NPatch 功能与 NPExt 修复](npatch-features.md)，该页也按行为索引 NPExt 缺陷修复链。

- `VehicleParachute=` 为空投的非步兵选择伞盖。
- `AIPlanningCount=`、`AIBuildLimit=`、`EnableAIBuildLimitation=` 与
  `DisableParallelAIQueues=` 覆盖 AI 规划、生产上限与生产队列。
- `[Sides]`、`SideGateOne/Two`、`OverlayWalls` 与 `PlayableCountries` 覆盖无 Ares 时的额外阵营。
- NPExt 缺陷修复链按行为索引，涵盖规则读取到场景生命周期。

## 原始项目与作者

VERA20K 用 Rust 实现文档所述行为。它既不加载也不修补 `gamemd.exe`，也不重新分发 NPatch 二进制文件。

NPatch（NewPatch）是由前 RockPatch 开发者 **CnCVK（VK）** 创建的、基于 RockPatch 的 YR 平台。该项目有多个版本：

- **NPatch 1.00** —— 由 CnCVK 发布的原始版本。
- **NPatch Extended（NPExt）** —— 由 **LH_Mouse** 于 2011 年 1 月作为 NPatch SE/AE 的扩展发布；其手册为 NPExt #169（2011），并致谢 pd 与 CnCVK。它比原始 NPatch 新，但比 NPSE 2.0 旧。VERA 的旧版 `EnableAIBuildLimitation` 路径引用 NPExt 的 `ext173` 读取器（`0xC2D132`，闸门 `0xC2CF67`）。
- **NPatch Special Edition（NPSE）** —— CnCVK 的 NPatch 下载页上的安装包 #0020。**NPSE 2.0 #359** 的手册与变更日志由 **lydjjlyd** 撰写；其最新条目日期为 2026-07-07。
- **NPatch Autumn Edition（NPAE）** —— 同一页面上的安装包 #0011。

NPSE 2.0 手册致谢其测试者 **我爱二次元**、**蓝天白云fd**、**好人先昇**、**行少** 与 **凌敏SHOS**。该手册及其发行版是上文 `0xC3xxxx` 地址的来源。

简体中文：[扩展支持与原作者](credits.md)。

<a id="cross-extension-compatibility"></a>
## 跨扩展兼容性

Ares、Phobos 与 NPatch 可以混用。新游戏固定启用已实现的扩展。

无论 Ares 是否在运行、其他能力是否编译进来，每个已实现的功能都必须照常工作。一条链可以依赖另一个**能力自身**的状态（例如只有 Phobos 类型才会读取的 Phobos 键），但不得假设其他功能不存在，也不得重新占有另一个能力已经拥有的状态。当两个扩展触及同一处原生位置时，一方按原生优先级胜出，另一方保留自己的所有者——Phobos 的辐射激活取代原版激活、同时为缺少该能力的构建保留原版替代，就是要遵循的模式。

构建能力按组合记录：某个组合的存档无法在另一个组合中加载，所以混合构建永远不会读到单扩展构建写出的存档。NPatch 在成为逐局开关后离开了该矩阵：每个构建都携带它，带 NPatch 键的对局通过规则摘要而非构建标记与原版对局区分。仍带 `npatch` 特性的构建写出的存档会写明该能力，并被当前构建拒绝，同时指出不匹配之处。
