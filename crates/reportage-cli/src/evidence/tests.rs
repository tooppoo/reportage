use std::collections::BTreeSet;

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

fn inspect(manifest: &Value, case: Option<&str>) -> Result<Value, String> {
    document(&serde_json::to_vec(manifest).unwrap(), Derived::Graph, case)
}

fn inspect_usage(manifest: &Value) -> Result<Value, String> {
    document(&serde_json::to_vec(manifest).unwrap(), Derived::Usage, None)
}

/// What a consumer may rely on in any usage document, for any input.
fn assert_usage_is_self_contained(output: &Value, manifest: &Value, context: &str) {
    assert_eq!(
        items(&output["cases"]).count(),
        items(&manifest["tests"]).count(),
        "{context}"
    );
    for (case, test) in items(&output["cases"]).zip(items(&manifest["tests"])) {
        assert_eq!(case["caseId"], test["id"], "{context}");
        assert_eq!(case["status"], test["status"], "{context}");
        let ids: Vec<&Value> = items(&case["evidence"]).map(|e| &e["id"]).collect();
        for finding in items(&case["findings"]) {
            assert!(
                ids.contains(&&finding["evidenceRef"]),
                "{context}: {finding}"
            );
        }
    }
}

fn compile(schema: &str) -> jsonschema::Validator {
    let schema = serde_json::from_str(schema).unwrap();
    jsonschema::draft202012::meta::validate(&schema).unwrap();
    jsonschema::draft202012::new(&schema).unwrap()
}

/// Every kind of schema violation that the command is known to let through, as the damage done and
/// where. None of these members reaches a printed document.
const TOLERATED_VIOLATIONS: &[(&str, &str)] = &[
    // The schema ties the comparison details to `observed` and `outcome`.
    (
        "removed",
        "/tests/*/assertions/*/expectation/actualSizeBytes",
    ),
    (
        "removed",
        "/tests/*/assertions/*/expectation/expectedSizeBytes",
    ),
    ("removed", "/tests/*/assertions/*/expectation/mismatch"),
    ("removed", "/tests/*/assertions/*/expectation/outcome"),
    // The schema restricts the text of codes and digests.
    ("\"unexpected\"", "/diagnostics/*/code"),
    ("\"unexpected\"", "/tests/*/actions/*/coverage/*/sha256"),
    ("\"unexpected\"", "/tests/*/actions/*/stderr/sha256"),
    ("\"unexpected\"", "/tests/*/actions/*/stdout/sha256"),
];

/// Damages every position of every fixture manifest in turn and judges each result twice, by the
/// command and by the published schemas.
///
/// - `graph` and `usage` accept the same manifests and refuse the others for the same reason.
/// - Whatever they accept yields documents that conform and are closed over their ids.
/// - The Rust model never refuses the shape of a manifest that the schema allows.
/// - The violations the command lets through are exactly [`TOLERATED_VIOLATIONS`], so changing
///   only the schema or only the model fails here. Only members that a fixture contains are
///   compared.
#[test]
fn damaged_manifests_are_judged_as_the_published_schemas_judge_them() {
    let manifest_contract = compile(include_str!(
        "../../../../spec/artifacts/run-result/schema.json"
    ));
    let output_contract = compile(include_str!(
        "../../../../spec/output/evidence-graph/schema.json"
    ));
    let usage_contract = compile(include_str!(
        "../../../../spec/output/evidence-usage/schema.json"
    ));
    let replacements = [json!("unexpected"), json!(-1), json!(0), json!(null)];

    let mut tolerated = BTreeSet::new();
    let (mut refused, mut accepted) = (0, 0);
    for (name, manifest) in fixture_manifests() {
        let intact = inspect(&manifest, None).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_self_contained(&intact, &manifest, &name);
        let usage = inspect_usage(&manifest).unwrap_or_else(|e| panic!("{name}: {e}"));
        if let Err(e) = usage_contract.validate(&usage) {
            panic!("{name}: {e} at {}", e.instance_path());
        }
        assert_usage_is_self_contained(&usage, &manifest, &name);

        let mut positions = Vec::new();
        pointers(&manifest, "", &mut positions);
        for pointer in positions {
            let mut removed = manifest.clone();
            remove(&mut removed, &pointer);
            let mut damages = vec![("removed".to_owned(), removed)];
            for replacement in &replacements {
                let mut replaced = manifest.clone();
                *replaced.pointer_mut(&pointer).unwrap() = replacement.clone();
                damages.push((replacement.to_string(), replaced));
            }

            for (damage, damaged) in damages {
                let context = format!("{name}: {pointer} {damage}");
                let conforms = manifest_contract.is_valid(&damaged);
                let text = serde_json::to_vec(&damaged).unwrap();
                assert_eq!(
                    super::verify::strict_manifest(&text).is_ok(),
                    conforms,
                    "{context}: strict verify must agree with the published schema"
                );
                if conforms {
                    let text = serde_json::to_vec(&damaged).unwrap();
                    if let Err(reason) = parse_manifest(&text) {
                        panic!("{context}: the schema allows this, but: {reason}");
                    }
                }
                let usage = inspect_usage(&damaged);
                let output = match inspect(&damaged, None) {
                    Ok(output) => output,
                    Err(reason) => {
                        assert_eq!(usage, Err(reason), "{context}");
                        refused += 1;
                        continue;
                    }
                };
                let usage = usage.unwrap_or_else(|e| panic!("{context}: only usage refuses: {e}"));
                if let Err(e) = usage_contract.validate(&usage) {
                    panic!("{context}: usage: {e} at {}", e.instance_path());
                }
                assert_usage_is_self_contained(&usage, &damaged, &context);
                accepted += 1;
                if let Err(e) = output_contract.validate(&output) {
                    panic!("{context}: {e} at {}", e.instance_path());
                }
                assert_self_contained(&output, &damaged, &context);
                if !conforms {
                    tolerated.insert((damage, without_indexes(&pointer)));
                }
            }
        }
    }

    let declared = TOLERATED_VIOLATIONS
        .iter()
        .map(|(damage, at)| (damage.to_string(), at.to_string()))
        .collect::<BTreeSet<_>>();
    assert_eq!(tolerated, declared);
    // Both verdicts must be reached, or part of the above was never checked.
    assert!(refused > 100 && accepted > 100, "{refused}, {accepted}");
}

