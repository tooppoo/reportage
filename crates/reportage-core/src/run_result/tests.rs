use super::*;
use crate::result::{
    ActionRecord, ActionResult, AssertionBlockResult, FileError, NoCasesPolicy, RuntimeError,
    ScriptError,
};
use std::path::PathBuf;

fn passing_action() -> ActionRecord {
    ActionRecord {
        origin: StepOrigin::new(StepPhase::Case, 0),
        result: ActionResult::completed_for_test(
            "echo hello",
            Some(0),
            b"hello\n".to_vec(),
            vec![],
        ),
    }
}

fn report_with_cases(cases: Vec<CaseResult>) -> ExecutionReport {
    ExecutionReport {
        cases,
        ..ExecutionReport::default()
    }
}

#[test]
fn passed_case_produces_passed_status_and_evidence_references() {
    let case = CaseResult {
        name: "greets".to_string(),
        source_path: Some(PathBuf::from("hello.repor")),
        status: CaseStatus::Pass,
        actions: vec![passing_action()],
        assertion_blocks: vec![AssertionBlockResult {
            ignores: vec![],
            origin: StepOrigin::new(StepPhase::Case, 1),
            checkpoint_action_index: Some(0),
            expectations: vec![ExpectationResult {
                kind: ExpectationKind::StdoutContains {
                    expected_source: TextValueProvenance::Quoted("hello".to_string()),
                    actual: b"hello\n".to_vec(),
                },
                passed: true,
            }],
        }],
        steps: vec![],
        side_effects_executed: 0,
    };
    let report = report_with_cases(vec![case]);

    let doc = build_run_result_document(&report);

    assert_eq!(doc["status"], "passed");
    assert_eq!(doc["processExitCode"], 0);
    assert_eq!(doc["schemaVersion"], RUN_RESULT_SCHEMA_VERSION);
    assert_eq!(doc["noop"], false);
    assert!(doc["diagnostics"].as_array().unwrap().is_empty());
    assert_eq!(doc["tests"][0]["id"], "test-1");
    assert_eq!(doc["tests"][0]["status"], "passed");
    assert_eq!(
        doc["tests"][0]["actions"][0]["stdout"]["artifactRef"],
        "test-1/action-1/stdout.bin"
    );
    assert_eq!(doc["tests"][0]["actions"][0]["stdout"]["sizeBytes"], 6);
    assert_eq!(
        doc["tests"][0]["actions"][0]["stdout"]["sha256"],
        sha256_hex(b"hello\n")
    );
    // Captured bytes are never inlined: only the reference triple is present.
    assert!(
        doc["tests"][0]["actions"][0]["stdout"]
            .get("data")
            .is_none()
    );
    assert_eq!(
        doc["tests"][0]["assertions"][0]["expectation"]["actualRef"],
        "test-1/action-1/stdout.bin"
    );
    assert!(
        doc["tests"][0]["assertions"][0]["expectation"]
            .get("actual")
            .is_none()
    );
}

#[test]
fn sha256_hex_matches_known_digest() {
    // Digest of the empty input is a well-known SHA-256 test vector.
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}

#[test]
fn noop_report_produces_noop_true_and_empty_tests() {
    let report = report_with_cases(vec![]);

    let doc = build_run_result_document(&report);

    assert_eq!(doc["status"], "passed");
    assert_eq!(doc["processExitCode"], 0);
    assert_eq!(doc["noop"], true);
    assert!(doc["tests"].as_array().unwrap().is_empty());
    assert_eq!(doc["summary"]["scripts"], 0);
    assert_eq!(doc["summary"]["actions"], 0);
    assert_eq!(doc["summary"]["assertions"], 0);
}

#[test]
fn noop_report_under_fail_policy_is_an_error_that_stays_a_noop() {
    let mut report = report_with_cases(vec![]);
    report.no_cases = NoCasesPolicy::Fail;

    let doc = build_run_result_document(&report);

    assert_eq!(doc["status"], "error");
    assert_eq!(doc["processExitCode"], 2);
    assert_eq!(doc["noop"], true);
    assert!(doc["tests"].as_array().unwrap().is_empty());
}

#[test]
fn fail_policy_does_not_change_a_run_that_has_cases() {
    let case = CaseResult {
        name: "passes".to_string(),
        source_path: Some(PathBuf::from("pass.repor")),
        status: CaseStatus::Pass,
        actions: vec![passing_action()],
        assertion_blocks: vec![],
        steps: vec![],
        side_effects_executed: 0,
    };
    let mut report = report_with_cases(vec![case]);
    report.no_cases = NoCasesPolicy::Fail;

    let doc = build_run_result_document(&report);

    assert_eq!(doc["status"], "passed");
    assert_eq!(doc["processExitCode"], 0);
    assert_eq!(doc["noop"], false);
}

