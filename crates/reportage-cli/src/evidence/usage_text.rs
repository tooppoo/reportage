//! `reportage evidence usage --format human`: the findings worth a person's attention, then the
//! observations `ignore` entries left unasserted, with their reasons.
//! The wording is for people and is not a stable contract.

use reportage_core::evidence_usage::{
    CaseEvidenceUsage, EvidenceUsage, Ignored, Observation, analyze_evidence_usage,
};
use serde_json::Value;

use super::{checked_cases, items, parse_manifest};
use crate::render::counted;

pub fn render(text: &[u8], case: Option<&str>) -> Result<String, String> {
    let manifest = parse_manifest(text)?;
    let cases = checked_cases(&manifest, case, |test, graph| {
        let usage = analyze_evidence_usage(test)?;
        let details = usage.notable_findings().map(|shown| -> Vec<String> {
            shown.iter().map(|found| detail(found, &graph)).collect()
        });
        let ignored = usage.ignored_findings().map_or_else(Vec::new, |ignored| {
            let detail = |(found, ignored): &(&EvidenceUsage, &Ignored)| {
                let reason = printable(&ignored.reason);
                format!("{}\n    reason: {reason}", detail(found, &graph))
            };
            ignored.iter().map(detail).collect()
        });
        Some((usage, details, ignored))
    })?;

    let mut out = String::new();
    let mut ignored_out = String::new();
    let (mut shown, mut cases_shown, mut judged, mut omitted) = (0, 0, 0, 0);
    for (usage, details, ignored) in &cases {
        let Some(details) = details else { continue };
        judged += 1;
        omitted += usage.findings.as_ref().map_or(0, Vec::len) - details.len() - ignored.len();
        if !ignored.is_empty() {
            ignored_out += &format!("{}\n", heading(usage));
            for detail in ignored {
                ignored_out += &format!("  {detail}\n");
            }
            ignored_out += "\n";
        }
        if details.is_empty() {
            continue;
        }
        cases_shown += 1;
        shown += details.len();
        out += &format!("{}\n", heading(usage));
        for detail in details {
            out += &format!("  {detail}\n");
        }
        out += "\n";
    }

    if !ignored_out.is_empty() {
        out += "Ignored on purpose by `ignore` entries:\n";
        out += &ignored_out;
    }
    out += &format!(
        "{} in {cases_shown} of {}",
        counted(shown, "unchecked observation"),
        counted(judged, "judged case")
    );
    if omitted > 0 {
        out += &format!(
            "\nNot shown: {} on empty output, exit code 0 or output captured by a binding; --format json lists them",
            counted(omitted, "finding")
        );
    }
    let unjudged = cases.len() - judged;
    if unjudged > 0 {
        out += &format!(
            "\nNot judged: {} that did not pass",
            counted(unjudged, "case")
        );
    }
    Ok(out)
}

fn heading(usage: &CaseEvidenceUsage) -> String {
    let path = usage.path.as_ref().map(|path| format!("{path} :: "));
    printable(&format!(
        "{}{} [{}]",
        path.unwrap_or_default(),
        usage.name,
        usage.case_id
    ))
}

fn detail(found: &EvidenceUsage, graph: &Value) -> String {
    let place = items(&graph["nodes"])
        .find(|node| node["id"] == found.action_ref.as_str())
        .and_then(|action| action["sourceRange"]["startLine"].as_u64())
        .map_or(found.action_ref.clone(), |line| format!("line {line}"));
    let stream = |name: &str, size: u64, file: &str| {
        let unit = if size == 1 { "byte" } else { "bytes" };
        format!("{name}, {size} {unit}, {file}")
    };
    let what = match &found.observation {
        Observation::Stdout {
            artifact_ref,
            size_bytes,
        } => stream("stdout", *size_bytes, artifact_ref),
        Observation::Stderr {
            artifact_ref,
            size_bytes,
        } => stream("stderr", *size_bytes, artifact_ref),
        Observation::ExitCode { value } => format!("exit code {value}"),
    };
    printable(&format!("{place}: {what}"))
}

/// Escapes control characters, because a bundle from elsewhere could otherwise drive the terminal
/// or forge lines.
fn printable(text: &str) -> String {
    text.chars()
        .flat_map(|c| {
            let escaped = c.is_control().then(|| c.escape_default());
            let plain = escaped.is_none().then_some(c);
            escaped.into_iter().flatten().chain(plain)
        })
        .collect()
}
