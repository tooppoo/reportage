//! Evidence usage analysis: which of a case's observations its expectations verified.
//!
//! Reads one canonical manifest test through [`project_evidence_graph`], so it depends on the
//! recorded references only, never on the script model or the evaluator. Not persisted. Presenting
//! findings as warnings and suppressing them are consumer concerns.
//! See docs/reference/artifacts.md#evidence-usage-analysis for the vocabulary.

use serde::Serialize;
use serde_json::Value;

use crate::evidence_graph::project_evidence_graph;

/// Version of the serialized form of [`CaseEvidenceUsage`].
pub const EVIDENCE_USAGE_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaseEvidenceUsage {
    pub schema_version: u32,
    pub case_id: String,
    pub name: String,
    pub path: Option<String>,
    pub status: String,
    /// Every stdout, stderr and exit code the case's completed actions produced, in action order.
    pub evidence: Vec<EvidenceUsage>,
    /// `None` unless the case passed: a case that stopped early may have left unexecuted the
    /// expectation that would have read the evidence, so nothing can be concluded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub findings: Option<Vec<EvidenceFinding>>,
}

/// One observation and the records that refer to it. All ids are evidence graph node ids.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceUsage {
    pub id: String,
    pub action_ref: String,
    #[serde(flatten)]
    pub observation: Observation,
    /// Expectations that compared this evidence as their actual value, whatever their outcome.
    pub asserted_by: Vec<String>,
    /// Expectations whose expected value came from this evidence through a binding.
    pub used_as_expected_by: Vec<String>,
    /// Binding steps that captured this evidence, used later or not.
    pub captured_by: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Observation {
    Stdout {
        artifact_ref: String,
        size_bytes: u64,
    },
    Stderr {
        artifact_ref: String,
        size_bytes: u64,
    },
    ExitCode {
        value: i64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum EvidenceFinding {
    /// No expectation compared the evidence as its actual value. `evidence_ref` is an
    /// [`EvidenceUsage::id`] of the same case.
    UnassertedEvidence { evidence_ref: String },
}

fn owned(ids: Vec<&str>) -> Vec<String> {
    ids.into_iter().map(str::to_owned).collect()
}

/// Analyze how one canonical manifest test used the evidence it observed.
///
/// Returns `None` when the test yields no evidence graph; see [`project_evidence_graph`].
pub fn analyze_evidence_usage(test: &Value) -> Option<CaseEvidenceUsage> {
    let graph = project_evidence_graph(test)?;
    let edges = graph["edges"].as_array()?;
    // Targets in edge order, which is step order, without repeats: one expectation may use several
    // bindings of the same stream.
    let targets = |sources: &[&str], relation: &str| {
        let mut found = Vec::new();
        for edge in edges.iter().filter(|e| e["relation"] == relation) {
            if let (Some(from), Some(to)) = (edge["from"].as_str(), edge["to"].as_str())
                && sources.contains(&from)
                && !found.contains(&to)
            {
                found.push(to);
            }
        }
        found
    };

    let mut evidence = Vec::new();
    for edge in edges.iter().filter(|e| e["relation"] == "produced") {
        let action = test["actions"]
            .as_array()?
            .iter()
            .find(|a| a["id"] == edge["from"])?;
        let node = graph["nodes"]
            .as_array()?
            .iter()
            .find(|n| n["id"] == edge["to"])?;
        let id = edge["to"].as_str()?;
        let captured_by = targets(&[id], "captured_as");
        evidence.push(EvidenceUsage {
            id: id.to_owned(),
            action_ref: edge["from"].as_str()?.to_owned(),
            observation: match node["kind"].as_str()? {
                "stdout" => Observation::Stdout {
                    artifact_ref: node["artifactRef"].as_str()?.to_owned(),
                    size_bytes: action["stdout"]["sizeBytes"].as_u64()?,
                },
                "stderr" => Observation::Stderr {
                    artifact_ref: node["artifactRef"].as_str()?.to_owned(),
                    size_bytes: action["stderr"]["sizeBytes"].as_u64()?,
                },
                "exitCode" => Observation::ExitCode {
                    value: node["value"].as_i64()?,
                },
                _ => return None,
            },
            asserted_by: owned(targets(&[id], "asserted_by")),
            used_as_expected_by: owned(targets(&captured_by, "used_as_expected")),
            captured_by: owned(captured_by),
        });
    }

    let status = test["status"].as_str()?;
    let findings = (status == "passed").then(|| {
        evidence
            .iter()
            .filter(|usage| usage.asserted_by.is_empty())
            .map(|usage| EvidenceFinding::UnassertedEvidence {
                evidence_ref: usage.id.clone(),
            })
            .collect()
    });
    Some(CaseEvidenceUsage {
        schema_version: EVIDENCE_USAGE_SCHEMA_VERSION,
        case_id: test["id"].as_str()?.to_owned(),
        name: test["name"].as_str()?.to_owned(),
        path: test["path"].as_str().map(str::to_owned),
        status: status.to_owned(),
        evidence,
        findings,
    })
}

#[cfg(test)]
mod tests;
