//! Optional receipts for the offline studio. The registry is sampled *after*
//! Process, without replaying parsers, rebuilding a RuleSet or registering
//! additional reads with the Ares switches.
use super::{IniFile, RulesLayerKind, RulesPassProcessor, RulesTypeFamily};

#[derive(Default)]
pub struct PassTrace {
    passes: Vec<Receipt>,
}

struct Receipt {
    layer: &'static str,
    ini: IniFile,
    weapons: Vec<(String, [i32; 3])>,
}

pub struct PassField<'a> {
    pub layer: &'static str,
    pub text: Option<&'a str>,
    pub weapon_value: Option<i32>,
    pub duplicate_weapon_ids: bool,
}

impl PassTrace {
    pub(super) fn record_ini(
        &mut self,
        kind: RulesLayerKind,
        ini: &IniFile,
        processor: &RulesPassProcessor,
    ) {
        self.record(kind.label(), ini, processor);
    }

    pub(super) fn record(
        &mut self,
        layer: &'static str,
        ini: &IniFile,
        processor: &RulesPassProcessor,
    ) {
        let weapons = processor
            .families
            .get(&RulesTypeFamily::Weapon)
            .into_iter()
            .flatten()
            .map(|member| {
                let w = &member.weapon;
                (
                    member.native_stored_id.clone(),
                    [w.damage, w.speed, w.range_leptons],
                )
            })
            .collect();
        self.passes.push(Receipt {
            layer,
            ini: ini.clone(),
            weapons,
        });
    }

    pub fn field<'a>(&'a self, section: &str, key: &str) -> Vec<PassField<'a>> {
        let column = ["Damage", "Speed", "Range"]
            .iter()
            .position(|name| *name == key);
        self.passes
            .iter()
            .map(|pass| {
                let mut weapons = pass
                    .weapons
                    .iter()
                    .filter(|(name, _)| name.eq_ignore_ascii_case(section));
                let first = weapons.next();
                let duplicate_weapon_ids = weapons.next().is_some();
                PassField {
                    layer: pass.layer,
                    text: pass.ini.section(section).and_then(|s| s.peek_value(key)),
                    weapon_value: if duplicate_weapon_ids {
                        None
                    } else {
                        first.zip(column).map(|((_, v), i)| v[i])
                    },
                    duplicate_weapon_ids,
                }
            })
            .collect()
    }
}
