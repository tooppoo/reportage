//! `reportage evidence graph` run against bundles that the real binary wrote.
//!
//! Each bundle is reduced to its `result.json` in a directory unrelated to the original run before
//! it is inspected. Success then shows that the command needs neither the original workspace nor
//! the evidence files, on any machine. How damaged manifests are handled is covered in
//! `src/evidence/tests.rs`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Output;

use assert_cmd::Command;
use assert_fs::TempDir;
use serde_json::Value;

#[path = "support/json_schema.rs"]
mod json_schema;

fn fixture_dir() -> PathBuf {
    json_schema::repository_root().join("tests/fixtures/run_result")
}

fn reportage(cwd: &Path) -> Command {
    let mut command = Command::cargo_bin("reportage").unwrap();
    command.current_dir(cwd);
    command
}

/// Runs `script` and returns a directory holding a copy of only the resulting `result.json`.
/// The original workspace is gone by then.
fn saved_run(script: &Path) -> (TempDir, Value) {
    let origin = TempDir::new().unwrap();
    let name = script.file_name().unwrap();
    std::fs::copy(script, origin.path().join(name)).unwrap();
    reportage(origin.path())
        .args(["--debug-run-id", "saved"])
        .arg(name)
        .output()
        .unwrap();

    let moved = TempDir::new().unwrap();
    let manifest = std::fs::read(origin.path().join(".reportage/runs/saved/result.json")).unwrap();
    std::fs::write(moved.path().join("result.json"), &manifest).unwrap();
    (moved, serde_json::from_slice(&manifest).unwrap())
}

fn inspect(run_dir: &Path, args: &[&str]) -> Output {
    reportage(run_dir)
        .args(["evidence", "graph", "."])
        .args(args)
        .output()
        .unwrap()
}

