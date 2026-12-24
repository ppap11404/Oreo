//! Executed original EBolt geometry/Main continuation and packed-surface pixels.
//! Each geometry comparison starts at a recorded native draw boundary; app
//! registry tests separately own lifetime, reverse traversal and scene clearing.

#[test]
fn bolt_random_range_ini_defaults_units_and_limits() {
    use crate::rules::ini_parser::IniSection;
    use crate::rules::weapon_type::WeaponType;

    let read = |laser, value: Option<&str>| {
        let mut section = IniSection::new("BoltProbe".into());
        section.set("DrawBoltAsLaser", if laser { "yes" } else { "no" });
        if let Some(value) = value {
            section.set("Bolt.RandomRange", value);
        }
        WeaponType::from_ini_section("BoltProbe", &section).bolt_random_range
    };
    let mut section = IniSection::new("BoltProbe".into());
    let beam = |s: &IniSection| WeaponType::from_ini_section("BoltProbe", s).beam_light;
    assert_eq!(beam(&section).radius, 150);
    section.set("Bolt.LightRadius", "2.25");
    section.set("Bolt.LightIntensity", "0");
    assert_eq!(beam(&section).radius, 225);
    assert_eq!(beam(&section).intensity, 0);
    section.set("Bolt.LightIntensity", "9.0");
    assert_eq!(beam(&section).intensity, 400);
    let spacing = |s: &IniSection| WeaponType::from_ini_section("BoltProbe", s).bolt_segment_length;
    assert_eq!(spacing(&section), 0);
    section.set("DrawBoltAsLaser", "yes");
    assert_eq!(spacing(&section), 14);
    section.set("Bolt.SegmentLength", "22");
    assert_eq!(spacing(&section), 22);
    section.set("Bolt.SegmentLength", "0");
    assert_eq!(spacing(&section), 0);
    assert_eq!(read(false, None), 100);
    assert_eq!(read(true, None), 130);
    assert_eq!(read(true, Some("100%")), 100);
    assert_eq!(read(false, Some("130%")), 130);
    assert_eq!(read(true, Some("1.5")), 150);
    assert_eq!(read(true, Some("0%")), 0);
    assert_eq!(read(true, Some("400%")), 300);
    for invalid in ["-0.2", "bad", "NaN", "inf"] {
        assert_eq!(read(true, Some(invalid)), 130);
    }
}
