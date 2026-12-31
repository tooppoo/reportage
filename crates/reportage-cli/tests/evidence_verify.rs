//! Exercise the saved-bundle CLI independently of the original run workspace.
#![cfg(unix)]

use assert_cmd::Command;
use assert_fs::TempDir;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;

fn cli() -> Command {
    Command::cargo_bin("reportage").unwrap()
}

fn verify(path: &Path, code: i32) -> Value {
    let output = cli()
        .args(["evidence", "verify"])
        .arg(path)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    let (document, empty) = if code == 0 {
        (&output.stdout, &output.stderr)
    } else {
        (&output.stderr, &output.stdout)
    };
    assert!(empty.is_empty());
    let result: Value = serde_json::from_slice(document).unwrap();
    let schema: Value = serde_json::from_str(include_str!(
        "../../../spec/output/evidence-verify/schema.json"
    ))
    .unwrap();
    assert!(
        jsonschema::validator_for(&schema)
            .unwrap()
            .is_valid(&result),
        "{result}"
    );
    assert_eq!(result["schemaVersion"], 1);
    assert_eq!(
        result["status"],
        match code {
            0 => "verified",
            2 => "inconsistent",
            _ => "unavailable",
        }
    );
    result
}

fn bundle(script: &Path, args: &[&str]) -> TempDir {
    let origin = TempDir::new().unwrap();
    fs::copy(script, origin.path().join("case.repor")).unwrap();
    cli()
        .current_dir(origin.path())
        .args(["--debug-run-id", "saved"])
        .args(args)
        .arg("case.repor")
        .output()
        .unwrap();
    let saved = TempDir::new().unwrap();
    // Move only the run directory to an unrelated workspace.
    fs::rename(
        origin.path().join(".reportage/runs/saved"),
        saved.path().join("bundle"),
    )
    .unwrap();
    saved
}

fn fixture(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/run_result")
        .join(format!("{name}.repor"))
}

fn manifest(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path.join("result.json")).unwrap()).unwrap()
}

fn write_manifest(path: &Path, document: &Value) {
    fs::write(
        path.join("result.json"),
        serde_json::to_vec(document).unwrap(),
    )
    .unwrap();
}

fn check_reason(result: &Value, reason: &str) {
    assert!(
        result["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["reason"] == reason),
        "{result}"
    );
}

fn bundle_bytes(root: &Path) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
    let mut files = std::collections::BTreeMap::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                dirs.push(entry.path());
            } else {
                files.insert(entry.path(), fs::read(entry.path()).unwrap());
            }
        }
    }
    files
}

#[test]
fn every_real_fixture_verifies_without_source_or_timeline() {
    for entry in fs::read_dir(fixture("passed").parent().unwrap()).unwrap() {
        let script = entry.unwrap().path();
        if script.extension().is_none_or(|ext| ext != "repor") {
            continue;
        }
        let saved = bundle(&script, &[]);
        let root = saved.path().join("bundle");
        let doc = manifest(&root);
        for case in doc["tests"].as_array().unwrap() {
            fs::remove_file(
                root.join(case["id"].as_str().unwrap())
                    .join("timeline.json"),
            )
            .unwrap();
        }
        let before = bundle_bytes(&root);
        let result = verify(&root, 0);
        assert!(
            result["checks"]
                .as_array()
                .unwrap()
                .iter()
                .all(|c| c["status"] == "verified"),
            "{}",
            script.display()
        );
        assert_eq!(bundle_bytes(&root), before);
    }
    for (name, option) in [
        ("coverage", "--no-coverage"),
        ("noop", "--fail-on-no-cases"),
    ] {
        let root = bundle(&fixture(name), &[option]);
        verify(&root.path().join("bundle"), 0);
    }
}

#[test]
fn damaged_manifest_is_rejected_even_when_graph_accepts_it() {
    let dir = bundle(&fixture("passed"), &[]);
    let root = dir.path().join("bundle");
    let original = manifest(&root);
    let changes = [
        ("/schemaVersion", json!(999)),
        ("/tests/0/actions/0/stdout/sha256", json!("not-a-digest")),
        ("/tests/0/actions/0/stdout/artifactRef", json!("../outside")),
        (
            "/tests/0/actions/0/stderr/artifactRef",
            json!("/etc/passwd"),
        ),
        ("/summary/passed", json!(123)),
        ("/processExitCode", json!(3)),
        ("/tests/0/assertions/0/checkpoint", json!("action-999")),
        ("/tests/0/assertions/1/id", json!("assertion-1")),
        ("/tests/0/actions/0/step/index", json!(99)),
        (
            "/tests/0/assertions/1/expectation/actualRef",
            json!("missing.bin"),
        ),
    ];
    for (pointer, value) in changes {
        let mut doc = original.clone();
        *doc.pointer_mut(pointer).unwrap() = value;
        write_manifest(&root, &doc);
        verify(&root, 2);
    }
    let mut duplicate = original.clone();
    duplicate["tests"]
        .as_array_mut()
        .unwrap()
        .push(original["tests"][0].clone());
    write_manifest(&root, &duplicate);
    verify(&root, 2);
    let mut bad_digest = original.clone();
    bad_digest["tests"][0]["actions"][0]["stdout"]["sha256"] = json!("bad");
    write_manifest(&root, &bad_digest);
    cli()
        .args(["evidence", "graph"])
        .arg(&root)
        .assert()
        .success();
    check_reason(&verify(&root, 2), "schema_violation");
    for bad in [
        "{".to_owned(),
        format!(
            "{{\"schemaVersion\":5,{}",
            serde_json::to_string(&original)
                .unwrap()
                .trim_start_matches('{')
        ),
    ] {
        fs::write(root.join("result.json"), bad).unwrap();
        verify(&root, 2);
    }
}

