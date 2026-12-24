//! Original scalar voice readers, fixed catalog and reached Rules passes.
//! Source: input_oracle/unit_voice_playback.py's --slave-miner-pack-voice
//! mode and input_oracle/slave_miner_pack_voice.{json,meta.json}.

use super::ini_parser::IniFile;
use super::process_owner::{NativeRulesProcessOwner, NativeScenarioRulesPrefix};
use super::ruleset::RuleSet;
use super::sound_ini::SoundRegistry;
use serde_json::Value;
use std::sync::Arc;

fn section(name: &str, keys: &Value) -> String {
    let mut text = format!("[{name}]\n");
    for (key, value) in keys.as_object().unwrap() {
        text.push_str(&format!("{key}={}\n", value.as_str().unwrap()));
    }
    text
}

fn sounds(corpus: &Value) -> SoundRegistry {
    let mut text = String::new();
    for (name, keys) in corpus["sound_registry"]["selected"].as_object().unwrap() {
        text.push_str(&section(name, keys));
    }
    SoundRegistry::from_ini(&IniFile::from_str(&text))
}

pub fn control_rules(corpus: &Value, input: &Value) -> RuleSet {
    let mut text = String::from("[BuildingTypes]\n0=YAREFN\n[YAREFN]\nStrength=2000\n");
    for (field, key) in [
        ("voice_deploy", "VoiceDeploy"),
        ("voice_harvest", "VoiceHarvest"),
    ] {
        if let Some(name) = input[field].as_str() {
            text.push_str(&format!("{key}={name}\n"));
        }
    }
    for (field, key) in [
        ("resource_gatherer", "ResourceGatherer"),
        ("resource_destination", "ResourceDestination"),
    ] {
        text.push_str(&format!(
            "{key}={}\n",
            if input[field].as_bool().unwrap() {
                "yes"
            } else {
                "no"
            }
        ));
    }
    let mut owner = NativeRulesProcessOwner::from_cold_start_sources(
        IniFile::from_str(&text),
        None,
        IniFile::from_str(""),
        Arc::new(sounds(corpus)),
        Default::default(),
    )
    .unwrap();
    owner
        .load_scenario(
            NativeScenarioRulesPrefix::NonCampaign(None),
            &IniFile::from_str(""),
        )
        .unwrap()
        .into_parts()
        .0
}
