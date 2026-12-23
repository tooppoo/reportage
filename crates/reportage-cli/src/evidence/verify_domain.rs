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
    let errors = items(&doc["diagnostics"])
        .filter(|d| d["severity"] == "error")
        .count();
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
    ] {
        if summary[key].as_u64() != Some(count as u64) {
            return Err("summary_mismatch");
        }
    }
    if errors < count_status("error") {
        return Err("missing_error_diagnostic");
    }
    let noop = tests.is_empty() && errors == 0;
    if doc["noop"] != noop {
        return Err("noop_mismatch");
    }
    let exit = if items(&doc["diagnostics"]).any(|d| d["category"] == "runtime") {
        3
    } else if errors > 0 || (noop && doc["status"] == "error") {
        2
    } else if count_status("failed") > 0 {
        1
    } else {
        0
    };
    let status = match exit {
        0 => "passed",
        1 => "failed",
        _ => "error",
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
    for (i, action) in items(&test["actions"]).enumerate() {
        if action["id"] != action_id(i) {
            return Err("invalid_action_id");
        }
        if let Some(coverage) = action.get("coverage") {
            if doc["coverage"]["collect"] == false || items(coverage).count() == 0 {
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
        let error = step["status"] == "error";
        if error {
            check_diagnostic(step, test, diagnostics, used, false)?;
            terminal = Some("error");
        } else if step.get("diagnosticRef").is_some() {
            return Err("unexpected_diagnostic_ref");
        }
        match step["kind"].as_str().unwrap() {
            "action" if !error => {
                checkpoint = step["actionRef"].as_str().unwrap();
                action_count += 1;
            }
            "action" if step.get("actionRef").is_some() => return Err("unexpected_action_ref"),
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
    if terminal.is_some_and(|status| test["status"] != status)
        || (terminal.is_none() && test["status"] == "failed")
        || (test["status"] == "passed" && !body_assertion)
        || (test["status"] == "error"
            && terminal.is_none()
            && items(&test["steps"]).next().is_some())
    {
        return Err("case_status_mismatch");
    }
    // A case that failed before execution has a diagnostic with no step origin.
    if test["status"] == "error" && terminal.is_none() {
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
    if origin["kind"] == "test" {
        origin["test"] == test["id"]
    } else {
        origin["source"] == test["path"]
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
