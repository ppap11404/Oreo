# Oreo gameplay and content

Start new gameplay, superweapons, AI, behavior trees, missions, game UI, maps and effects in the
target Oreo Forge project. Read [the Forge workflow](../.agents/skills/oreo-forge-first/SKILL.md).
Run `python -m tools.forge_first "feature or API"` from the checkout. Check the
actual SDK and project revision before relying on a search result. Prefer rules,
data, Lua, timelines and project assets. Preserve one authority for simulation.

Before adding native game-specific behavior, describe the attempted project
implementation, missing capability and evidence. Expose only a reusable primitive
and test it with the project and without the feature. Direct fixes to a proven
engine defect, platform or performance problem belong in the owning subsystem.
Review native changes with `python -m tools.forge_review` and read the actual
diff. Respect the user's requested scope and [project contract](../AGENTS.md).
