//! Evidence usage analysis: which of a case's observations its expectations verified.
//!
//! Reads one canonical manifest test through [`project_evidence_graph`] and the test's `ignores`
//! records, so it depends on the recorded references only, never on the script model or the
//! evaluator. Not persisted. Rendering findings is a consumer concern.
//! See docs/reference/artifacts.md#evidence-usage-analysis for the vocabulary.

use serde::Serialize;
use serde_json::Value;

use crate::evidence_graph::project_evidence_graph;

/// Version of the serialized form of [`CaseEvidenceUsage`].
pub const EVIDENCE_USAGE_SCHEMA_VERSION: u32 = 2;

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
    UnassertedEvidence {
        evidence_ref: String,
        /// The `ignore` entry that left this evidence unasserted on purpose, if any.
        #[serde(flatten, skip_serializing_if = "Option::is_none")]
        ignored: Option<Ignored>,
    },
}

/// An `ignore` entry that a finding is attributed to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ignored {
    /// The manifest's `tests[].ignores[].id`.
    pub ignored_by: String,
    pub reason: String,
}

impl CaseEvidenceUsage {
    /// The evidence behind the findings that are shown to a person by default, or `None` when the
    /// case was not judged. The serialized form keeps every finding.
    /// See docs/reference/artifacts.md#findings-shown-by-default for the policy.
    pub fn notable_findings(&self) -> Option<Vec<&EvidenceUsage>> {
        let findings = self.findings_with_evidence()?;
        let unignored = findings.filter(|(_, ignored)| ignored.is_none());
        Some(
            unignored
                .map(|(usage, _)| usage)
                .filter(|usage| usage.is_notable())
                .collect(),
        )
    }

    /// The evidence an `ignore` entry left unasserted, with that entry, or `None` when the case
    /// was not judged.
    pub fn ignored_findings(&self) -> Option<Vec<(&EvidenceUsage, &Ignored)>> {
        let findings = self.findings_with_evidence()?;
        Some(
            findings
                .filter_map(|(usage, ignored)| Some((usage, ignored?)))
                .collect(),
        )
    }

    fn findings_with_evidence(
        &self,
    ) -> Option<impl Iterator<Item = (&EvidenceUsage, Option<&Ignored>)>> {
        let findings = self.findings.as_ref()?;
        Some(findings.iter().filter_map(|finding| {
            let EvidenceFinding::UnassertedEvidence {
                evidence_ref,
                ignored,
            } = finding;
            let usage = self
                .evidence
                .iter()
                .find(|usage| usage.id == *evidence_ref)?;
            Some((usage, ignored.as_ref()))
        }))
    }
}

impl EvidenceUsage {
    /// Whether leaving this evidence unasserted deserves a person's attention.
    fn is_notable(&self) -> bool {
        let says_something = match self.observation {
            Observation::Stdout { size_bytes, .. } | Observation::Stderr { size_bytes, .. } => {
                size_bytes > 0
            }
            Observation::ExitCode { value } => value != 0,
        };
        says_something && self.captured_by.is_empty()
    }
}

impl Observation {
    /// The serialized `kind`.
    fn kind(&self) -> &'static str {
        match self {
            Observation::Stdout { .. } => "stdout",
            Observation::Stderr { .. } => "stderr",
            Observation::ExitCode { .. } => "exitCode",
        }
    }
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

    // Every ignore record names one action's evidence; one that names none disagrees with the
    // records it was derived with.
    let mut ignores = Vec::new();
    for ignore in test["ignores"].as_array().into_iter().flatten() {
        let kind = match ignore["subject"].as_str()? {
            "exit" => "exitCode",
            subject => subject,
        };
        let usage = evidence.iter().find(|usage| {
            usage.action_ref == ignore["checkpoint"].as_str().unwrap_or_default()
                && usage.observation.kind() == kind
        })?;
        let ignored = Ignored {
            ignored_by: ignore["id"].as_str()?.to_owned(),
            reason: ignore["reason"].as_str()?.to_owned(),
        };
        ignores.push((usage.id.clone(), ignored));
    }

    let status = test["status"].as_str()?;
    let findings = (status == "passed").then(|| {
        evidence
            .iter()
            .filter(|usage| usage.asserted_by.is_empty())
            .map(|usage| EvidenceFinding::UnassertedEvidence {
                evidence_ref: usage.id.clone(),
                ignored: ignores
                    .iter()
                    .find(|(id, _)| *id == usage.id)
                    .map(|(_, ignored)| ignored.clone()),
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
