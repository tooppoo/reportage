use super::*;

#[test]
fn write_step_target_already_exists_is_a_runtime_step_error() {
    let dir = TempDir::new().unwrap();
    let script = write_script(
        &dir,
        "test.repor",
        r#"
case "write twice to same path" {
  write <"a.txt"> ```
    first
    ```
  write <"a.txt"> ```
    second
    ```
  assert {
    exit 0
  }
}
"#,
    );
    reportage(&dir)
        .arg(script)
        .assert()
        .code(3)
        .stderr(predicates::str::contains("step.write.target_exists"));
}

#[test]
fn write_step_parent_path_has_regular_file_is_a_runtime_step_error() {
    let dir = TempDir::new().unwrap();
    let script = write_script(
        &dir,
        "test.repor",
        r#"
case "parent is a regular file" {
  write <"blocker"> ```
    i am a file
    ```
  write <"blocker/child.txt"> ```
    unreachable
    ```
  assert {
    exit 0
  }
}
"#,
    );
    reportage(&dir)
        .arg(script)
        .assert()
        .code(3)
        .stderr(predicates::str::contains(
            "step.write.parent_not_a_directory",
        ));
}

#[test]
#[cfg(unix)]
fn write_step_rejects_symlink_parent_instead_of_escaping_the_workspace() {
    // A `$` action plants a symlink to a directory *outside* the workspace
    // before a later `write` step targets a path through it. The write must
    // be rejected as a runtime step error, and nothing must actually be
    // written outside the isolated workspace through the symlink.
    let dir = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    let script = write_script(
        &dir,
        "test.repor",
        &format!(
            r#"
case "escape via symlink parent" {{
  $ ln -s {outside} escape
  write <"escape/leaked.txt"> ```
    leaked
    ```
  assert {{
    exit 0
  }}
}}
"#,
            outside = outside.path().display(),
        ),
    );
    reportage(&dir)
        .arg(script)
        .assert()
        .code(3)
        .stderr(predicates::str::contains(
            "step.write.parent_not_a_directory",
        ));

    outside
        .child("leaked.txt")
        .assert(predicates::path::missing());
}

#[test]
fn write_step_failure_stops_subsequent_steps_in_the_same_case() {
    // The second write step fails (create-only, target already exists). The
    // case must stop there: the trailing `$` action's exit code, which
    // would otherwise satisfy `assert { exit 1 }`, must never be reached.
    let dir = TempDir::new().unwrap();
    let script = write_script(
        &dir,
        "test.repor",
        r#"
case "write error stops the case" {
  write <"a.txt"> ```
    first
    ```
  write <"a.txt"> ```
    second
    ```
  $ false
  assert {
    exit 1
  }
}
"#,
    );
    reportage(&dir).arg(script).assert().code(3);
}

#[test]
fn before_each_write_failure_is_a_runtime_error_naming_the_block() {
    // The second before_each write violates the create-only overwrite policy.
    // The failure must be attributed to the module-level block with its
    // 1-based position, not to a case body step.
    let dir = TempDir::new().unwrap();
    let script = write_script(
        &dir,
        "test.repor",
        r#"
before_each {
  write <"a.txt"> "first\n"
  write <"a.txt"> "second\n"
}

case "never runs its body" {
  $ true
  assert {
    exit 0
  }
}
"#,
    );
    reportage(&dir)
        .arg(script)
        .assert()
        .code(3)
        .stderr(predicates::str::contains(
            "before_each write step at step 2",
        ))
        .stderr(predicates::str::contains("step.write.target_exists"));
}

#[cfg(unix)]
fn materialization_config(placements: &str) -> String {
    format!(
        r#"reportage {{
    config {{ version 1; }}
    workspace {{ {placements} }}
    tests {{ path "inner.repor"; }}
}}"#
    )
}

