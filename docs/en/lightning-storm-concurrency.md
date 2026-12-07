# Concurrent Lightning Storms

The retail game keeps one set of Lightning Storm globals (`0x00A9FAB4` and
neighbours): a storm that rages or counts down refuses every other launch,
whoever owns it (`LightningStorm::HasDeferment @ 0x0053A0E0`, checked by
`SuperClass::ClickFire`). VERA can raise that limit from a mod or a map's data.
The original stays the default: without the key, the game plays as gamemd does.

```ini
; A mod's RULESMD.INI, or a map
[General]
LightningStormMaxConcurrent=3   ; 1 is the retail game; clamped to 1..=20
[LightningStormSpecial]         ; unchanged: one superweapon, many storms
Type=LightningStorm
```

- The cap counts storms that rage or count down. A storm's duration, start
  frame, cell, house and clouds are its own; a new storm starts on the first
  free instance, in creation order. Lighting is shared: any raging storm takes
  the Ion profile, and the Ares `Light.*` of the first storm with one applies.
  Each storm starts its own radar outage for every house it does not count an
  ally.
- A launch past the cap is refused as the retail one always is: no charge, no
  cooldown, the owner's client prints the "storm active" line.
- Computer players fire while the count is below the cap. Ares's
  `lightningstorm_inactive` target warning means "the cap is reached".
- `Stop` (trigger action 45 and the team script) ends every raging storm.
- Trigger actions 44 and 102 keep the retail guard: they start nothing while a
  storm rages, and a countdown does not admit them.

Residuals: the trigger guard above is not raised to the cap yet; an Ares game's
trigger storm still attaches to the current Ares storm rather than reserving a
new instance; with several Ares storms the bolt explosion reads the first
storm's `Lightning.BoltExplosion`; a per-type cap is not read. The extra
instances are a saved field: older saves convert with one storm, as they
played (`sim::snapshot::migration`, [save compatibility](save-compatibility.md)).

The key is part of the rules INI, so the multiplayer rules digest already
covers it, and a game without this feature is another build, which the build
check refuses.

Code: `sim::superweapon::lightning_storm` (`LightningStorm::more`, `reserve_slot`,
`process_one`) and the cap read in `rules::ruleset::general`
(`LightningStormMaxConcurrent`, default 1, clamped to `1..=20`).


## Psychic Dominators and bolt weapons

Maps and mods can raise the Psychic Dominator limit separately. Both limits
default to 1 and accept values from 1 to 20. Each Dominator has its own launching
house, target, deferment, and animations. A storm and a Dominator can run
together in either launch order. The storm takes priority for the shared map
tint while it rages.

```ini
[General]
LightningStormMaxConcurrent=2
PsychicDominatorMaxConcurrent=2

[LightningStormSpecial]
Lightning.Weapon=StormBolt

[WeaponTypes]
900=StormBolt

[StormBolt]
Damage=150
Projectile=Invisible
Warhead=IonWH
```

On an Ares-style Lightning Storm superweapon, `Lightning.Weapon` detonates
the named weapon at each ground strike and credits the storm's house. The
normal lightning hit still runs. Set `SW.Damage=0` to use only the configured
weapon's damage. Omit `Lightning.Weapon` to keep the normal strike alone.
The weapon reference may also be cleared by setting it to `none`.
