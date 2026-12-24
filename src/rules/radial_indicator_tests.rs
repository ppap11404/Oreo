//! Production layered readers consume original type/default histories.
use super::ini_parser::IniFile;
use super::object_type::{ObjectCategory, ObjectType};
use super::ruleset::RuleSet;

/// Ares GetRangeOfRadial_LargeGap (1004D170, hook 0x4566D5): the int
/// TechnoTypeExt radius, where stock keeps the low byte (128 reads -128).
#[test]
fn ares_gap_radius_keeps_the_whole_int() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let ini = IniFile::from_str("[GAP]\nGapGenerator=yes\nGapRadiusInCells=128\n");
    let object =
        ObjectType::from_ini_section("GAP", ini.section_or_empty("GAP"), ObjectCategory::Building);
    assert_eq!(object.gap_radius_in_cells, 128);
    assert_eq!(object.building_sensor_range(false, None, true, false), 128);
}

/// NPATCH (NPExt bug-fix changelog item 53, issue #2930): the ring radius no
/// longer consults `SensorArray=`. A `SensorArray=yes` building keeps the
/// normal weapon-range radius instead of drawing `CloakRadiusInCells=`, while
/// a cloak generator's arm stays native.
#[test]
fn npatch_sensor_array_ring_uses_the_weapon_range_not_the_cloak_radius() {
    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[BuildingTypes]\n0=SENS\n1=CLAK\n\
         [SENS]\nSensorArray=yes\nCloakRadiusInCells=11\n\
         [CLAK]\nCloakGenerator=yes\nCloakRadiusInCells=11\n",
    ))
    .unwrap();
    let sensor = rules.object("SENS").unwrap();
    assert!(sensor.sensor_array && !sensor.cloak_generator);
    // Stock's SensorArray arm returns 11; NPatch falls through to the
    // weapon-range radius, 800/256.
    assert_eq!(sensor.building_sensor_range(false, Some(800), false, false), 11);
    assert_eq!(sensor.building_sensor_range(false, Some(800), false, true), 3);
    assert_eq!(sensor.building_sensor_range(true, Some(800), false, true), 3);
    assert_eq!(sensor.building_sensor_range(false, None, false, true), 0);
    // The cloak-generator arm is unchanged: still CloakRadiusInCells.
    let cloak = rules.object("CLAK").unwrap();
    assert!(cloak.cloak_generator && !cloak.sensor_array);
    assert_eq!(cloak.building_sensor_range(false, Some(800), false, true), 11);
}
