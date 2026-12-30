---
name: oreo-forge-first
description: Plan and implement Oreo gameplay or content through Oreo Forge. Use for superweapons, abilities, units, AI, behavior trees, missions, maps, in-game UI and effects, including 超武、技能、行为树、战役、地图、玩法特效. Separate project work from a missing reusable engine capability.
---

# Start with the playable project

Work in the requested mod or an isolated project. A named effect in native code
is not a template for another feature. Respect an explicit choice of layer.
For a reproduced engine defect, renderer performance or a fault in Studio itself,
follow the owning subsystem and reproduce it directly.

1. Identify the project and the compatible Studio build. Run
   `python -m tools.forge_first "task or API name"` from the checkout. Prefer
   `--studio <trusted-executable> --project <mod-dir> --json` for a real project.
   The tool reads `system.describe`, `engine.describe`, `project.index` and
   `edit.describe`. With no binary use the source inventory or `--sdk-dir <Forge/docs>`.
   Only `project.status=inspected` has a live project revision. For an INI-only mod,
   `needs-plugin` returns offline hints. Follow mod.ini and include files first.
   Add an enabled plugin in an isolated copy if needed, then repeat discovery.
   A missing search hit or an unavailable binary does not establish an engine gap.
2. Map the requested behavior to existing rules, mod data, Lua, UI, timeline cues
   or asset recipes. Read the relevant signatures, event phase and selectors.
   Check an analogous project in `examples/gameplay`. Use the existing project
   names and manifest role paths. Keep authoritative state in simulation.
3. Try the smallest observable project change. For managed edits, plan against
   the revision returned by `project.index`. Verify that candidate before writing.
   Never apply edits to an example or a live project just to probe a capability.
   Use the matching simulation, input, parity or visual checks for the behavior.
4. If part truly needs native support, record the tested interface, missing fact
   or operation and evidence, minimal general extension, and how project code
   will consume it. Keep names, timings, tuning and art selection in the project.
   Check another use or a parameter variant and the disabled path. Give the
   implementation layer and actual test evidence in the handoff.
5. Before submitting native changes, run `python -m tools.forge_review` from the
   target checkout. For committed work add `--base <branch-point> --head HEAD`.
   It flags path combinations for review. Read the diff even when it is quiet.

For a superweapon, first distinguish a new ability from reacting to an existing
launch. `OnSuperWeapon` is an after-event. It cannot by itself report each bolt
contact. A timeline bolt needs an actor. Never re-fire an existing weapon to
paint it. Check visibility, cancellation and exactly one damage owner. Start from
[LaunchCue](../../../examples/forge/LaunchCue/README.md) for a timed cell light.

[Decision guide and examples](../../../docs/zh-CN/forge-first.md) ·
[Forge protocol](../../../docs/zh-CN/forge.md) ·
[Skill and timing example](../../../examples/gameplay/EngineLab/README.md)
