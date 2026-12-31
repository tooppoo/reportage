//! Evidence dependency map: a graph view of what one case relied on and what it verified.
//!
//! The canonical manifest (`result.json`) already holds every relation as ids and
//! references. [`project_evidence_graph`] only re-expresses one manifest test as nodes and
//! edges, on demand. Nothing here is persisted, and no relation is inferred beyond what the
//! manifest states. See docs/adr/20261218T060000Z_evidence-dependency-map-projection.md and
//! docs/reference/artifacts.md#evidence-dependency-map for the vocabulary.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

/// Version of the graph view returned by [`project_evidence_graph`].
pub const EVIDENCE_GRAPH_SCHEMA_VERSION: u32 = 2;

/// Derive the evidence dependency map solely from one canonical manifest test.
///
/// Returns `None` when the test's records do not agree with each other: a step that names an
/// action, binding or evidence file the test does not contain, an evaluated assertion block
/// with neither results nor ignore entries, or an ignore entry whose checkpoint is not its block's.
/// Ignore entries add no node. Callers reading untrusted documents should validate the manifest schema first.
pub fn project_evidence_graph(test: &Value) -> Option<Value> {
    let mut graph = Graph::default();
    let mut actions = test["actions"].as_array()?.iter();
    let mut assertions = test["assertions"].as_array()?.iter().peekable();
    let mut written = Vec::new();
    let mut scope = Scope::default();
    let ignores = test["ignores"].as_array().into_iter().flatten();
    let mut checkpoints = HashMap::new();

    for step in test["steps"].as_array()? {
        let completed = step["status"] != "error";
        let step_id = step_node_id(&step["step"])?;
        let mut node = json!({});
        for key in ["step", "status", "source", "sourceRange", "diagnosticRef"] {
            if let Some(value) = step.get(key) {
                node[key] = value.clone();
            }
        }
        match step["kind"].as_str()? {
            "write" => {
                node["kind"] = json!("write");
                node["path"] = step["path"].clone();
                graph.node(&step_id, node)?;
                for name in step
                    .get("bindingRefs")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    graph.edge(
                        scope.bindings.get(name.as_str()?)?,
                        &step_id,
                        "used_as_content",
                    );
                }
                if completed {
                    let path = graph.workspace_path(step["path"].as_str()?);
                    graph.edge(&step_id, &path, "wrote");
                    written.push(step_id);
                }
            }
            "action" => {
                node["kind"] = json!("action");
                let has_result = step.get("actionRef").is_some();
                let id = if has_result {
                    let action = actions
                        .next()
                        .filter(|a| a["id"] == step["actionRef"] && a["step"] == step["step"])?;
                    let id = action["id"].as_str()?.to_owned();
                    node["command"] = action["command"].clone();
                    node["exitCode"] = action["exitCode"].clone();
                    if let Some(warnings) = action.get("shimEventParseWarnings") {
                        node["shimEventParseWarnings"] = warnings.clone();
                    }
                    graph.node(&id, node)?;
                    for stream in ["stdout", "stderr"] {
                        let evidence = format!("{id}/{stream}");
                        let artifact_ref = action[stream]["artifactRef"].as_str()?;
                        graph.node(
                            &evidence,
                            json!({"kind": stream, "artifactRef": artifact_ref}),
                        )?;
                        graph.edge(&id, &evidence, "produced");
                        scope.streams.insert(artifact_ref.to_owned(), evidence);
                    }
                    if !action["exitCode"].is_null() {
                        action["exitCode"].as_i64()?;
                        let exit = format!("{id}/exit");
                        graph.node(
                            &exit,
                            json!({"kind": "exitCode", "value": action["exitCode"]}),
                        )?;
                        graph.edge(&id, &exit, "produced");
                    }
                    // Execution reach, kept out of `scope.streams`: no expectation can read it, so it never gains `asserted_by`.
                    for file in action
                        .get("coverage")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                    {
                        let artifact_ref = file["artifactRef"].as_str()?;
                        let coverage = format!("coverage:{artifact_ref}");
                        graph.node(
                            &coverage,
                            json!({"kind": "coverage", "artifactRef": artifact_ref}),
                        )?;
                        graph.edge(&id, &coverage, "recorded_coverage");
                    }
                    id
                } else {
                    if completed {
                        return None;
                    }
                    graph.node(&step_id, node)?;
                    step_id
                };
                for write in &written {
                    graph.edge(write, &id, "available_to");
                }
            }
            "binding" => {
                node["kind"] = json!("binding");
                node["name"] = step["name"].clone();
                node["stream"] = step["stream"].clone();
                let source = format!(
                    "{}/{}",
                    step["actionRef"].as_str()?,
                    step["stream"].as_str()?
                );
                if !graph.ids.contains(&source) {
                    return None;
                }
                graph.node(&step_id, node)?;
                graph.edge(&source, &step_id, "captured_as");
                scope
                    .bindings
                    .insert(step["name"].as_str()?.to_owned(), step_id);
            }
            "assertion" => {
                node["kind"] = json!("assertion");
                if !completed {
                    graph.node(&step_id, node)?;
                    continue;
                }
                // A block of only `ignore` entries has no assertion record; its ignore
                // records name the same checkpoint.
                let checkpoint = assertions
                    .peek()
                    .copied()
                    .into_iter()
                    .chain(ignores.clone())
                    .find(|record| record["step"] == step["step"])?["checkpoint"]
                    .as_str()?
                    .to_owned();
                node["checkpoint"] = json!(checkpoint);
                checkpoints.insert(step_id.clone(), checkpoint.clone());
                graph.node(&step_id, node)?;
                let mut sources = step["expectationSources"].as_array().into_iter().flatten();
                while let Some(assertion) = assertions.next_if(|a| a["step"] == step["step"]) {
                    graph.expectation(
                        assertion["id"].as_str()?,
                        (&step_id, "has_expectation"),
                        &assertion["expectation"],
                        &mut sources,
                        (&scope, &checkpoint),
                    )?;
                }
            }
            _ => return None,
        }
    }

    for ignore in ignores {
        let checkpoint = checkpoints.get(&step_node_id(&ignore["step"])?)?;
        if ignore["checkpoint"] != checkpoint.as_str() || !graph.ids.contains(checkpoint) {
            return None;
        }
    }

    Some(json!({
        "schemaVersion": EVIDENCE_GRAPH_SCHEMA_VERSION,
        "caseId": test["id"],
        "name": test["name"],
        "path": test["path"],
        "status": test["status"],
        "nodes": graph.nodes,
        "edges": graph.edges,
    }))
}

