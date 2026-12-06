//! Ares's INI syntax, which a thread that reads the Ares way loads with
//! (`ares_switch::ares_way`): each test opens that scope first.
use super::super::IniFile;

fn physical(ini: &IniFile, ordinal: usize) -> Vec<(&str, &str)> {
    ini.sections[ordinal].physical_entries().collect()
}

#[test]
fn fresh_load_renames_plus_keys_and_lists_a_repeated_key_last() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let ini = IniFile::from_str("[BuildingTypes]\n+=GAPOWR\n+=GACNST\n[General]\nA=1\nB=2\nA=3\n");
    assert_eq!(
        physical(&ini, 0),
        [("var_0", "GAPOWR"), ("var_1", "GACNST")]
    );
    // INIClass_Parse_Override deletes the first A; the later entry is last.
    assert_eq!(physical(&ini, 1), [("B", "2"), ("A", "3")]);
    assert_eq!(ini.section("General").unwrap().get_for_test("A"), Some("3"));
}

#[test]
fn fresh_inheritance_keeps_base_keys_and_child_overrides_in_one_section() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let ini = IniFile::from_str(
        "[Base]\nImage=ParentBALL\nROT=12\n[Child]:[Base]\nImage=ChildBALL\n[Grandchild]:[Child]\n",
    );
    let inherited = [("ROT", "12"), ("Image", "ChildBALL")];

    assert_eq!(ini.section_names(), ["Base", "Child", "Grandchild"]);
    assert_eq!(physical(&ini, 1), inherited);
    assert_eq!(physical(&ini, 2), inherited);
    let child = ini.section("Child").unwrap();
    assert_eq!(child.get_for_test("ROT"), Some("12"));
    assert_eq!(child.get_for_test("Image"), Some("ChildBALL"));
}
