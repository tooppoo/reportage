//! Relations of a schema-valid canonical manifest that JSON Schema cannot express.
use std::collections::{HashMap, HashSet};

use reportage_core::artifact::{action_id, test_id};
use serde_json::Value;

use super::{items, verify_files::safe_component};

pub fn layout(test: &Value, action: &Value, name: &str, path: &str) -> bool {
    let test = test["id"].as_str().unwrap();
    let action = action["id"].as_str().unwrap();
    if !path.split('/').all(safe_component) || !safe_component(test) || !safe_component(action) {
        return false;
    }
    let prefix = format!("{test}/{action}/");
    if name.starts_with("coverage/") {
        path.strip_prefix(&format!("{prefix}coverage/"))
            .is_some_and(|rest| !rest.is_empty())
    } else {
        path == format!("{prefix}{name}.bin")
    }
}

fn is_timeout_or_cancel_code(code: Option<&str>) -> bool {
    matches!(
        code,
        Some(
            "runtime.action.timed_out"
                | "runtime.run.timed_out"
                | "runtime.action.cancelled"
                | "runtime.run.cancelled"
                | "runtime.action.termination_incomplete"
        )
    )
}

pub fn outcome(doc: &Value) -> Result<(), &'static str> {
    let tests = doc["tests"].as_array().unwrap();
    let summary = &doc["summary"];
    let count_status = |status| tests.iter().filter(|t| t["status"] == status).count();
    let scripts = tests
        .iter()
        .filter_map(|t| t["path"].as_str().map(std::path::Path::new))
        .collect::<HashSet<_>>()
        .len();
    let scripts = if scripts == 0 { tests.len() } else { scripts };

    let file_errors = if tests.is_empty() {
        items(&doc["diagnostics"])
            .filter(|d| {
                d["severity"] == "error"
                    && d["origin"]["kind"] == "source"
                    && !is_timeout_or_cancel_code(d["code"].as_str())
            })
            .count()
    } else {
        0
    };
    let error_tests = count_status("error");
    let errors = file_errors + error_tests;
    let non_interruption_error_diags = items(&doc["diagnostics"])
        .filter(|d| d["severity"] == "error" && !is_timeout_or_cancel_code(d["code"].as_str()))
        .count();
    if non_interruption_error_diags < errors {
        return Err("missing_error_diagnostic");
    }

    for (key, count) in [
        ("scripts", scripts),
        (
            "actions",
            tests.iter().map(|t| items(&t["actions"]).count()).sum(),
        ),
        (
            "assertions",
            tests.iter().map(|t| items(&t["assertions"]).count()).sum(),
        ),
        ("passed", count_status("passed")),
        ("failed", count_status("failed")),
        ("errors", errors),
        ("timedOut", count_status("timed_out")),
        ("cancelled", count_status("cancelled")),
        ("skipped", count_status("skipped")),
    ] {
        if summary[key].as_u64() != Some(count as u64) {
            return Err("summary_mismatch");
        }
    }

    let has_cancelled = count_status("cancelled") > 0
        || tests.iter().any(|t| t["skipReason"]["kind"] == "cancelled")
        || items(&doc["diagnostics"]).any(|d| {
            matches!(
                d["code"].as_str(),
                Some("runtime.action.cancelled" | "runtime.run.cancelled")
            )
        });
    let has_timed_out = count_status("timed_out") > 0
        || tests
            .iter()
            .any(|t| t["skipReason"]["kind"] == "run_timed_out")
        || items(&doc["diagnostics"]).any(|d| {
            matches!(
                d["code"].as_str(),
                Some("runtime.action.timed_out" | "runtime.run.timed_out")
            )
        });
    let noop = tests.is_empty() && errors == 0 && !has_cancelled && !has_timed_out;
    if doc["noop"] != noop {
        return Err("noop_mismatch");
    }

    if has_cancelled {
        if doc["status"] != "cancelled"
            || !matches!(doc["processExitCode"].as_i64(), Some(130 | 143))
        {
            return Err("run_outcome_mismatch");
        }
        return Ok(());
    }

    let has_runtime_error = items(&doc["diagnostics"])
        .any(|d| d["category"] == "runtime" && !is_timeout_or_cancel_code(d["code"].as_str()));
    let (status, exit) = if has_runtime_error {
        ("error", 3)
    } else if errors > 0 || (noop && doc["status"] == "error") {
        ("error", 2)
    } else if has_timed_out {
        ("timed_out", 5)
    } else if count_status("failed") > 0 {
        ("failed", 1)
    } else {
        ("passed", 0)
    };
    if doc["status"] != status || doc["processExitCode"] != exit {
        return Err("run_outcome_mismatch");
    }
    Ok(())
}

