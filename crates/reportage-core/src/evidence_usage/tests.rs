use serde_json::json;

use super::*;

/// One action that printed 3 bytes to stdout and exited 7, followed by `steps_after`.
fn case(status: &str, steps_after: Value, assertions: Value) -> Value {
    let mut steps = vec![json!({
        "kind": "action", "actionRef": "action-1", "durationMs": 0, "status": "completed",
        "step": {"phase": "case", "index": 0},
    })];
    steps.extend(steps_after.as_array().unwrap().iter().cloned());
    json!({
        "id": "test-1",
        "name": "case",
        "path": "case.repor",
        "status": status,
        "steps": steps,
        "actions": [{
            "id": "action-1",
            "command": "true",
            "step": {"phase": "case", "index": 0},
            "exitCode": 7,
            "stdout": {"artifactRef": "test-1/action-1/stdout.bin", "sizeBytes": 3, "sha256": ""},
            "stderr": {"artifactRef": "test-1/action-1/stderr.bin", "sizeBytes": 0, "sha256": ""},
        }],
        "assertions": assertions,
    })
}

fn let_stdout(name: &str, index: u64) -> Value {
    json!({
        "kind": "binding", "name": name, "actionRef": "action-1", "stream": "stdout",
        "status": "completed", "step": {"phase": "case", "index": index},
    })
}

fn assert_step(index: u64) -> Value {
    json!({"kind": "assertion", "status": "passed", "step": {"phase": "case", "index": index}})
}

fn assertion(index: u64, expectation: Value) -> Value {
    json!({
        "id": "assertion-1", "status": "passed", "step": {"phase": "case", "index": index},
        "checkpoint": "action-1", "expectation": expectation,
    })
}

fn usage<'a>(report: &'a CaseEvidenceUsage, id: &str) -> &'a EvidenceUsage {
    report.evidence.iter().find(|e| e.id == id).unwrap()
}

#[test]
fn unasserted_observations_are_structured_findings_that_keep_what_was_observed() {
    let report = analyze_evidence_usage(&case(
        "passed",
        json!([assert_step(1)]),
        json!([assertion(
            1,
            json!({"kind": "stderrEmpty", "actualRef": "test-1/action-1/stderr.bin", "status": "passed"})
        )]),
    ))
    .unwrap();

    assert_eq!(
        serde_json::to_value(&report).unwrap(),
        json!({
                "schemaVersion": 3,
            "caseId": "test-1",
            "name": "case",
            "path": "case.repor",
            "status": "passed",
            "evidence": [
                {"id": "action-1/stdout", "actionRef": "action-1", "kind": "stdout",
                 "artifactRef": "test-1/action-1/stdout.bin", "sizeBytes": 3,
                 "assertedBy": [], "usedAsExpectedBy": [], "capturedBy": []},
                {"id": "action-1/stderr", "actionRef": "action-1", "kind": "stderr",
                 "artifactRef": "test-1/action-1/stderr.bin", "sizeBytes": 0,
                 "assertedBy": ["assertion-1"], "usedAsExpectedBy": [], "capturedBy": []},
                {"id": "action-1/exit", "actionRef": "action-1", "kind": "exitCode", "value": 7,
                 "assertedBy": [], "usedAsExpectedBy": [], "capturedBy": []},
            ],
            "findings": [
                {"kind": "unasserted_evidence", "evidenceRef": "action-1/stdout"},
                {"kind": "unasserted_evidence", "evidenceRef": "action-1/exit"},
            ],
        })
    );
}

#[test]
fn an_expectation_nested_in_a_composition_asserts_its_evidence_even_when_it_did_not_hold() {
    let report = analyze_evidence_usage(&case(
        "passed",
        json!([assert_step(1)]),
        json!([assertion(
            1,
            json!({"kind": "logical", "operator": "not", "status": "passed", "children": [
                {"kind": "exit", "expected": 0, "actual": 7, "status": "failed"},
            ]})
        )]),
    ))
    .unwrap();

    assert_eq!(
        usage(&report, "action-1/exit").asserted_by,
        ["assertion-1/0"]
    );
}

#[test]
fn evidence_reaching_an_expectation_only_through_bindings_is_traced_but_still_unasserted() {
    let report = analyze_evidence_usage(&case(
        "passed",
        json!([let_stdout("a", 1), let_stdout("b", 2), let_stdout("unused", 3), assert_step(4)]),
        json!([assertion(
            4,
            json!({
                "kind": "fileTextEquals", "path": "out.txt", "status": "passed",
                "expectedSource": {"kind": "interpolated", "references": [{"name": "a"}, {"name": "b"}]},
            })
        )]),
    ))
    .unwrap();

    let stdout = usage(&report, "action-1/stdout");
    assert_eq!(stdout.asserted_by, [""; 0]);
    assert_eq!(stdout.used_as_expected_by, ["assertion-1"]);
    assert_eq!(
        stdout.captured_by,
        ["step:case:1", "step:case:2", "step:case:3"]
    );
    assert!(
        report
            .findings
            .unwrap()
            .contains(&EvidenceFinding::UnassertedEvidence {
                evidence_ref: "action-1/stdout".to_owned(),
                ignored: None,
            })
    );
}

