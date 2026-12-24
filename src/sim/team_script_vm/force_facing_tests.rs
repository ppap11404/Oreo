//! Script42 and ILocomotion+4C field/timer results, executed by
//! tools/team_recruit_oracle.py --force-facing. Its moving answers are bounded
//! fixture inputs; movement-query parity belongs to the existing motion corpora.
use super::*;
use crate::rules::rule_policy::RulePolicy;

#[test]
fn retail_all01_facing_scripts_reach_the_shared_turn_owner() {
    let Some((_, assets)) = crate::rules::retail_ini_fixture::retail_assets() else {
        return;
    };
    let map =
        crate::map::map_file::MapFile::from_bytes(assets.get_ref("ALL01UMD.MAP").unwrap()).unwrap();
    let registry = crate::rules::team_ai_ini::TeamAiIniRegistry::load_retail(
        &assets,
        &map.ini,
        RulePolicy::stock_campaign(),
    )
    .unwrap();
    let scripts: Vec<_> = registry
        .scripts
        .iter()
        .filter(|script| script.actions.iter().any(|action| action.action_id == 42))
        .collect();
    assert!(!scripts.is_empty(), "ALL01 registers facing scripts");
    for ares_way in [false, true] {
        assert!(action_is_ported(42, ares_way));
    }
    // The actual authored octants go through the production script decoder,
    // and the caller compares a raw direction word rather than type ROT.
    assert!(
        scripts
            .iter()
            .flat_map(|script| &script.actions)
            .filter(|action| action.action_id == 42)
            .all(|action| (0..=7).contains(&action.argument))
    );
}