#[cfg(unix)]
#[test]
fn copy_rejects_symlinks_and_special_files_and_symlink_rejects_an_external_target() {
    use std::os::unix::fs::symlink;

    let outside = TempDir::new().unwrap();
    outside.child("secret").write_str("private").unwrap();
    for (placement, expected_message) in [
        (r#"copy "nested/link";"#, "copy source contains a symlink"),
        (r#"copy "alias/regular";"#, "copy source contains a symlink"),
        (r#"copy "nested";"#, "copy source contains a symlink"),
        (
            r#"copy "fifo";"#,
            "source must be a regular file or directory",
        ),
        (
            r#"symlink "fifo";"#,
            "source must be a regular file or directory",
        ),
        (
            r#"symlink "outside/secret";"#,
            "source resolves outside the config directory",
        ),
        (r#"symlink "absent";"#, "No such file or directory"),
    ] {
        let dir = TempDir::new().unwrap();
        dir.child("nested/regular").write_str("regular").unwrap();
        symlink("regular", dir.path().join("nested/link")).unwrap();
        symlink("nested", dir.path().join("alias")).unwrap();
        symlink(outside.path(), dir.path().join("outside")).unwrap();
        assert!(
            std::process::Command::new("mkfifo")
                .arg(dir.path().join("fifo"))
                .status()
                .unwrap()
                .success()
        );
        dir.child("tmp").create_dir_all().unwrap();
        write_script(&dir, "inner.repor", PASSING_CASE);
        write_config(&dir, &materialization_config(placement));
        reportage(&dir)
            .env("TMPDIR", dir.path().join("tmp"))
            .assert()
            .code(3)
            .stderr(predicates::str::contains(expected_message))
            .stderr(predicates::str::contains(
                "runtime.workspace.materialization_failed",
            ));
        let (manifest, _) = read_single_result_json(&dir);
        assert_eq!(
            manifest["tests"][0]["steps"],
            serde_json::json!([]),
            "{placement}"
        );
        assert_eq!(
            manifest["tests"][0]["actions"],
            serde_json::json!([]),
            "{placement}"
        );
        assert_eq!(manifest["diagnostics"][0]["category"], "runtime");
        assert!(
            std::fs::read_dir(dir.path().join("tmp"))
                .unwrap()
                .next()
                .is_none(),
            "{placement}"
        );
        assert_eq!(
            std::fs::read_to_string(outside.path().join("secret")).unwrap(),
            "private"
        );
    }
}

#[cfg(unix)]
#[test]
fn copied_directory_permissions_and_cleanup_are_preserved_even_on_partial_failure() {
    use std::os::unix::fs::PermissionsExt;

    for fail in [false, true] {
        let dir = TempDir::new().unwrap();
        dir.child("tree/data").write_binary(b"\x00\xff\n").unwrap();
        std::fs::set_permissions(
            dir.path().join("tree/data"),
            std::fs::Permissions::from_mode(0o751),
        )
        .unwrap();
        std::fs::set_permissions(
            dir.path().join("tree"),
            std::fs::Permissions::from_mode(0o555),
        )
        .unwrap();
        dir.child("tmp").create_dir_all().unwrap();
        write_script(
            &dir,
            "inner.repor",
            r#"
case "copied permission bits" {
  $ ls -ld tree && ls -l tree/data
  assert {
    exit 0
    stdout text contains "dr-xr-xr-x"
    stdout text contains "-rwxr-x--x"
  }
}
"#,
        );
        let placements = if fail {
            r#"copy "tree"; copy "missing";"#
        } else {
            r#"copy "tree";"#
        };
        write_config(&dir, &materialization_config(placements));
        let output = reportage(&dir)
            .env("TMPDIR", dir.path().join("tmp"))
            .output()
            .unwrap();
        // Restore the source's own mode only after observing it, to let the test
        // harness remove its temporary project directory.
        let mode = std::fs::metadata(dir.path().join("tree"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        std::fs::set_permissions(
            dir.path().join("tree"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        assert_eq!(mode, 0o555);
        assert_eq!(
            output.status.code(),
            Some(if fail { 3 } else { 0 }),
            "{output:?}"
        );
        assert_eq!(
            std::fs::read(dir.path().join("tree/data")).unwrap(),
            b"\x00\xff\n"
        );
        assert!(
            std::fs::read_dir(dir.path().join("tmp"))
                .unwrap()
                .next()
                .is_none(),
            "{output:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn copying_a_tree_that_contains_the_workspace_fails_without_recursing() {
    let dir = TempDir::new().unwrap();
    dir.child("tmp").create_dir_all().unwrap();
    write_script(&dir, "inner.repor", PASSING_CASE);
    write_config(&dir, &materialization_config(r#"copy "tmp";"#));
    reportage(&dir)
        .env("TMPDIR", dir.path().join("tmp"))
        .assert()
        .code(3)
        .stderr(predicates::str::contains(
            "copy source contains the case workspace",
        ));
    assert!(
        std::fs::read_dir(dir.path().join("tmp"))
            .unwrap()
            .next()
            .is_none()
    );
}

#[cfg(unix)]
#[test]
fn filesystem_aliases_cannot_hide_parent_child_collisions() {
    let dir = TempDir::new().unwrap();
    dir.child("case-probe").write_str("probe").unwrap();
    if !dir.path().join("CASE-PROBE").exists() {
        return; // These spellings are distinct paths on this filesystem.
    }
    dir.child("source/file").write_str("protected").unwrap();
    dir.child("input").write_str("input").unwrap();
    write_script(&dir, "inner.repor", PASSING_CASE);
    for placements in [
        r#"copy "source" to="shared"; copy "input" to="SHARED/child";"#,
        r#"copy "input" to="SHARED/child"; copy "source" to="shared";"#,
        r#"symlink "source" to="shared"; copy "input" to="SHARED/child";"#,
        r#"copy "input" to="SHARED/child"; symlink "source" to="shared";"#,
    ] {
        write_config(&dir, &materialization_config(placements));
        reportage(&dir)
            .assert()
            .code(3)
            .stderr(predicates::str::contains(
                "runtime.workspace.materialization_failed",
            ));
        dir.child("source/child")
            .assert(predicates::path::missing());
        dir.child("source/file").assert("protected");
    }
}
