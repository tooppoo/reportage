use super::*;

#[test]
fn binding_expected_source_records_provenance_without_copying_the_value() {
    let dir = TempDir::new().unwrap();
    let script = write_script(
        &dir,
        "binding.repor",
        r#"
case "provenance" {
  $ printf 'runtime-value'
  let expected <- stdout_line
  assert {
    stdout text equals &expected
    stdout text contains &expected
  }
}
"#,
    );

    reportage(&dir).arg(script).assert().success();
    let (json, _) = read_single_result_json(&dir);
    let source = &json["tests"][0]["assertions"][0]["expectation"]["expectedSource"];
    assert_eq!(source["kind"], "binding");
    assert_eq!(source["name"], "expected");
    assert_eq!(source["actionIndex"], 0);
    assert_eq!(source["stream"], "stdout");
    assert_eq!(source["captureMode"], "line");
    assert!(source.get("value").is_none());
    assert_eq!(
        json["tests"][0]["assertions"][1]["expectation"]["expected"],
        "&expected"
    );
    let contains_source = &json["tests"][0]["assertions"][1]["expectation"]["expectedSource"];
    assert_eq!(contains_source["kind"], "binding");
    assert_eq!(contains_source["name"], "expected");
    assert_eq!(contains_source["actionIndex"], 0);
    assert_eq!(contains_source["stream"], "stdout");
    assert_eq!(contains_source["captureMode"], "line");
    assert!(contains_source.get("value").is_none());
}

// --- bootstrap / structural: no-op run artifact shape ---
//
// Representative passing/failing-assertion CLI scenarios live in
// e2e/cases/passing-and-failing.repor (#109). The tests below verify `result.json`
// structure for a no-op run, which a `.repor` self-test cannot express directly.

#[test]
fn empty_script_is_noop_success() {
    let dir = TempDir::new().unwrap();
    let script = write_script(&dir, "empty.repor", "");

    reportage(&dir)
        .arg(script)
        .assert()
        .code(0)
        .stdout(predicates::str::contains("NO-OP"))
        .stdout(predicates::str::contains("no cases found"));

    let (json, run_dir) = read_single_result_json(&dir);
    assert_eq!(json["status"], "passed");
    assert_eq!(json["noop"], true);
    assert_eq!(json["summary"]["scripts"], 0);
    assert_eq!(json["summary"]["actions"], 0);
    assert_eq!(json["summary"]["assertions"], 0);
    assert_eq!(json["summary"]["passed"], 0);
    assert_eq!(json["summary"]["failed"], 0);
    assert_eq!(json["summary"]["errors"], 0);
    assert_eq!(json["tests"].as_array().unwrap().len(), 0);
    assert!(
        !run_dir.join("cases").exists(),
        "no-op run must not create case/checkpoint/evidence artifacts"
    );
}

#[test]
fn whitespace_only_script_is_noop_success() {
    let dir = TempDir::new().unwrap();
    let script = write_script(&dir, "whitespace.repor", " \n\t\n  \n");

    reportage(&dir)
        .arg(script)
        .assert()
        .code(0)
        .stdout(predicates::str::contains("NO-OP"));

    let (json, _run_dir) = read_single_result_json(&dir);
    assert_eq!(json["status"], "passed");
    assert_eq!(json["noop"], true);
    assert_eq!(json["summary"]["actions"], 0);
    assert_eq!(json["summary"]["assertions"], 0);
}

#[test]
fn timeline_projects_the_persisted_case_through_the_first_failure() {
    let dir = TempDir::new().unwrap();
    let script = write_script(
        &dir,
        "trace.repor",
        r#"before_each {
  write <"seed"> "private fixture"
  $ printf 'one'
  let value <- stdout_line
}
case "stop" {
  assert { file <"seed"> exists }
  $ printf 'two'; exit 7
  assert {
    exit 7
    any {
      stdout text contains "missing"
      stderr text contains "missing"
    }
  }
  $ true
}
"#,
    );
    reportage(&dir)
        .arg(script)
        .arg("--format=json")
        .assert()
        .code(1);
    let (manifest, root) = read_single_result_json(&dir);
    assert_eq!(manifest["schemaVersion"], 4);
    let test = &manifest["tests"][0];
    let timeline: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("test-1/timeline.json")).unwrap()).unwrap();
    assert_eq!(timeline["caseId"], test["id"]);
    let events = timeline["timeline"].as_array().unwrap();
    assert_eq!(
        events
            .iter()
            .map(|e| e["kind"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "write",
            "action",
            "binding",
            "assertion",
            "action",
            "assertion"
        ]
    );
    assert_eq!(events[0]["path"], "seed");
    assert!(!timeline.to_string().contains("private fixture"));
    assert_eq!(events[2]["actionRef"], "action-1");
    assert_eq!(events[2]["stream"], "stdout");
    assert_eq!(events[3]["checkpoint"], "initial");
    assert_eq!(events[4]["exitCode"], 7);
    assert_eq!(events[4]["source"], "$ printf 'two'; exit 7");
    assert!(events[4]["durationMs"].is_u64());
    assert_eq!(
        std::fs::read(root.join(events[4]["stdoutPath"].as_str().unwrap())).unwrap(),
        b"two"
    );
    assert_eq!(events[5]["status"], "failed");
    assert_eq!(events[5]["checkpoint"], "action-2");
    let expectations = &events[5]["expectations"];
    assert_eq!(expectations[0]["status"], "passed");
    assert_eq!(expectations[1]["sourceRange"]["endLine"], 14);
    let child = &expectations[1]["children"][0];
    assert_eq!(child["source"], r#"stdout text contains "missing""#);
    assert_eq!(child["sourceRange"]["startLine"], 12);
    assert_eq!(child["actualRef"], events[4]["stdoutPath"]);
    assert_eq!(child["status"], "failed");
    assert_eq!(
        reportage_core::artifact::project_timeline(test).unwrap(),
        timeline
    );
}

#[test]
fn actionless_cases_keep_their_own_steps_and_error_diagnostics() {
    let dir = TempDir::new().unwrap();
    let script = write_script(
        &dir,
        "writes.repor",
        r#"before_each {
  write <"seed"> "hello"
}
case "first" {
  assert { file <"seed"> exists }
}
case "second" {
  write <"seed"> "another"
  assert { file <"seed"> exists }
}
"#,
    );
    reportage(&dir).arg(script).assert().code(3);
    let (manifest, root) = read_single_result_json(&dir);
    let read = |n| -> serde_json::Value {
        serde_json::from_slice(
            &std::fs::read(root.join(format!("test-{n}/timeline.json"))).unwrap(),
        )
        .unwrap()
    };
    let first = read(1);
    let second = read(2);
    assert_eq!(first["status"], "passed");
    assert_eq!(first["timeline"][1]["sourceRange"]["startLine"], 5);
    assert_eq!(first["timeline"][0], second["timeline"][0]);
    assert_eq!(second["timeline"].as_array().unwrap().len(), 2);
    let failed = &second["timeline"][1];
    assert_eq!(failed["sourceRange"]["startLine"], 8);
    assert_eq!(failed["status"], "error");
    assert_eq!(failed["diagnosticRef"], manifest["diagnostics"][0]["id"]);
}