pub fn references(doc: &Value) -> Result<(), (String, &'static str)> {
    let mut diagnostics = HashMap::new();
    let cases: HashSet<_> = items(&doc["tests"])
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    for (index, diagnostic) in items(&doc["diagnostics"]).enumerate() {
        let invalid = |reason| (format!("/diagnostics/{index}"), reason);
        if diagnostics
            .insert(diagnostic["id"].as_str().unwrap(), diagnostic)
            .is_some()
        {
            return Err(invalid("duplicate_diagnostic_id"));
        }
        if diagnostic["origin"]["kind"] == "test"
            && !cases.contains(diagnostic["origin"]["test"].as_str().unwrap())
        {
            return Err(invalid("unknown_diagnostic_origin"));
        }
        if (diagnostic["category"] == "assertion") != (diagnostic["severity"] == "failure") {
            return Err(invalid("diagnostic_severity_mismatch"));
        }
    }

    let mut used = HashSet::new();
    for (index, test) in items(&doc["tests"]).enumerate() {
        case_references(doc, test, index, &diagnostics, &mut used)
            .map_err(|reason| (format!("/tests/{index}"), reason))?;
    }
    // Step-attributed diagnostics must be reachable from the corresponding case record.
    if diagnostics.values().any(|d| {
        !used.contains(d["id"].as_str().unwrap())
            && (d.get("step").is_some()
                || d["origin"]["kind"] == "test"
                || d["severity"] == "failure")
    }) {
        return Err(("/diagnostics".to_owned(), "unreferenced_diagnostic"));
    }
    Ok(())
}

