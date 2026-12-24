//! Original selector, charge arithmetic and FireAt rearm-copy comparisons.
//! Passenger/cargo caller integration belongs to the passenger-owner tests.
use super::*;
use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;
// The installed Ares SwitchGunner hook uses WeaponCount instead of eighteen.
// The installed Ares SwitchGunner hook uses WeaponCount instead of eighteen.
/// Ares `PassengerTurret` (TechnoClass_Update 1004B320, hook 0x6F9E50):
/// the current turret is the passenger count, capped by `TurretCount - 1`.
#[test]
fn ares_passenger_turret_follows_the_passenger_count() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[VehicleTypes]\n0=IFV\n[IFV]\nPassengers=5\nTurretCount=3\nPassengerTurret=yes\n",
    ))
    .unwrap();
    let object = rules.object("IFV").unwrap();
    let turret = |passengers: usize| {
        let mut entity = GameEntity::test_default(1, "IFV", "A", 1, 1);
        entity
            .passenger_role_mut_for_test()
            .ensure_hold()
            .set_passengers_for_test((10..10 + passengers as u64).collect());
        entity.update_passenger_turret(object);
        entity.current_turret_index()
    };
    assert_eq!((turret(0), turret(1), turret(4)), (0, 1, 2));
}