fn printed(output: &Output) -> Value {
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn every_fixture_run_can_be_inspected_after_it_was_moved() {
    let schema: Value = serde_json::from_str(
        &std::fs::read_to_string(
            json_schema::repository_root().join("spec/output/evidence-graph/schema.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let contract = json_schema::compile(&schema).unwrap();

    let (mut outcomes, mut relations) = (BTreeSet::new(), BTreeSet::new());
    for entry in glob::glob(fixture_dir().join("*.repor").to_str().unwrap()).unwrap() {
        let script = entry.unwrap();
        let context = script.display();
        let (run_dir, manifest) = saved_run(&script);
        let before = std::fs::read(run_dir.path().join("result.json")).unwrap();

        let document = printed(&inspect(run_dir.path(), &[]));

        if let Err(e) = contract.validate(&document) {
            panic!("{context}: {e} at {}", e.instance_path());
        }
        for field in ["status", "processExitCode", "noop"] {
            assert_eq!(document["run"][field], manifest[field], "{context}");
        }
        let cases = manifest["tests"].as_array().unwrap();
        let graphs = document["graphs"].as_array().unwrap();
        assert_eq!(graphs.len(), cases.len(), "{context}");
        for (graph, case) in graphs.iter().zip(cases) {
            assert_eq!(graph["caseId"], case["id"], "{context}");
            assert_eq!(graph["status"], case["status"], "{context}");
            for edge in graph["edges"].as_array().unwrap() {
                relations.insert(edge["relation"].as_str().unwrap().to_owned());
            }
        }
        outcomes.insert((
            manifest["status"].as_str().unwrap().to_owned(),
            cases.is_empty(),
        ));

        assert_eq!(
            std::fs::read(run_dir.path().join("result.json")).unwrap(),
            before,
            "{context}"
        );
        assert_eq!(
            std::fs::read_dir(run_dir.path()).unwrap().count(),
            1,
            "{context}: inspection left files behind"
        );
    }

    // The fixtures must keep reaching each kind of run and nearly every relation the schema allows.
    let outcome = |status: &str, empty| (status.to_owned(), empty);
    assert_eq!(
        outcomes,
        BTreeSet::from([
            outcome("passed", false),
            outcome("failed", false),
            outcome("error", false),
            outcome("passed", true),
            outcome("error", true),
        ])
    );
    let declared: BTreeSet<String> =
        serde_json::from_value(schema["$defs"]["Edge"]["properties"]["relation"]["enum"].clone())
            .unwrap();
    assert_eq!(relations, declared);
}

#[test]
fn the_printed_graph_is_the_reviewed_fixture_graph() {
    let (run_dir, _) = saved_run(&fixture_dir().join("write_bindings.repor"));
    let document = printed(&inspect(run_dir.path(), &["--case", "test-1"]));

    let reviewed =
        std::fs::read_to_string(fixture_dir().join("write_bindings.evidence-graph.json")).unwrap();
    assert_eq!(
        document["graphs"],
        Value::Array(vec![serde_json::from_str(&reviewed).unwrap()])
    );
}

#[test]
fn case_selects_one_graph_and_keeps_the_document_shape() {
    let (run_dir, _) = saved_run(&fixture_dir().join("expectation_kinds.repor"));
    let all = printed(&inspect(run_dir.path(), &[]));
    let selected = printed(&inspect(run_dir.path(), &["--case", "test-2"]));

    assert_eq!(all["graphs"].as_array().unwrap().len(), 2);
    assert_eq!(selected["run"], all["run"]);
    assert_eq!(
        selected["graphs"],
        Value::Array(vec![all["graphs"][1].clone()])
    );
}

/// The reason printed for a refused inspection, which must leave stdout empty.
fn refusal(output: &Output) -> String {
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = String::from_utf8(output.stderr.clone()).unwrap();
    assert!(stderr.starts_with("error: "), "{stderr}");
    stderr
}

#[test]
fn an_unknown_case_is_refused_and_the_recorded_ids_are_named() {
    for (fixture, recorded) in [
        ("expectation_kinds", "2 cases, \"test-1\" to \"test-2\""),
        ("passed", "only \"test-1\""),
        ("noop", "no cases"),
    ] {
        let (run_dir, _) = saved_run(&fixture_dir().join(format!("{fixture}.repor")));
        let reason = refusal(&inspect(run_dir.path(), &["--case", "test-9"]));
        assert!(reason.contains("\"test-9\""), "{reason}");
        assert!(reason.contains(recorded), "{reason}");
    }
}

#[test]
fn a_directory_without_a_usable_manifest_is_refused() {
    let dir = TempDir::new().unwrap();
    let manifest = dir.path().join("result.json");
    assert!(refusal(&inspect(dir.path(), &[])).contains("cannot read the run manifest"));

    for (content, reason) in [
        ("{\"schemaVersion\": 5, ", "not valid JSON"),
        ("[]", "no usable schemaVersion"),
        (
            "{\"schemaVersion\": 4}",
            "has schemaVersion 4; this reportage supports only 5",
        ),
        (
            "{\"schemaVersion\": 6}",
            "has schemaVersion 6; this reportage supports only 5",
        ),
        (
            "{\"schemaVersion\": 5}",
            "violates the schemaVersion 5 contract",
        ),
    ] {
        std::fs::write(&manifest, content).unwrap();
        let printed = refusal(&inspect(dir.path(), &[]));
        assert!(printed.contains(reason), "{content}: {printed}");
    }
}

#[cfg(unix)]
#[test]
fn a_manifest_that_is_a_symlink_is_not_followed() {
    let (run_dir, _) = saved_run(&fixture_dir().join("passed.repor"));
    let linked = TempDir::new().unwrap();
    std::os::unix::fs::symlink(
        run_dir.path().join("result.json"),
        linked.path().join("result.json"),
    )
    .unwrap();
    assert!(refusal(&inspect(linked.path(), &[])).contains("not a regular file"));
}

#[test]
fn run_status_rejects_skipped_while_case_status_accepts_it_in_graph_and_usage_schemas() {
    let graph_schema: Value = serde_json::from_str(
        &std::fs::read_to_string(
            json_schema::repository_root().join("spec/output/evidence-graph/schema.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let usage_schema: Value = serde_json::from_str(
        &std::fs::read_to_string(
            json_schema::repository_root().join("spec/output/evidence-usage/schema.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let graph_validator = json_schema::compile(&graph_schema).unwrap();
    let usage_validator = json_schema::compile(&usage_schema).unwrap();

    let valid_graph = serde_json::json!({
        "schemaVersion": 2,
        "run": { "status": "timed_out", "processExitCode": 5, "noop": false },
        "graphs": [{
            "schemaVersion": 2,
            "caseId": "test-1",
            "name": "skipped case",
            "path": "suite.repor",
            "status": "skipped",
            "nodes": [],
            "edges": []
        }]
    });
    assert!(graph_validator.is_valid(&valid_graph));
    let mut bad_graph = valid_graph;
    bad_graph["run"]["status"] = serde_json::json!("skipped");
    assert!(!graph_validator.is_valid(&bad_graph));

    let valid_usage = serde_json::json!({
        "schemaVersion": 3,
        "run": { "status": "timed_out", "processExitCode": 5, "noop": false },
        "cases": [{
            "schemaVersion": 3,
            "caseId": "test-1",
            "name": "skipped case",
            "path": "suite.repor",
            "status": "skipped",
            "evidence": []
        }]
    });
    assert!(usage_validator.is_valid(&valid_usage));
    let mut bad_usage = valid_usage;
    bad_usage["run"]["status"] = serde_json::json!("skipped");
    assert!(!usage_validator.is_valid(&bad_usage));
}
