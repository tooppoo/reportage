//! Strict verification of the canonical bundle. Graph and usage keep their existing input contract.
use std::io::{self, Read};
use std::path::Path;

use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{
    RUN_RESULT_SCHEMA_VERSION, check_manifest_shape, checked_cases, items, verify_domain,
    verify_files::Bundle,
};

const MANIFEST_LIMIT: u64 = 64 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Verified,
    Inconsistent,
    Unavailable,
    Skipped,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Check {
    kind: &'static str,
    target: String,
    status: Status,
    reason: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    schema_version: u32,
    status: Status,
    checks: Vec<Check>,
}

impl Report {
    pub fn exit_code(&self) -> i32 {
        match self.status {
            Status::Verified => 0,
            Status::Inconsistent => 2,
            Status::Unavailable | Status::Skipped => 3,
        }
    }

    pub fn human(&self) -> String {
        let mut lines = vec![format!(
            "Evidence verification: {}",
            match self.status {
                Status::Verified => "verified",
                Status::Inconsistent => "inconsistent",
                _ => "unavailable",
            }
        )];
        for check in &self.checks {
            if check.status != Status::Verified {
                lines.push(format!("{} {}: {}", check.kind, check.target, check.reason));
            }
        }
        lines.join("\n")
    }

    fn record(
        &mut self,
        kind: &'static str,
        target: impl Into<String>,
        status: Status,
        reason: &'static str,
    ) {
        if status == Status::Unavailable
            || (status == Status::Inconsistent && self.status == Status::Verified)
        {
            self.status = status;
        }
        self.checks.push(Check {
            kind,
            target: target.into(),
            status,
            reason,
        });
    }

    fn check(
        &mut self,
        kind: &'static str,
        target: impl Into<String>,
        result: Result<(), &'static str>,
    ) -> bool {
        match result {
            Ok(()) => {
                self.record(kind, target, Status::Verified, "ok");
                true
            }
            Err(reason) => {
                self.record(kind, target, Status::Inconsistent, reason);
                false
            }
        }
    }

    fn io_error(&mut self, kind: &'static str, target: impl Into<String>, error: io::Error) {
        let (status, reason) = match error.kind() {
            io::ErrorKind::NotFound => (Status::Inconsistent, "file_missing"),
            io::ErrorKind::NotADirectory
            | io::ErrorKind::InvalidInput
            | io::ErrorKind::InvalidData => (Status::Inconsistent, "invalid_file_type_or_path"),
            _ if is_symlink_error(&error) => (Status::Inconsistent, "symlink"),
            io::ErrorKind::PermissionDenied => (Status::Unavailable, "permission_denied"),
            io::ErrorKind::Unsupported => {
                (Status::Unavailable, "unsupported_platform_or_filesystem")
            }
            _ => (Status::Unavailable, "io_error"),
        };
        self.record(kind, target, status, reason);
    }
}

#[cfg(unix)]
fn is_symlink_error(error: &io::Error) -> bool {
    error.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error())
}
#[cfg(not(unix))]
fn is_symlink_error(_: &io::Error) -> bool {
    false
}

pub fn verify(path: &Path) -> Report {
    let mut report = Report {
        schema_version: 1,
        status: Status::Verified,
        checks: Vec::new(),
    };
    let manifest = Bundle::open(path).and_then(|bundle| {
        let mut bytes = Vec::new();
        bundle
            .file("result.json")?
            .take(MANIFEST_LIMIT + 1)
            .read_to_end(&mut bytes)?;
        Ok((bundle, bytes))
    });
    match manifest {
        Err(error) => report.io_error("manifest", "result.json", error),
        Ok((bundle, bytes)) if bytes.len() as u64 <= MANIFEST_LIMIT => {
            report.record("manifest", "result.json", Status::Verified, "ok");
            verify_manifest(&mut report, &bundle, &bytes);
        }
        Ok(_) => report.record(
            "manifest",
            "result.json",
            Status::Unavailable,
            "manifest_size_limit",
        ),
    }
    for kind in [
        "schema",
        "references",
        "outcome",
        "graph",
        "layout",
        "raw_evidence",
    ] {
        if !report.checks.iter().any(|check| check.kind == kind) {
            report.record(kind, "result.json", Status::Skipped, "prerequisite_failed");
        }
    }
    report
}

/// Parse the closed consumer shape and validate the actual published schema.
pub(super) fn strict_manifest(bytes: &[u8]) -> Result<Value, &'static str> {
    // serde_json::Value collapses duplicate members, including those inside shim events.
    // Check before interpreting a Value or deserializing the typed consumer.
    serde_json::from_slice::<UniqueMembers>(bytes).map_err(|error| {
        // serde_json exposes no separate public error category for its recursion limit.
        if error.to_string().starts_with("recursion limit exceeded") {
            "json_nesting_limit"
        } else {
            "invalid_or_ambiguous_json"
        }
    })?;
    let document: Value = serde_json::from_slice(bytes).map_err(|_| "invalid_or_ambiguous_json")?;
    if document["schemaVersion"].as_u64() != Some(RUN_RESULT_SCHEMA_VERSION.into()) {
        return Err("unsupported_schema_version");
    }
    static VALIDATOR: std::sync::OnceLock<jsonschema::Validator> = std::sync::OnceLock::new();
    let validator = VALIDATOR.get_or_init(|| {
        let schema: Value = serde_json::from_str(include_str!(
            "../../../../spec/artifacts/run-result/schema.json"
        ))
        .expect("embedded schema");
        jsonschema::validator_for(&schema).expect("valid embedded schema")
    });
    if !validator.is_valid(&document) {
        return Err("schema_violation");
    }
    check_manifest_shape(bytes, &document).map_err(|_| "consumer_shape_violation")?;
    Ok(document)
}

