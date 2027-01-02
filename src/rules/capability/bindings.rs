//! Registry and **import-only** defaults. The ID column is the protocol
//! identity. Add a policy to its domain in lexical order. Clients, mode
//! scripts and tools enumerate these rows rather than copying a feature list.

use crate::rules::ruleset::RuleSet;

#[derive(Clone, Copy)]
enum Preset {
    On,
    Ares,
    TypedData,
    Phobos,
    Kratos,
    NPatch,
    Fixes,
    ActiveWithData,
    EitherFactory,
    EitherSide,
    EitherMuzzle,
    RetainBurst,
    ExcludeDeploy,
    ActiveAndTyped,
}

pub(super) struct Spec {
    pub capability: Capability,
    pub id: &'static str,
    pub summary: &'static str,
    pub owner: &'static str,
    pub configurable: bool,
    pub authoritative: bool,
    default: Preset,
}

impl Spec {
    // Resolve defaults only after all readers have reported their inputs.
    // A typed projection may contain definitions with the feature disabled.
    pub fn resolve(&self, rules: &RuleSet) -> (bool, bool) {
        let on = match self.default {
            Preset::On => true,
            Preset::RetainBurst => rules.reads_ares_way() || rules.npatch_fixes(),
            Preset::ActiveAndTyped => rules.ares() && rules.reads_ares_way(),
            Preset::ExcludeDeploy => {
                if rules.ares() {
                    !rules.imported_type_select_deploy()
                } else {
                    rules.npatch_fixes()
                }
            }
            Preset::Ares => rules.ares(),
            Preset::TypedData => rules.reads_ares_way(),
            Preset::Phobos => rules.phobos(),
            Preset::Kratos => rules.kratos(),
            Preset::NPatch => rules.npatch(),
            Preset::Fixes => rules.npatch_fixes(),
            Preset::ActiveWithData => return (rules.ares(), rules.reads_ares_way()),
            Preset::EitherFactory => rules.phobos() || rules.ares(),
            Preset::EitherSide => rules.reads_ares_way() || rules.npatch(),
            Preset::EitherMuzzle => rules.ares() || rules.npatch_fixes(),
        };
        (on, on)
    }
}

macro_rules! registry {
    ($( $name:ident, $id:literal, $owner:literal, $summary:literal, $preset:ident, $configurable:literal, $authoritative:literal; )*) => {
        #[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[repr(u16)]
        pub enum Capability {
            $($name,)*
        }

        pub(super) const SPECS: &[Spec] = &[
            $(Spec {
                capability: Capability::$name,
                id: $id,
                owner: $owner,
                summary: $summary,
                default: Preset::$preset,
                configurable: $configurable,
                authoritative: $authoritative,
            },)*
        ];
    };
}

