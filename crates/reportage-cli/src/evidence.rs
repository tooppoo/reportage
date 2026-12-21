//! `reportage evidence`: prints what can be derived from the evidence records of a saved run.
//!
//! The only file read is `<run-directory>/result.json`. No path recorded inside the bundle is ever
//! opened, so a bundle from another machine, or an untrusted one, can be inspected safely.
//! Output contracts: `spec/output/evidence-graph/` and `spec/output/evidence-usage/`.

mod manifest;

use std::collections::HashSet;
use std::path::Path;

use reportage_core::evidence_graph::project_evidence_graph;
use reportage_core::evidence_usage::analyze_evidence_usage;
use reportage_core::run_result::RUN_RESULT_SCHEMA_VERSION;
use serde_json::{Value, json};

/// What to derive from each case. Every view accepts and refuses the same manifests.
#[derive(Debug, Clone, Copy)]
pub enum View {
    /// The evidence dependency map.
    Graph,
    /// Which observations the case's expectations verified.
    Usage,
}

impl View {
    /// Version of the stdout document, independent of the version of what it holds per case and
    /// of the manifest's.
    fn output_schema_version(self) -> u32 {
        match self {
            View::Graph => 1,
            View::Usage => 1,
        }
    }

    /// Member of the stdout document that lists the derived cases.
    fn list_name(self) -> &'static str {
        match self {
            View::Graph => "graphs",
            View::Usage => "cases",
        }
    }
}

/// Builds the stdout document for the run saved in `run_dir`, or explains why it cannot be used.
pub fn inspect_run(run_dir: &Path, view: View, case: Option<&str>) -> Result<Value, String> {
    let path = run_dir.join("result.json");
    read_manifest(&path)
        .and_then(|text| document(&text, view, case))
        .map_err(|reason| format!("{}: {reason}", path.display()))
}

fn read_manifest(path: &Path) -> Result<Vec<u8>, String> {
    // Reportage writes a regular file. Anything else could redirect the read or never end.
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|e| format!("cannot read the run manifest: {e}; pass a run directory such as .reportage/runs/<run-id>"))?;
    if !metadata.is_file() {
        return Err("the run manifest is not a regular file".to_owned());
    }
    std::fs::read(path).map_err(|e| format!("cannot read the run manifest: {e}"))
}

/// Derives `view` from the manifest in `text`, checking all of it even when `case` selects one case.
fn document(text: &[u8], view: View, case: Option<&str>) -> Result<Value, String> {
    let manifest = parse_manifest(text)?;

    let diagnostics: HashSet<&Value> = items(&manifest["diagnostics"]).map(|d| &d["id"]).collect();
    let mut case_ids = Vec::new();
    let mut derived = Vec::new();
    for test in items(&manifest["tests"]) {
        let id = test["id"].as_str().unwrap_or_default();
        if case_ids.contains(&id) {
            return Err(format!("two cases share the id {id:?}"));
        }
        case_ids.push(id);

        let disagreement = || format!("the records of case {id:?} do not agree with each other");
        let graph = project_evidence_graph(test)
            .filter(|graph| covers_every_record(graph, test))
            .ok_or_else(disagreement)?;
        for node in items(&graph["nodes"]) {
            match node.get("diagnosticRef") {
                Some(reference) if !diagnostics.contains(reference) => {
                    return Err(format!(
                        "case {id:?} refers to the diagnostic {reference}, which the manifest does not contain"
                    ));
                }
                None if node["status"] == "error" => {
                    return Err(format!(
                        "case {id:?} has a step that ended in an error without naming a diagnostic"
                    ));
                }
                _ => {}
            }
        }
        let item = match view {
            View::Graph => graph,
            View::Usage => json!(analyze_evidence_usage(test).ok_or_else(disagreement)?),
        };
        if case.is_none_or(|selected| selected == id) {
            derived.push(item);
        }
    }

    if let (Some(selected), true) = (case, derived.is_empty()) {
        let recorded = match case_ids.as_slice() {
            [] => "no cases".to_owned(),
            [only] => format!("only {only:?}"),
            [first, .., last] => format!("{} cases, {first:?} to {last:?}", case_ids.len()),
        };
        return Err(format!(
            "no case has the id {selected:?}; the run recorded {recorded}"
        ));
    }

    Ok(json!({
        "schemaVersion": view.output_schema_version(),
        "run": {
            "status": manifest["status"],
            "processExitCode": manifest["processExitCode"],
            "noop": manifest["noop"],
        },
        view.list_name(): derived,
    }))
}

/// Parses `text` and checks it against the contract. Messages give positions, never values,
/// because a manifest can hold captured output.
fn parse_manifest(text: &[u8]) -> Result<Value, String> {
    let manifest: Value = serde_json::from_slice(text)
        .map_err(|e| format!("the run manifest is not valid JSON: {e}"))?;

    let version = manifest.get("schemaVersion").and_then(Value::as_u64);
    if version != Some(RUN_RESULT_SCHEMA_VERSION.into()) {
        let found = version.map_or("no usable schemaVersion".to_owned(), |v| {
            format!("schemaVersion {v}")
        });
        return Err(format!(
            "the run manifest has {found}; this reportage supports only {RUN_RESULT_SCHEMA_VERSION}"
        ));
    }

    // The projection reads the untyped value, so the typed one only proves the shape.
    serde_json::from_slice::<manifest::RunResultDocument>(text).map_err(|e| {
        format!(
            "the run manifest violates the schemaVersion {RUN_RESULT_SCHEMA_VERSION} contract near line {}, column {}",
            e.line(),
            e.column()
        )
    })?;
    if !items(&manifest["tests"]).all(|test| kinds_are_text(&test["assertions"])) {
        return Err(format!(
            "the run manifest violates the schemaVersion {RUN_RESULT_SCHEMA_VERSION} contract: an expectation has a kind that is not text"
        ));
    }
    Ok(manifest)
}

/// Inside a tagged enum, serde also accepts a variant's position as its tag, so `"kind": 0` passes
/// the typed model. The projection would then skip relations it cannot recognize.
fn kinds_are_text(value: &Value) -> bool {
    match value {
        Value::Object(members) => members
            .iter()
            .all(|(key, member)| (key != "kind" || member.is_string()) && kinds_are_text(member)),
        Value::Array(elements) => elements.iter().all(kinds_are_text),
        _ => true,
    }
}

/// The projection follows `steps`, so a result no step accounts for would otherwise vanish silently.
fn covers_every_record(graph: &Value, test: &Value) -> bool {
    let nodes: HashSet<&Value> = items(&graph["nodes"]).map(|node| &node["id"]).collect();
    items(&test["actions"])
        .chain(items(&test["assertions"]))
        .all(|record| nodes.contains(&record["id"]))
}

fn items(array: &Value) -> impl Iterator<Item = &Value> {
    array.as_array().into_iter().flatten()
}

#[cfg(test)]
mod tests;
