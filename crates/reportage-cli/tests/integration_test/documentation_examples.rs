//! Run the scripts published in the README and the living documentation.
//! The Markdown is the only source of these examples: they are extracted from
//! its fenced blocks, so what a reader copies is what is tested.
use super::*;
use std::path::Path;
use std::process::Output;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Split `line` into its code fence, if it starts with one, and the rest.
/// As in CommonMark, a fence may be indented by up to three spaces.
fn split_fence(line: &str) -> Option<(&str, &str)> {
    let text = line.trim_start_matches(' ');
    let marker = text.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let rest = text.trim_start_matches(marker);
    let fence = &text[..text.len() - rest.len()];
    (line.len() - text.len() <= 3 && fence.len() >= 3).then_some((fence, rest.trim()))
}

/// The contents of every fenced block in `markdown` whose info string is `language`.
/// A block closes where a Markdown renderer closes it, even when the author meant
/// that line as a heredoc's own fence: such an example must not pass here.
fn fenced_blocks(markdown: &str, language: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut lines = markdown.lines();
    while let Some(line) = lines.next() {
        let Some((opening, info)) = split_fence(line) else {
            continue;
        };
        let mut content = String::new();
        loop {
            let line = lines.next().expect("unclosed fenced block");
            if split_fence(line)
                .is_some_and(|(fence, rest)| fence.starts_with(opening) && rest.is_empty())
            {
                break;
            }
            content.push_str(line);
            content.push('\n');
        }
        if info == language {
            blocks.push(content);
        }
    }
    blocks
}

fn only_block(markdown: &str, language: &str) -> String {
    let blocks = fenced_blocks(markdown, language);
    assert_eq!(blocks.len(), 1, "expected one `{language}` block");
    blocks.into_iter().next().unwrap()
}

#[test]
fn fenced_blocks_selects_by_language_and_closes_like_a_renderer() {
    let markdown = "```sh\nskip\n```\n````repor\na\n  ```\n````\n~~~repor\nb\n~~~\n";
    assert_eq!(fenced_blocks(markdown, "repor"), ["a\n  ```\n", "b\n"]);

    let closed_by_heredoc = "```repor\na\n  ```\n```\n```\n";
    assert_eq!(fenced_blocks(closed_by_heredoc, "repor"), ["a\n"]);
}

/// The README and every document under `docs/`, except the ADRs: those are
/// historical records and keep the syntax of their time.
fn living_documents() -> Vec<PathBuf> {
    let root = repo_root();
    let adr = root.join("docs/adr");
    let pattern = root.join("docs/**/*.md");
    let mut documents = vec![root.join("README.md")];
    documents.extend(
        glob::glob(pattern.to_str().unwrap())
            .unwrap()
            .map(Result::unwrap)
            .filter(|path| !path.starts_with(&adr)),
    );
    documents
}

#[test]
fn published_repor_blocks_pass() {
    // An example may run `reportage` itself; it must be the one under test.
    let bin = assert_cmd::cargo::cargo_bin("reportage");
    let path = format!(
        "{}:{}",
        bin.parent().unwrap().display(),
        std::env::var("PATH").unwrap()
    );

    let mut run = 0;
    let mut problems = Vec::new();
    for document in living_documents() {
        let name = document.display();
        let markdown = std::fs::read_to_string(&document).unwrap();
        if !fenced_blocks(&markdown, "reportage").is_empty() {
            problems.push(format!(
                "{name}: tag a complete script `repor`, or anything else `text`"
            ));
        }
        for example in fenced_blocks(&markdown, "repor") {
            run += 1;
            let dir = TempDir::new().unwrap();
            write_script(&dir, "example.repor", &example);
            let output = reportage(&dir)
                .env("PATH", &path)
                .arg("example.repor")
                .output()
                .unwrap();
            if !output.status.success() {
                problems.push(format!(
                    "{name}: this `repor` block failed:\n{example}{}{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    assert!(run > 0, "no `repor` block was found");
}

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
    let guide = std::fs::read_to_string(repo_root().join("docs/guide/getting-started.md")).unwrap();
    let dir = TempDir::new().unwrap();
    write_script(&dir, "hello.repor", &only_block(&guide, "repor"));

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
    write_config(&dir, &only_block(&guide, "kdl"));
    let output = reportage(&dir).output().unwrap();
    assert_human_result(&dir, &output, 0, "passed");
}
