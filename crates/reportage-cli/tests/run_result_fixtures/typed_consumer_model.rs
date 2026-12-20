//! Reads producer output through the model `reportage evidence graph` reads saved runs with.
//!
//! This is a consumer compatibility check, not schema validation: it shows that this repository's
//! own reader accepts what the producer writes. Instance conformance is `support/json_schema.rs`;
//! the invariants no schema can state are `support/invariants.rs`.

use serde_json::Value;

#[path = "../../src/evidence/manifest.rs"]
mod manifest;

/// Asserts `document` deserializes into the typed model of the full stable contract.
///
/// `context` names the fixture the document came from, and prefixes a deserialization failure.
pub(super) fn assert_deserializes(document: &Value, context: &str) {
    // Round-tripped through text rather than deserialised from the value directly, so a failure can
    // print the document that caused it next to serde's path into it.
    let text = serde_json::to_string(document).unwrap();
    if let Err(e) = serde_json::from_str::<manifest::RunResultDocument>(&text) {
        panic!(
            "fixture {context} produced a result.json the typed Rust consumer model cannot deserialize: {e}\n{text}"
        );
    }
}