#[test]
fn raw_evidence_integrity_and_read_boundary() {
    use std::os::unix::fs::symlink;
    let dir = bundle(&fixture("passed"), &[]);
    let root = dir.path().join("bundle");
    let file = root.join("test-1/action-1/stdout.bin");
    let original = fs::read(&file).unwrap();
    let mut changed = original.clone();
    changed[0] ^= 1;
    fs::write(&file, changed).unwrap();
    check_reason(&verify(&root, 2), "digest_mismatch");
    fs::write(&file, []).unwrap();
    check_reason(&verify(&root, 2), "size_mismatch");
    fs::remove_file(&file).unwrap();
    check_reason(&verify(&root, 2), "file_missing");
    let outside = dir.path().join("outside");
    fs::write(&outside, &original).unwrap();
    symlink(&outside, &file).unwrap();
    check_reason(&verify(&root, 2), "symlink");
    fs::remove_file(&file).unwrap();
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&file)
            .status()
            .unwrap()
            .success()
    );
    check_reason(&verify(&root, 2), "invalid_file_type_or_path");
    fs::remove_file(&file).unwrap();
    fs::write(&file, original).unwrap();
    let action = root.join("test-1/action-1");
    let moved = dir.path().join("action");
    fs::rename(&action, &moved).unwrap();
    symlink(&moved, &action).unwrap();
    verify(&root, 2);
    fs::remove_file(&action).unwrap();
    fs::rename(&moved, &action).unwrap();
    let manifest = root.join("result.json");
    fs::rename(&manifest, &outside).unwrap();
    symlink(&outside, &manifest).unwrap();
    verify(&root, 2);
}

