use super::*;
use crate::result::{
    ActionRecord, ActionResult, AssertionBlockResult, FileError, NoCasesPolicy, RuntimeError,
    ScriptError,
};
use std::path::PathBuf;

fn passing_action() -> ActionRecord {
    ActionRecord {
        origin: StepOrigin::new(StepPhase::Case, 0),
        result: ActionResult {
            command: "echo hello".to_string(),
            exit_code: 0,
            stdout: b"hello\n".to_vec(),
            stderr: vec![],
            shim_invocations: vec![],
            shim_event_parse_warnings: vec![],
            coverage: vec![],
        },
    }
}

fn report_with_cases(cases: Vec<CaseResult>) -> ExecutionReport {
    ExecutionReport {
        cases,
        file_errors: vec![],
        no_cases: NoCasesPolicy::default(),
        coverage: CoverageCollection::default(),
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
                    actual: 0,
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
                        actual: 0,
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
                        actual: 0,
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