#[test]
fn a_case_that_did_not_pass_reports_usage_without_judging_it() {
    for status in ["failed", "error", "timed_out", "cancelled"] {
        let report = analyze_evidence_usage(&case(status, json!([]), json!([]))).unwrap();
        assert_eq!(report.evidence.len(), 3, "{status}");
        assert_eq!(report.findings, None, "{status}");
        assert!(
            serde_json::to_value(&report)
                .unwrap()
                .get("findings")
                .is_none(),
            "{status}"
        );
    }
}

#[test]
fn records_that_yield_no_graph_yield_no_usage() {
    let mut dangling = case("passed", json!([]), json!([]));
    dangling["actions"] = json!([]);
    assert_eq!(analyze_evidence_usage(&dangling), None);
}

/// Ids of the findings shown by default for a passed case whose only action is described by
/// `[exit code, stdout size, stderr size]`.
fn notable([exit, stdout, stderr]: [u64; 3], steps: Value) -> Vec<String> {
    let mut case = case("passed", steps, json!([]));
    let action = &mut case["actions"][0];
    action["exitCode"] = json!(exit);
    action["stdout"]["sizeBytes"] = json!(stdout);
    action["stderr"]["sizeBytes"] = json!(stderr);
    let report = analyze_evidence_usage(&case).unwrap();
    assert_eq!(report.findings.as_ref().unwrap().len(), 3);
    let shown = report.notable_findings().unwrap();
    shown.iter().map(|usage| usage.id.clone()).collect()
}

#[test]
fn only_output_that_exists_and_a_nonzero_exit_code_are_shown_by_default() {
    assert_eq!(notable([0, 0, 0], json!([])), Vec::<String>::new());
    assert_eq!(notable([1, 0, 0], json!([])), ["action-1/exit"]);
    assert_eq!(notable([0, 1, 0], json!([])), ["action-1/stdout"]);
    assert_eq!(notable([0, 0, 1], json!([])), ["action-1/stderr"]);
}

#[test]
fn output_captured_by_a_binding_is_not_shown_by_default_even_when_the_binding_is_unused() {
    assert_eq!(
        notable([0, 1, 1], json!([let_stdout("unused", 1)])),
        ["action-1/stderr"]
    );
}

#[test]
fn an_unjudged_case_has_no_verdict_to_show_rather_than_an_empty_one() {
    let failed = case("failed", json!([]), json!([]));
    let report = analyze_evidence_usage(&failed).unwrap();
    assert_eq!(report.notable_findings(), None);
}

fn ignore(id: &str, checkpoint: &str, subject: &str) -> Value {
    json!({
        "id": id, "step": {"phase": "case", "index": 1}, "checkpoint": checkpoint,
        "subject": subject, "reason": format!("{subject} is not under test"),
    })
}

#[test]
fn an_ignored_finding_names_its_ignore_entry_and_is_not_shown_by_default() {
    let mut passed = case("passed", json!([assert_step(1)]), json!([]));
    passed["ignores"] = json!([
        ignore("ignore-1", "action-1", "stdout"),
        ignore("ignore-2", "action-1", "exit")
    ]);
    let report = analyze_evidence_usage(&passed).unwrap();

    assert_eq!(
        serde_json::to_value(&report).unwrap()["findings"],
        json!([
            {"kind": "unasserted_evidence", "evidenceRef": "action-1/stdout",
             "ignoredBy": "ignore-1", "reason": "stdout is not under test"},
            {"kind": "unasserted_evidence", "evidenceRef": "action-1/stderr"},
            {"kind": "unasserted_evidence", "evidenceRef": "action-1/exit",
             "ignoredBy": "ignore-2", "reason": "exit is not under test"},
        ])
    );
    // Without the ignores, the 3-byte stdout and exit code 7 would both be shown.
    assert_eq!(
        report.notable_findings().unwrap(),
        Vec::<&EvidenceUsage>::new()
    );
    let ignored: Vec<_> = report
        .ignored_findings()
        .unwrap()
        .into_iter()
        .map(|(usage, ignored)| (usage.id.as_str(), ignored.ignored_by.as_str()))
        .collect();
    assert_eq!(
        ignored,
        [
            ("action-1/stdout", "ignore-1"),
            ("action-1/exit", "ignore-2")
        ]
    );
}

#[test]
fn an_unjudged_case_keeps_its_ignores_out_of_any_verdict() {
    let mut failed = case("failed", json!([assert_step(1)]), json!([]));
    failed["ignores"] = json!([ignore("ignore-1", "action-1", "stdout")]);
    let report = analyze_evidence_usage(&failed).unwrap();
    assert_eq!(report.ignored_findings(), None);
}

#[test]
fn an_ignore_that_names_no_observation_yields_no_usage() {
    let mut dangling = case("passed", json!([assert_step(1)]), json!([]));
    dangling["ignores"] = json!([ignore("ignore-1", "action-2", "stdout")]);
    assert_eq!(analyze_evidence_usage(&dangling), None);
}