fn case_references<'a>(
    doc: &'a Value,
    test: &Value,
    index: usize,
    diagnostics: &HashMap<&'a str, &'a Value>,
    used: &mut HashSet<&'a str>,
) -> Result<(), &'static str> {
    if test["id"] != test_id(index) {
        return Err("invalid_case_id");
    }
    if (test["status"] == "skipped") != test.get("skipReason").is_some() {
        return Err("case_status_mismatch");
    }
    if test["status"] == "skipped" {
        if items(&test["steps"]).next().is_some()
            || items(&test["actions"]).next().is_some()
            || items(&test["assertions"]).next().is_some()
            || items(&test["ignores"]).next().is_some()
        {
            return Err("unaccounted_case_record");
        }
        return Ok(());
    }
    for (i, action) in items(&test["actions"]).enumerate() {
        if action["id"] != action_id(i) {
            return Err("invalid_action_id");
        }
        let termination = &action["termination"];
        let cleanup = termination["cleanup"].as_str().unwrap_or_default();
        if (cleanup == "unreaped") != termination.get("diagnosticRef").is_some() {
            return Err("termination_cleanup_mismatch");
        }
        if let Some(diag_ref) = termination.get("diagnosticRef") {
            let reference = diag_ref.as_str().ok_or("missing_diagnostic_ref")?;
            let (&id, diagnostic) = diagnostics
                .get_key_value(reference)
                .ok_or("unknown_diagnostic_ref")?;
            if !same_case(diagnostic, test)
                || diagnostic["step"] != action["step"]
                || diagnostic["category"] != "runtime"
                || diagnostic["code"] != "runtime.action.termination_incomplete"
                || !used.insert(id)
            {
                return Err("diagnostic_attribution_mismatch");
            }
        }
        let coverage_state = action["coverageCollection"].as_str().unwrap_or_default();
        let coverage_enabled = doc["coverage"]["collect"] != false;
        if coverage_enabled == (coverage_state == "disabled") {
            return Err("invalid_coverage_setting");
        }
        if matches!(coverage_state, "disabled" | "uncollected") && action.get("coverage").is_some()
        {
            return Err("invalid_coverage_setting");
        }
        if let Some(coverage) = action.get("coverage") {
            if !coverage_enabled || items(coverage).count() == 0 {
                return Err("invalid_coverage_setting");
            }
            if !coverage
                .as_array()
                .unwrap()
                .windows(2)
                .all(|pair| pair[0]["artifactRef"].as_str() < pair[1]["artifactRef"].as_str())
            {
                return Err("coverage_order_or_duplicate");
            }
        }
    }
    for (collection, prefix) in [("assertions", "assertion"), ("ignores", "ignore")] {
        for (i, record) in items(&test[collection]).enumerate() {
            if record["id"] != format!("{prefix}-{}", i + 1) {
                return Err("invalid_record_id");
            }
        }
    }

    let mut checkpoint = "initial";
    let mut phase = "";
    let mut index = 0;
    let mut bindings = HashMap::new();
    let mut action_count = 0;
    let mut terminal = None;
    let mut body_assertion = false;
    let mut assertions = items(&test["assertions"]).peekable();
    let mut ignores = items(&test["ignores"]).peekable();
    for step in items(&test["steps"]) {
        let next_phase = step["step"]["phase"].as_str().unwrap();
        if next_phase != phase {
            if phase == "case" {
                return Err("invalid_step_order");
            }
            phase = next_phase;
            index = 0;
            checkpoint = "initial";
        }
        if terminal.is_some() || step["step"]["index"] != index {
            return Err("invalid_step_order");
        }
        index += 1;
        let step_status = step["status"].as_str().unwrap();
        let error = step_status == "error";
        let interrupted = matches!(step_status, "timed_out" | "cancelled");
        if error || interrupted {
            check_diagnostic(step, test, diagnostics, used, false)?;
            terminal = Some(step_status);
        } else if step.get("diagnosticRef").is_some() {
            return Err("unexpected_diagnostic_ref");
        }
        match step["kind"].as_str().unwrap() {
            "action" if !error || step.get("actionRef").is_some() => {
                let action_ref = step["actionRef"].as_str().unwrap();
                let action = test["actions"]
                    .get(action_count)
                    .filter(|a| a["id"] == action_ref && a["step"] == step["step"])
                    .ok_or("unaccounted_case_record")?;
                let reason = action["termination"]["reason"].as_str().unwrap_or_default();
                let valid_pair = match step_status {
                    "completed" => matches!(reason, "completed" | "signal"),
                    "timed_out" => matches!(reason, "action_timed_out" | "run_timed_out"),
                    "cancelled" => reason == "cancelled",
                    "error" => matches!(reason, "completed" | "signal"),
                    _ => false,
                };
                if !valid_pair {
                    return Err("termination_reason_mismatch");
                }
                if !error {
                    checkpoint = action_ref;
                }
                action_count += 1;
            }
            "action" => {}
            "binding" => {
                if checkpoint == "initial" || step["actionRef"] != checkpoint {
                    return Err("binding_checkpoint_mismatch");
                }
                if !error
                    && bindings
                        .insert(
                            step["name"].as_str().unwrap(),
                            (action_count - 1, &step["stream"]),
                        )
                        .is_some()
                {
                    return Err("duplicate_binding");
                }
            }
            "write" => {
                let mut names = HashSet::new();
                if !items(&step["bindingRefs"])
                    .all(|name| bindings.contains_key(name.as_str().unwrap()) && names.insert(name))
                {
                    return Err("invalid_write_binding");
                }
            }
            "assertion" if !error => {
                let mut failed = false;
                let mut expectation_count = 0;
                body_assertion |= phase == "case";
                let action = if checkpoint == "initial" {
                    None
                } else {
                    test["actions"].get(action_count - 1)
                };
                while let Some(assertion) = assertions.next_if(|a| a["step"] == step["step"]) {
                    let expectation = &assertion["expectation"];
                    expectation_count += expectation_nodes(expectation);
                    if assertion["checkpoint"] != checkpoint
                        || assertion["status"] != expectation["status"]
                        || assertion.get("diagnosticRef") != expectation.get("diagnosticRef")
                    {
                        return Err("assertion_reference_mismatch");
                    }
                    if assertion["status"] == "failed" {
                        failed = true;
                        check_diagnostic(assertion, test, diagnostics, used, true)?;
                    } else if assertion.get("diagnosticRef").is_some() {
                        return Err("unexpected_diagnostic_ref");
                    }
                    check_expectation(expectation, action, &bindings, false)?;
                }
                while let Some(ignore) = ignores.next_if(|a| a["step"] == step["step"]) {
                    if checkpoint == "initial" || ignore["checkpoint"] != checkpoint {
                        return Err("ignore_checkpoint_mismatch");
                    }
                }
                if step
                    .get("expectationSources")
                    .is_some_and(|sources| items(sources).count() != expectation_count)
                {
                    return Err("expectation_source_count_mismatch");
                }
                if step["status"] != if failed { "failed" } else { "passed" } {
                    return Err("assertion_block_status_mismatch");
                }
                if failed {
                    terminal = Some("failed");
                }
            }
            _ => {}
        }
    }
    if assertions.next().is_some()
        || ignores.next().is_some()
        || action_count != items(&test["actions"]).count()
    {
        return Err("unaccounted_case_record");
    }
    if matches!(
        test["status"].as_str(),
        Some("error" | "timed_out" | "cancelled")
    ) && terminal.is_none()
        && items(&test["steps"]).next().is_some()
        && test["status"] == "error"
    {
        return Err("case_status_mismatch");
    }
    if terminal.is_some_and(|status| test["status"] != status)
        || (terminal.is_none() && test["status"] == "failed")
        || (test["status"] == "passed" && !body_assertion)
    {
        return Err("case_status_mismatch");
    }
    // A case that aborted before execution or between steps has a diagnostic with no step origin.
    if matches!(
        test["status"].as_str(),
        Some("error" | "timed_out" | "cancelled")
    ) && terminal.is_none()
    {
        let diagnostic = items(&doc["diagnostics"])
            .find(|diagnostic| {
                diagnostic["severity"] == "error"
                    && diagnostic.get("step").is_none()
                    && same_case(diagnostic, test)
                    && !used.contains(diagnostic["id"].as_str().unwrap())
            })
            .ok_or("missing_case_diagnostic")?;
        used.insert(diagnostic["id"].as_str().unwrap());
    }
    Ok(())
}

