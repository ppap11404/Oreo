//! Static rule provenance over the very same immutable image as project.index.
//! No launch, loose filesystem fallback, archive mount or script execution.
use super::*;
use content::Image;
use vera20k_core::map::map_file;
use vera20k_core::rules::capability;
use vera20k_core::rules::ini_parser::{
    IniFile,
    directives::{DirectiveOptions, include_identity, process_directives},
};
use vera20k_core::util::{
    ares_launch::{AresSetting, GAME_ARES_SETTING},
    ini_roots::IniRootConfig,
    mod_definition::ModDefinition,
};

/// Index the live registry for the existing engine.describe section/key lookup.
pub(super) fn catalog() -> Result<Value> {
    let Value::Array(entries) = capability::catalog() else {
        bail!("invalid capability registry");
    };
    let mut table = serde_json::Map::new();
    for entry in entries {
        let id = field(&entry, "id")?.to_owned();
        ensure!(table.insert(id, entry).is_none(), "duplicate capability ID");
    }
    Ok(Value::Object(table))
}

fn managed<'a>(image: &'a Image, name: &str) -> Option<(&'a str, &'a [u8])> {
    // Image::put forbids case aliases. Never resolve a project-supplied path
    // against the host, even if the manifest points outside the managed set.
    image
        .files
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(key, data)| (key.as_str(), data.as_ref()))
}

fn rules_name(image: &Image) -> Option<String> {
    let base = IniRootConfig::default();
    let config = if let Some((_, data)) = managed(image, "mod.ini") {
        if data.len() > 64 << 10 {
            return None;
        }
        ModDefinition::parse(&String::from_utf8_lossy(data))
            .ok()?
            .resources(&base)
            .ini
    } else {
        base
    };
    // A root outside the image may live in the installation. A managed
    // zero-byte winner is definitive: it shadows lower-priority providers.
    let roots = config
        .resolve(|name| managed(image, name).is_none_or(|(_, bytes)| !bytes.is_empty()))
        .ok()?;
    Some(roots.rules().to_owned())
}

#[derive(Default)]
struct Inputs {
    layers: Vec<(String, IniFile)>,
    order: Vec<Value>,
    gaps: Vec<Value>,
    rejected: bool,
    bytes: usize,
}

impl Inputs {
    fn gap(&mut self, path: &str, reason: &str) {
        self.gaps.push(json!({"path":path,"reason":reason}));
    }

    fn admit(&mut self, path: &str, size: usize) -> bool {
        // Bound the whole query, including repeated reads across roots. The
        // underlying directive reader separately bounds traversal depth/work.
        if size > (32 << 20) - self.bytes {
            self.gap(path, "query-byte-limit");
            return false;
        }
        self.bytes += size;
        true
    }

    fn root(&mut self, image: &Image, name: &str, kind: &str) {
        if self.rejected {
            return;
        }
        let Some((path, raw)) = managed(image, name) else {
            self.gap(name, "outside-managed-image");
            return;
        };
        if !self.admit(path, raw.len()) {
            return;
        }
        // Use the core physical reader. Preserve byte syntax, line numbers and
        // fresh-load EOF handling; never use the text editor's UTF-8 conversion.
        // Loose maps can be MIX containers under a .map/.mpr/.yrm name.
        // Match the game's map-member selection before expanding directives.
        let is_map = kind == "map";
        let parsed = if is_map {
            map_file::ini_from_file_bytes(raw.into()).ok()
        } else {
            IniFile::from_bytes(raw).ok()
        };
        let Some(ini) = parsed else {
            self.rejected = true;
            self.gap(path, "ini-parse-error");
            return;
        };
        let wrapped = is_map && map_file::is_mix_header(raw);
        if !wrapped && !raw.is_empty() && !raw.ends_with(b"\n") {
            self.gap(path, "unterminated-line-not-loaded");
        }
        self.order.push(json!({"path":path, "kind":kind}));
        let options = DirectiveOptions::production();
        let expanded = process_directives(
            ini,
            path,
            |reference| {
                let logical = include_identity(reference);
                let Some((child, bytes)) = managed(image, &logical) else {
                    self.gap(&logical, "unresolved-include");
                    return Ok(None);
                };
                if !child.to_ascii_lowercase().ends_with(".ini") {
                    self.gap(child, "non-ini-include");
                    return Ok(None);
                }
                if !self.admit(child, bytes.len()) {
                    return Err("capability query byte limit".to_owned());
                }
                // The core retains source locations and the physical read order.
                // Do not re-parse the child or pass it again as an extra layer.
                self.order
                    .push(json!({"path":child,"kind":"include","reference":reference}));
                Ok(Some(bytes.to_vec()))
            },
            options,
        );
        match expanded {
            Err(_) => {
                self.rejected = true;
                self.gap(path, "directive-error");
            }
            Ok(document) => {
                if !document.diagnostics.is_empty() {
                    self.gap(path, "directive-diagnostics");
                }
                self.layers.push((path.to_owned(), document.ini));
            }
        }
    }
}

