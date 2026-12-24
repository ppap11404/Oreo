//! Original GuardSound66AE1C and VoiceSpecialAttack712CC5 reader results.
//! Expected lists and defaults come from the executed Area Guard corpus;
//! the fixture supplies its selected physical sections to the production
//! layer processor and fixed SOUNDMD resolver.

use super::ini_parser::IniFile;
use super::sound_ini::SoundRegistry;
use serde_json::Value;
fn sections_ini(sections: &Value) -> IniFile {
    let mut text = String::new();
    for (name, entries) in sections.as_object().unwrap() {
        text.push_str(&format!("[{name}]\n"));
        for (key, value) in entries.as_object().unwrap() {
            text.push_str(&format!("{key}={}\n", value.as_str().unwrap()));
        }
    }
    IniFile::from_str(&text)
}

pub fn catalog(corpus: &Value) -> SoundRegistry {
    SoundRegistry::from_ini(&sections_ini(
        &corpus["retail"]["sound_registry"]["selected"],
    ))
}

pub fn voice_overrides(case: &Value) -> IniFile {
    let mut text = String::new();
    if let Some(lists) = case["voice_lists"].as_object() {
        for (name, list) in lists {
            text.push_str(&format!(
                "[{name}]\nVoiceSpecialAttack={}\n",
                list.as_str().unwrap()
            ));
        }
    }
    IniFile::from_str(&text)
}
