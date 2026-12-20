use super::*;

/// The manifests checked in as fixture snapshots, with the one placeholder that changes a value's
/// type replaced.
fn fixture_manifests() -> Vec<(String, Value)> {
    let pattern = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/run_result/*.snapshot.json"
    );
    let manifests: Vec<_> = glob::glob(pattern)
        .unwrap()
        .map(|path| {
            let path = path.unwrap();
            let text = std::fs::read_to_string(&path)
                .unwrap()
                .replace("\"<DURATION_MS>\"", "0");
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, serde_json::from_str(&text).unwrap())
        })
        .collect();
    assert!(!manifests.is_empty());
    manifests
}

fn pointers(value: &Value, at: &str, found: &mut Vec<String>) {
    let children: Vec<(String, &Value)> = match value {
        Value::Object(map) => map.iter().map(|(k, v)| (k.clone(), v)).collect(),
        Value::Array(list) => list
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        _ => vec![],
    };
    for (key, child) in children {
        let pointer = format!("{at}/{}", key.replace('~', "~0").replace('/', "~1"));
        pointers(child, &pointer, found);
        found.push(pointer);
    }
}

fn remove(document: &mut Value, pointer: &str) {
    let (parent, key) = pointer.rsplit_once('/').unwrap();
    match document.pointer_mut(parent).unwrap() {
        Value::Object(map) => {
            map.remove(&key.replace("~1", "/").replace("~0", "~"));
        }
        Value::Array(list) => {
            list.remove(key.parse().unwrap());
        }
        _ => unreachable!("only containers have children"),
    }
}

/// What a consumer may rely on in any document the command prints, for any input.
fn assert_self_contained(output: &Value, manifest: &Value, context: &str) {
    let diagnostics: Vec<&Value> = items(&manifest["diagnostics"]).map(|d| &d["id"]).collect();
    assert_eq!(
        items(&output["graphs"]).count(),
        items(&manifest["tests"]).count(),
        "{context}"
    );
    for (graph, test) in items(&output["graphs"]).zip(items(&manifest["tests"])) {
        assert_eq!(graph["caseId"], test["id"], "{context}");
        let ids: Vec<&Value> = items(&graph["nodes"]).map(|node| &node["id"]).collect();
        for edge in items(&graph["edges"]) {
            for end in ["from", "to"] {
                assert!(ids.contains(&&edge[end]), "{context}: dangling {edge}");
            }
        }
        for record in items(&test["actions"]).chain(items(&test["assertions"])) {
            assert!(ids.contains(&&record["id"]), "{context}: lost {record}");
        }
        for node in items(&graph["nodes"]) {
            if let Some(reference) = node.get("diagnosticRef") {
                assert!(diagnostics.contains(&reference), "{context}: {node}");
            }
        }
    }
}

/// Damages every position of every fixture manifest in turn. The command must either refuse the
/// manifest or print a document that satisfies the published schema and is closed over its ids.
#[test]
fn a_damaged_manifest_is_refused_or_still_yields_a_conforming_document() {
    let schema = serde_json::from_str(include_str!(
        "../../../../spec/output/evidence-graph/schema.json"
    ))
    .unwrap();
    jsonschema::draft202012::meta::validate(&schema).unwrap();
    let output_contract = jsonschema::draft202012::new(&schema).unwrap();

    let (mut refused, mut accepted) = (0, 0);
    for (name, manifest) in fixture_manifests() {
        let intact = graph_document(&manifest, None).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_self_contained(&intact, &manifest, &name);

        let mut positions = Vec::new();
        pointers(&manifest, "", &mut positions);
        for pointer in positions {
            let mut removed = manifest.clone();
            remove(&mut removed, &pointer);
            let mut replaced = manifest.clone();
            *replaced.pointer_mut(&pointer).unwrap() = json!("unexpected");

            for (damage, damaged) in [("removed", removed), ("replaced", replaced)] {
                let context = format!("{name}: {pointer} {damage}");
                match graph_document(&damaged, None) {
                    Err(reason) => {
                        assert!(!reason.is_empty(), "{context}");
                        refused += 1;
                    }
                    Ok(output) => {
                        if let Err(e) = output_contract.validate(&output) {
                            panic!("{context}: {e} at {}", e.instance_path());
                        }
                        assert_self_contained(&output, &damaged, &context);
                        accepted += 1;
                    }
                }
            }
        }
    }
    // Both outcomes must be reached, or one half of the property was never checked.
    assert!(refused > 100 && accepted > 100, "{refused}, {accepted}");
}

fn passed() -> Value {
    let (_, manifest) = fixture_manifests()
        .into_iter()
        .find(|(name, _)| name == "passed.snapshot.json")
        .unwrap();
    manifest
}

#[test]
fn a_result_that_no_step_accounts_for_is_refused_instead_of_dropped() {
    for records in ["actions", "assertions"] {
        let mut manifest = passed();
        let list = manifest["tests"][0][records].as_array_mut().unwrap();
        let mut orphan = list[0].clone();
        orphan["id"] = json!("orphan-1");
        orphan["step"]["index"] = json!(9);
        list.push(orphan);

        let reason = graph_document(&manifest, None).unwrap_err();
        assert!(
            reason.contains("\"test-1\" do not agree"),
            "{records}: {reason}"
        );
    }
}

#[test]
fn cases_that_share_an_id_are_refused_because_selection_would_be_ambiguous() {
    let mut manifest = passed();
    let duplicate = manifest["tests"][0].clone();
    manifest["tests"].as_array_mut().unwrap().push(duplicate);

    let reason = graph_document(&manifest, Some("test-1")).unwrap_err();
    assert!(reason.contains("share the id \"test-1\""), "{reason}");
}

#[test]
fn damage_in_an_unselected_case_is_reported() {
    let mut manifest = passed();
    let mut broken = manifest["tests"][0].clone();
    broken["id"] = json!("test-2");
    broken["steps"][0]["actionRef"] = json!("action-9");
    manifest["tests"].as_array_mut().unwrap().push(broken);

    let reason = graph_document(&manifest, Some("test-1")).unwrap_err();
    assert!(reason.contains("\"test-2\""), "{reason}");
}

#[test]
fn a_contract_violation_is_located_without_repeating_the_recorded_value() {
    let mut manifest = passed();
    manifest["tests"][0]["actions"][0]["exitCode"] = json!("s3cret");

    let reason = graph_document(&manifest, None).unwrap_err();
    assert!(reason.contains("/tests/0/actions/0/exitCode"), "{reason}");
    assert!(!reason.contains("s3cret"), "{reason}");
}