fn check_diagnostic<'a>(
    record: &Value,
    test: &Value,
    diagnostics: &HashMap<&'a str, &'a Value>,
    used: &mut HashSet<&'a str>,
    assertion: bool,
) -> Result<(), &'static str> {
    let reference = record["diagnosticRef"]
        .as_str()
        .ok_or("missing_diagnostic_ref")?;
    let (&id, diagnostic) = diagnostics
        .get_key_value(reference)
        .ok_or("unknown_diagnostic_ref")?;
    if !same_case(diagnostic, test)
        || diagnostic["step"] != record["step"]
        || (diagnostic["category"] == "assertion") != assertion
        || !used.insert(id)
    {
        return Err("diagnostic_attribution_mismatch");
    }
    Ok(())
}

fn same_case(diagnostic: &Value, test: &Value) -> bool {
    let origin = &diagnostic["origin"];
    match origin["kind"].as_str() {
        Some("test") => origin["test"] == test["id"],
        Some("source") => origin["source"] == test["path"],
        _ => false,
    }
}

fn expectation_nodes(expectation: &Value) -> usize {
    1 + items(&expectation["children"])
        .map(expectation_nodes)
        .sum::<usize>()
}

fn check_expectation(
    expectation: &Value,
    action: Option<&Value>,
    bindings: &HashMap<&str, (usize, &Value)>,
    child: bool,
) -> Result<(), &'static str> {
    if child && expectation.get("diagnosticRef").is_some() {
        return Err("logical_child_diagnostic_ref");
    }
    let kind = expectation["kind"].as_str().unwrap();
    let stream = if kind.starts_with("stdout") {
        Some("stdout")
    } else if kind.starts_with("stderr") {
        Some("stderr")
    } else {
        None
    };
    if let Some(stream) = stream {
        let evidence = action
            .ok_or("missing_action_checkpoint")?
            .get(stream)
            .unwrap();
        if expectation.get("actualRef") != evidence.get("artifactRef")
            || expectation["actualSizeBytes"] != evidence["sizeBytes"]
        {
            return Err("stream_reference_mismatch");
        }
    }
    if kind == "exit" {
        let action = action.ok_or("missing_action_checkpoint")?;
        if expectation["actual"] != action["exitCode"] {
            return Err("exit_reference_mismatch");
        }
    }
    let expected = &expectation["expectedSource"];
    let refs = match expected["kind"].as_str() {
        Some("binding") => vec![expected],
        Some("interpolated") => items(&expected["references"]).collect(),
        _ => vec![],
    };
    for reference in refs {
        let Some((index, stream)) = bindings.get(reference["name"].as_str().unwrap()) else {
            return Err("unknown_binding");
        };
        if reference["actionIndex"] != *index || reference["stream"] != **stream {
            return Err("binding_provenance_mismatch");
        }
    }
    for nested in items(&expectation["children"]) {
        check_expectation(nested, action, bindings, true)?;
    }
    Ok(())
}