registry! {
    // Variant, stable ID, owner, description, import preset, independent switch, authoritative.
    CombatAirstrike, "combat.airstrike", "combat.resolution", "非建筑空袭目标与标记所有权", Phobos, false, true;
    CombatAmmoAirfield, "combat.ammo.airfield", "combat.ammo", "机场分槽装填时序", TypedData, false, true;
    CombatAmmoReload, "combat.ammo.reload", "combat.ammo", "按武器实际耗弹量启动装填", Ares, false, true;
    CombatAmmoWeaponCost, "combat.ammo.weapon_cost", "combat.ammo", "开火时按武器耗弹量扣除", Ares, false, true;
    CombatAnimationBounce, "combat.animation_bounce", "combat.resolution", "弹跳动画接触时检查伤害与弹头", Ares, false, true;
    CombatAnimationDamage, "combat.animation_damage", "combat.resolution", "动画伤害来源与武器引爆", TypedData, false, true;
    CombatAreaDamageEntry, "combat.area_damage.entry", "combat.area_damage", "零伤或禁伤时判定范围伤害是否进入", Ares, false, true;
    CombatAreaDamageHeight, "combat.area_damage.height", "combat.area_damage", "伤害源高度相对桥面和地面判定", Ares, false, true;
    CombatAreaDamageMaxAffect, "combat.area_damage.max_affect", "combat.area_damage", "同一对象受范围伤害的记录条数上限", ActiveAndTyped, true, true;
    CombatAreaDamageSpread, "combat.area_damage.spread", "combat.area_damage", "范围伤害控制覆盖格", Ares, false, true;
    CombatAttachedBomb, "combat.attached_bomb", "combat.resolution", "炸弹安装者和类型设置", ActiveWithData, false, true;
    CombatAttachedBombDetachable, "combat.attached_bomb.detachable", "combat.resolution", "弹头能否拆除指定炸弹", ActiveWithData, false, true;
    CombatAttachedBombExpiry, "combat.attached_bomb.expiry", "combat.resolution", "目标销毁时维护炸弹引用", Ares, false, true;
    CombatAttachedBombManual, "combat.attached_bomb.manual", "combat.resolution", "玩家手动引爆资格", TypedData, false, true;
    CombatAttachedBombOwnerChange, "combat.attached_bomb.owner_change", "combat.resolution", "目标换主时是否保留引爆器", Ares, false, true;
    CombatAttachedBombPayload, "combat.attached_bomb.payload", "combat.resolution", "爆炸伤害弹头与拆桥设置", TypedData, false, true;
    CombatAttachedBombSell, "combat.attached_bomb.sell", "combat.resolution", "出售时引爆附着炸弹", TypedData, false, true;
    CombatBurstRetainOnClear, "combat.burst.retain_on_clear", "combat.burst", "清除目标时保留尚未结束的连射进度", RetainBurst, true, true;
    CombatBurstSlots, "combat.burst.slots", "combat.burst", "特定单位的连射槽数", Fixes, false, true;
    CombatC4Allied, "combat.c4.allied", "combat.resolution", "禁止对友军建筑放置新炸药", Fixes, false, true;
    CombatCloakAdmission, "combat.cloak.admission", "combat.resolution", "按伞降电磁脉冲与瘫痪等状态判定隐形和显形", Ares, false, true;
    CombatCloakAirborne, "combat.cloak.airborne", "combat.resolution", "空中是否允许隐形", Ares, false, true;
    CombatCloakFieldHeight, "combat.cloak.field_height", "combat.resolution", "己方隐形场生效高度", Ares, false, true;
    CombatCloakIntrinsic, "combat.cloak.intrinsic", "combat.resolution", "判定被动索敌者的自身隐形能力", Ares, false, true;
    CombatCloakPowered, "combat.cloak.powered", "combat.resolution", "隐形所需电力", Ares, false, true;
    CombatCloakProducer, "combat.cloak.producer", "combat.resolution", "产生隐形场的单位维持逐帧更新", Ares, false, true;
    CombatCloakRecloakDelay, "combat.cloak.recloak_delay", "combat.resolution", "重新隐形延迟", Ares, false, true;
    CombatCloakSonar, "combat.cloak.sonar", "combat.resolution", "有效声呐禁止隐形", Ares, false, true;
    CombatCriticalArmorVerses, "combat.critical.armor_verses", "combat.resolution", "暴击准入检查装甲倍率", Ares, false, true;
    CombatDamageBridge, "combat.damage.bridge", "combat.damage", "弹头直接摧毁桥梁", Ares, false, true;
    CombatDamageDeployedInfantry, "combat.damage.deployed_infantry", "combat.damage", "已部署步兵受击倍率", Ares, false, true;
    CombatDamageDirectional, "combat.damage.directional", "combat.damage", "按弹体射向计算方向伤害", Phobos, false, true;
    CombatDamageFactoryExit, "combat.damage.factory_exit", "combat.damage", "海军工厂出口单位的伤害豁免判定", Ares, false, true;
    CombatDamageHouseFilter, "combat.damage.house_filter", "combat.damage", "弹头对阵营的作用范围", Ares, false, true;
    CombatDamageMalicious, "combat.damage.malicious", "combat.damage", "判定弹头是否敌意伤害", Ares, false, true;
    CombatDamageRelative, "combat.damage.relative", "combat.damage", "按目标血量比例结算伤害", ActiveWithData, false, true;
    CombatDamageSuppressScatter, "combat.damage.suppress_scatter", "combat.damage", "弹头阻止受击后散开", Ares, false, true;
    CombatDamageUncloak, "combat.damage.uncloak", "combat.damage", "伤害无效时保持隐形", Ares, false, true;
    CombatDamageVoxel, "combat.damage.voxel", "combat.damage", "VXL动画伤害范围与来源", Ares, false, true;
    CombatDamageWall, "combat.damage.wall", "combat.damage", "波束破墙按弹头墙体伤害标志", Ares, false, true;
    CombatDamageWave, "combat.damage.wave", "combat.damage", "波束沿途的环境伤害", Ares, false, true;
    CombatDeathCrashWeapon, "combat.death.crash_weapon", "combat.resolution", "跳跃喷气单位坠毁时触发死亡武器", Fixes, false, true;
    CombatDeathSuicideSource, "combat.death.suicide_source", "combat.resolution", "按自杀武器的自伤标记决定死亡引爆", Fixes, false, true;
    CombatDeathSuppressWeapon, "combat.death.suppress_weapon", "combat.resolution", "弹头按目标类型抑制死亡爆炸武器", Ares, false, true;
    CombatElectricAssault, "combat.electric_assault", "combat.resolution", "电击支援命中", Ares, false, true;
    CombatEmpDuration, "combat.emp.duration", "combat.resolution", "电磁脉冲逐帧计时", Ares, false, true;
    CombatEmpUndeploy, "combat.emp.undeploy", "combat.resolution", "收起建筑时继承电磁脉冲", Ares, false, true;
    CombatFireAaOnly, "combat.fire.aa_only", "combat.fire", "开火时核对只允许对空攻击的武器", Kratos, false, true;
    CombatFireBerserkRate, "combat.fire.berserk_rate", "combat.fire", "狂暴时的开火冷却倍率", Ares, false, true;
    CombatFireCloakedTransport, "combat.fire.cloaked_transport", "combat.fire", "隐形载具内的开火限制", Ares, false, true;
    CombatFireCost, "combat.fire.cost", "combat.fire", "按武器资金门槛决定能否开火", Kratos, false, true;
    CombatFireCrashing, "combat.fire.crashing", "combat.fire", "禁止已坠毁或正在坠毁的对象继续开火", Fixes, true, true;
    CombatFireGunnerTransport, "combat.fire.gunner_transport", "combat.fire", "按炮手和敞篷组合判定载员开火", Ares, false, true;
    CombatFireLandTargeting, "combat.fire.land_targeting", "combat.fire", "按武器类型核对陆地目标", Fixes, true, true;
    CombatFireMuzzle, "combat.fire.muzzle", "combat.fire", "开火时创建炮口动画", Ares, false, true;
    CombatFireNavalTargeting, "combat.fire.naval_targeting", "combat.fire", "按武器类型核对水面目标", Fixes, true, true;
    CombatFireSecondaryLandFire, "combat.fire.secondary_land_fire", "combat.fire", "副武器在水上的动作序列", Phobos, false, true;
    CombatFireUncloakRange, "combat.fire.uncloak_range", "combat.fire", "进入射程后显形开火的并行判定", Ares, false, true;
    CombatFirestormAbsorb, "combat.firestorm.absorb", "combat.resolution", "火风暴墙吸收伤害", Ares, false, true;
    CombatFirestormContact, "combat.firestorm.contact", "combat.resolution", "火风暴墙接触伤害与活跃单位唤醒", Ares, false, true;
    CombatFirestormLinks, "combat.firestorm.links", "combat.resolution", "建筑入场离场更新火风暴墙连接", Ares, false, true;
    CombatGattlingCyclic, "combat.gattling.cyclic", "combat.resolution", "循环加特林阶段", Ares, false, true;
    CombatHealthSelfHeal, "combat.health.self_heal", "combat.health", "坠毁或沉没时禁用自愈", Ares, false, true;
    CombatHealthYellowThreshold, "combat.health.yellow_threshold", "combat.health", "命中后生命恰好等于阈值时进入黄色受损状态", Fixes, true, true;
    CombatImmunityBerserk, "combat.immunity.berserk", "combat.resolution", "狂暴状态免疫", Ares, false, true;
    CombatImmunityQuery, "combat.immunity.query", "combat.resolution", "汇总脚本可读的单位免疫状态", Ares, false, true;
    CombatInvulnerabilityDuration, "combat.invulnerability.duration", "combat.resolution", "铁幕和力场持续时间按单位类型缩放", Ares, false, true;
    CombatLineOfFireLookupOrder, "combat.line_of_fire.lookup_order", "combat.resolution", "直射路径起点与终点的格子查询顺序", Ares, false, true;
    CombatLineOfFireObstacles, "combat.line_of_fire.obstacles", "combat.resolution", "直射路径按弹体与地表判定障碍", Ares, false, true;
    CombatMuzzleCrawling, "combat.muzzle.crawling", "combat.resolution", "按伏地状态和军衔选择步兵开火偏移", Kratos, false, true;
    CombatMuzzleTransport, "combat.muzzle.transport", "combat.resolution", "受载单位按最外层运输工具计算开火位置", Fixes, false, true;
    CombatOreChainReaction, "combat.ore_chain_reaction", "combat.resolution", "矿物连锁反应的伤害与碎片", ActiveWithData, false, true;
    CombatOreExplosion, "combat.ore_explosion", "combat.resolution", "载矿单位死亡引爆矿物", Ares, false, true;
    CombatParticleGas, "combat.particle.gas", "combat.resolution", "毒气粒子的伤害范围与来源", TypedData, false, true;
    CombatParticleSource, "combat.particle.source", "combat.resolution", "火焰粒子按发射方结算伤害", TypedData, false, true;
    CombatPostTurnInfantry, "combat.post_turn.infantry", "combat.resolution", "步兵装填与断电恐慌回到完整回合", Ares, false, true;
    CombatPostTurnOfflinePanic, "combat.post_turn.offline_panic", "combat.resolution", "断电状态的步兵恐慌处理", TypedData, false, true;
    CombatPrismConstruction, "combat.prism.construction", "combat.resolution", "建造中的光棱塔不可支援", Fixes, false, true;
    CombatPrismFixedMultiplier, "combat.prism.fixed_multiplier", "combat.resolution", "按固定比例计算每座支援塔的伤害加成", Fixes, true, true;
    CombatPrismNetwork, "combat.prism.network", "combat.resolution", "开火时判断是否中断光棱支援", Ares, false, true;
    CombatPrismSupportModifier, "combat.prism.support_modifier", "combat.resolution", "光棱延迟发射时结算支援加成", Ares, false, true;
    CombatProjectileAirburst, "combat.projectile.airburst", "combat.projectile", "空爆弹分裂与子弹投放", Ares, false, true;
    CombatProjectileDirect, "combat.projectile.direct", "combat.projectile", "弹体直射", Phobos, false, true;
    CombatProjectileFirewall, "combat.projectile.firewall", "combat.projectile", "防火墙拦截弹体", Ares, false, true;
    CombatProjectileInstant, "combat.projectile.instant", "combat.projectile", "瞬时弹体处理破片散布与火风暴拦截", Ares, false, true;
    CombatProjectileInvisibleImpact, "combat.projectile.invisible_impact", "combat.projectile", "瞬发弹引爆动画的随机散布", Phobos, false, true;
    CombatProjectileLostAircraft, "combat.projectile.lost_aircraft", "combat.projectile", "目标飞机死亡或停机时抛弃目标", Fixes, false, true;
    CombatProjectileParachutedBomb, "combat.projectile.parachuted_bomb", "combat.projectile", "伞降炸弹的状态标记", TypedData, false, true;
    CombatProjectilePreImpact, "combat.projectile.pre_impact", "combat.projectile", "并行弹道遇透明图形或预引爆规则回到完整执行", Ares, false, true;
    CombatProjectileRange, "combat.projectile.range", "combat.projectile", "子弹继承自定义射程", TypedData, false, true;
    CombatProjectileRocketProfile, "combat.projectile.rocket_profile", "combat.projectile", "导弹飞行参数、类型及发射等待帧", Ares, false, true;
    CombatProjectileScatter, "combat.projectile.scatter", "combat.projectile", "弹体散布", Ares, false, true;
    CombatProjectileShrapnelWeapon, "combat.projectile.shrapnel_weapon", "combat.projectile", "破片携带子武器引用", Ares, false, true;
    CombatProjectileSolid, "combat.projectile.solid", "combat.projectile", "弹体受实体阻挡", Ares, false, true;
    CombatRadiationBuildings, "combat.radiation.buildings", "combat.resolution", "建筑按辐射规则接收伤害", Phobos, false, true;
    CombatRadiationDeploy, "combat.radiation.deploy", "combat.resolution", "按兵种角色识别辐射部署者", ActiveWithData, false, true;
    CombatRadiationSkipDead, "combat.radiation.skip_dead", "combat.resolution", "辐射跳过已死亡步兵", Fixes, false, true;
    CombatRailgunAttribution, "combat.railgun.attribution", "combat.resolution", "磁轨炮伤害归属", Ares, false, true;
    CombatRailgunDetached, "combat.railgun.detached", "combat.resolution", "磁轨炮独立于发射者结算", Ares, false, true;
    CombatRangeCliffs, "combat.range.cliffs", "combat.resolution", "抛射物跨越悬崖的射线检查", Fixes, false, true;
    CombatRangePlanar, "combat.range.planar", "combat.resolution", "直射射程按平面距离判定", Ares, false, true;
    CombatRetaliationBusy, "combat.retaliation.busy", "combat.resolution", "已有目标时限制自动还击", Fixes, false, true;
    CombatRetaliationDriverless, "combat.retaliation.driverless", "combat.resolution", "无驾驶员目标禁止还击", Ares, false, true;
    CombatRetaliationTransport, "combat.retaliation.transport", "combat.resolution", "反击敞篷载具内乘员的运输工具", Ares, false, true;
    CombatShield, "combat.shield", "combat.shield", "使用护盾优先承受伤害，并将未吸收的部分交给生命结算", On, true, true;
    CombatShieldWarheads, "combat.shield.warheads", "combat.shield", "按弹头定义强制破盾或附加护盾，穿透和伤害比例由命中规则处理", Phobos, true, true;
    CombatTargetAirborne, "combat.target.airborne", "combat.target", "切换到空中目标后是否保留", Ares, false, true;
    CombatTargetAircraft, "combat.target.aircraft", "combat.target", "保留飞机已锁定的目标", Ares, false, true;
    CombatTargetBatchScan, "combat.target.batch_scan", "combat.target", "光棱延迟或炮塔武器改走完整索敌", Ares, false, true;
    CombatTargetCivilianEnemy, "combat.target.civilian_enemy", "combat.target", "中立敌对单位判定", Ares, false, true;
    CombatTargetDriverless, "combat.target.driverless", "combat.target", "无驾驶员单位禁止索敌", Ares, false, true;
    CombatTargetHealing, "combat.target.healing", "combat.target", "友军治疗时解除载具类型限制", Ares, false, true;
    CombatTargetImmuneWeapon, "combat.target.immune_weapon", "combat.target", "按所选弹头检查目标免疫", Fixes, false, true;
    CombatTargetInvulnerable, "combat.target.invulnerable", "combat.target", "索敌排除无敌目标", Fixes, false, true;
    CombatTargetOwnerChange, "combat.target.owner_change", "combat.target", "目标更换阵营后清除攻击引用", Fixes, false, true;
    CombatTargetPassive, "combat.target.passive", "combat.target", "人类警戒时按被动索敌和隐形设置筛选", Ares, false, true;
    CombatTargetPassiveApproach, "combat.target.passive_approach", "combat.target", "被动索敌后能否主动接近目标", TypedData, false, true;
    CombatTargetScanMask, "combat.target.scan_mask", "combat.target", "索敌类别掩码", Ares, false, true;
    CombatTargetZone, "combat.target.zone", "combat.target", "索敌通行区域", Phobos, false, true;
    CombatTemporalAir, "combat.temporal.air", "combat.resolution", "时间攻击准入空中和顶层目标", Ares, false, true;
    CombatTemporalDamage, "combat.temporal.damage", "combat.resolution", "根据实际时间武器取得伤害", Ares, false, true;
    CombatTemporalErase, "combat.temporal.erase", "combat.resolution", "时间抹除时的动画播报和关系清理", TypedData, false, true;
    CombatTemporalExperience, "combat.temporal.experience", "combat.resolution", "时间抹除时抑制额外经验", Fixes, false, true;
    CombatTemporalInitiate, "combat.temporal.initiate", "combat.resolution", "时间攻击初始化与目标生命值换算", TypedData, false, true;
    CombatTemporalSuppressJamming, "combat.temporal.suppress_jamming", "combat.resolution", "时间攻击期间停用雷达干扰", TypedData, false, true;
    CombatTemporalTarget, "combat.temporal.target", "combat.resolution", "排除即将传送的目标并识别船厂", TypedData, false, true;
    CombatVeterancyAllies, "combat.veterancy.allies", "combat.veterancy", "处决友军能否获得经验", Ares, false, true;
    CombatVeterancyC4, "combat.veterancy.c4", "combat.veterancy", "按等级能力授权放置炸药", ActiveWithData, false, true;
    CombatVeterancyCull, "combat.veterancy.cull", "combat.veterancy", "按军衔和剩余血量处决", Ares, false, true;
    CombatVeterancyGarrison, "combat.veterancy.garrison", "combat.veterancy", "将击杀经验分配给开火的驻军成员", Fixes, false, true;
    CombatVeterancyImmunity, "combat.veterancy.immunity", "combat.veterancy", "军衔授予辐射心灵毒素免疫", Ares, false, true;
    CombatVeterancyInitial, "combat.veterancy.initial", "combat.veterancy", "按所属方和海军类别指定初始军衔", Ares, false, true;
    CombatVeterancyKillCredit, "combat.veterancy.kill_credit", "combat.veterancy", "经验分配和即时晋升", Ares, false, true;
    CombatVeterancyOwnerCost, "combat.veterancy.owner_cost", "combat.veterancy", "按经验接收者所属方计算价格", Fixes, false, true;
    CombatVeterancyPromotion, "combat.veterancy.promotion", "combat.veterancy", "军衔晋升更新", Ares, false, true;
    CombatVeterancyRateOfFire, "combat.veterancy.rate_of_fire", "combat.veterancy", "特殊武器应用老兵射速奖励", Fixes, false, true;
    CombatVeterancySelfHeal, "combat.veterancy.self_heal", "combat.veterancy", "军衔自愈量与冷却", Ares, false, true;
    CombatVeterancyUnwarpable, "combat.veterancy.unwarpable", "combat.veterancy", "通过军衔取得时间攻击免疫", TypedData, false, true;
    CombatWarheadBulletEffects, "combat.warhead.bullet_effects", "combat.warhead", "引爆动画的创建间隔、散布和所有权", Phobos, false, true;
    CombatWarheadHealingAnimation, "combat.warhead.healing_animation", "combat.warhead", "治疗伤害的模拟动画选择", Ares, false, true;
    CombatWarheadOnDetonate, "combat.warhead.on_detonate", "combat.warhead", "弹头引爆共享入口含涟漪绑架铁幕电磁脉冲及附加效果", Ares, false, true;
    CombatWarheadRandomExplosion, "combat.warhead.random_explosion", "combat.warhead", "按弹头的随机列表选取爆炸动画", Phobos, false, true;
    CombatWarheadWaterImpactUnits, "combat.warhead.water_impact_units", "combat.warhead", "有水面舰船时选择引爆类型", Phobos, false, true;
    CombatWarheadWaterSplash, "combat.warhead.water_splash", "combat.warhead", "水花列表及其随机选取", Phobos, false, true;
    CombatWarheadZeroDamageAnimation, "combat.warhead.zero_damage_animation", "combat.warhead", "零伤害命中的动画准入", Phobos, false, true;
    CombatWeaponDiskLaser, "combat.weapon.disk_laser", "combat.weapon", "飞碟激光命中时创建动画", Ares, false, true;
    CombatWeaponGattling, "combat.weapon.gattling", "combat.weapon", "出售时清除加特林循环播放锁存", Fixes, false, true;
    CombatWeaponGunnerMode, "combat.weapon.gunner_mode", "combat.weapon", "炮手离开后复位载具武器槽", Ares, false, true;
    CombatWeaponMagneticRange, "combat.weapon.magnetic_range", "combat.weapon", "磁力波检查实际武器射程", Fixes, false, true;
    CombatWeaponNoAmmo, "combat.weapon.no_ammo", "combat.weapon", "弹药不足时切换备用武器", Ares, false, true;
    CombatWeaponTemporalGunner, "combat.weapon.temporal_gunner", "combat.weapon", "时移武器炮手检查", Ares, false, true;
    CombatWeaponWaveSlot, "combat.weapon.wave_slot", "combat.weapon", "以发射时武器槽结算波束", Fixes, false, true;
    CombatWeaponWeaponWave, "combat.weapon.weapon_wave", "combat.weapon", "武器波对象和持续射击准入", Ares, false, true;
    CombatWeaponLock, "combat.weapon_lock", "combat.resolution", "禁武状态拒绝开火", Ares, false, true;
    CombatWeaponSelection, "combat.weapon_selection", "combat.resolution", "从可用武器中查找特殊功能武器", Ares, false, true;
    EffectsLifecycleAttach, "effects.lifecycle.attach", "effects.lifecycle", "附加效果定义开关和分阶段调度", Kratos, false, true;
    EffectsLifecycleDamageSparks, "effects.lifecycle.damage_sparks", "effects.lifecycle", "低血量对象的受损火花", TypedData, false, true;
    EffectsLifecycleElectricBolt, "effects.lifecycle.electric_bolt", "effects.lifecycle", "电弧命中的粒子系统与颜色", Ares, false, true;
    EffectsLifecycleParticle, "effects.lifecycle.particle", "effects.lifecycle", "粒子实例的扩展模拟数据", Ares, false, true;
    EffectsLifecycleParticleRange, "effects.lifecycle.particle_range", "effects.lifecycle", "动画中段的粒子散布", TypedData, false, true;
    EffectsLifecyclePowerSparks, "effects.lifecycle.power_sparks", "effects.lifecycle", "停机单位的火花准入", TypedData, false, true;
    EffectsLifecycleRadiationLight, "effects.lifecycle.radiation_light", "effects.lifecycle", "辐射点在雪地上的光色状态", Ares, false, true;
    EffectsLifecycleTrailerCadence, "effects.lifecycle.trailer_cadence", "effects.lifecycle", "模拟动画尾迹的创建周期", Ares, false, true;
    EffectsStatsCrate, "effects.stats.crate", "effects.stats", "取得箱子后重算隐形防御火力和速度倍率", TypedData, false, true;
    EffectsStatsLifecycle, "effects.stats.lifecycle", "effects.stats", "销毁对象时清理附加属性", Ares, false, true;
    EffectsStatsRateOfFire, "effects.stats.rate_of_fire", "effects.stats", "开火间隔应用附加效果倍率", Ares, false, true;
    EntityLifecycleAirRate, "entity.lifecycle.air_rate", "entity.lifecycle", "悬空机体的帧计数节奏", Ares, false, true;
    EntityLifecycleAircraftCrash, "entity.lifecycle.aircraft_crash", "entity.lifecycle", "飞机死亡转入坠毁", Ares, false, true;
    EntityLifecycleAnimationSpawnFailure, "entity.lifecycle.animation_spawn_failure", "entity.lifecycle", "动画创建步兵失败时清理", TypedData, false, true;
    EntityLifecycleAnimationSpawnOwner, "entity.lifecycle.animation_spawn_owner", "entity.lifecycle", "触发动画生成步兵的所有者判定", ActiveWithData, false, true;
    EntityLifecycleBuildingCrew, "entity.lifecycle.building_crew", "entity.lifecycle", "销售或摧毁建筑时选择乘员与工程师", TypedData, false, true;
    EntityLifecycleBuildingSleep, "entity.lifecycle.building_sleep", "entity.lifecycle", "干扰或待装填建筑禁止休眠", Ares, false, true;
    EntityLifecycleCrashSmoke, "entity.lifecycle.crash_smoke", "entity.lifecycle", "受损飞机冒烟的触发与动画", Ares, false, true;
    EntityLifecycleCrashSpin, "entity.lifecycle.crash_spin", "entity.lifecycle", "坠毁时是否旋转", Ares, false, true;
    EntityLifecycleCrew, "entity.lifecycle.crew", "entity.lifecycle", "阵营专用乘员类型", Ares, false, true;
    EntityLifecycleDeployConversion, "entity.lifecycle.deploy_conversion", "entity.lifecycle", "完成部署后按目标类型转换单位", TypedData, false, true;
    EntityLifecycleDeployTransfer, "entity.lifecycle.deploy_transfer", "entity.lifecycle", "展开收起时转移炸弹和生产国家", Ares, false, true;
    EntityLifecycleEngineerOpening, "entity.lifecycle.engineer_opening", "entity.lifecycle", "工程师进驻前后建筑启用动画槽", Fixes, false, true;
    EntityLifecycleEngineerPower, "entity.lifecycle.engineer_power", "entity.lifecycle", "未进驻工程师时暂停建筑动画", TypedData, false, true;
    EntityLifecycleIdleChecks, "entity.lifecycle.idle_checks", "entity.lifecycle", "有持续逻辑的单位不可进入静止优化", Ares, false, true;
    EntityLifecycleInfantryDeploy, "entity.lifecycle.infantry_deploy", "entity.lifecycle", "步兵部署任务重试时序", Ares, false, true;
    EntityLifecycleInfantryIdle, "entity.lifecycle.infantry_idle", "entity.lifecycle", "步兵待机行为、朝向和散开", TypedData, false, true;
    EntityLifecycleLimboCleanup, "entity.lifecycle.limbo_cleanup", "entity.lifecycle", "单位离场清理雷达干扰供电及附加效果", Ares, false, true;
    EntityLifecycleMapLimbo, "entity.lifecycle.map_limbo", "entity.lifecycle", "初始化地图对象时处理场外单位", Phobos, false, true;
    EntityLifecycleMobileUpdate, "entity.lifecycle.mobile_update", "entity.lifecycle", "单位逐帧类型转换载客炮塔供电与附加属性", Ares, false, true;
    EntityLifecycleOperability, "entity.lifecycle.operability", "entity.lifecycle", "驾驶员与供电状态检查雷达干扰和赏金", Ares, false, true;
    EntityLifecycleRefineryActive, "entity.lifecycle.refinery_active", "entity.lifecycle", "矿场的工作动画与储量槽", Phobos, false, true;
    EntityLifecycleRubble, "entity.lifecycle.rubble", "entity.lifecycle", "建筑受毁转化为废墟", Ares, false, true;
    EntityLifecycleScriptConversion, "entity.lifecycle.script_conversion", "entity.lifecycle", "允许编队按当前类型执行脚本转换", Ares, false, true;
    EntityLifecycleSurvivorDivisor, "entity.lifecycle.survivor_divisor", "entity.lifecycle", "按阵营设置生还率除数", Ares, false, true;
    EntityLifecycleTechnician, "entity.lifecycle.technician", "entity.lifecycle", "阵营专用技师类型", Ares, false, true;
    EntityLifecycleUndeployCleanup, "entity.lifecycle.undeploy_cleanup", "entity.lifecycle", "安置失败清理新造单位", Fixes, false, true;
    EntityLifecycleUndeployPlacement, "entity.lifecycle.undeploy_placement", "entity.lifecycle", "收起建筑时按初始化方式放置单位", Ares, false, true;
    EntityLifecycleUnitLost, "entity.lifecycle.unit_lost", "entity.lifecycle", "单位损失事件中的阵营语音编号", TypedData, false, true;
    EntityLifecycleUnitLostSuppress, "entity.lifecycle.unit_lost_suppress", "entity.lifecycle", "致命伤害决策中的损失播报位", TypedData, false, true;
    EntityLifecycleVehicleSurvivors, "entity.lifecycle.vehicle_survivors", "entity.lifecycle", "载具或飞机死亡时释放幸存者", Ares, false, true;
    EntityRelationsAirdropCargo, "entity.relations.airdrop_cargo", "entity.relations", "允许非步兵载荷从飞机投放", TypedData, false, true;
    EntityRelationsAirdropRelease, "entity.relations.airdrop_release", "entity.relations", "落地解除载具和吊运引用", TypedData, false, true;
    EntityRelationsArmory, "entity.relations.armory", "entity.relations", "兵工厂按医院处理单位出口", ActiveWithData, false, true;
    EntityRelationsBunker, "entity.relations.bunker", "entity.relations", "离场时解除载具掩体关系", Ares, false, true;
    EntityRelationsCarryallLift, "entity.relations.carryall_lift", "entity.relations", "吊运机按类型与状态筛选可吊运目标", TypedData, false, true;
    EntityRelationsCarryallUnload, "entity.relations.carryall_unload", "entity.relations", "吊运机卸载朝向与落点失败及解除关系", TypedData, false, true;
    EntityRelationsControlBuilding, "entity.relations.control_building", "entity.relations", "解除控制后的建筑恢复任务", TypedData, false, true;
    EntityRelationsControlDriverless, "entity.relations.control_driverless", "entity.relations", "排除无驾驶员的精神控制目标", TypedData, false, true;
    EntityRelationsControlRelease, "entity.relations.control_release", "entity.relations", "换主时清理精神控制关系", Fixes, false, true;
    EntityRelationsDefaultDisguise, "entity.relations.default_disguise", "entity.relations", "阵营默认伪装类型", Ares, false, true;
    EntityRelationsDefeatedStructure, "entity.relations.defeated_structure", "entity.relations", "阵营战败时归还建筑", Ares, false, true;
    EntityRelationsDock, "entity.relations.dock", "entity.relations", "进驻建筑检查停靠清单和位置", Ares, false, true;
    EntityRelationsDriverKill, "entity.relations.driver_kill", "entity.relations", "杀死驾驶员后的归属处理", Ares, false, true;
    EntityRelationsEngineerCapture, "entity.relations.engineer_capture", "entity.relations", "工程师进驻敌方建筑与多人占领", Ares, false, true;
    EntityRelationsEngineerRebuild, "entity.relations.engineer_rebuild", "entity.relations", "工程师重建废墟", Ares, false, true;
    EntityRelationsEngineerRepair, "entity.relations.engineer_repair", "entity.relations", "按建筑类型允许工程师修理", Ares, false, true;
    EntityRelationsGarrison, "entity.relations.garrison", "entity.relations", "驻军合法性和进驻后的关系维护", TypedData, false, true;
    EntityRelationsGarrisonAssault, "entity.relations.garrison_assault", "entity.relations", "驻军突击者准入", TypedData, false, true;
    EntityRelationsGarrisonRaid, "entity.relations.garrison_raid", "entity.relations", "清空驻军后归还突袭建筑", TypedData, false, true;
    EntityRelationsGarrisonRed, "entity.relations.garrison_red", "entity.relations", "红血建筑允许同属方进驻", Fixes, false, true;
    EntityRelationsGarrisonRelease, "entity.relations.garrison_release", "entity.relations", "无可用出口时保留待释放的驻军", Fixes, false, true;
    EntityRelationsGrinderIvan, "entity.relations.grinder_ivan", "entity.relations", "非强制攻击时允许伊文进入友军回收厂", Ares, false, true;
    EntityRelationsInfiltration, "entity.relations.infiltration", "entity.relations", "间谍渗透的同盟判定与自定义效果", ActiveWithData, false, true;
    EntityRelationsInitialPayload, "entity.relations.initial_payload", "entity.relations", "首次入场创建初始驻军或载荷", Ares, false, true;
    EntityRelationsLiftRelease, "entity.relations.lift_release", "entity.relations", "磁力波中断或停止命令时释放被提起的目标", Fixes, false, true;
    EntityRelationsOwnerCleanup, "entity.relations.owner_cleanup", "entity.relations", "换主时清理干扰状态与赏金显示", Ares, false, true;
    EntityRelationsParasiteAirEject, "entity.relations.parasite_air_eject", "entity.relations", "寄生者从空中目标脱离", Fixes, false, true;
    EntityRelationsParasiteDetach, "entity.relations.parasite_detach", "entity.relations", "寄生关系解除", Ares, false, true;
    EntityRelationsParasiteFollow, "entity.relations.parasite_follow", "entity.relations", "寄生者坐标随宿主移动", TypedData, false, true;
    EntityRelationsParasiteParalysis, "entity.relations.parasite_paralysis", "entity.relations", "寄生瘫痪时长", Fixes, false, true;
    EntityRelationsRepairBay, "entity.relations.repair_bay", "entity.relations", "维修站准入及无线电应答", Ares, false, true;
    EntityRelationsSlaveRecall, "entity.relations.slave_recall", "entity.relations", "负延迟禁止奴隶召回", Ares, false, true;
    EntityRelationsSpawnOwnerDetach, "entity.relations.spawn_owner_detach", "entity.relations", "发射者短暂脱离时保留子机引用", Ares, false, true;
    EntityRelationsTechCaptureEva, "entity.relations.tech_capture_eva", "entity.relations", "占领建筑时的播报与消息编号", Ares, false, true;
    EntityRelationsTemporalRelease, "entity.relations.temporal_release", "entity.relations", "解除时间攻击时处理附加控制关系", ActiveWithData, false, true;
    EntityRelationsTransport, "entity.relations.transport", "entity.relations", "建筑运输准入与隧道入口", TypedData, false, true;
    EntityRelationsTransportCapacity, "entity.relations.transport.capacity", "entity.relations", "载具按人数或体积判定剩余容量", TypedData, false, true;
    EntityRelationsTransportManualEnter, "entity.relations.transport.manual_enter", "entity.relations", "禁止手动进入指定运输工具", Ares, false, true;
    EntityRelationsTransportQuickBoarding, "entity.relations.transport.quick_boarding", "entity.relations", "乘客快速登车", Phobos, true, true;
    EntityRelationsTrench, "entity.relations.trench", "entity.relations", "战壕重定向指令验证与执行", Ares, false, true;
    EntityRelationsTunnel, "entity.relations.tunnel", "entity.relations", "最后一个隧道入口消失时处理内部步兵", ActiveWithData, false, true;
    EntityRelationsUnload, "entity.relations.unload", "entity.relations", "落地与传送状态和手动卸载限制", TypedData, false, true;
    EntityRelationsUnloadGunner, "entity.relations.unload_gunner", "entity.relations", "卸载时识别带炮手的运输工具", Ares, false, true;
    EntityRelationsVehicleCapture, "entity.relations.vehicle_capture", "entity.relations", "驾驶员寻找可占据的载具", ActiveWithData, false, true;
    GameplayAiBaseDefense, "gameplay.ai.base_defense", "gameplay.ai", "阵营防御建筑数量", Ares, false, true;
    GameplayAiBasePlan, "gameplay.ai.base_plan", "gameplay.ai", "基地计划候选优先级与防御名额", TypedData, false, true;
    GameplayAiBypassBuildLimit, "gameplay.ai.bypass_build_limit", "gameplay.ai", "允许指定难度的电脑玩家忽略建造上限", Ares, false, true;
    GameplayAiCountryWeight, "gameplay.ai.country_weight", "gameplay.ai", "AI 专用国家权重", Ares, false, true;
    GameplayAiDeployGather, "gameplay.ai.deploy_gather", "gameplay.ai", "基地车展开后集结部队", Phobos, false, true;
    GameplayAiEarliestTeam, "gameplay.ai.earliest_team", "gameplay.ai", "优先补充最早缺员编队的生产概率", TypedData, false, true;
    GameplayAiEmpRecovery, "gameplay.ai.emp_recovery", "gameplay.ai", "AI 电磁脉冲后恢复任务", Ares, false, true;
    GameplayAiEnemyGatherDistance, "gameplay.ai.enemy_gather_distance", "gameplay.ai", "编队在敌方基地集结的距离偏移", TypedData, false, true;
    GameplayAiHarvesterTech, "gameplay.ai.harvester_tech", "gameplay.ai", "采矿车生产的科技等级判定", TypedData, false, true;
    GameplayAiInnerBase, "gameplay.ai.inner_base", "gameplay.ai", "在基地内部优先放置特定设施", TypedData, false, true;
    GameplayAiLastLegs, "gameplay.ai.last_legs", "gameplay.ai", "无工厂后的投降与追击策略", Phobos, false, true;
    GameplayAiNavalQueue, "gameplay.ai.naval_queue", "gameplay.ai", "分开陆军和海军的生产选择及工厂队列", NPatch, false, true;
    GameplayAiNearestEnemy, "gameplay.ai.nearest_enemy", "gameplay.ai", "按仇恨值更新优先敌人和最近敌军选择", TypedData, false, true;
    GameplayAiParallelFactories, "gameplay.ai.parallel_factories", "gameplay.ai", "清理并行工厂的生产槽关联", EitherFactory, false, true;
    GameplayAiParallelQueues, "gameplay.ai.parallel_queues", "gameplay.ai", "AI 多厂并行建造", Phobos, false, true;
    GameplayAiPlanningRepeats, "gameplay.ai.planning_repeats", "gameplay.ai", "同型建筑加入基地计划的重复次数", NPatch, false, true;
    GameplayAiPowerPlants, "gameplay.ai.power_plants", "gameplay.ai", "按国家和发电设施规则给基地计划补充电厂", TypedData, false, true;
    GameplayAiProductionLimits, "gameplay.ai.production_limits", "gameplay.ai", "AI建造上限判定", NPatch, false, true;
    GameplayAiRegroupDistance, "gameplay.ai.regroup_distance", "gameplay.ai", "编队在己方基地集结的距离偏移", TypedData, false, true;
    GameplayAiReinforcementOwner, "gameplay.ai.reinforcement_owner", "gameplay.ai", "增援前校验编队所属方", TypedData, false, true;
    GameplayAiSeparateNavalQueues, "gameplay.ai.separate_naval_queues", "gameplay.ai", "放置成功时释放并行建造名额", NPatch, false, true;
    GameplayAiSerialQueues, "gameplay.ai.serial_queues", "gameplay.ai", "AI 单一串行队列", Ares, false, true;
    GameplayAiSpatialThreat, "gameplay.ai.spatial_threat", "gameplay.ai", "单位入场移动移除或换主时更新空间威胁图", TypedData, false, true;
    GameplayAiTeamActionTypes, "gameplay.ai.team_action_types", "gameplay.ai", "编队脚本处理载具搜寻与单位转换", TypedData, false, true;
    GameplayAiTeamActions, "gameplay.ai.team_actions", "gameplay.ai", "调试断言检查编队支持的脚本动作", Ares, false, true;
    GameplayAiTeamDeploy, "gameplay.ai.team_deploy", "gameplay.ai", "编队中的基地车跳过自动展开", TypedData, false, true;
    GameplayAiTeamFactories, "gameplay.ai.team_factories", "gameplay.ai", "编队成员要求已知类型和有效工厂", TypedData, false, true;
    GameplayAiTeamRetaliation, "gameplay.ai.team_retaliation", "gameplay.ai", "编队遭受伤害后的还击选择", TypedData, false, true;
    GameplayAiTechLevel, "gameplay.ai.tech_level", "gameplay.ai", "AI生产时对科技等级限制的处理", TypedData, false, true;
    GameplayAiTriggerSide, "gameplay.ai.trigger_side", "gameplay.ai", "按所有已登记阵营筛选小队触发条件", EitherSide, true, true;
    GameplayCrateAircraftSpeed, "gameplay.crate.aircraft_speed", "gameplay.crate", "飞机能否获得加速箱", Ares, false, true;
    GameplayCrateCloak, "gameplay.crate.cloak", "gameplay.crate", "隐形箱资格考虑已有军衔和原生隐形", TypedData, false, true;
    GameplayCrateMoney, "gameplay.crate.money", "gameplay.crate", "金钱箱随机奖励范围", TypedData, false, true;
    GameplayCrateUnarmedFirepower, "gameplay.crate.unarmed_firepower", "gameplay.crate", "无武器单位能否拾取火力箱", Ares, false, true;
    GameplayEconomyAcademy, "gameplay.economy.academy", "gameplay.economy", "离场或换主时维护军事学院归属", Ares, false, true;
    GameplayEconomyBaseSpace, "gameplay.economy.base_space", "gameplay.economy", "友军建筑和单位提供的基地建造范围", TypedData, false, true;
    GameplayEconomyBattery, "gameplay.economy.battery", "gameplay.economy", "电池为充能建筑提供额外电力", ActiveWithData, false, true;
    GameplayEconomyBounty, "gameplay.economy.bounty", "gameplay.economy", "发放击杀赏金", Ares, false, true;
    GameplayEconomyBountyText, "gameplay.economy.bounty_text", "gameplay.economy", "离场时清空待显示的赏金", Ares, false, true;
    GameplayEconomyBuildAdmission, "gameplay.economy.build_admission", "gameplay.economy", "选择工厂与前置条件豁免顺序", TypedData, false, true;
    GameplayEconomyBuildLimit, "gameplay.economy.build_limit", "gameplay.economy", "建造上限与AI绕过规则", TypedData, false, true;
    GameplayEconomyBuildTime, "gameplay.economy.build_time", "gameplay.economy", "类型建造速度及耗时倍率", TypedData, false, true;
    GameplayEconomyBuildingSale, "gameplay.economy.building_sale", "gameplay.economy", "被突袭建筑与墙体的出售资格", TypedData, false, true;
    GameplayEconomyCashProduction, "gameplay.economy.cash_production", "gameplay.economy", "建筑升级部件按自身规则产钱", TypedData, false, true;
    GameplayEconomyCloning, "gameplay.economy.cloning", "gameplay.economy", "海陆工厂产出时派发克隆单位", TypedData, false, true;
    GameplayEconomyConstructionYards, "gameplay.economy.construction_yards", "gameplay.economy", "按建造厂列表判定持有", TypedData, false, true;
    GameplayEconomyCostModifiers, "gameplay.economy.cost_modifiers", "gameplay.economy", "按国家和所属方的额外系数计算成本", Ares, false, true;
    GameplayEconomyDefenseQueue, "gameplay.economy.defense_queue", "gameplay.economy", "分开建筑和防御队列", TypedData, false, true;
    GameplayEconomyDockCell, "gameplay.economy.dock_cell", "gameplay.economy", "建筑卸货位置偏移", TypedData, false, true;
    GameplayEconomyDrain, "gameplay.economy.drain", "gameplay.economy", "装配建筑汲取关系时刷新状态", TypedData, false, true;
    GameplayEconomyFactorySelection, "gameplay.economy.factory_selection", "gameplay.economy", "工厂筛选次序和可用性检查", TypedData, false, true;
    GameplayEconomyFirestormSale, "gameplay.economy.firestorm_sale", "gameplay.economy", "出售火风暴墙并处理附着炸弹", TypedData, false, true;
    GameplayEconomyFreeUnitMission, "gameplay.economy.free_unit_mission", "gameplay.economy", "免费单位按采矿角色选择初始任务", TypedData, false, true;
    GameplayEconomyGrinder, "gameplay.economy.grinder", "gameplay.economy", "回收单位时处理逆向研究与驾驶员退款", TypedData, false, true;
    GameplayEconomyHarvesterIdle, "gameplay.economy.harvester_idle", "gameplay.economy", "无矿场时采矿车休眠条件", TypedData, false, true;
    GameplayEconomyHouseDecay, "gameplay.economy.house_decay", "gameplay.economy", "读取阵营衰退设置", Ares, false, true;
    GameplayEconomyHouseTracking, "gameplay.economy.house_tracking", "gameplay.economy", "汇总维持阵营存活标记与部队价值", TypedData, false, true;
    GameplayEconomyOpeningFreeUnits, "gameplay.economy.opening_free_units", "gameplay.economy", "重复开门不重复赠送单位", Ares, false, true;
    GameplayEconomyOpeningRegistration, "gameplay.economy.opening_registration", "gameplay.economy", "建筑开门时登记秘密实验室和训练设施", TypedData, false, true;
    GameplayEconomyOreGift, "gameplay.economy.ore_gift", "gameplay.economy", "资源赠送按矿物库存处理", TypedData, false, true;
    GameplayEconomyOreRemains, "gameplay.economy.ore_remains", "gameplay.economy", "单位死亡留下矿物残余", Ares, false, true;
    GameplayEconomyOreSpill, "gameplay.economy.ore_spill", "gameplay.economy", "单位死亡散落库存矿物", Ares, false, true;
    GameplayEconomyOreStorage, "gameplay.economy.ore_storage", "gameplay.economy", "摧毁矿场时处理矿物库存", TypedData, false, true;
    GameplayEconomyOrganicVehicleCost, "gameplay.economy.organic_vehicle_cost", "gameplay.economy", "有机载具按本国成本系数调整价格", Fixes, false, true;
    GameplayEconomyPlantMultiplier, "gameplay.economy.plant_multiplier", "gameplay.economy", "保留工业工厂价格倍率", TypedData, false, true;
    GameplayEconomyPowerOutput, "gameplay.economy.power_output", "gameplay.economy", "计算建筑发电耗电与辅助电力", TypedData, false, true;
    GameplayEconomyPowerSurplus, "gameplay.economy.power_surplus", "gameplay.economy", "电力结余与耗电缩放", Phobos, false, true;
    GameplayEconomyPowerToggle, "gameplay.economy.power_toggle", "gameplay.economy", "建筑手动断电与恢复开关", ActiveWithData, false, true;
    GameplayEconomyPoweredUnit, "gameplay.economy.powered_unit", "gameplay.economy", "恢复运作前检查电力和电磁脉冲", TypedData, false, true;
    GameplayEconomyPrerequisites, "gameplay.economy.prerequisites", "gameplay.economy", "解析建筑组和多套先决条件", ActiveWithData, false, true;
    GameplayEconomyProductionEmp, "gameplay.economy.production_emp", "gameplay.economy", "电磁脉冲中断建筑生产选项", TypedData, false, true;
    GameplayEconomyProductionOwners, "gameplay.economy.production_owners", "gameplay.economy", "工厂归属与地图环境和负先决条件的限制", ActiveWithData, false, true;
    GameplayEconomyRadarPower, "gameplay.economy.radar_power", "gameplay.economy", "备用电力和电磁干扰影响雷达", TypedData, false, true;
    GameplayEconomyReadyFactory, "gameplay.economy.ready_factory", "gameplay.economy", "校验等待安放的产品仍有可用生产工厂", TypedData, false, true;
    GameplayEconomyRefineryFacing, "gameplay.economy.refinery_facing", "gameplay.economy", "矿场卸矿朝向", TypedData, false, true;
    GameplayEconomyRepairFunds, "gameplay.economy.repair_funds", "gameplay.economy", "资金不足时是否停止维修", TypedData, false, true;
    GameplayEconomySaleTime, "gameplay.economy.sale_time", "gameplay.economy", "按建筑类型选择回收耗时", TypedData, false, true;
    GameplayEconomySecretLab, "gameplay.economy.secret_lab", "gameplay.economy", "秘密实验室不重复抽取可研究项目", Fixes, false, true;
    GameplayEconomySellingRally, "gameplay.economy.selling_rally", "gameplay.economy", "销售中忽略新设置的集结目标", Ares, false, true;
    GameplayEconomyShortage, "gameplay.economy.shortage", "gameplay.economy", "资源接近满仓和低电力时触发警报及火墙掉电", TypedData, false, true;
    GameplayEconomyUndeployRefund, "gameplay.economy.undeploy_refund", "gameplay.economy", "建筑收起失败时退款", Ares, false, true;
    GameplayEconomyUnfinishedFactory, "gameplay.economy.unfinished_factory", "gameplay.economy", "工厂施工中禁用生产", Fixes, false, true;
    GameplayEconomyUnitSale, "gameplay.economy.unit_sale", "gameplay.economy", "单位在建筑内售卖的资格判定", Ares, false, true;
    GameplayEconomyWallGateSide, "gameplay.economy.wall_gate_side", "gameplay.economy", "按墙归属及阵营判定建门", NPatch, false, true;
    GameplayEconomyWallGateTypes, "gameplay.economy.wall_gate_types", "gameplay.economy", "用地表和门类型规则判断墙上建门", TypedData, false, true;
    GameplayEconomyWallLines, "gameplay.economy.wall_lines", "gameplay.economy", "自动补齐可连接建筑之间的墙段", TypedData, false, true;
    GameplayEconomyWarheadCash, "gameplay.economy.warhead_cash", "gameplay.economy", "引爆弹头时为所属方增减资金", Kratos, false, true;
    GameplayScenarioCountryWeight, "gameplay.scenario.country_weight", "gameplay.scenario", "随机选取国家权重", Ares, false, true;
    GameplayScenarioSideAdmission, "gameplay.scenario.side_admission", "gameplay.scenario", "多人开局是否跳过阵营限制", Ares, false, true;
    GameplaySetupConstructionYard, "gameplay.setup.construction_yard", "gameplay.setup", "初始建造场及出生格", TypedData, false, true;
    GameplaySetupRandomRules, "gameplay.setup.random_rules", "gameplay.setup", "依据场景随机化规则", Ares, false, true;
    GameplaySetupStartingUnits, "gameplay.setup.starting_units", "gameplay.setup", "初始单位候选列表与预算", TypedData, false, true;
    GameplaySuperweaponActivation, "gameplay.superweapon.activation", "gameplay.superweapon", "超武选择关联来源和释放前校验", TypedData, false, true;
    GameplaySuperweaponActiveEffects, "gameplay.superweapon.active_effects", "gameplay.superweapon", "更新投送和超时空等持续效果", TypedData, false, true;
    GameplaySuperweaponAdditional, "gameplay.superweapon.additional", "gameplay.superweapon", "建筑额外超武进入数字显示选项", TypedData, false, true;
    GameplaySuperweaponAiFire, "gameplay.superweapon.ai_fire", "gameplay.superweapon", "特定策略分支仍允许AI使用超武", TypedData, false, true;
    GameplaySuperweaponAiTargeting, "gameplay.superweapon.ai_targeting", "gameplay.superweapon", "超级武器使用 AI 选点策略", Ares, false, true;
    GameplaySuperweaponAvailability, "gameplay.superweapon.availability", "gameplay.superweapon", "超武适用阵营和战局限制", TypedData, false, true;
    GameplaySuperweaponBestRallyFilter, "gameplay.superweapon.best_rally_filter", "gameplay.superweapon", "按最佳集结点选择超级武器目标时排除隐形单位", TypedData, true, true;
    GameplaySuperweaponChargeDrain, "gameplay.superweapon.charge_drain", "gameplay.superweapon", "点击超武时切换充放能状态", TypedData, false, true;
    GameplaySuperweaponChronoFollowup, "gameplay.superweapon.chrono_followup", "gameplay.superweapon", "按已选超时空武器索引或配置匹配后续落点武器", TypedData, false, true;
    GameplaySuperweaponDominatorOwner, "gameplay.superweapon.dominator_owner", "gameplay.superweapon", "心灵支配者按自身实例归属", Fixes, false, true;
    GameplaySuperweaponEmpCannon, "gameplay.superweapon.emp_cannon", "gameplay.superweapon", "电磁炮超级武器的落点弹体与延迟", Ares, false, true;
    GameplaySuperweaponGrantCharge, "gameplay.superweapon.grant_charge", "gameplay.superweapon", "获得超武时的初始充能", TypedData, false, true;
    GameplaySuperweaponHandlers, "gameplay.superweapon.handlers", "gameplay.superweapon", "超武效果调用和类型分派", TypedData, false, true;
    GameplaySuperweaponIonCannon, "gameplay.superweapon.ion_cannon", "gameplay.superweapon", "离子炮持续时间与打击参数", Ares, false, true;
    GameplaySuperweaponLightningStorm, "gameplay.superweapon.lightning_storm", "gameplay.superweapon", "雷暴实例选择起始效果与落雷结算", TypedData, false, true;
    GameplaySuperweaponNuclear, "gameplay.superweapon.nuclear", "gameplay.superweapon", "核弹生成时保留超级武器引用", ActiveWithData, false, true;
    GameplaySuperweaponPairSuspended, "gameplay.superweapon.pair_suspended", "gameplay.superweapon", "前置超武挂起时拒绝后置超武", Fixes, false, true;
    GameplaySuperweaponPairedSelection, "gameplay.superweapon.paired_selection", "gameplay.superweapon", "两阶段超武的已付费前置选择及取消", TypedData, false, true;
    GameplaySuperweaponParadropAircraft, "gameplay.superweapon.paradrop_aircraft", "gameplay.superweapon", "国家或阵营空投机选择", Ares, false, true;
    GameplaySuperweaponParadropComposition, "gameplay.superweapon.paradrop_composition", "gameplay.superweapon", "国家或阵营空投兵种和数量", Ares, false, true;
    GameplaySuperweaponProvider, "gameplay.superweapon.provider", "gameplay.superweapon", "建筑提供超武的授权在线与停用条件", TypedData, false, true;
    GameplaySuperweaponPsychicDominator, "gameplay.superweapon.psychic_dominator", "gameplay.superweapon", "心灵支配者实例效果处理", TypedData, false, true;
    GameplaySuperweaponRoomOption, "gameplay.superweapon.room_option", "gameplay.superweapon", "超武建筑受到房间选项限制", TypedData, false, true;
    GameplaySuperweaponSkipCloaked, "gameplay.superweapon.skip_cloaked", "gameplay.superweapon", "AI 使用离子炮或最佳集结点算法时排除隐形目标", Fixes, true, true;
    GameplaySuperweaponSuperweaponCharge, "gameplay.superweapon.superweapon_charge", "gameplay.superweapon", "超武充能状态关联的建筑动画槽", TypedData, false, true;
    GameplaySuperweaponSuperweaponDetection, "gameplay.superweapon.superweapon_detection", "gameplay.superweapon", "超武建成播报的类型编号", ActiveWithData, false, true;
    GameplaySuperweaponTargeting, "gameplay.superweapon.targeting", "gameplay.superweapon", "超武自动选点", TypedData, false, true;
    GameplaySuperweaponTeamIronCurtain, "gameplay.superweapon.team_iron_curtain", "gameplay.superweapon", "编队使用铁幕时的选型与目标", TypedData, false, true;
    GameplaySuperweaponUnitDelivery, "gameplay.superweapon.unit_delivery", "gameplay.superweapon", "单位投送配置可用性", TypedData, false, true;
    GameplayTriggerActions, "gameplay.trigger.actions", "gameplay.trigger", "附加触发动作的可用性及参数解析", TypedData, false, true;
    GameplayTriggerBuildingC4, "gameplay.trigger.building_c4", "gameplay.trigger", "使用炸药摧毁建筑后的阵营受袭事件", Fixes, false, true;
    GameplayTriggerDamaged, "gameplay.trigger.damaged", "gameplay.trigger", "受击时含无来源事件并补发攻击方和任意攻击事件", Ares, false, true;
    GameplayTriggerDestroyedByHouse, "gameplay.trigger.destroyed_by_house", "gameplay.trigger", "按击杀来源派发所属方摧毁事件", Ares, false, true;
    GameplayTriggerEvents, "gameplay.trigger.events", "gameplay.trigger", "附加触发事件的可用性", TypedData, false, true;
    GameplayTriggerHouseSelector, "gameplay.trigger.house_selector", "gameplay.trigger", "事件阵营选择器和无效值处理", TypedData, false, true;
    GameplayTriggerRandomWaypoint, "gameplay.trigger.random_waypoint", "gameplay.trigger", "随机路标音效的场景抽签", Ares, false, true;
    GameplayUiActionCursors, "gameplay.ui.action_cursors", "gameplay.ui", "按动作、武器与射程选择指针并判断雷达指令能否下达", Ares, false, true;
    GameplayUiBerserkStop, "gameplay.ui.berserk_stop", "gameplay.ui", "发出停止命令前排除狂暴单位", Ares, false, true;
    GameplayUiBuildingStatus, "gameplay.ui.building_status", "gameplay.ui", "建筑状态额外显示伪装和金钱标签", TypedData, false, false;
    GameplayUiBuildingTypeSelection, "gameplay.ui.building_type_selection", "gameplay.ui", "是否允许按类型选中建筑", Ares, false, true;
    GameplayUiCameoCapacity, "gameplay.ui.cameo_capacity", "gameplay.ui", "重建和恢复生产列表时统一应用图标容量约束", Ares, false, true;
    GameplayUiCameoFlash, "gameplay.ui.cameo_flash", "gameplay.ui", "按图标类型索引定位需要闪烁的生产按钮", Ares, false, false;
    GameplayUiCameoVeterancyByCategory, "gameplay.ui.cameo_veterancy_by_category", "gameplay.ui", "按初始老兵、海军和各类间谍老兵资格选择替代图标", Ares, false, false;
    GameplayUiCameoVeterancyCountryNaval, "gameplay.ui.cameo_veterancy_country_naval", "gameplay.ui", "海军只认国家初始老兵且不继承战车工厂老兵标志", Fixes, false, false;
    GameplayUiCampaignMenu, "gameplay.ui.campaign_menu", "gameplay.ui", "按 UIMD 定制战役菜单按钮或列表", Ares, false, true;
    GameplayUiCancelArmedSuperweapon, "gameplay.ui.cancel_armed_superweapon", "gameplay.ui", "切换编组或侧栏选择时取消待释放的超武", Fixes, false, true;
    GameplayUiCountryListOrder, "gameplay.ui.country_list_order", "gameplay.ui", "国家列表排序权重", Ares, false, true;
    GameplayUiCountryStatus, "gameplay.ui.country_status", "gameplay.ui", "国家状态提示标签", Ares, false, false;
    GameplayUiDeactivatedActions, "gameplay.ui.deactivated_actions", "gameplay.ui", "断电单位禁止移动指令", Ares, false, true;
    GameplayUiDeactivatedReceivers, "gameplay.ui.deactivated_receivers", "gameplay.ui", "编队、排队命令和选择计数统一排除停机单位", Ares, false, true;
    GameplayUiEmpDeploy, "gameplay.ui.emp_deploy", "gameplay.ui", "受电磁脉冲的展开单位拒绝点击自身展开", Ares, false, true;
    GameplayUiEnemyTooltip, "gameplay.ui.enemy_tooltip", "gameplay.ui", "对非己方单位使用敌方提示规则", Ares, false, false;
    GameplayUiExcludeDeployCounterpart, "gameplay.ui.exclude_deploy_counterpart", "gameplay.ui", "按类型选择时排除展开或收起的对应物", ExcludeDeploy, true, true;
    GameplayUiFpsCounter, "gameplay.ui.fps_counter", "gameplay.ui", "启用帧率计数时持续刷新静止画面", Ares, false, false;
    GameplayUiGuardAuthority, "gameplay.ui.guard_authority", "gameplay.ui", "区域警戒检查本地控制权限", Ares, false, true;
    GameplayUiHotkeyCatalog, "gameplay.ui.hotkey_catalog", "gameplay.ui", "仅显示本局开放的专项快捷键", Ares, false, true;
    GameplayUiHotkeyRelease, "gameplay.ui.hotkey_release", "gameplay.ui", "界面拦截输入时仍处理按键释放并解除持续滚屏", Fixes, false, true;
    GameplayUiInfiltrationCursors, "gameplay.ui.infiltration_cursors", "gameplay.ui", "按渗透动作选择指针并判断雷达渗透指令能否下达", Ares, false, true;
    GameplayUiMinerGuard, "gameplay.ui.miner_guard", "gameplay.ui", "禁止向不可控制的矿车下达警戒", Fixes, false, true;
    GameplayUiOrganicRepair, "gameplay.ui.organic_repair", "gameplay.ui", "按有机属性区分步兵、载具治疗和焊接指针", Ares, false, true;
    GameplayUiProductionIcon, "gameplay.ui.production_icon", "gameplay.ui", "建筑被毁时清理生产标记", Ares, false, true;
    GameplayUiProductionPrediction, "gameplay.ui.production_prediction", "gameplay.ui", "预测生产进度时按类别和海军属性分组", Ares, false, true;
    GameplayUiRubbleRepair, "gameplay.ui.rubble_repair", "gameplay.ui", "工程师可修复废墟时显示修复指针", Ares, false, true;
    GameplayUiSelfDetonation, "gameplay.ui.self_detonation", "gameplay.ui", "狂暴或传送状态仍可按自身引爆规则判断点击", Ares, false, true;
    GameplayUiSelfGuard, "gameplay.ui.self_guard", "gameplay.ui", "医疗兵能否对自己使用区域警戒", Ares, false, true;
    GameplayUiSpawnSelection, "gameplay.ui.spawn_selection", "gameplay.ui", "子机不可单独选中", Fixes, false, true;
    GameplayUiSuperweaponCursors, "gameplay.ui.superweapon_cursors", "gameplay.ui", "按已选超武选择指针并判断雷达发射指令能否下达", TypedData, false, true;
    GameplayUiSuperweaponHotkey, "gameplay.ui.superweapon_hotkey", "gameplay.ui", "超武快捷键检查拒绝理由并触发相应反馈", TypedData, false, true;
    GameplayUiSuperweaponMessages, "gameplay.ui.superweapon_messages", "gameplay.ui", "显示超武触发时的自定义战场消息", TypedData, false, false;
    GameplayUiSuperweaponStatus, "gameplay.ui.superweapon_status", "gameplay.ui", "超武图标可见性与侧栏、快捷键发射条件", TypedData, false, true;
    GameplayUiSuperweaponTimer, "gameplay.ui.superweapon_timer", "gameplay.ui", "按持有者和可见性条件过滤超武计时器", TypedData, false, false;
    GameplayUiTriggerMessageSide, "gameplay.ui.trigger_message_side", "gameplay.ui", "按场景阵营选用触发消息样式", ActiveWithData, false, false;
    GameplayUiTurretTooltip, "gameplay.ui.turret_tooltip", "gameplay.ui", "显示武器或多功能步兵车炮塔的专用说明", Ares, false, false;
    GameplayUiTypeSelectionGroup, "gameplay.ui.type_selection_group", "gameplay.ui", "同类选择按 GroupAs 分组键匹配", ActiveWithData, true, true;
    MotionNavigationAirDeploy, "motion.navigation.air_deploy", "motion.navigation", "空中单位部署与着陆限制", Ares, false, true;
    MotionNavigationBib, "motion.navigation.bib", "motion.navigation", "仅友军单位可通过建筑前沿", Ares, false, true;
    MotionNavigationCellArrival, "motion.navigation.cell_arrival", "motion.navigation", "载具抵达时触发合并与碾压伤害", TypedData, false, true;
    MotionNavigationCellEffects, "motion.navigation.cell_effects", "motion.navigation", "单位进格时触发矿物伤害和猎杀者攻击", TypedData, false, true;
    MotionNavigationChronoOverlap, "motion.navigation.chrono_overlap", "motion.navigation", "传送时的同格对象遍历", Ares, false, true;
    MotionNavigationChronoSelf, "motion.navigation.chrono_self", "motion.navigation", "传送复核无敌阻挡时忽略自身", Ares, false, true;
    MotionNavigationChronoWater, "motion.navigation.chrono_water", "motion.navigation", "水上落点的浮空和两栖生存条件", Ares, false, true;
    MotionNavigationCrushAggression, "motion.navigation.crush_aggression", "motion.navigation", "全向碾压单位是否主动接近目标", TypedData, false, true;
    MotionNavigationDeployDefaultFacing, "motion.navigation.deploy_default_facing", "motion.navigation", "读取单位默认部署朝向", ActiveWithData, false, true;
    MotionNavigationDeployFacing, "motion.navigation.deploy_facing", "motion.navigation", "自定义部署朝向和任意朝向设置", Phobos, false, true;
    MotionNavigationDeployTerrain, "motion.navigation.deploy_terrain", "motion.navigation", "简单部署禁止地表", Phobos, false, true;
    MotionNavigationDig, "motion.navigation.dig", "motion.navigation", "钻地时的音效与模拟动画", TypedData, false, true;
    MotionNavigationDigDestination, "motion.navigation.dig_destination", "motion.navigation", "钻地前校验目的地", TypedData, false, true;
    MotionNavigationDriverlessScatter, "motion.navigation.driverless_scatter", "motion.navigation", "无驾驶员载具禁止散开", TypedData, false, true;
    MotionNavigationDropPod, "motion.navigation.drop_pod", "motion.navigation", "空降舱回到专用移动流程", Ares, false, true;
    MotionNavigationFirestorm, "motion.navigation.firestorm", "motion.navigation", "火风暴墙激活时不可通过", Ares, false, true;
    MotionNavigationFreeze, "motion.navigation.freeze", "motion.navigation", "冻结状态阻止移动和转向", Kratos, false, true;
    MotionNavigationHunterSeeker, "motion.navigation.hunter_seeker", "motion.navigation", "猎杀者起降追踪与高度控制", Ares, false, true;
    MotionNavigationHunterSeekerClimb, "motion.navigation.hunter_seeker_climb", "motion.navigation", "猎杀者爬升参数", TypedData, false, true;
    MotionNavigationInfantryWater, "motion.navigation.infantry_water", "motion.navigation", "步兵在水面的动作与阶段时钟", Fixes, false, true;
    MotionNavigationLiftMove, "motion.navigation.lift_move", "motion.navigation", "磁力悬挂时的移动声音状态", Fixes, false, true;
    MotionNavigationLiftSpeed, "motion.navigation.lift_speed", "motion.navigation", "吊起单位时采用对象速度", Fixes, false, true;
    MotionNavigationNavalRally, "motion.navigation.naval_rally", "motion.navigation", "船厂集结格必须为水面", Fixes, false, true;
    MotionNavigationOfflineScatter, "motion.navigation.offline_scatter", "motion.navigation", "断电步兵禁止散开", TypedData, false, true;
    MotionNavigationParachute, "motion.navigation.parachute", "motion.navigation", "车辆的下降伞动画和绑定", NPatch, false, true;
    MotionNavigationParachuteFall, "motion.navigation.parachute_fall", "motion.navigation", "降落伞和自由落体的速度上限", TypedData, false, true;
    MotionNavigationParachuteHouse, "motion.navigation.parachute_house", "motion.navigation", "按国家和阵营选伞并回退", Ares, false, true;
    MotionNavigationParachuteType, "motion.navigation.parachute_type", "motion.navigation", "按单位类型覆盖下降伞", Ares, false, true;
    MotionNavigationPassableBuilding, "motion.navigation.passable_building", "motion.navigation", "建筑允许穿过时放行并避免驱赶步兵", Ares, false, true;
    MotionNavigationProneSpeed, "motion.navigation.prone_speed", "motion.navigation", "获取步兵匍匐速度倍率", Phobos, false, true;
    MotionNavigationTeleportPower, "motion.navigation.teleport_power", "motion.navigation", "断电或失去动力时拒绝瞬移", TypedData, false, true;
    MotionNavigationTeleportReset, "motion.navigation.teleport_reset", "motion.navigation", "步兵离场时重置瞬移状态", Ares, false, true;
    MotionNavigationTurretRate, "motion.navigation.turret_rate", "motion.navigation", "载具和飞机使用副朝向转速", Ares, false, true;
    MotionNavigationTypeFallRate, "motion.navigation.type_fall_rate", "motion.navigation", "各类型的降落速度步长和上限", Ares, false, true;
    MotionNavigationWarpInOrders, "motion.navigation.warp_in_orders", "motion.navigation", "跃入期间对物体与地格统一限制命令", Fixes, false, true;
    PresentationAssetsAircraftLight, "presentation.assets.aircraft_light", "presentation.assets", "飞机按高度调整附加光照", Phobos, false, false;
    PresentationAssetsAirstrikeColor, "presentation.assets.airstrike_color", "presentation.assets", "空袭标记与连线颜色", Phobos, false, false;
    PresentationAssetsAirstrikeMarker, "presentation.assets.airstrike_marker", "presentation.assets", "采集非建筑及建筑上的空袭目标标记归属", Phobos, false, false;
    PresentationAssetsAlphaShape, "presentation.assets.alpha_shape", "presentation.assets", "动画透明形状跟随坐标刷新", Ares, false, false;
    PresentationAssetsAnimationUpdate, "presentation.assets.animation_update", "presentation.assets", "并行动画快路径需回退的透明形状与尾迹等行为", Ares, false, true;
    PresentationAssetsBeacon, "presentation.assets.beacon", "presentation.assets", "选择阵营信标美术资源", Ares, false, false;
    PresentationAssetsBeamColor, "presentation.assets.beam_color", "presentation.assets", "武器指定辐射和时空光束颜色", Ares, false, false;
    PresentationAssetsBeamMuzzle, "presentation.assets.beam_muzzle", "presentation.assets", "按实际武器槽计算射线起点", EitherMuzzle, true, false;
    PresentationAssetsBombIcon, "presentation.assets.bomb_icon", "presentation.assets", "使用炸弹计时选择图标帧", TypedData, false, false;
    PresentationAssetsBuildingPalette, "presentation.assets.building_palette", "presentation.assets", "建筑使用独立调色板名和后缀", Ares, false, false;
    PresentationAssetsCameoImages, "presentation.assets.cameo_images", "presentation.assets", "普通、替代和超武图标使用自定义图像及调色板", Ares, false, false;
    PresentationAssetsCloakedControlRing, "presentation.assets.cloaked_control_ring", "presentation.assets", "隐形单位不绘制心灵控制环", Fixes, false, false;
    PresentationAssetsCountryFlag, "presentation.assets.country_flag", "presentation.assets", "国家旗帜路径与表面读取", Ares, false, false;
    PresentationAssetsCurtainTint, "presentation.assets.curtain_tint", "presentation.assets", "区分铁幕与力场护盾的状态染色", Phobos, false, false;
    PresentationAssetsDeathAnimation, "presentation.assets.death_animation", "presentation.assets", "摧毁动画按车身炮塔朝向和随机规则生成并记录归属", Phobos, false, true;
    PresentationAssetsDeathRemap, "presentation.assets.death_remap", "presentation.assets", "爆炸动画按归属着色", Ares, false, true;
    PresentationAssetsDeployLight, "presentation.assets.deploy_light", "presentation.assets", "按部署动画所属单位继承光照和染色", Phobos, false, false;
    PresentationAssetsDeployVisibility, "presentation.assets.deploy_visibility", "presentation.assets", "部署动画期间按类型保留单位可见性", Phobos, false, false;
    PresentationAssetsDialogBackground, "presentation.assets.dialog_background", "presentation.assets", "按阵营加载对话框背景", Ares, false, false;
    PresentationAssetsDigitalDisplay, "presentation.assets.digital_display", "presentation.assets", "预载数字显示资源并采集及绘制单位数值", Phobos, false, false;
    PresentationAssetsDisguiseTint, "presentation.assets.disguise_tint", "presentation.assets", "伪装单位使用伪装外观时抑制本体染色", Phobos, false, false;
    PresentationAssetsGather, "presentation.assets.gather", "presentation.assets", "按采集资源种类选择并预载矿车采集动画", Phobos, false, false;
    PresentationAssetsGraphicalText, "presentation.assets.graphical_text", "presentation.assets", "阵营图形文字贴图和色盘", Ares, false, false;
    PresentationAssetsHarvestEmp, "presentation.assets.harvest_emp", "presentation.assets", "受电磁脉冲时隐藏采集动画", Ares, false, false;
    PresentationAssetsHdTypeFallback, "presentation.assets.hd_type_fallback", "presentation.assets", "高清载具图像缺少映射时回退到类型名", Ares, false, false;
    PresentationAssetsHealthBarVisibility, "presentation.assets.health_bar_visibility", "presentation.assets", "单位血条和数字读数采用扩展可见性判断", Ares, false, false;
    PresentationAssetsInactiveDimming, "presentation.assets.inactive_dimming", "presentation.assets", "采集操作员和停机状态并压暗不可运行单位", Ares, false, false;
    PresentationAssetsInfantryDeath, "presentation.assets.infantry_death", "presentation.assets", "弹头指定步兵死亡动画", Ares, false, true;
    PresentationAssetsInsignia, "presentation.assets.insignia", "presentation.assets", "加载并绘制自定义军衔徽章及可见性规则", Phobos, false, false;
    PresentationAssetsInsigniaByRank, "presentation.assets.insignia_by_rank", "presentation.assets", "从对象类型按军衔加载徽章图像", TypedData, false, false;
    PresentationAssetsInvulnerabilityFlash, "presentation.assets.invulnerability_flash", "presentation.assets", "无敌命中闪光", Ares, false, false;
    PresentationAssetsJumpjetLight, "presentation.assets.jumpjet_light", "presentation.assets", "跳跃喷气移动体按高度和地形计算附加光照", Phobos, false, false;
    PresentationAssetsLaserSingleColor, "presentation.assets.laser_single_color", "presentation.assets", "激光使用单一颜色", Phobos, false, false;
    PresentationAssetsLaserThickness, "presentation.assets.laser_thickness", "presentation.assets", "武器激光宽度和光棱增援加粗", Ares, false, false;
    PresentationAssetsLaserTracking, "presentation.assets.laser_tracking", "presentation.assets", "受载单位激光追踪外层载具", Fixes, false, false;
    PresentationAssetsMindControlPips, "presentation.assets.mind_control_pips", "presentation.assets", "按武器伤害确定心灵控制状态格上限", Ares, false, false;
    PresentationAssetsOutcomeBanner, "presentation.assets.outcome_banner", "presentation.assets", "使用阵营独立的胜负横幅", Ares, false, false;
    PresentationAssetsOverlayRadar, "presentation.assets.overlay_radar", "presentation.assets", "覆盖物雷达颜色允许按显式颜色覆盖", Ares, false, false;
    PresentationAssetsPassengerCaptureLinks, "presentation.assets.passenger_capture_links", "presentation.assets", "控制连线从外层载具绘制并包含受载成员", Fixes, false, false;
    PresentationAssetsPassengerPips, "presentation.assets.passenger_pips", "presentation.assets", "按乘客状态格规则确定帧、间距和绘制分支", Ares, false, false;
    PresentationAssetsPipLayout, "presentation.assets.pip_layout", "presentation.assets", "使用建筑和单位分开的弹药与通用状态格布局", Phobos, false, false;
    PresentationAssetsPlacementGhost, "presentation.assets.placement_ghost", "presentation.assets", "绘制建筑摆放预览虚影", Phobos, false, false;
    PresentationAssetsPlacementGrid, "presentation.assets.placement_grid", "presentation.assets", "使用建筑摆放网格透明度", Phobos, false, false;
    PresentationAssetsProjectileFrames, "presentation.assets.projectile_frames", "presentation.assets", "按弹体图像和方向选择动画帧", TypedData, false, true;
    PresentationAssetsRadialBuilding, "presentation.assets.radial_building", "presentation.assets", "建造预览和已放置建筑支持半径覆盖及传感器视野圈", Ares, false, false;
    PresentationAssetsRadialMobile, "presentation.assets.radial_mobile", "presentation.assets", "已启用的移动单位绘制半径圈", Ares, false, false;
    PresentationAssetsRadialSensorFallback, "presentation.assets.radial_sensor_fallback", "presentation.assets", "无显式半径时传感器阵列跳过隐形半径并尝试武器射程", Fixes, false, false;
    PresentationAssetsRepairWrench, "presentation.assets.repair_wrench", "presentation.assets", "按维修、传送和所属方条件决定扳手图标是否显示", TypedData, false, false;
    PresentationAssetsResetCameraShake, "presentation.assets.reset_camera_shake", "presentation.assets", "切换场景或还原对局时重置残余镜头震动", Fixes, false, true;
    PresentationAssetsShpFacings, "presentation.assets.shp_facings", "presentation.assets", "按扩展车身朝向布局选择 SHP 帧和炮塔起始帧", Ares, false, true;
    PresentationAssetsShpVehicleShadow, "presentation.assets.shp_vehicle_shadow", "presentation.assets", "SHP 载具伪装时的炮塔及独立阴影绘制", Ares, false, false;
    PresentationAssetsShpWaterImage, "presentation.assets.shp_water_image", "presentation.assets", "加载并切换涉水单位的 WaterImage", Ares, false, false;
    PresentationAssetsSidebarSide, "presentation.assets.sidebar_side", "presentation.assets", "以场景阵营选择并预载侧栏资源", Ares, false, false;
    PresentationAssetsSidebarTheme, "presentation.assets.sidebar_theme", "presentation.assets", "选择阵营定制侧栏样式及资源", Ares, false, false;
    PresentationAssetsSpawnRemap, "presentation.assets.spawn_remap", "presentation.assets", "爆炸动画生成单位或步兵时按归属着色", Phobos, false, true;
    PresentationAssetsStatusMarkers, "presentation.assets.status_markers", "presentation.assets", "维修、断电、炸弹图标帧选择，同一标志还控制军衔与火风暴墙血条", TypedData, false, false;
    PresentationAssetsStatusTexts, "presentation.assets.status_texts", "presentation.assets", "载入自定义界面状态文本", Ares, false, false;
    PresentationAssetsTechnoTint, "presentation.assets.techno_tint", "presentation.assets", "统一计算 SHP 和体素单位的状态染色", Phobos, false, false;
    PresentationAssetsTooltipColor, "presentation.assets.tooltip_color", "presentation.assets", "按阵营选取提示颜色", Ares, false, false;
    PresentationAssetsVoxelImageSwap, "presentation.assets.voxel_image_swap", "presentation.assets", "按 Art.ImageSwap 选择对象的体素资源 ID", Phobos, false, false;
    PresentationAssetsVoxelTurretSlots, "presentation.assets.voxel_turret_slots", "presentation.assets", "按扩展炮塔槽校验模型并确定模拟使用的车体尺寸", TypedData, false, true;
    PresentationAssetsVoxelWaterImage, "presentation.assets.voxel_water_image", "presentation.assets", "预载载具和卸货模型的水中外观", Ares, false, false;
    PresentationAssetsWake, "presentation.assets.wake", "presentation.assets", "按单位类型选择、预载并生成常规、缠绕和沉没尾迹动画实体", Phobos, false, true;
    PresentationAssetsWeederEligibility, "presentation.assets.weeder_eligibility", "presentation.assets", "除草建筑状态格的对象准入条件", Ares, false, false;
    PresentationAssetsWeederPips, "presentation.assets.weeder_pips", "presentation.assets", "除草建筑状态格的储存与显示条件", Phobos, false, false;
    PresentationAudioActivation, "presentation.audio.activation", "presentation.audio", "单位放置期间抑制启用和停用音效", Ares, false, false;
    PresentationAudioAirstrikeDesignator, "presentation.audio.airstrike_designator", "presentation.audio", "按指示器和指定者选择空袭语音", TypedData, false, false;
    PresentationAudioAttackVoice, "presentation.audio.attack_voice", "presentation.audio", "按武器选择治疗和攻击语音", Ares, false, false;
    PresentationAudioCloak, "presentation.audio.cloak", "presentation.audio", "显形和隐形音效选择", Ares, false, false;
    PresentationAudioControlRelease, "presentation.audio.control_release", "presentation.audio", "精神控制解除音效限有关阵营接收", Fixes, false, false;
    PresentationAudioCountryTaunt, "presentation.audio.country_taunt", "presentation.audio", "国家挑衅音频模板", Ares, false, false;
    PresentationAudioDeathOverride, "presentation.audio.death_override", "presentation.audio", "弹头覆盖单位死亡语音与音效", Ares, false, true;
    PresentationAudioEvaSide, "presentation.audio.eva_side", "presentation.audio", "选择阵营语音包和扩展阵营语音索引", TypedData, false, false;
    PresentationAudioGate, "presentation.audio.gate", "presentation.audio", "开门关门时的音效", TypedData, false, false;
    PresentationAudioLiftCrash, "presentation.audio.lift_crash", "presentation.audio", "磁力坠落时抑制普通坠机语音音效", Fixes, false, false;
    PresentationAudioPromotionEva, "presentation.audio.promotion_eva", "presentation.audio", "按单位类型选择晋升播报", Ares, false, false;
    PresentationAudioSuperweaponEva, "presentation.audio.superweapon_eva", "presentation.audio", "超武告警、费用不足和发射使用自定义语音规则，同一标志也控制建筑落位音", TypedData, false, false;
    WorldSpatialHiddenOccupation, "world.spatial.hidden_occupation", "world.spatial", "隐藏占用计数减少时防止下溢", TypedData, false, true;
    WorldSpatialLargeMapDistance, "world.spatial.large_map_distance", "world.spatial", "大地图距离计算防溢出", Ares, false, true;
    WorldSpatialOccupationPlane, "world.spatial.occupation_plane", "world.spatial", "记录并释放地面或桥面占用层", TypedData, false, true;
    WorldSpatialSensorArray, "world.spatial.sensor_array", "world.spatial", "建筑启停更新传感覆盖", ActiveWithData, false, true;
    WorldSpatialSensorDeposit, "world.spatial.sensor_deposit", "world.spatial", "记录实际传感覆盖避免重复加减", Fixes, false, true;
    WorldSpatialWallList, "world.spatial.wall_list", "world.spatial", "按墙体清单识别阻挡射线的墙体", NPatch, false, true;
    WorldSpatialWallOverlay, "world.spatial.wall_overlay", "world.spatial", "按覆盖物属性识别阻挡射线的墙体", TypedData, false, true;
    WorldTerrainCliffCollapse, "world.terrain.cliff_collapse", "world.terrain", "磁轨炮命中地形时触发悬崖倒塌", Ares, false, true;
    WorldTerrainIgnition, "world.terrain.ignition", "world.terrain", "地形物着火和死亡时清理循环动画", Ares, false, true;
    WorldTerrainLogic, "world.terrain.logic", "world.terrain", "地形物恢复后加入逻辑列表", TypedData, false, true;
    WorldTerrainOreMutation, "world.terrain.ore_mutation", "world.terrain", "读取地图的矿物致死突变规则", Ares, false, true;
    WorldVisibilityFirestormFrames, "world.visibility.firestorm_frames", "world.visibility", "围墙连接帧和迷雾中的建筑快照", TypedData, false, true;
    WorldVisibilityFogReset, "world.visibility.fog_reset", "world.visibility", "重置视野时重建未探索对象的迷雾状态", Fixes, false, true;
    WorldVisibilitySpotlight, "world.visibility.spotlight", "world.visibility", "探照灯对象、扫描和地图事件", ActiveWithData, false, true;
    WorldVisibilitySpySatellite, "world.visibility.spy_satellite", "world.visibility", "雷达干扰和电磁脉冲停用间谍卫星", Ares, false, true;
}
