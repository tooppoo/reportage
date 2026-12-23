//! Walk the public tutorial in a fresh directory with its canonical inputs.
//! The examples suite already runs the passing scenario; this test checks
//! the standalone user workflow, diagnostics and retained evidence.
use super::*;
use std::process::Output;

const HELLO: &str = include_str!("../../../../examples/getting-started/hello.repor");
const SUITE: &str = include_str!("../../../../examples/getting-started/hello.kdl");

fn assert_human_result(dir: &TempDir, output: &Output, code: i32, status: &str) {
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    let stdout = std::str::from_utf8(&output.stdout).unwrap();
    let manifest = stdout
        .lines()
        .find_map(|line| line.strip_prefix("Results: "))
        .expect("the human report should tell a new user where the manifest is");
    let result: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join(manifest)).unwrap()).unwrap();
    assert_eq!(result["status"], status);
    assert_eq!(result["processExitCode"], code);
    assert_eq!(result["tests"].as_array().unwrap().len(), 1);
}

fn assert_json_evidence(dir: &TempDir, output: &Output, code: i32, status: &str) -> PathBuf {
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["status"], status);
    assert_eq!(report["processExitCode"], code);
    let run = dir.path().join(report["artifactRoot"].as_str().unwrap());
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(run.join("result.json")).unwrap()).unwrap();
    assert_eq!(manifest["status"], status);
    assert_eq!(manifest["processExitCode"], code);
    let test = &manifest["tests"][0];
    assert_eq!(test["status"], status);
    let action = &test["actions"][0];
    assert_eq!(
        action["exitCode"], 0,
        "the command succeeds even in the failing tutorial"
    );
    assert_eq!(
        action["stdout"]["artifactRef"],
        "test-1/action-1/stdout.bin"
    );
    assert_eq!(
        action["stderr"]["artifactRef"],
        "test-1/action-1/stderr.bin"
    );
    assert_eq!(
        std::fs::read(run.join("test-1/action-1/stdout.bin")).unwrap(),
        b"Hello, reportage!\n"
    );
    assert!(
        std::fs::read(run.join("test-1/action-1/stderr.bin"))
            .unwrap()
            .is_empty()
    );
    if code == 1 {
        assert!(
            manifest["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .any(|diagnostic| {
                    diagnostic["category"] == "assertion"
                        && diagnostic["code"] == "assertion.stdout.text.equals.mismatch"
                })
        );
    } else {
        assert_eq!(manifest["diagnostics"], serde_json::json!([]));
        assert_eq!(manifest["summary"]["passed"], 1);
    }
    run
}

fn assert_bundle_verified(dir: &TempDir, run: &std::path::Path) {
    let output = reportage(dir)
        .args(["evidence", "verify", "--format", "human"])
        .arg(run)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(
        std::str::from_utf8(&output.stdout)
            .unwrap()
            .contains("Evidence verification: verified"),
        "{output:?}"
    );
}

#[test]
fn getting_started_walkthrough_passes_and_retains_evidence_on_failure() {
    let dir = TempDir::new().unwrap();
    write_script(&dir, "hello.repor", HELLO);

    // Human output is the first command in the walkthrough.
    let output = reportage(&dir).arg("hello.repor").output().unwrap();
    assert_human_result(&dir, &output, 0, "passed");

    let output = reportage(&dir)
        .args(["hello.repor", "--format=json"])
        .output()
        .unwrap();
    let run = assert_json_evidence(&dir, &output, 0, "passed");

    for subcommand in ["graph", "usage"] {
        let output = reportage(&dir)
            .args(["evidence", subcommand])
            .arg(&run)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let document: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(document["run"]["status"], "passed");
    }

    let usage = reportage(&dir)
        .args(["evidence", "usage", "--format", "human"])
        .arg(&run)
        .output()
        .unwrap();
    assert!(usage.status.success(), "{usage:?}");
    assert!(
        std::str::from_utf8(&usage.stdout)
            .unwrap()
            .contains("0 unchecked observations"),
        "{usage:?}"
    );

    assert_bundle_verified(&dir, &run);

    // Use the same one-line edit the guide shows: change the expectation,
    // while leaving the input and the action unchanged.
    let changed = std::process::Command::new("sed")
        .args([
            "s/stdout text equals \"Hello, reportage!/stdout text equals \"Unexpected greeting!/",
            "hello.repor",
        ])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(changed.status.success());
    dir.child("failing.repor")
        .write_binary(&changed.stdout)
        .unwrap();
    let output = reportage(&dir).arg("failing.repor").output().unwrap();
    assert_human_result(&dir, &output, 1, "failed");
    assert!(
        std::str::from_utf8(&output.stderr)
            .unwrap()
            .contains("assertion.stdout.text.equals.mismatch")
    );

    let output = reportage(&dir)
        .args(["failing.repor", "--format=json"])
        .output()
        .unwrap();
    let failed_run = assert_json_evidence(&dir, &output, 1, "failed");
    assert_bundle_verified(&dir, &failed_run);

    // The documented discovery config selects just the passing script, even
    // when the intentional failure is present beside it.
    write_config(&dir, SUITE);
    let output = reportage(&dir).output().unwrap();
    assert_human_result(&dir, &output, 0, "passed");
}
