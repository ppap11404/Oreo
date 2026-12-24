//! Ares3.0 ListContainsAll10008370 controls and planner integration.

use super::*;
use crate::rules::ini_parser::IniFile;

#[test]
fn generic_stock_groups_replace_ai_families_and_ignore_alternates() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[BuildingTypes]\n0=MEMBER\n1=AI_POWER\n2=ALTERNATE\n3=Q\n\
         [AI]\nBuildPower=AI_POWER\n\
         [General]\nPrerequisitePower=MEMBER\nPrerequisitePowerAlternate=ALTERNATE\n\
         [Q]\nPrerequisite=POWER\n",
    ))
    .unwrap();
    let candidate = rules.object("Q").unwrap();
    for (name, expected) in [("MEMBER", true), ("AI_POWER", false), ("ALTERNATE", false)] {
        assert_eq!(
            prerequisites_satisfied(candidate, &[rules.object(name).unwrap()], &rules),
            expected,
            "{name}"
        );
    }
}