fn selected_map(id: &str) -> Result<String> {
    let leaf = id
        .strip_prefix("project/")
        .or_else(|| id.strip_prefix("Maps/"))
        .context("expected a managed project/<map> or Maps/<map>")?;
    content::safe(leaf)?;
    ensure!(
        leaf.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(ext.to_ascii_lowercase().as_str(), "map" | "mpr" | "yrm")
        }),
        "expected a map, mpr or yrm file"
    );
    Ok(format!("Maps/{leaf}"))
}

/// A selected mode and one selected scenario follow the rules root, as in
/// NativeRulesProcessOwner::scenario_layers. Sibling maps are never stacked.
/// The report is informational: only the core owns field matching and validity.
pub(in super::super) fn report(image: &Image, params: &Value) -> Result<Value> {
    let selected = if params.get("capability").is_some() {
        Some(
            capability::Capability::parse(field(params, "capability")?)
                .context("unknown capability ID")?
                .id(),
        )
    } else {
        None
    };
    let mut input = Inputs::default();
    // A scoped parser setting matches the normal launcher in this process.
    // Leave both the global launch and the calling thread's prior state alone.
    let _reader =
        vera20k_core::rules::ares_switch::read_ares_way(GAME_ARES_SETTING == AresSetting::On);
    if let Some(name) = rules_name(image) {
        input.root(image, &name, "rules");
    } else {
        // A missing external file limits coverage. A malformed managed
        // manifest rejects the whole launch before any map can contribute.
        input.rejected = true;
        input.gap("mod.ini", "invalid-root-selection");
    }
    if managed(image, "langrule.ini").is_some() {
        // Runtime admission depends on a checked load, not mere file presence.
        input.gap("langrule.ini", "requires-runtime-admission");
    }
    if let Some(mode) = params.get("mode") {
        let name = mode.as_str().context("expected mode INI")?;
        content::name(name)?;
        ensure!(
            name.to_ascii_lowercase().ends_with(".ini"),
            "expected mode INI"
        );
        ensure!(
            managed(image, name).is_some(),
            "mode INI not managed by this project"
        );
        input.root(image, name, "mode");
    }
    if let Some(map) = params.get("map") {
        let name = selected_map(map.as_str().context("expected project map ID")?)?;
        ensure!(
            managed(image, &name).is_some(),
            "map not managed by this project"
        );
        input.root(image, &name, "map");
    }
    let views: Vec<_> = input
        .layers
        .iter()
        .map(|(path, ini)| (path.as_str(), ini))
        .collect();
    let mut report = capability::inspect_ini_layers(&views);
    // Missing external inputs only limit coverage. A managed document the
    // engine rejected invalidates the stack, including a valid prefix.
    if input.rejected {
        report["valid"] = json!(false);
        report["definitions"] = json!([]);
    }
    for key in ["definitions", "diagnostics"] {
        let rows = report[key]
            .as_array_mut()
            .context("invalid capability response")?;
        let count = rows.len();
        if let Some(id) = selected {
            rows.retain(|item| item["id"] == id);
        }
        if rows.len() > 4096 {
            rows.truncate(4096);
            input.gap(key, "result-limit");
        }
        report["totals"][key] = json!(count);
    }
    report["coverage"] = json!({
        "scope":"managed-static-rules",
        "selected":selected, "validity":"all inspected layers, before filtering",
        "complete":input.gaps.is_empty(),
        "layers":input.order, "gaps":input.gaps,
        "excludes":["installation","archives","script-execution","unregistered-fields","unselected-modes-and-maps"]
    });
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(files: &[(&str, &[u8])]) -> Image {
        let mut image = Image::default();
        for (path, raw) in files {
            image.put((*path).into(), raw.to_vec().into()).unwrap();
        }
        image
    }

    fn capacity(result: &Value) -> &Value {
        result["definitions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == "combat.shield" && row["field"] == "Shield.Capacity")
            .expect("registered shield definition")
    }

    #[test]
    fn root_includes_mode_and_only_the_selected_project_map_are_ordered() {
        let image = fixture(&[
            ("mod.ini", b"[Files]\nRules=Project.ini\n"),
            ("rulesmd.ini", b"[Capabilities]\ncombat.shield=no\n"),
            ("Project.ini", b"[ShieldTypes]\r\n0=Barrier\r\n[Barrier]\r\nStrength=50\r\n[#include]\r\n0=Addon.ini\r\n"),
            ("Addon.ini", b"[Barrier]\nShield.Capacity=75\n"),
            ("Mode.ini", b"[Barrier]\nShield.Capacity=100\n"),
            ("Maps/chosen.map", b"[Map]\n[Barrier]\nShield.Capacity=125\n"),
            ("Maps/other.map", b"[Barrier]\nShield.Capacity=999\n"),
        ]);
        let before = image.revision();
        let result = report(
            &image,
            &json!({
                "mode":"Mode.ini","map":"project/chosen.map","capability":"combat.shield"
            }),
        )
        .unwrap();
        assert_eq!(before, image.revision());
        assert_eq!(result["valid"], true, "{result}");
        assert_eq!(result["coverage"]["complete"], true);
        let sources = capacity(&result)["sources"].as_array().unwrap();
        assert_eq!(sources.len(), 4, "{result}");
        for (source, (path, line)) in sources.iter().zip([
            ("Project.ini", 4),
            ("Addon.ini", 2),
            ("Mode.ini", 2),
            ("Maps/chosen.map", 3),
        ]) {
            assert_eq!(source["path"], path);
            assert_eq!(source["line"], line);
        }
        assert_eq!(sources[0]["field"], "Strength");
        assert_eq!(sources[3]["field"], "Shield.Capacity");
        assert_eq!(
            capacity(&result)["value"].to_string().trim_matches('"'),
            "125"
        );
        let base = report(&image, &json!({})).unwrap();
        assert_eq!(capacity(&base)["sources"].as_array().unwrap().len(), 2);
        assert!(!base.to_string().contains("other.map"));
    }

    #[test]
    fn same_layer_collision_retains_each_physical_location() {
        let image = fixture(&[("rulesmd.ini",
            b"[ShieldTypes]\n0=Barrier\n[Barrier]\nStrength=50\nShield.Capacity=75\n[Tank]\nStrength=500\n")]);
        let result = report(&image, &json!({})).unwrap();
        assert_eq!(result["valid"], false, "{result}");
        let issue = result["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == "combat.shield")
            .unwrap();
        let lines = issue["sources"]
            .as_array()
            .unwrap()
            .iter()
            .map(|source| source["line"].as_u64().unwrap())
            .collect::<BTreeSet<_>>();
        assert_eq!(lines, BTreeSet::from([4, 5]));
        assert!(!result["definitions"].to_string().contains("Tank"));
    }

    #[test]
    fn rejected_root_does_not_publish_a_selected_map_override() {
        let image = fixture(&[
            (
                "rulesmd.ini",
                b"[ShieldTypes]\n0=Barrier\n[Barrier]\nStrength=10\nShield.Capacity=20\n",
            ),
            ("Maps/Arena.map", b"[Barrier]\nStrength=50\n"),
        ]);
        let result = report(
            &image,
            &json!({"capability":"combat.shield","map":"project/Arena.map"}),
        )
        .unwrap();
        assert_eq!(result["valid"], false, "{result}");
        assert_eq!(result["definitions"], json!([]));
        assert_eq!(result["diagnostics"][0]["code"], "same-layer-conflict");
        assert_eq!(
            result["diagnostics"][0]["sources"][0]["path"],
            "rulesmd.ini"
        );
    }

    #[test]
    fn malformed_wrapped_map_cannot_supply_rules_from_arbitrary_member_text() {
        let image = fixture(&[
            (
                "rulesmd.ini",
                b"[ShieldTypes]\n0=Barrier\n[Barrier]\nStrength=10\n",
            ),
            (
                "Maps/Bad.map",
                b"\0\0\0\0\0\0\0\0\0\0\n[Barrier]\nStrength=999\n",
            ),
        ]);
        let result = report(&image, &json!({"map":"project/Bad.map"})).unwrap();
        assert_eq!(result["valid"], false, "{result}");
        assert_eq!(result["definitions"], json!([]));
        assert_eq!(result["coverage"]["complete"], false);
        assert_eq!(result["coverage"]["gaps"][0]["reason"], "ini-parse-error");
    }

    #[test]
    fn map_include_uses_managed_identity_but_keeps_the_authored_reference() {
        let mut image = fixture(&[
            (
                "rulesmd.ini",
                b"[ShieldTypes]\n0=Barrier\n[Barrier]\nStrength=10\n",
            ),
            (
                "Maps/Arena.map",
                b"[Barrier]\nSTRENGTH=25\n[#include]\n0=.\\Armor.ini\n",
            ),
            ("ArMoR.iNi", b"[Barrier]\nshield.capacity=35\n"),
        ]);
        assert!(image.put("armor.ini".into(), vec![0].into()).is_err());
        let result = report(&image, &json!({"map":"project/Arena.map"})).unwrap();
        assert_eq!(result["valid"], true, "{result}");
        assert_eq!(result["coverage"]["complete"], true, "{result}");
        assert_eq!(capacity(&result)["value"], 35);
        let layers = result["coverage"]["layers"].as_array().unwrap();
        assert_eq!(layers[2]["path"], "ArMoR.iNi");
        let sources = capacity(&result)["sources"].as_array().unwrap();
        assert_eq!(sources.len(), 3);
        assert_eq!(sources[2]["path"], layers[2]["reference"]);
        assert_eq!(sources[2]["line"], 2);
    }

    #[test]
    fn project_index_uses_the_same_revision_and_registry_as_the_rpc_contract() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("Mods").join("Probe");
        create_project(&root)?;
        fs::write(
            root.join("rulesmd.ini"),
            b"[Capabilities]\ncombat.shield=yes\n",
        )?;
        let mut service = Service::new(Workspace::open(&root, None, false)?, None);
        let before = Image::read(&service.ws)?.revision();
        let spec = service.call(
            "engine.describe",
            &json!({"section":"capabilities","key":"combat.shield"}),
        )?;
        let result = service.call("project.index", &json!({"capability": "COMBAT.SHIELD"}))?;
        assert_eq!(result["revision"], before);
        assert_eq!(
            result["capabilityReport"]["definitions"][0]["id"],
            spec["id"]
        );
        assert_eq!(result["capabilityReport"]["definitions"][0]["value"], true);
        assert_eq!(
            result["capabilityReport"]["definitions"][0]["sources"][0]["line"],
            2
        );
        assert_eq!(Image::read(&service.ws)?.revision(), before);
        assert!(
            service
                .call("project.index", &json!({"capability":false}))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn query_exposes_gaps_and_cannot_read_unmanaged_data() {
        let image = fixture(&[
            (
                "rulesmd.ini",
                b"[#include]\n0=missing.ini\n1=Plugins/Test/private.lua\n",
            ),
            (
                "Plugins/Test/private.lua",
                b"[Capabilities]\ncombat.shield=no\n",
            ),
            ("langrule.ini", b"[Capabilities]\ncombat.shield=yes\n"),
        ]);
        let result = report(&image, &json!({})).unwrap();
        assert_eq!(result["coverage"]["complete"], false);
        assert!(result["definitions"].as_array().unwrap().is_empty());
        for reason in [
            "unresolved-include",
            "non-ini-include",
            "requires-runtime-admission",
        ] {
            assert!(
                result["coverage"]["gaps"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|it| it["reason"] == reason),
                "{reason} missing: {result}"
            );
        }
        for query in [
            json!({"map":"project/../outside.map"}),
            json!({"mode":"missing.ini"}),
            json!({"mode":"../rulesmd.ini"}),
            json!({"map":"game/missing.map"}),
            json!({"capability":"fake.unknown"}),
        ] {
            assert!(report(&image, &query).is_err(), "{query}");
        }
    }

    #[test]
    fn empty_managed_required_root_rejects_all_layers() {
        for kind in ["Rules", "Art", "AI"] {
            let manifest = format!("[Files]\n{kind}=Project.ini\n");
            let image = fixture(&[
                ("mod.ini", manifest.as_bytes()),
                ("PROject.ini", b""),
                ("rulesmd.ini", b"[Capabilities]\ncombat.shield=yes\n"),
                ("Maps/range.map", b"[Capabilities]\ncombat.shield=no\n"),
            ]);
            let result = report(&image, &json!({"map":"project/range.map"})).unwrap();
            assert_eq!(result["valid"], false, "{kind}: {result}");
            assert_eq!(result["definitions"], json!([]));
            assert_eq!(result["coverage"]["complete"], false);
            assert_eq!(
                result["coverage"]["gaps"][0]["reason"],
                "invalid-root-selection"
            );
        }
    }

    #[test]
    fn invalid_managed_manifest_never_publishes_a_map_only_result() {
        for manifest in [b"[Files]\nRules=\n".to_vec(), vec![b' '; (64 << 10) + 1]] {
            let image = fixture(&[
                ("mod.ini", &manifest),
                ("Maps/range.map", b"[Capabilities]\ncombat.shield=no\n"),
            ]);
            let result = report(&image, &json!({"map":"project/range.map"})).unwrap();
            assert_eq!(result["valid"], false);
            assert_eq!(result["definitions"], json!([]));
            assert_eq!(
                result["coverage"]["gaps"][0]["reason"],
                "invalid-root-selection"
            );
        }
    }

    #[test]
    fn custom_root_absence_never_falls_back_to_the_default_filename() {
        let image = fixture(&[
            ("mod.ini", b"[Files]\nRules=missing.ini\n"),
            ("rulesmd.ini", b"[Capabilities]\ncombat.shield=yes\n"),
        ]);
        let result = report(&image, &json!({})).unwrap();
        assert!(result["definitions"].as_array().unwrap().is_empty());
        assert_eq!(result["coverage"]["gaps"][0]["path"], "missing.ini");
    }
}