#[test]
fn assertion_failure_produces_failed_status_and_assertion_diagnostic() {
    let case = CaseResult {
        name: "wrong".to_string(),
        source_path: Some(PathBuf::from("fail.repor")),
        status: CaseStatus::Fail,
        actions: vec![passing_action()],
        assertion_blocks: vec![AssertionBlockResult {
            ignores: vec![],
            origin: StepOrigin::new(StepPhase::Case, 1),
            checkpoint_action_index: Some(0),
            expectations: vec![ExpectationResult {
                kind: ExpectationKind::StdoutContains {
                    expected_source: TextValueProvenance::Quoted("world".to_string()),
                    actual: b"hello\n".to_vec(),
                },
                passed: false,
            }],
        }],
        steps: vec![],
        side_effects_executed: 0,
    };
    let report = report_with_cases(vec![case]);

    let doc = build_run_result_document(&report);

    assert_eq!(doc["status"], "failed");
    assert_eq!(doc["processExitCode"], 1);
    let diagnostics = doc["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0]["category"], "assertion");
    assert_eq!(diagnostics[0]["severity"], "failure");
    assert_eq!(
        diagnostics[0]["code"],
        "assertion.stdout.text.contains.mismatch"
    );
    assert_eq!(
        doc["tests"][0]["assertions"][0]["diagnosticRef"],
        "diagnostic-1"
    );
}

#[test]
fn parse_error_produces_error_status_with_parse_category() {
    let mut report = report_with_cases(vec![]);
    report.file_errors.push(FileError {
        source_path: PathBuf::from("broken.repor"),
        kind: FileErrorKind::ParseError {
            message: "parse error at line 1".to_string(),
            diagnostic_code: DiagnosticCode::ParseSyntax,
            location: Some(DiagnosticLocation {
                line: 1,
                column: Some(3),
            }),
        },
    });

    let doc = build_run_result_document(&report);

    assert_eq!(doc["status"], "error");
    assert_eq!(doc["processExitCode"], 2);
    assert_eq!(doc["diagnostics"][0]["category"], "parse");
    assert_eq!(doc["diagnostics"][0]["code"], "parse.syntax");
    assert_eq!(doc["diagnostics"][0]["severity"], "error");
    assert_eq!(doc["diagnostics"][0]["location"]["line"], 1);
    assert_eq!(doc["diagnostics"][0]["location"]["column"], 3);
}

#[test]
fn parse_error_without_column_has_null_column_but_a_line() {
    // Not every `ParseError` variant carries a column (e.g. `EmptyCase` only knows the
    // line a construct started on) — see `parser::ParseError::to_diagnostic`.
    let mut report = report_with_cases(vec![]);
    report.file_errors.push(FileError {
        source_path: PathBuf::from("broken.repor"),
        kind: FileErrorKind::ParseError {
            message: "case 'x' has no steps".to_string(),
            diagnostic_code: DiagnosticCode::ParseEmptyCase,
            location: Some(DiagnosticLocation {
                line: 4,
                column: None,
            }),
        },
    });

    let doc = build_run_result_document(&report);

    assert_eq!(doc["diagnostics"][0]["location"]["line"], 4);
    assert!(doc["diagnostics"][0]["location"]["column"].is_null());
}

#[test]
fn non_parse_diagnostics_have_null_location() {
    // Semantic / runtime / assertion diagnostics never carry a location in v0: source
    // ranges are not yet tracked on the evaluator side. See issue #89's non-goals.
    let case = CaseResult {
        name: "wrong".to_string(),
        source_path: Some(PathBuf::from("fail.repor")),
        status: CaseStatus::Fail,
        actions: vec![passing_action()],
        assertion_blocks: vec![AssertionBlockResult {
            ignores: vec![],
            origin: StepOrigin::new(StepPhase::Case, 1),
            checkpoint_action_index: Some(0),
            expectations: vec![ExpectationResult {
                kind: ExpectationKind::StdoutContains {
                    expected_source: TextValueProvenance::Quoted("world".to_string()),
                    actual: b"hello\n".to_vec(),
                },
                passed: false,
            }],
        }],
        steps: vec![],
        side_effects_executed: 0,
    };
    let doc = build_run_result_document(&report_with_cases(vec![case]));

    assert!(doc["diagnostics"][0]["location"].is_null());
}

#[test]
fn read_error_produces_error_status_with_internal_category_and_no_code() {
    let mut report = report_with_cases(vec![]);
    report.file_errors.push(FileError {
        source_path: PathBuf::from("missing.repor"),
        kind: FileErrorKind::ReadError("No such file or directory".to_string()),
    });

    let doc = build_run_result_document(&report);

    assert_eq!(doc["status"], "error");
    assert_eq!(doc["diagnostics"][0]["category"], "internal");
    assert!(doc["diagnostics"][0].get("code").is_none());
}

#[test]
fn semantic_script_error_produces_error_status_with_semantic_category() {
    let case = CaseResult {
        name: "no action yet".to_string(),
        source_path: Some(PathBuf::from("noaction.repor")),
        status: CaseStatus::ScriptError(ScriptError {
            message: "uses a process expectation but no action has run yet".to_string(),
            diagnostic_code: Some(DiagnosticCode::SemanticExpectationRequiresAction),
            origin: Some(StepOrigin::new(StepPhase::Case, 0)),
        }),
        actions: vec![],
        assertion_blocks: vec![],
        steps: vec![],
        side_effects_executed: 0,
    };
    let report = report_with_cases(vec![case]);

    let doc = build_run_result_document(&report);

    assert_eq!(doc["status"], "error");
    assert_eq!(doc["processExitCode"], 2);
    assert_eq!(doc["tests"][0]["status"], "error");
    assert_eq!(doc["diagnostics"][0]["category"], "semantic");
    assert_eq!(
        doc["diagnostics"][0]["code"],
        "semantic.expectation.requires_action"
    );
}

#[test]
fn runtime_error_produces_error_status_with_runtime_category() {
    let case = CaseResult {
        name: "write conflict".to_string(),
        source_path: Some(PathBuf::from("runtimeerr.repor")),
        status: CaseStatus::RuntimeError(RuntimeError {
            message: "write step at step 2 failed: target path already exists".to_string(),
            diagnostic_code: Some(DiagnosticCode::StepWriteTargetExists),
            origin: Some(StepOrigin::new(StepPhase::Case, 1)),
        }),
        actions: vec![],
        assertion_blocks: vec![],
        steps: vec![],
        side_effects_executed: 1,
    };
    let report = report_with_cases(vec![case]);

    let doc = build_run_result_document(&report);

    assert_eq!(doc["status"], "error");
    assert_eq!(doc["processExitCode"], 3);
    assert_eq!(doc["diagnostics"][0]["category"], "runtime");
    assert_eq!(doc["diagnostics"][0]["code"], "step.write.target_exists");
}

#[test]
fn status_precedence_prefers_error_over_failed() {
    let failed_case = CaseResult {
        name: "fails".to_string(),
        source_path: Some(PathBuf::from("a.repor")),
        status: CaseStatus::Fail,
        actions: vec![],
        assertion_blocks: vec![],
        steps: vec![],
        side_effects_executed: 0,
    };
    let error_case = CaseResult {
        name: "errors".to_string(),
        source_path: Some(PathBuf::from("b.repor")),
        status: CaseStatus::RuntimeError(RuntimeError {
            message: "boom".to_string(),
            diagnostic_code: None,
            origin: None,
        }),
        actions: vec![],
        assertion_blocks: vec![],
        steps: vec![],
        side_effects_executed: 0,
    };
    let report = report_with_cases(vec![failed_case, error_case]);

    let doc = build_run_result_document(&report);

    assert_eq!(doc["status"], "error");
    assert_eq!(doc["summary"]["failed"], 1);
    assert_eq!(doc["summary"]["errors"], 1);
}

// --- Logical composition diagnostic attribution ---
//
// A composition's children are independently evaluated and never flipped by `not` (see
// `ExpectationKind::Logical`'s own doc comment): a child's raw `passed` does not indicate
// whether it is "responsible" for the composition's outcome. These tests pin down that a
// *passing* composition never contributes a `diagnostics[]` entry (even when one of its
// children individually "did not hold"), and a *failing* composition always contributes
// exactly one composition-level entry (even when every child individually "held").

#[test]
fn passing_not_composition_with_a_failing_child_produces_no_diagnostics() {
    // not { file <"x"> exists } passes because the file is genuinely missing, i.e. the
    // child itself did not hold.
    let case = CaseResult {
        name: "not passes".to_string(),
        source_path: Some(PathBuf::from("notpass.repor")),
        status: CaseStatus::Pass,
        actions: vec![passing_action()],
        assertion_blocks: vec![AssertionBlockResult {
            ignores: vec![],
            origin: StepOrigin::new(StepPhase::Case, 1),
            checkpoint_action_index: Some(0),
            expectations: vec![ExpectationResult {
                kind: ExpectationKind::Logical {
                    operator: crate::model::LogicalOperator::Not,
                    children: vec![ExpectationResult {
                        kind: ExpectationKind::FileExists {
                            path: "does-not-exist.txt".to_string(),
                            observation: FileExistsObservation::Missing,
                        },
                        passed: false,
                    }],
                },
                passed: true,
            }],
        }],
        steps: vec![],
        side_effects_executed: 0,
    };
    let report = report_with_cases(vec![case]);

    let doc = build_run_result_document(&report);

    assert_eq!(doc["status"], "passed");
    assert!(
        doc["diagnostics"].as_array().unwrap().is_empty(),
        "a passing composition must not contribute any diagnostic, \
         even when a child's own raw result is `failed`: {doc:#}"
    );
    assert!(
        doc["tests"][0]["assertions"][0]
            .get("diagnosticRef")
            .is_none()
    );
    assert!(
        doc["tests"][0]["assertions"][0]["expectation"]["children"][0]
            .get("diagnosticRef")
            .is_none(),
        "children must never carry their own diagnosticRef"
    );
}

#[test]
fn failing_not_composition_with_a_holding_child_produces_one_diagnostic() {
    // not { file <"x"> exists } fails because the file genuinely exists, i.e. the child
    // itself held (passed: true) — the opposite raw state from the case above, yet this
    // is the one that must produce a diagnostic.
    let case = CaseResult {
        name: "not fails".to_string(),
        source_path: Some(PathBuf::from("notfail.repor")),
        status: CaseStatus::Fail,
        actions: vec![passing_action()],
        assertion_blocks: vec![AssertionBlockResult {
            ignores: vec![],
            origin: StepOrigin::new(StepPhase::Case, 1),
            checkpoint_action_index: Some(0),
            expectations: vec![ExpectationResult {
                kind: ExpectationKind::Logical {
                    operator: crate::model::LogicalOperator::Not,
                    children: vec![ExpectationResult {
                        kind: ExpectationKind::FileExists {
                            path: "present.txt".to_string(),
                            observation: FileExistsObservation::RegularFile,
                        },
                        passed: true,
                    }],
                },
                passed: false,
            }],
        }],
        steps: vec![],
        side_effects_executed: 0,
    };
    let report = report_with_cases(vec![case]);

    let doc = build_run_result_document(&report);

    assert_eq!(doc["status"], "failed");
    let diagnostics = doc["diagnostics"].as_array().unwrap();
    assert_eq!(
        diagnostics.len(),
        1,
        "a failing composition must contribute exactly one diagnostic, \
         even when every child's own raw result is `passed`: {doc:#}"
    );
    assert_eq!(diagnostics[0]["category"], "assertion");
    assert!(diagnostics[0].get("code").is_none());
    assert_eq!(
        doc["tests"][0]["assertions"][0]["diagnosticRef"],
        "diagnostic-1"
    );
    assert!(
        doc["tests"][0]["assertions"][0]["expectation"]["children"][0]
            .get("diagnosticRef")
            .is_none(),
        "children must never carry their own diagnosticRef"
    );
}

// --- expectation kind coverage ---

#[test]
fn exit_expectation_kind_json_shape() {
    let case = CaseResult {
        name: "exit".to_string(),
        source_path: Some(PathBuf::from("exit.repor")),
        status: CaseStatus::Fail,
        actions: vec![passing_action()],
        assertion_blocks: vec![AssertionBlockResult {
            ignores: vec![],
            origin: StepOrigin::new(StepPhase::Case, 1),
            checkpoint_action_index: Some(0),
            expectations: vec![ExpectationResult {
                kind: ExpectationKind::Exit {
                    expected: 1,
                    actual: Some(0),
                },
                passed: false,
            }],
        }],
        steps: vec![],
        side_effects_executed: 0,
    };
    let doc = build_run_result_document(&report_with_cases(vec![case]));

    let expectation = &doc["tests"][0]["assertions"][0]["expectation"];
    assert_eq!(expectation["kind"], "exit");
    assert_eq!(expectation["expected"], 1);
    assert_eq!(expectation["actual"], 0);
    assert_eq!(
        doc["diagnostics"][0]["code"],
        "assertion.exit.equals.mismatch"
    );
}

#[test]
fn file_and_dir_expectation_kinds_json_shape() {
    let case = CaseResult {
        name: "file and dir".to_string(),
        source_path: Some(PathBuf::from("filedir.repor")),
        status: CaseStatus::Fail,
        actions: vec![],
        assertion_blocks: vec![AssertionBlockResult {
            ignores: vec![],
            origin: StepOrigin::new(StepPhase::Case, 0),
            checkpoint_action_index: None,
            expectations: vec![
                ExpectationResult {
                    kind: ExpectationKind::FileContains {
                        path: "out.txt".to_string(),
                        expected_source: TextValueProvenance::Quoted("ok".to_string()),
                        observation: FileContentObservation::NotFound,
                    },
                    passed: false,
                },
                ExpectationResult {
                    kind: ExpectationKind::DirExists {
                        path: "out".to_string(),
                        observation: DirExistsObservation::Missing,
                    },
                    passed: false,
                },
                ExpectationResult {
                    kind: ExpectationKind::DirContains {
                        path: "out".to_string(),
                        expected_entry: "a.txt".to_string(),
                        observation: DirContainsObservation::EntryMissing,
                    },
                    passed: false,
                },
            ],
        }],
        steps: vec![],
        side_effects_executed: 0,
    };
    let doc = build_run_result_document(&report_with_cases(vec![case]));

    let assertions = doc["tests"][0]["assertions"].as_array().unwrap();
    assert_eq!(assertions[0]["expectation"]["kind"], "fileContains");
    assert_eq!(assertions[0]["expectation"]["observed"], "notFound");
    assert_eq!(assertions[1]["expectation"]["kind"], "dirExists");
    assert_eq!(assertions[1]["expectation"]["observed"], "missing");
    assert_eq!(assertions[2]["expectation"]["kind"], "dirContains");
    assert_eq!(assertions[2]["expectation"]["observed"], "entryMissing");

    let diagnostics = doc["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 3);
    assert_eq!(
        diagnostics[0]["code"],
        "assertion.file.text.contains.mismatch"
    );
    assert_eq!(diagnostics[1]["code"], "assertion.dir.exists.missing");
    assert_eq!(
        diagnostics[2]["code"],
        "assertion.dir.contains.entry_missing"
    );
}

#[test]
fn file_text_equals_expectation_kind_json_shape() {
    let comparison = ContentsEqualsComparison::compare(b"hellp".to_vec(), b"hello".to_vec());
    let case = CaseResult {
        name: "file text equals".to_string(),
        source_path: Some(PathBuf::from("textequals.repor")),
        status: CaseStatus::Fail,
        actions: vec![],
        assertion_blocks: vec![AssertionBlockResult {
            ignores: vec![],
            origin: StepOrigin::new(StepPhase::Case, 0),
            checkpoint_action_index: None,
            expectations: vec![ExpectationResult {
                kind: ExpectationKind::FileTextEquals {
                    path: "out.txt".to_string(),
                    expected_source: TextValueProvenance::Quoted("hello".to_string()),
                    observation: ContentsEqualsObservation::Compared(comparison),
                },
                passed: false,
            }],
        }],
        steps: vec![],
        side_effects_executed: 0,
    };
    let doc = build_run_result_document(&report_with_cases(vec![case]));

    let expectation = &doc["tests"][0]["assertions"][0]["expectation"];
    assert_eq!(expectation["kind"], "fileTextEquals");
    assert_eq!(expectation["path"], "out.txt");
    assert_eq!(expectation["expectedSource"]["kind"], "quoted");
    assert_eq!(expectation["expectedSource"]["value"], "hello");
    assert_eq!(expectation["observed"], "compared");
    assert_eq!(expectation["outcome"], "mismatch");
    assert_eq!(
        doc["diagnostics"][0]["code"],
        "assertion.file.text.equals.mismatch"
    );
}

#[test]
fn contents_equals_fixture_source_and_stream_shapes_use_contract_field_names() {
    // The representative fixtures only exercise `bytes equals` with a workspace expected source (see tests/fixtures/run_result/contents_equals.repor).
    // Without this test, the `fixture` expected-source shape and `stderrContentsEquals` would have no coverage pinning their manifest field names against the schema.
    let mismatch = ContentsEqualsComparison::compare(b"hellp\n".to_vec(), b"hello\n".to_vec());
    let matching = ContentsEqualsComparison::compare(b"".to_vec(), b"".to_vec());
    let case = CaseResult {
        name: "bytes equals shapes".to_string(),
        source_path: Some(PathBuf::from("contentsequals.repor")),
        status: CaseStatus::Fail,
        actions: vec![passing_action()],
        assertion_blocks: vec![AssertionBlockResult {
            ignores: vec![],
            origin: StepOrigin::new(StepPhase::Case, 1),
            checkpoint_action_index: Some(0),
            expectations: vec![
                ExpectationResult {
                    kind: ExpectationKind::FileContentsEquals {
                        path: "actual.txt".to_string(),
                        expected_source: ContentsEqualsExpectedSource::Fixture(
                            "expected.txt".to_string(),
                        ),
                        observation: ContentsEqualsObservation::Compared(mismatch),
                    },
                    passed: false,
                },
                ExpectationResult {
                    kind: ExpectationKind::StderrContentsEquals {
                        expected_source: ContentsEqualsExpectedSource::Workspace(
                            "empty.txt".to_string(),
                        ),
                        comparison: matching,
                    },
                    passed: true,
                },
            ],
        }],
        steps: vec![],
        side_effects_executed: 0,
    };
    let doc = build_run_result_document(&report_with_cases(vec![case]));

    let file_expectation = &doc["tests"][0]["assertions"][0]["expectation"];
    assert_eq!(file_expectation["kind"], "fileContentsEquals");
    assert_eq!(file_expectation["expectedSource"]["kind"], "fixture");
    assert_eq!(file_expectation["expectedSource"]["path"], "expected.txt");
    assert_eq!(file_expectation["observed"], "compared");
    assert_eq!(file_expectation["outcome"], "mismatch");
    assert_eq!(file_expectation["actualSizeBytes"], 6);
    assert_eq!(file_expectation["expectedSizeBytes"], 6);
    let mismatch_json = &file_expectation["mismatch"];
    assert_eq!(mismatch_json["firstDiffOffset"], 4);
    assert_eq!(mismatch_json["firstDiffLine"], 1);
    assert!(mismatch_json["actualContext"].is_string());
    assert!(mismatch_json["expectedContext"].is_string());
    assert_eq!(
        doc["diagnostics"][0]["code"],
        "assertion.file.bytes.equals.mismatch"
    );

    let stderr_expectation = &doc["tests"][0]["assertions"][1]["expectation"];
    assert_eq!(stderr_expectation["kind"], "stderrContentsEquals");
    assert_eq!(stderr_expectation["expectedSource"]["kind"], "workspace");
    assert_eq!(
        stderr_expectation["actualRef"],
        "test-1/action-1/stderr.bin"
    );
    assert_eq!(stderr_expectation["outcome"], "match");
    assert!(stderr_expectation.get("mismatch").is_none());
}

#[test]
fn file_text_equals_heredoc_expected_source_json_shape() {
    // Mirrors `file_text_equals_expectation_kind_json_shape`, but for the `Heredoc` variant
    // of `TextValueProvenance`: the `Quoted` case above must not be the only one
    // exercised, since `text_equals_expected_source_json`'s two match arms are otherwise
    // untested on the `Heredoc` side.
    let comparison =
        ContentsEqualsComparison::compare(b"hello\nWORLD\n".to_vec(), b"hello\nworld\n".to_vec());
    let case = CaseResult {
        name: "file text equals heredoc".to_string(),
        source_path: Some(PathBuf::from("textequals.repor")),
        status: CaseStatus::Fail,
        actions: vec![],
        assertion_blocks: vec![AssertionBlockResult {
            ignores: vec![],
            origin: StepOrigin::new(StepPhase::Case, 0),
            checkpoint_action_index: None,
            expectations: vec![ExpectationResult {
                kind: ExpectationKind::FileTextEquals {
                    path: "out.txt".to_string(),
                    expected_source: TextValueProvenance::Heredoc("hello\nworld\n".to_string()),
                    observation: ContentsEqualsObservation::Compared(comparison),
                },
                passed: false,
            }],
        }],
        steps: vec![],
        side_effects_executed: 0,
    };
    let doc = build_run_result_document(&report_with_cases(vec![case]));

    let expectation = &doc["tests"][0]["assertions"][0]["expectation"];
    assert_eq!(expectation["expectedSource"]["kind"], "heredoc");
    assert_eq!(expectation["expectedSource"]["value"], "hello\nworld\n");
}

#[test]
fn checkpoint_reflects_the_action_in_effect_at_each_assertion_block() {
    // Two actions, two assertion blocks: the second block's checkpoint must reference the
    // second action, not the first.
    let case = CaseResult {
        name: "two actions".to_string(),
        source_path: Some(PathBuf::from("two.repor")),
        status: CaseStatus::Pass,
        actions: vec![passing_action(), passing_action()],
        assertion_blocks: vec![
            AssertionBlockResult {
                ignores: vec![],
                origin: StepOrigin::new(StepPhase::Case, 1),
                checkpoint_action_index: Some(0),
                expectations: vec![ExpectationResult {
                    kind: ExpectationKind::Exit {
                        expected: 0,
                        actual: Some(0),
                    },
                    passed: true,
                }],
            },
            AssertionBlockResult {
                ignores: vec![],
                origin: StepOrigin::new(StepPhase::Case, 3),
                checkpoint_action_index: Some(1),
                expectations: vec![ExpectationResult {
                    kind: ExpectationKind::Exit {
                        expected: 0,
                        actual: Some(0),
                    },
                    passed: true,
                }],
            },
        ],
        steps: vec![],
        side_effects_executed: 0,
    };
    let doc = build_run_result_document(&report_with_cases(vec![case]));

    let assertions = doc["tests"][0]["assertions"].as_array().unwrap();
    assert_eq!(assertions[0]["checkpoint"], "action-1");
    assert_eq!(assertions[1]["checkpoint"], "action-2");
}

#[test]
fn timeout_and_skipped_cases_record_termination_unreaped_diagnostic_and_run_origin() {
    use crate::result::{
        CaseInterruption, CoverageCollectionState, RecordedStep, RunInterruption, SkipReason,
        StepRecord,
    };
    use crate::supervision::{ActionStopReason, ActionTermination, CleanupStatus};
    use std::time::Duration;

    let mut timed_out_action =
        ActionResult::completed_for_test("sleep 10", None, b"partial".to_vec(), vec![]);
    timed_out_action.coverage_collection = CoverageCollectionState::Uncollected;
    timed_out_action.termination = ActionTermination {
        reason: ActionStopReason::RunTimedOut,
        cleanup: CleanupStatus::Unreaped,
        signal: Some(9),
        timeout_ms: Some(250),
    };

    let active_case = CaseResult {
        name: "active timed out".to_string(),
        source_path: Some(PathBuf::from("suite.repor")),
        status: CaseStatus::TimedOut(CaseInterruption {
            message: "run timed out after 250ms".to_string(),
            diagnostic_code: DiagnosticCode::RuntimeRunTimedOut,
            origin: Some(StepOrigin::new(StepPhase::Case, 0)),
        }),
        actions: vec![ActionRecord {
            origin: StepOrigin::new(StepPhase::Case, 0),
            result: timed_out_action,
        }],
        assertion_blocks: vec![],
        steps: vec![StepRecord {
            origin: StepOrigin::new(StepPhase::Case, 0),
            source: None,
            kind: RecordedStep::Action {
                duration: Duration::from_millis(250),
            },
        }],
        side_effects_executed: 0,
    };
    let skipped_case = CaseResult::skipped(
        "unstarted",
        std::path::Path::new("suite.repor"),
        SkipReason::RunTimedOut,
    );

    let mut report = report_with_cases(vec![active_case, skipped_case]);
    report.interruption = Some(RunInterruption::RunTimedOut { limit_ms: 250 });

    let doc = build_run_result_document(&report);
    assert_eq!(doc["status"], "timed_out");
    assert_eq!(doc["processExitCode"], 5);
    assert_eq!(doc["summary"]["timedOut"], 1);
    assert_eq!(doc["summary"]["skipped"], 1);
    assert_eq!(doc["tests"][0]["status"], "timed_out");
    assert_eq!(doc["tests"][0]["steps"][0]["status"], "timed_out");
    assert!(doc["tests"][0]["actions"][0]["exitCode"].is_null());
    assert_eq!(
        doc["tests"][0]["actions"][0]["coverageCollection"],
        "uncollected"
    );
    assert_eq!(
        doc["tests"][0]["actions"][0]["termination"]["reason"],
        "run_timed_out"
    );
    assert_eq!(
        doc["tests"][0]["actions"][0]["termination"]["cleanup"],
        "unreaped"
    );
    assert!(
        doc["tests"][0]["actions"][0]["termination"]["diagnosticRef"]
            .as_str()
            .is_some()
    );
    assert_eq!(doc["tests"][1]["status"], "skipped");
    assert_eq!(doc["tests"][1]["skipReason"]["kind"], "run_timed_out");

    let codes: Vec<&str> = doc["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["code"].as_str().unwrap())
        .collect();
    assert!(codes.contains(&"runtime.action.termination_incomplete"));
    assert!(codes.contains(&"runtime.run.timed_out"));
    assert!(
        doc["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["origin"]["kind"] == "source" && d["code"] == "runtime.run.timed_out")
    );

    let between_cases_skipped = CaseResult::skipped(
        "skipped between cases",
        std::path::Path::new("suite.repor"),
        SkipReason::RunTimedOut,
    );
    let mut between_report = report_with_cases(vec![between_cases_skipped]);
    between_report.interruption = Some(RunInterruption::RunTimedOut { limit_ms: 250 });
    let between_doc = build_run_result_document(&between_report);
    assert_eq!(between_doc["status"], "timed_out");
    assert_eq!(between_doc["processExitCode"], 5);
    assert!(
        between_doc["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["origin"]["kind"] == "run" && d["code"] == "runtime.run.timed_out")
    );

    // An earlier action_timed_out case must not suppress the run-level runtime.run.timed_out diagnostic
    // when the run deadline later expires between cases.
    let action_timeout_case = CaseResult {
        name: "earlier action timed out".to_string(),
        source_path: Some(PathBuf::from("suite.repor")),
        status: CaseStatus::TimedOut(CaseInterruption {
            message: "action timed out after 100ms".to_string(),
            diagnostic_code: DiagnosticCode::RuntimeActionTimedOut,
            origin: Some(StepOrigin::new(StepPhase::Case, 0)),
        }),
        actions: vec![ActionRecord {
            origin: StepOrigin::new(StepPhase::Case, 0),
            result: ActionResult {
                termination: ActionTermination {
                    reason: ActionStopReason::ActionTimedOut,
                    cleanup: CleanupStatus::Clean,
                    signal: Some(15),
                    timeout_ms: Some(100),
                },
                coverage_collection: CoverageCollectionState::Partial,
                ..ActionResult::completed_for_test("sleep 10", None, vec![], vec![])
            },
        }],
        assertion_blocks: vec![],
        steps: vec![StepRecord {
            origin: StepOrigin::new(StepPhase::Case, 0),
            source: None,
            kind: RecordedStep::Action {
                duration: Duration::from_millis(100),
            },
        }],
        side_effects_executed: 0,
    };
    let skipped_after_action_timeout = CaseResult::skipped(
        "later skipped by run timeout",
        std::path::Path::new("suite.repor"),
        SkipReason::RunTimedOut,
    );
    let mut mixed_timeout_report =
        report_with_cases(vec![action_timeout_case, skipped_after_action_timeout]);
    mixed_timeout_report.interruption = Some(RunInterruption::RunTimedOut { limit_ms: 250 });
    let mixed_doc = build_run_result_document(&mixed_timeout_report);
    assert!(
        mixed_doc["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "runtime.action.timed_out")
    );
    assert!(
        mixed_doc["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["origin"]["kind"] == "run" && d["code"] == "runtime.run.timed_out")
    );
}

#[test]
fn post_spawn_coverage_error_preserves_action_ref_and_streams_on_error_step() {
    use crate::result::{CoverageCollectionState, RecordedStep, StepRecord};
    use std::time::Duration;

    let mut action =
        ActionResult::completed_for_test("echo partial", Some(0), b"partial\n".to_vec(), vec![]);
    action.coverage_collection = CoverageCollectionState::Uncollected;
    let case = CaseResult {
        name: "coverage read failed".to_string(),
        source_path: Some(PathBuf::from("cov.repor")),
        status: CaseStatus::RuntimeError(RuntimeError {
            message: "failed to collect coverage files".to_string(),
            diagnostic_code: None,
            origin: Some(StepOrigin::new(StepPhase::Case, 0)),
        }),
        actions: vec![ActionRecord {
            origin: StepOrigin::new(StepPhase::Case, 0),
            result: action,
        }],
        assertion_blocks: vec![],
        steps: vec![StepRecord {
            origin: StepOrigin::new(StepPhase::Case, 0),
            source: None,
            kind: RecordedStep::Action {
                duration: Duration::from_millis(5),
            },
        }],
        side_effects_executed: 0,
    };
    let doc = build_run_result_document(&report_with_cases(vec![case]));
    assert_eq!(doc["tests"][0]["steps"][0]["status"], "error");
    assert_eq!(doc["tests"][0]["steps"][0]["actionRef"], "action-1");
    assert_eq!(doc["tests"][0]["actions"][0]["stdout"]["sizeBytes"], 8);
    assert_eq!(
        doc["tests"][0]["actions"][0]["coverageCollection"],
        "uncollected"
    );
}

#[test]
fn cancelled_run_records_cancelled_status_signal_exit_code_and_null_exit_expectation() {
    use crate::result::{
        CaseInterruption, CoverageCollectionState, RecordedStep, RunInterruption, SkipReason,
        StepRecord,
    };
    use crate::supervision::{ActionStopReason, ActionTermination, CancelSignal, CleanupStatus};
    use std::time::Duration;

    let mut signal_action = ActionResult::completed_for_test("kill -9 $$", None, vec![], vec![]);
    signal_action.coverage_collection = CoverageCollectionState::Partial;
    signal_action.termination = ActionTermination {
        reason: ActionStopReason::Signal,
        cleanup: CleanupStatus::Clean,
        signal: Some(9),
        timeout_ms: None,
    };

    let signal_case = CaseResult {
        name: "crashed before cancel".to_string(),
        source_path: Some(PathBuf::from("suite.repor")),
        status: CaseStatus::Fail,
        actions: vec![ActionRecord {
            origin: StepOrigin::new(StepPhase::Case, 0),
            result: signal_action,
        }],
        assertion_blocks: vec![AssertionBlockResult {
            ignores: vec![],
            origin: StepOrigin::new(StepPhase::Case, 1),
            checkpoint_action_index: Some(0),
            expectations: vec![ExpectationResult {
                kind: ExpectationKind::Exit {
                    expected: 0,
                    actual: None,
                },
                passed: false,
            }],
        }],
        steps: vec![],
        side_effects_executed: 0,
    };

    let mut cancelled_action = ActionResult::completed_for_test("sleep 10", None, vec![], vec![]);
    cancelled_action.coverage_collection = CoverageCollectionState::Partial;
    cancelled_action.termination = ActionTermination {
        reason: ActionStopReason::Cancelled,
        cleanup: CleanupStatus::EscalatedSigkill,
        signal: Some(9),
        timeout_ms: None,
    };

    let cancelled_case = CaseResult {
        name: "cancelled".to_string(),
        source_path: Some(PathBuf::from("suite.repor")),
        status: CaseStatus::Cancelled(CaseInterruption {
            message: "cancelled by SIGINT".to_string(),
            diagnostic_code: DiagnosticCode::RuntimeActionCancelled,
            origin: Some(StepOrigin::new(StepPhase::Case, 0)),
        }),
        actions: vec![ActionRecord {
            origin: StepOrigin::new(StepPhase::Case, 0),
            result: cancelled_action,
        }],
        assertion_blocks: vec![],
        steps: vec![StepRecord {
            origin: StepOrigin::new(StepPhase::Case, 0),
            source: None,
            kind: RecordedStep::Action {
                duration: Duration::from_millis(20),
            },
        }],
        side_effects_executed: 0,
    };
    let skipped_case = CaseResult::skipped(
        "skipped on cancel",
        std::path::Path::new("suite.repor"),
        SkipReason::Cancelled,
    );

    let mut report = report_with_cases(vec![signal_case, cancelled_case, skipped_case]);
    report.interruption = Some(RunInterruption::Cancelled(CancelSignal::SigInt));

    let doc = build_run_result_document(&report);
    assert_eq!(doc["status"], "cancelled");
    assert_eq!(doc["processExitCode"], 130);
    assert_eq!(doc["summary"]["failed"], 1);
    assert_eq!(doc["summary"]["cancelled"], 1);
    assert_eq!(doc["summary"]["skipped"], 1);
    assert!(
        doc["tests"][0]["assertions"][0]["expectation"]["actual"].is_null(),
        "signal-terminated process must record actual: null on exit expectation"
    );
    assert_eq!(doc["tests"][1]["status"], "cancelled");
    assert_eq!(doc["tests"][1]["steps"][0]["status"], "cancelled");
    assert_eq!(doc["tests"][2]["skipReason"]["kind"], "cancelled");
}
