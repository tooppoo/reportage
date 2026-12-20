//! `reportage evidence graph`: prints the evidence dependency maps of a saved run.
//!
//! The only file read is `<run-directory>/result.json`. No path recorded inside the bundle is ever
//! opened, so a bundle from another machine, or an untrusted one, can be inspected safely.
//! Output contract: `spec/output/evidence-graph/`.

use std::collections::HashSet;
use std::path::Path;
use std::sync::LazyLock;

use jsonschema::Validator;
use reportage_core::evidence_graph::project_evidence_graph;
use reportage_core::run_result::RUN_RESULT_SCHEMA_VERSION;
use serde_json::{Value, json};

/// Version of the stdout document, independent of the graph's and the manifest's own versions.
const EVIDENCE_GRAPH_OUTPUT_SCHEMA_VERSION: u32 = 1;

/// The published contract of `result.json`, embedded so that inspection needs no repository.
static RUN_RESULT_CONTRACT: LazyLock<Validator> = LazyLock::new(|| {
    let schema = include_str!("../../../spec/artifacts/run-result/schema.json");
    let schema = serde_json::from_str(schema).expect("the embedded schema is JSON");
    jsonschema::draft202012::new(&schema).expect("the embedded schema compiles")
});

/// Builds the stdout document for the run saved in `run_dir`, or explains why it cannot be used.
pub fn inspect_graph(run_dir: &Path, case: Option<&str>) -> Result<Value, String> {
    let path = run_dir.join("result.json");
    read_manifest(&path)
        .and_then(|manifest| graph_document(&manifest, case))
        .map_err(|reason| format!("{}: {reason}", path.display()))
}

fn read_manifest(path: &Path) -> Result<Value, String> {
    // Reportage writes a regular file. Anything else could redirect the read or never end.
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|e| format!("cannot read the run manifest: {e}; pass a run directory such as .reportage/runs/<run-id>"))?;
    if !metadata.is_file() {
        return Err("the run manifest is not a regular file".to_owned());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read the run manifest: {e}"))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("the run manifest is not valid JSON: {e}"))
}

/// Projects `manifest`, checking all of it even when `case` selects one graph.
fn graph_document(manifest: &Value, case: Option<&str>) -> Result<Value, String> {
    check_shape(manifest)?;

    let diagnostics: HashSet<&Value> = items(&manifest["diagnostics"]).map(|d| &d["id"]).collect();
    let mut case_ids = Vec::new();
    let mut graphs = Vec::new();
    for test in items(&manifest["tests"]) {
        let id = test["id"].as_str().unwrap_or_default();
        if case_ids.contains(&id) {
            return Err(format!("two cases share the id {id:?}"));
        }
        case_ids.push(id);

        let graph = project_evidence_graph(test)
            .filter(|graph| covers_every_record(graph, test))
            .ok_or_else(|| format!("the records of case {id:?} do not agree with each other"))?;
        if let Some(dangling) = items(&graph["nodes"])
            .filter_map(|node| node.get("diagnosticRef"))
            .find(|reference| !diagnostics.contains(reference))
        {
            return Err(format!(
                "case {id:?} refers to the diagnostic {dangling}, which the manifest does not contain"
            ));
        }
        if case.is_none_or(|selected| selected == id) {
            graphs.push(graph);
        }
    }

    if let (Some(selected), true) = (case, graphs.is_empty()) {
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
        "schemaVersion": EVIDENCE_GRAPH_OUTPUT_SCHEMA_VERSION,
        "run": {
            "status": manifest["status"],
            "processExitCode": manifest["processExitCode"],
            "noop": manifest["noop"],
        },
        "graphs": graphs,
    }))
}

/// Checks `manifest` against the published contract. Messages name locations, never values,
/// because a manifest can hold captured output.
fn check_shape(manifest: &Value) -> Result<(), String> {
    let version = manifest.get("schemaVersion").and_then(Value::as_u64);
    if version != Some(RUN_RESULT_SCHEMA_VERSION.into()) {
        let found = version.map_or("no usable schemaVersion".to_owned(), |v| {
            format!("schemaVersion {v}")
        });
        return Err(format!(
            "the run manifest has {found}; this reportage supports only {RUN_RESULT_SCHEMA_VERSION}"
        ));
    }

    RUN_RESULT_CONTRACT
        .validate(manifest)
        .map_err(|violation| {
            format!(
                "the run manifest violates the schemaVersion {RUN_RESULT_SCHEMA_VERSION} contract at \"{}\"",
                violation.instance_path()
            )
        })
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