/// The node id of the step a record's `step` origin names.
fn step_node_id(origin: &Value) -> Option<String> {
    Some(format!(
        "step:{}:{}",
        origin["phase"].as_str()?,
        origin["index"].as_u64()?
    ))
}

/// What later steps can refer back to: bindings by name, captured streams by `artifactRef`.
#[derive(Default)]
struct Scope {
    bindings: HashMap<String, String>,
    streams: HashMap<String, String>,
}

#[derive(Default)]
struct Graph {
    nodes: Vec<Value>,
    edges: Vec<Value>,
    ids: HashSet<String>,
    edge_keys: HashSet<(String, String, &'static str)>,
}

impl Graph {
    /// Adds a node for a record with its own identity; a repeated id means the records disagree.
    fn node(&mut self, id: &str, node: Value) -> Option<()> {
        self.ids.insert(id.to_owned()).then(|| self.push(id, node))
    }

    /// Adds a node that several records may name, such as a path, once.
    fn shared(&mut self, id: &str, node: Value) {
        if self.ids.insert(id.to_owned()) {
            self.push(id, node);
        }
    }

    fn push(&mut self, id: &str, mut node: Value) {
        node["id"] = json!(id);
        self.nodes.push(node);
    }

    fn edge(&mut self, from: &str, to: &str, relation: &'static str) {
        if self
            .edge_keys
            .insert((from.to_owned(), to.to_owned(), relation))
        {
            self.edges
                .push(json!({"from": from, "to": to, "relation": relation}));
        }
    }

    fn workspace_path(&mut self, path: &str) -> String {
        let id = format!("workspace:{path}");
        self.shared(&id, json!({"kind": "workspacePath", "path": path}));
        id
    }

    /// Adds one expectation node, its source text, the evidence it read and its children.
    fn expectation<'a>(
        &mut self,
        id: &str,
        (parent, relation): (&str, &'static str),
        expectation: &Value,
        sources: &mut impl Iterator<Item = &'a Value>,
        (scope, checkpoint): (&Scope, &str),
    ) -> Option<()> {
        let mut node = json!({"kind": "expectation", "expectationKind": expectation["kind"]});
        if let Some(source) = sources.next() {
            node["source"] = source["source"].clone();
            node["sourceRange"] = source["sourceRange"].clone();
        }
        for key in ["status", "operator", "path", "diagnosticRef"] {
            if let Some(value) = expectation.get(key) {
                node[key] = value.clone();
            }
        }
        self.node(id, node)?;
        self.edge(parent, id, relation);

        if let Some(actual) = expectation.get("actualRef") {
            self.edge(scope.streams.get(actual.as_str()?)?, id, "asserted_by");
        }
        if expectation["kind"] == "exit" && checkpoint != "initial" {
            if !self.ids.contains(checkpoint) {
                return None;
            }
            let exit = format!("{checkpoint}/exit");
            if expectation["actual"].is_null() {
                if self.ids.contains(&exit) {
                    return None;
                }
            } else {
                if !self.ids.contains(&exit) {
                    return None;
                }
                self.edge(&exit, id, "asserted_by");
            }
        }
        if let Some(path) = expectation.get("path") {
            let path = self.workspace_path(path.as_str()?);
            self.edge(&path, id, "asserted_by");
        }

        let expected = &expectation["expectedSource"];
        let names: Vec<&Value> = match expected["kind"].as_str() {
            Some("binding") => vec![&expected["name"]],
            Some("interpolated") => expected["references"]
                .as_array()?
                .iter()
                .map(|reference| &reference["name"])
                .collect(),
            Some("workspace") => {
                let path = self.workspace_path(expected["path"].as_str()?);
                self.edge(&path, id, "used_as_expected");
                vec![]
            }
            Some("fixture") => {
                let path = expected["path"].as_str()?;
                let fixture = format!("fixture:{path}");
                self.shared(&fixture, json!({"kind": "fixture", "path": path}));
                self.edge(&fixture, id, "used_as_expected");
                vec![]
            }
            _ => vec![],
        };
        for name in names {
            self.edge(scope.bindings.get(name.as_str()?)?, id, "used_as_expected");
        }

        for (index, child) in expectation["children"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            self.expectation(
                &format!("{id}/{index}"),
                (id, "has_child"),
                child,
                sources,
                (scope, checkpoint),
            )?;
        }
        Some(())
    }
}

#[cfg(test)]
mod tests;