fn without_indexes(pointer: &str) -> String {
    let parts = pointer.split('/').map(|part| match part.parse::<usize>() {
        Ok(_) => "*",
        Err(_) => part,
    });
    parts.collect::<Vec<_>>().join("/")
}

/// No fixture holds an action that ended in an error, so the sweep above cannot reach this rule.
#[test]
fn a_step_that_ended_in_an_error_must_name_its_diagnostic() {
    let mut manifest = passed();
    manifest["diagnostics"] = json!([{
        "id": "diagnostic-1",
        "category": "runtime",
        "severity": "error",
        "message": "cannot run",
        "origin": {"kind": "test", "test": "test-1"},
        "location": null,
    }]);
    let test = &mut manifest["tests"][0];
    test["actions"] = json!([]);
    test["assertions"] = json!([]);
    test["steps"] = json!([{
        "kind": "action",
        "status": "error",
        "durationMs": 0,
        "step": {"phase": "case", "index": 0},
        "diagnosticRef": "diagnostic-1",
    }]);
    let graph = inspect(&manifest, None).unwrap();
    assert_eq!(
        graph["graphs"][0]["nodes"][0]["diagnosticRef"],
        "diagnostic-1"
    );

    remove(&mut manifest, "/tests/0/steps/0/diagnosticRef");
    let reason = inspect(&manifest, None).unwrap_err();
    assert!(reason.contains("without naming a diagnostic"), "{reason}");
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

        let reason = inspect(&manifest, None).unwrap_err();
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

    let reason = inspect(&manifest, Some("test-1")).unwrap_err();
    assert!(reason.contains("share the id \"test-1\""), "{reason}");
}

#[test]
fn damage_in_an_unselected_case_is_reported() {
    let mut manifest = passed();
    let mut broken = manifest["tests"][0].clone();
    broken["id"] = json!("test-2");
    broken["steps"][0]["actionRef"] = json!("action-9");
    manifest["tests"].as_array_mut().unwrap().push(broken);

    let reason = inspect(&manifest, Some("test-1")).unwrap_err();
    assert!(reason.contains("\"test-2\""), "{reason}");
}

#[test]
fn a_contract_violation_is_located_without_repeating_the_recorded_value() {
    let mut manifest = passed();
    manifest["tests"][0]["actions"][0]["exitCode"] = json!("s3cret");
    let text = serde_json::to_string_pretty(&manifest).unwrap();
    let line = 1 + text.lines().position(|l| l.contains("s3cret")).unwrap();

    let reason = document(text.as_bytes(), Derived::Graph, None).unwrap_err();
    assert!(reason.contains(&format!("near line {line},")), "{reason}");
    assert!(!reason.contains("s3cret"), "{reason}");
}
