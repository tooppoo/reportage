use super::*;

fn step(phase: &str, index: u64) -> Value {
    json!({"phase": phase, "index": index})
}

fn action(id: &str, origin: Value, exit_code: i64) -> Value {
    let test = "test-1";
    json!({
        "id": id,
        "command": "true",
        "step": origin,
        "exitCode": exit_code,
        "stdout": {"artifactRef": format!("{test}/{id}/stdout.bin"), "sizeBytes": 0, "sha256": ""},
        "stderr": {"artifactRef": format!("{test}/{id}/stderr.bin"), "sizeBytes": 0, "sha256": ""},
    })
}

fn test_doc(steps: Value, actions: Value, assertions: Value) -> Value {
    json!({
        "id": "test-1",
        "name": "case",
        "path": "case.repor",
        "status": "passed",
        "steps": steps,
        "actions": actions,
        "assertions": assertions,
    })
}

fn edges(graph: &Value) -> Vec<(String, String, String)> {
    graph["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["from"].as_str().unwrap().to_owned(),
                e["relation"].as_str().unwrap().to_owned(),
                e["to"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn has_edge(graph: &Value, from: &str, relation: &str, to: &str) -> bool {
    edges(graph).contains(&(from.to_owned(), relation.to_owned(), to.to_owned()))
}

fn node<'a>(graph: &'a Value, id: &str) -> &'a Value {
    graph["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap_or_else(|| panic!("no node {id} in {graph:#}"))
}

#[test]
fn a_write_is_available_to_every_later_action_including_one_that_errored() {
    let graph = project_evidence_graph(&test_doc(
        json!([
            {"kind": "write", "path": "in.txt", "status": "completed", "step": step("case", 0)},
            {"kind": "action", "actionRef": "action-1", "durationMs": 0, "status": "completed", "step": step("case", 1)},
            {"kind": "action", "durationMs": 0, "status": "error", "diagnosticRef": "diagnostic-1", "step": step("case", 2)},
        ]),
        json!([action("action-1", step("case", 1), 0)]),
        json!([]),
    ))
    .unwrap();

    assert!(has_edge(&graph, "step:case:0", "wrote", "workspace:in.txt"));
    assert!(has_edge(&graph, "step:case:0", "available_to", "action-1"));
    assert!(has_edge(
        &graph,
        "step:case:0",
        "available_to",
        "step:case:2"
    ));
    assert_eq!(node(&graph, "step:case:2")["diagnosticRef"], "diagnostic-1");
    assert!(has_edge(&graph, "action-1", "produced", "action-1/stdout"));
    assert_eq!(
        node(&graph, "action-1/stdout")["artifactRef"],
        "test-1/action-1/stdout.bin"
    );
}

#[test]
fn a_write_that_errored_creates_no_file_and_is_available_to_nothing() {
    let graph = project_evidence_graph(&test_doc(
        json!([
            {"kind": "write", "path": "in.txt", "status": "error", "diagnosticRef": "diagnostic-1", "step": step("case", 0)},
        ]),
        json!([]),
        json!([]),
    ))
    .unwrap();

    assert_eq!(edges(&graph), vec![]);
    assert!(
        graph["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|n| n["kind"] != "workspacePath")
    );
}

#[test]
fn nested_expectations_read_the_checkpoint_exit_status_and_expected_fixture() {
    let graph = project_evidence_graph(&test_doc(
        json!([
            {"kind": "action", "actionRef": "action-1", "durationMs": 0, "status": "completed", "step": step("case", 0)},
            {"kind": "assertion", "status": "passed", "step": step("case", 1),
             "expectationSources": [
                 {"source": "all { ... }", "sourceRange": {"startLine": 3, "endLine": 6}},
                 {"source": "exit 0", "sourceRange": {"startLine": 4, "endLine": 4}},
                 {"source": "file <\"out.txt\"> bytes equals @\"expected.txt\"", "sourceRange": {"startLine": 5, "endLine": 5}},
             ]},
        ]),
        json!([action("action-1", step("case", 0), 0)]),
        json!([{
            "id": "assertion-1",
            "status": "passed",
            "step": step("case", 1),
            "checkpoint": "action-1",
            "expectation": {"kind": "logical", "operator": "all", "status": "passed", "children": [
                {"kind": "exit", "expected": 0, "actual": 0, "status": "passed"},
                {"kind": "fileContentsEquals", "path": "out.txt", "status": "passed",
                 "expectedSource": {"kind": "fixture", "path": "expected.txt"}},
            ]},
        }]),
    ))
    .unwrap();

    assert!(has_edge(
        &graph,
        "step:case:1",
        "has_expectation",
        "assertion-1"
    ));
    assert!(has_edge(
        &graph,
        "assertion-1",
        "has_child",
        "assertion-1/0"
    ));
    assert!(has_edge(
        &graph,
        "action-1/exit",
        "asserted_by",
        "assertion-1/0"
    ));
    assert!(has_edge(
        &graph,
        "workspace:out.txt",
        "asserted_by",
        "assertion-1/1"
    ));
    assert!(has_edge(
        &graph,
        "fixture:expected.txt",
        "used_as_expected",
        "assertion-1/1"
    ));
    assert_eq!(node(&graph, "step:case:1")["checkpoint"], "action-1");
    assert_eq!(node(&graph, "assertion-1/0")["source"], "exit 0");
    assert_eq!(node(&graph, "assertion-1/1")["sourceRange"]["startLine"], 5);
    assert_eq!(node(&graph, "action-1/exit")["value"], 0);
}

#[test]
fn records_that_name_something_the_test_does_not_contain_yield_no_graph() {
    let binding_without_action = test_doc(
        json!([{"kind": "binding", "name": "x", "actionRef": "action-1", "stream": "stdout", "status": "completed", "step": step("case", 0)}]),
        json!([]),
        json!([]),
    );
    let write_with_undeclared_binding = test_doc(
        json!([{"kind": "write", "path": "a", "bindingRefs": ["x"], "status": "completed", "step": step("case", 0)}]),
        json!([]),
        json!([]),
    );
    let completed_action_without_result = test_doc(
        json!([{"kind": "action", "actionRef": "action-1", "durationMs": 0, "status": "completed", "step": step("case", 0)}]),
        json!([]),
        json!([]),
    );
    let evaluated_block_without_results = test_doc(
        json!([{"kind": "assertion", "status": "passed", "step": step("case", 0)}]),
        json!([]),
        json!([]),
    );

    let repeated_assertion_id = {
        let assertion = json!({
            "id": "assertion-1", "status": "passed", "step": step("case", 0), "checkpoint": "initial",
            "expectation": {"kind": "fileExists", "path": "a", "observed": "regularFile", "status": "passed"},
        });
        test_doc(
            json!([{"kind": "assertion", "status": "passed", "step": step("case", 0)}]),
            json!([]),
            json!([assertion.clone(), assertion]),
        )
    };

    for doc in [
        repeated_assertion_id,
        binding_without_action,
        write_with_undeclared_binding,
        completed_action_without_result,
        evaluated_block_without_results,
    ] {
        assert_eq!(project_evidence_graph(&doc), None, "{doc:#}");
    }
}

#[test]
fn coverage_is_execution_reach_that_no_expectation_can_assert() {
    let mut with_coverage = action("action-1", step("case", 0), 0);
    with_coverage["coverage"] = json!([
        {"artifactRef": "test-1/action-1/coverage/run.profraw", "sizeBytes": 3, "sha256": ""},
    ]);
    let steps = json!([
        {"kind": "action", "actionRef": "action-1", "durationMs": 0, "status": "completed", "step": step("case", 0)},
        {"kind": "assertion", "status": "passed", "step": step("case", 1)},
    ]);
    let assertion_reading = |actual_ref: &str| {
        json!([{
            "id": "assertion-1", "status": "passed", "step": step("case", 1), "checkpoint": "action-1",
            "expectation": {"kind": "stdoutEmpty", "actualRef": actual_ref, "actualSizeBytes": 0, "status": "passed"},
        }])
    };

    let graph = project_evidence_graph(&test_doc(
        steps.clone(),
        json!([with_coverage.clone()]),
        assertion_reading("test-1/action-1/stdout.bin"),
    ))
    .unwrap();
    let coverage = "coverage:test-1/action-1/coverage/run.profraw";
    assert_eq!(node(&graph, coverage)["kind"], "coverage");
    assert_eq!(
        node(&graph, coverage)["artifactRef"],
        "test-1/action-1/coverage/run.profraw"
    );
    let touching: Vec<_> = edges(&graph)
        .into_iter()
        .filter(|(from, _, to)| from == coverage || to == coverage)
        .collect();
    assert_eq!(
        touching,
        vec![(
            "action-1".to_owned(),
            "recorded_coverage".to_owned(),
            coverage.to_owned()
        )]
    );

    // A record claiming an expectation compared a coverage file names nothing an assertion can read.
    assert_eq!(
        project_evidence_graph(&test_doc(
            steps,
            json!([with_coverage]),
            assertion_reading("test-1/action-1/coverage/run.profraw"),
        )),
        None
    );
}

#[test]
fn signal_or_timed_out_action_with_null_exit_code_omits_exit_node_and_attaches_exit_assertion_to_action()
 {
    let null_exit_action = json!({
        "id": "action-1",
        "command": "sh -c 'kill -9 $$'",
        "step": step("case", 0),
        "exitCode": null,
        "stdout": {"artifactRef": "test-1/action-1/stdout.bin", "sizeBytes": 0, "sha256": ""},
        "stderr": {"artifactRef": "test-1/action-1/stderr.bin", "sizeBytes": 0, "sha256": ""},
    });

    let timed_out_graph = project_evidence_graph(&json!({
        "id": "test-1",
        "name": "timed out",
        "path": "case.repor",
        "status": "timed_out",
        "steps": [
            {
                "kind": "action",
                "actionRef": "action-1",
                "durationMs": 100,
                "status": "timed_out",
                "diagnosticRef": "diagnostic-1",
                "step": step("case", 0)
            }
        ],
        "actions": [null_exit_action.clone()],
        "assertions": []
    }))
    .unwrap();

    assert_eq!(timed_out_graph["schemaVersion"], 2);
    assert_eq!(timed_out_graph["status"], "timed_out");
    assert!(node(&timed_out_graph, "action-1")["exitCode"].is_null());
    assert_eq!(node(&timed_out_graph, "action-1")["status"], "timed_out");
    assert!(
        timed_out_graph["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|n| n["id"] != "action-1/exit"),
        "null exitCode must not synthesize an exitCode node"
    );
    assert!(has_edge(
        &timed_out_graph,
        "action-1",
        "produced",
        "action-1/stdout"
    ));

    let crash_graph = project_evidence_graph(&json!({
        "id": "test-1",
        "name": "signal crash asserted",
        "path": "case.repor",
        "status": "failed",
        "steps": [
            {"kind": "action", "actionRef": "action-1", "durationMs": 5, "status": "completed", "step": step("case", 0)},
            {"kind": "assertion", "status": "failed", "step": step("case", 1)}
        ],
        "actions": [null_exit_action.clone()],
        "assertions": [{
            "id": "assertion-1",
            "status": "failed",
            "step": step("case", 1),
            "checkpoint": "action-1",
            "diagnosticRef": "diagnostic-1",
            "expectation": {"kind": "exit", "expected": 0, "actual": null, "status": "failed", "diagnosticRef": "diagnostic-1"}
        }]
    }))
    .unwrap();

    assert!(has_edge(
        &crash_graph,
        "step:case:1",
        "has_expectation",
        "assertion-1"
    ));
    assert!(
        crash_graph["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|n| n["id"] != "action-1/exit")
    );
    assert!(
        edges(&crash_graph)
            .iter()
            .all(|(_, rel, to)| !(rel == "asserted_by" && to == "assertion-1"))
    );

    let inconsistent_null_actual = json!({
        "id": "test-1",
        "name": "inconsistent exit",
        "path": "case.repor",
        "status": "failed",
        "steps": [
            {"kind": "action", "actionRef": "action-1", "durationMs": 5, "status": "completed", "step": step("case", 0)},
            {"kind": "assertion", "status": "failed", "step": step("case", 1)}
        ],
        "actions": [action("action-1", step("case", 0), 0)],
        "assertions": [{
            "id": "assertion-1",
            "status": "failed",
            "step": step("case", 1),
            "checkpoint": "action-1",
            "diagnosticRef": "diagnostic-1",
            "expectation": {"kind": "exit", "expected": 0, "actual": null, "status": "failed", "diagnosticRef": "diagnostic-1"}
        }]
    });
    assert_eq!(project_evidence_graph(&inconsistent_null_actual), None);

    let post_spawn_error = project_evidence_graph(&json!({
        "id": "test-1",
        "name": "post-spawn coverage failure",
        "path": "case.repor",
        "status": "error",
        "steps": [
            {
                "kind": "action",
                "actionRef": "action-1",
                "durationMs": 5,
                "status": "error",
                "diagnosticRef": "diagnostic-1",
                "step": step("case", 0)
            }
        ],
        "actions": [action("action-1", step("case", 0), 0)],
        "assertions": []
    }))
    .unwrap();
    assert_eq!(node(&post_spawn_error, "action-1")["status"], "error");
    assert!(has_edge(
        &post_spawn_error,
        "action-1",
        "produced",
        "action-1/stdout"
    ));
}