fn verify_manifest(report: &mut Report, bundle: &Bundle, bytes: &[u8]) {
    let document = match strict_manifest(bytes) {
        Ok(document) => {
            report.check("schema", "result.json", Ok(()));
            document
        }
        Err("json_nesting_limit") => {
            report.record(
                "schema",
                "result.json",
                Status::Unavailable,
                "json_nesting_limit",
            );
            return;
        }
        Err(reason) => {
            report.check("schema", "result.json", Err(reason));
            return;
        }
    };
    match verify_domain::references(&document) {
        Ok(()) => {
            report.check("references", "result.json", Ok(()));
        }
        Err((target, reason)) => {
            report.check("references", target, Err(reason));
        }
    }
    report.check("outcome", "result.json", verify_domain::outcome(&document));
    report.check(
        "graph",
        "result.json",
        checked_cases(&document, None, |_, _| Some(()))
            .map(|_| ())
            .map_err(|_| "graph_projection_failed"),
    );

    let mut seen = std::collections::HashSet::new();
    let mut references = 0;
    for (ti, test) in items(&document["tests"]).enumerate() {
        for (ai, action) in items(&test["actions"]).enumerate() {
            let prefix = format!("/tests/{ti}/actions/{ai}");
            for (name, reference) in [
                ("stdout".to_owned(), &action["stdout"]),
                ("stderr".to_owned(), &action["stderr"]),
            ]
            .into_iter()
            .chain(
                items(&action["coverage"])
                    .enumerate()
                    .map(|(i, r)| (format!("coverage/{i}"), r)),
            ) {
                references += 1;
                let target = format!("{prefix}/{name}");
                let path = reference["artifactRef"].as_str().unwrap();
                let valid = test["id"] == reportage_core::artifact::test_id(ti)
                    && action["id"] == reportage_core::artifact::action_id(ai)
                    && verify_domain::layout(test, action, &name, path)
                    && seen.insert(path);
                if report.check(
                    "layout",
                    &target,
                    valid
                        .then_some(())
                        .ok_or("invalid_or_duplicate_artifact_ref"),
                ) {
                    verify_raw(report, bundle, &target, path, reference);
                } else {
                    report.record(
                        "raw_evidence",
                        target,
                        Status::Skipped,
                        "invalid_artifact_ref",
                    );
                }
            }
        }
    }
    if references == 0 {
        report.record("layout", "result.json", Status::Verified, "no_references");
        report.record(
            "raw_evidence",
            "result.json",
            Status::Verified,
            "no_references",
        );
    }
}

fn verify_raw(report: &mut Report, bundle: &Bundle, target: &str, path: &str, reference: &Value) {
    let result = (|| -> io::Result<Result<(), &'static str>> {
        let file = bundle.file(path)?;
        let expected = reference["sizeBytes"].as_u64().unwrap();
        if file.metadata()?.len() != expected {
            return Ok(Err("size_mismatch"));
        }
        let mut reader = file.take(expected.saturating_add(1));
        let mut digest = Sha256::new();
        let mut size = 0;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let n = reader.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            size += n as u64;
            digest.update(&buffer[..n]);
        }
        if size != expected {
            return Ok(Err("size_mismatch"));
        }
        let calculated: String = digest
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        Ok((calculated == reference["sha256"].as_str().unwrap())
            .then_some(())
            .ok_or("digest_mismatch"))
    })();
    match result {
        Ok(result) => {
            report.check("raw_evidence", target, result);
        }
        Err(error) => report.io_error("raw_evidence", target, error),
    }
}

/// A syntax-only visitor which rejects repeated object members even in untyped subtrees.
struct UniqueMembers;

impl<'de> Deserialize<'de> for UniqueMembers {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(MemberVisitor)
    }
}

struct MemberVisitor;

impl<'de> Visitor<'de> for MemberVisitor {
    type Value = UniqueMembers;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("JSON without duplicate object members")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut keys = std::collections::HashSet::new();
        while let Some(key) = map.next_key::<String>()? {
            if !keys.insert(key) {
                return Err(de::Error::custom("duplicate object member"));
            }
            map.next_value::<UniqueMembers>()?;
        }
        Ok(UniqueMembers)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        while seq.next_element::<UniqueMembers>()?.is_some() {}
        Ok(UniqueMembers)
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
        Ok(UniqueMembers)
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
        Ok(UniqueMembers)
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
        Ok(UniqueMembers)
    }
    fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
        Ok(UniqueMembers)
    }
    fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
        Ok(UniqueMembers)
    }
    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(UniqueMembers)
    }
}