#[test]
fn resource_limit_is_unavailable_and_later_checks_are_skipped() {
    let root = TempDir::new().unwrap();
    fs::File::create(root.path().join("result.json"))
        .unwrap()
        .set_len(64 * 1024 * 1024 + 1)
        .unwrap();
    let report = verify(root.path(), 3);
    check_reason(&report, "manifest_size_limit");
    assert!(
        report["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["status"] == "skipped")
    );
    let deep = format!("{}0{}", "[".repeat(200), "]".repeat(200));
    fs::write(root.path().join("result.json"), deep).unwrap();
    check_reason(&verify(root.path(), 3), "json_nesting_limit");
}

#[test]
fn case_and_diagnostic_relations_are_checked() {
    let cases = [
        (
            "assertion_failure",
            "/diagnostics/0/origin/test",
            json!("test-999"),
            "unknown_diagnostic_origin",
        ),
        (
            "assertion_failure",
            "/diagnostics/0/severity",
            json!("error"),
            "diagnostic_severity_mismatch",
        ),
        (
            "assertion_failure",
            "/diagnostics/0/step/index",
            json!(5),
            "diagnostic_attribution_mismatch",
        ),
        (
            "assertion_failure",
            "/tests/0/assertions/0/diagnosticRef",
            json!("diagnostic-999"),
            "assertion_reference_mismatch",
        ),
        (
            "passed",
            "/tests/0/steps/0/step/index",
            json!(99),
            "invalid_step_order",
        ),
        (
            "passed",
            "/tests/0/actions/0/id",
            json!("action-9"),
            "invalid_action_id",
        ),
        (
            "passed",
            "/tests/0/assertions/0/expectation/actual",
            json!(9),
            "exit_reference_mismatch",
        ),
        (
            "passed",
            "/tests/0/steps/1/status",
            json!("failed"),
            "assertion_block_status_mismatch",
        ),
        (
            "passed",
            "/tests/0/steps/1/expectationSources",
            json!([]),
            "expectation_source_count_mismatch",
        ),
        (
            "passed",
            "/tests/0/status",
            json!("error"),
            "case_status_mismatch",
        ),
        ("passed", "/noop", json!(true), "noop_mismatch"),
        (
            "ignore_entries",
            "/tests/0/ignores/0/checkpoint",
            json!("action-99"),
            "ignore_checkpoint_mismatch",
        ),
        (
            "coverage",
            "/coverage/collect",
            json!(false),
            "invalid_coverage_setting",
        ),
        (
            "coverage",
            "/tests/0/actions/0/coverage",
            json!([]),
            "invalid_coverage_setting",
        ),
        (
            "write_bindings",
            "/tests/0/steps/2/actionRef",
            json!("action-2"),
            "binding_checkpoint_mismatch",
        ),
        (
            "write_bindings",
            "/tests/0/steps/3/bindingRefs",
            json!(["missing"]),
            "invalid_write_binding",
        ),
        (
            "write_bindings",
            "/tests/0/assertions/2/expectation/expectedSource/actionIndex",
            json!(1),
            "binding_provenance_mismatch",
        ),
        (
            "write_bindings",
            "/tests/0/assertions/2/expectation/expectedSource/name",
            json!("unknown"),
            "unknown_binding",
        ),
        (
            "passed",
            "/tests/0/actions/0/termination/reason",
            json!("cancelled"),
            "termination_reason_mismatch",
        ),
        (
            "passed",
            "/tests/0/actions/0/termination/cleanup",
            json!("unreaped"),
            "termination_cleanup_mismatch",
        ),
        (
            "passed",
            "/tests/0/actions/0/coverageCollection",
            json!("disabled"),
            "invalid_coverage_setting",
        ),
        (
            "passed",
            "/tests/0/actions/0/exitCode",
            json!(256),
            "schema_violation",
        ),
    ];
    for (name, pointer, value, reason) in cases {
        let saved = bundle(&fixture(name), &[]);
        let root = saved.path().join("bundle");
        let mut doc = manifest(&root);
        *doc.pointer_mut(pointer).unwrap() = value;
        write_manifest(&root, &doc);
        check_reason(&verify(&root, 2), reason);
    }

    let saved = bundle(&fixture("assertion_failure"), &[]);
    let root = saved.path().join("bundle");
    let mut doc = manifest(&root);
    let duplicate = doc["diagnostics"][0].clone();
    doc["diagnostics"].as_array_mut().unwrap().push(duplicate);
    write_manifest(&root, &doc);
    check_reason(&verify(&root, 2), "duplicate_diagnostic_id");
}

#[test]
fn no_step_case_error_is_a_consistent_run() {
    let source = TempDir::new().unwrap();
    fs::copy(fixture("passed"), source.path().join("case.repor")).unwrap();
    cli()
        .current_dir(source.path())
        .env("TMPDIR", source.path().join("nonexistent"))
        .args(["--debug-run-id", "saved", "case.repor"])
        .assert()
        .code(3);
    let root = source.path().join(".reportage/runs/saved");
    let doc = manifest(&root);
    assert_eq!(doc["status"], "error");
    assert_eq!(doc["tests"][0]["steps"], json!([]));
    verify(&root, 0);
}

#[test]
fn human_format_and_missing_manifest() {
    let saved = bundle(&fixture("passed"), &[]);
    let root = saved.path().join("bundle");
    cli()
        .args(["evidence", "verify", "--format", "human"])
        .arg(&root)
        .assert()
        .success()
        .stdout("Evidence verification: verified\n");
    fs::remove_file(root.join("result.json")).unwrap();
    check_reason(&verify(&root, 2), "file_missing");
    cli()
        .args(["evidence", "verify", "--format", "human"])
        .arg(&root)
        .assert()
        .code(2)
        .stdout("")
        .stderr(predicates::str::contains("file_missing"));
}

#[test]
fn duplicate_member_inside_open_shim_event_is_rejected() {
    let saved = bundle(&fixture("passed"), &[]);
    let root = saved.path().join("bundle");
    let mut doc = manifest(&root);
    doc["tests"][0]["actions"][0]["shimInvocations"] = json!([{
        "schemaVersion": 1, "commandName": "tool", "shimPath": "shim",
        "target": {"program": "tool", "args": []}, "forwardsCallerArgs": true,
        "extension": "opaque"
    }]);
    write_manifest(&root, &doc);
    verify(&root, 0);
    let bytes = serde_json::to_string(&doc).unwrap().replace(
        "\"extension\":\"opaque\"",
        "\"extension\":\"opaque\",\"extension\":\"opaque\"",
    );
    fs::write(root.join("result.json"), bytes).unwrap();
    check_reason(&verify(&root, 2), "invalid_or_ambiguous_json");
}

#[test]
fn inaccessible_evidence_is_unavailable_when_permissions_are_enforced() {
    use std::os::unix::fs::PermissionsExt;
    let saved = bundle(&fixture("passed"), &[]);
    let root = saved.path().join("bundle");
    let file = root.join("test-1/action-1/stdout.bin");
    let original_permissions = fs::metadata(&file).unwrap().permissions();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
    // A privileged test runner can read mode-000 files.
    if fs::File::open(&file).is_err() {
        check_reason(&verify(&root, 3), "permission_denied");
    }
    fs::set_permissions(&file, original_permissions).unwrap();
}
