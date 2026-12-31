use std::path::Path;
use std::process::{Command as StdCommand, Stdio};
use std::time::{Duration, Instant};

use assert_fs::TempDir;

use super::{read_single_result_json, reportage, write_script};

fn pid_alive(pid: i32) -> bool {
    let Some(pid) = rustix::process::Pid::from_raw(pid) else {
        return false;
    };
    match rustix::process::test_kill_process(pid) {
        Ok(()) => true,
        Err(rustix::io::Errno::PERM) => true,
        Err(_) => false,
    }
}

fn wait_for_file(path: &Path, limit: Duration) -> String {
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        if let Ok(text) = std::fs::read_to_string(path)
            && text.ends_with('\n')
        {
            return text.trim().to_string();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for {}", path.display());
}

struct KillOnDrop(i32);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        if let Some(pid) = rustix::process::Pid::from_raw(self.0) {
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
        }
    }
}

#[test]
fn action_timeout_kills_grandchild_processes_in_the_action_process_group() {
    let dir = TempDir::new().unwrap();
    let pid_file = dir.path().join("grandchild.pid");
    let script = write_script(
        &dir,
        "grandchild.repor",
        &format!(
            r#"case "spawns grandchild" {{
  $ sh -c 'sleep 60 & echo $! > "{}" ; wait'
  assert {{
    exit 0
  }}
}}
"#,
            pid_file.display()
        ),
    );

    reportage(&dir)
        .args(["--action-timeout", "150ms"])
        .arg(script)
        .assert()
        .code(5);

    let grandchild_pid: i32 = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let _guard = KillOnDrop(grandchild_pid);
    assert!(
        !pid_alive(grandchild_pid),
        "grandchild pid {grandchild_pid} must be terminated with its action process group"
    );
}

#[test]
fn stdio_closed_background_process_survives_across_steps_and_cases_then_is_reaped_at_run_exit() {
    let dir = TempDir::new().unwrap();
    let pid_file = dir.path().join("bg.pid");
    let script = write_script(
        &dir,
        "background.repor",
        &format!(
            r#"case "starts background daemon and checks it in next step" {{
  $ sleep 60 </dev/null >/dev/null 2>&1 & echo $! > "{0}"
  $ kill -0 "$(cat "{0}")"
  assert {{
    exit 0
  }}
}}

case "daemon still alive in later case during the same run" {{
  $ kill -0 "$(cat "{0}")"
  assert {{
    exit 0
  }}
}}
"#,
            pid_file.display()
        ),
    );

    reportage(&dir).arg(script).assert().code(0);

    let bg_pid: i32 = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let _guard = KillOnDrop(bg_pid);
    assert!(
        !pid_alive(bg_pid),
        "runner-created background process group pid {bg_pid} must be cleaned up when reportage exits"
    );
}

#[test]
fn process_detached_into_independent_session_is_outside_runner_ownership_and_not_killed() {
    let dir = TempDir::new().unwrap();
    let pid_file = dir.path().join("detached.pid");
    let script = write_script(
        &dir,
        "detached.repor",
        &format!(
            r#"case "spawns setsid process" {{
  $ python3 -c 'import os, subprocess; p = subprocess.Popen(["sleep", "60"], start_new_session=True, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); open("{}", "w").write(str(p.pid) + "\n")'
  assert {{
    exit 0
  }}
}}
"#,
            pid_file.display()
        ),
    );

    reportage(&dir).arg(script).assert().code(0);

    let detached_pid: i32 = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let _cleanup = KillOnDrop(detached_pid);
    assert!(
        pid_alive(detached_pid),
        "a process detached via setsid must not be killed by reportage"
    );
}

#[test]
fn sigint_and_sigterm_cancel_active_action_skip_remaining_cases_and_write_valid_partial_evidence() {
    for (signal, expected_code) in [
        (rustix::process::Signal::INT, 130),
        (rustix::process::Signal::TERM, 143),
    ] {
        let dir = TempDir::new().unwrap();
        let ready_file = dir.path().join("ready.pid");
        let script = write_script(
            &dir,
            "cancel.repor",
            &format!(
                r#"case "interrupted action" {{
  $ printf 'partial-before-signal'; sleep 60 & echo $! > "{}" ; wait
  assert {{
    exit 0
  }}
}}

case "unstarted case" {{
  $ echo "must-not-run"
  assert {{
    exit 0
  }}
}}
"#,
                ready_file.display()
            ),
        );

        let bin = assert_cmd::cargo::cargo_bin("reportage");
        let child = StdCommand::new(&bin)
            .current_dir(dir.path())
            .arg(&script)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();

        let sleeper_pid: i32 = wait_for_file(&ready_file, Duration::from_secs(5))
            .parse()
            .unwrap();
        let _guard = KillOnDrop(sleeper_pid);

        let runner_pid = rustix::process::Pid::from_raw(child.id() as i32).unwrap();
        rustix::process::kill_process(runner_pid, signal).unwrap();

        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(expected_code));
        assert!(!pid_alive(sleeper_pid));

        let (manifest, run_dir) = read_single_result_json(&dir);
        assert_eq!(manifest["status"], "cancelled");
        assert_eq!(manifest["processExitCode"], expected_code);
        assert_eq!(manifest["tests"][0]["status"], "cancelled");
        assert_eq!(manifest["tests"][1]["status"], "skipped");
        assert_eq!(manifest["tests"][1]["skipReason"]["kind"], "cancelled");
        assert_eq!(manifest["summary"]["cancelled"], 1);
        assert_eq!(manifest["summary"]["skipped"], 1);
        assert_eq!(
            std::fs::read(run_dir.join("test-1/action-1/stdout.bin")).unwrap(),
            b"partial-before-signal"
        );

        reportage(&dir)
            .args(["evidence", "verify"])
            .arg(&run_dir)
            .assert()
            .code(0);
    }
}

#[test]
fn repeated_sigint_escalates_immediately_to_sigkill_without_waiting_full_grace() {
    let dir = TempDir::new().unwrap();
    let ready_file = dir.path().join("trapped.ready");
    let script = write_script(
        &dir,
        "stubborn.repor",
        &format!(
            r#"case "ignores sigterm" {{
  $ trap '' TERM; printf 'ready\n' > "{}"; while :; do sleep 1; done
  assert {{
    exit 0
  }}
}}
"#,
            ready_file.display()
        ),
    );

    let bin = assert_cmd::cargo::cargo_bin("reportage");
    let child = StdCommand::new(&bin)
        .current_dir(dir.path())
        .arg(&script)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let _ = wait_for_file(&ready_file, Duration::from_secs(5));
    let runner_pid = rustix::process::Pid::from_raw(child.id() as i32).unwrap();

    let start = Instant::now();
    rustix::process::kill_process(runner_pid, rustix::process::Signal::INT).unwrap();
    std::thread::sleep(Duration::from_millis(60));
    rustix::process::kill_process(runner_pid, rustix::process::Signal::INT).unwrap();

    let output = child.wait_with_output().unwrap();
    assert!(
        start.elapsed() < Duration::from_millis(1500),
        "second SIGINT should escalate immediately instead of waiting full 2s grace"
    );
    assert_eq!(output.status.code(), Some(130));

    let (manifest, run_dir) = read_single_result_json(&dir);
    assert_eq!(
        manifest["tests"][0]["actions"][0]["termination"]["cleanup"],
        "escalated_sigkill"
    );
    reportage(&dir)
        .args(["evidence", "verify"])
        .arg(&run_dir)
        .assert()
        .code(0);
}

#[test]
fn exit_code_precedence_orders_runtime_error_above_timeout_and_timeout_above_assertion_failure() {
    let dir_err = TempDir::new().unwrap();
    let script_err = write_script(
        &dir_err,
        "timeout_and_runtime_err.repor",
        r#"case "times out" {
  $ sleep 5
  assert {
    exit 0
  }
}

case "runtime write error" {
  write <"dup.txt"> "a"
  write <"dup.txt"> "b"
  assert {
    file <"dup.txt"> exists
  }
}
"#,
    );
    reportage(&dir_err)
        .args(["--action-timeout", "60ms"])
        .arg(script_err)
        .assert()
        .code(3);
    let (manifest_err, run_dir_err) = read_single_result_json(&dir_err);
    assert_eq!(manifest_err["status"], "error");
    assert_eq!(manifest_err["summary"]["timedOut"], 1);
    assert_eq!(manifest_err["summary"]["errors"], 1);
    reportage(&dir_err)
        .args(["evidence", "verify"])
        .arg(&run_dir_err)
        .assert()
        .code(0);

    let dir_fail = TempDir::new().unwrap();
    let script_fail = write_script(
        &dir_fail,
        "fail_and_timeout.repor",
        r#"case "assertion fails" {
  $ false
  assert {
    exit 0
  }
}

case "times out" {
  $ sleep 5
  assert {
    exit 0
  }
}
"#,
    );
    reportage(&dir_fail)
        .args(["--action-timeout", "60ms"])
        .arg(script_fail)
        .assert()
        .code(5);
    let (manifest_fail, run_dir_fail) = read_single_result_json(&dir_fail);
    assert_eq!(manifest_fail["status"], "timed_out");
    assert_eq!(manifest_fail["summary"]["failed"], 1);
    assert_eq!(manifest_fail["summary"]["timedOut"], 1);
    reportage(&dir_fail)
        .args(["evidence", "verify"])
        .arg(&run_dir_fail)
        .assert()
        .code(0);
}

#[test]
fn sigterm_received_during_end_of_run_background_sweep_marks_run_cancelled() {
    let dir = TempDir::new().unwrap();
    let ready_file = dir.path().join("daemon.ready");
    let script = write_script(
        &dir,
        "sweep_cancel.repor",
        &format!(
            r#"case "completes after spawning stubborn daemon" {{
  $ (trap '' TERM; printf 'ready\n' > "{0}"; sleep 30) </dev/null >/dev/null 2>&1 &
  assert {{
    exit 0
  }}
}}
"#,
            ready_file.display()
        ),
    );

    let bin = assert_cmd::cargo::cargo_bin("reportage");
    let child = StdCommand::new(&bin)
        .current_dir(dir.path())
        .arg(&script)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let _ = wait_for_file(&ready_file, Duration::from_secs(5));
    // Give the case a moment to finish so reportage enters terminate_remaining()'s 2s SIGTERM grace.
    std::thread::sleep(Duration::from_millis(80));
    let runner_pid = rustix::process::Pid::from_raw(child.id() as i32).unwrap();
    rustix::process::kill_process(runner_pid, rustix::process::Signal::TERM).unwrap();
    std::thread::sleep(Duration::from_millis(30));
    rustix::process::kill_process(runner_pid, rustix::process::Signal::TERM).unwrap();

    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(143));

    let (manifest, run_dir) = read_single_result_json(&dir);
    assert_eq!(manifest["status"], "cancelled");
    assert_eq!(manifest["processExitCode"], 143);
    assert_eq!(manifest["tests"][0]["status"], "passed");
    reportage(&dir)
        .args(["evidence", "verify"])
        .arg(&run_dir)
        .assert()
        .code(0);
}

#[test]
fn second_signal_during_action_timeout_grace_escalates_immediately_and_preserves_timeout_reason() {
    let dir = TempDir::new().unwrap();
    let ready_file = dir.path().join("grace.ready");
    let script = write_script(
        &dir,
        "timeout_grace_signal.repor",
        &format!(
            r#"case "ignores term after action timeout" {{
  $ trap '' TERM; printf 'ready\n' > "{0}"; while :; do sleep 1; done
  assert {{
    exit 0
  }}
}}
"#,
            ready_file.display()
        ),
    );

    let bin = assert_cmd::cargo::cargo_bin("reportage");
    let child = StdCommand::new(&bin)
        .current_dir(dir.path())
        .args(["--action-timeout", "80ms"])
        .arg(&script)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let _ = wait_for_file(&ready_file, Duration::from_secs(5));
    // Wait past the 80ms action timeout so termination is already inside the 2s SIGTERM grace window.
    std::thread::sleep(Duration::from_millis(160));
    let runner_pid = rustix::process::Pid::from_raw(child.id() as i32).unwrap();

    let start = Instant::now();
    rustix::process::kill_process(runner_pid, rustix::process::Signal::INT).unwrap();
    std::thread::sleep(Duration::from_millis(30));
    rustix::process::kill_process(runner_pid, rustix::process::Signal::TERM).unwrap();

    let output = child.wait_with_output().unwrap();
    assert!(
        start.elapsed() < Duration::from_millis(1500),
        "second signal during timeout grace should escalate immediately"
    );
    assert_eq!(output.status.code(), Some(130));

    let (manifest, run_dir) = read_single_result_json(&dir);
    assert_eq!(manifest["status"], "cancelled");
    assert_eq!(
        manifest["tests"][0]["actions"][0]["termination"]["reason"],
        "action_timed_out"
    );
    assert_eq!(
        manifest["tests"][0]["actions"][0]["termination"]["cleanup"],
        "escalated_sigkill"
    );
    reportage(&dir)
        .args(["evidence", "verify"])
        .arg(&run_dir)
        .assert()
        .code(0);
}

#[test]
fn action_timed_out_followed_by_run_timed_out_between_cases_emits_both_diagnostics() {
    let dir = TempDir::new().unwrap();
    let script = write_script(
        &dir,
        "mixed_timeouts.repor",
        r#"case "hits action timeout then lingers during grace" {
  $ trap 'sleep 0.12; exit 0' TERM; sleep 5
  assert {
    exit 0
  }
}

case "skipped after run deadline expires during prior grace" {
  $ echo "must-not-run"
  assert {
    exit 0
  }
}
"#,
    );

    reportage(&dir)
        .args(["--action-timeout", "50ms", "--run-timeout", "100ms"])
        .arg(script)
        .assert()
        .code(5);

    let (manifest, run_dir) = read_single_result_json(&dir);
    assert_eq!(manifest["status"], "timed_out");
    assert_eq!(manifest["tests"][0]["status"], "timed_out");
    assert_eq!(
        manifest["tests"][0]["actions"][0]["termination"]["reason"],
        "action_timed_out"
    );
    assert_eq!(manifest["tests"][1]["status"], "skipped");
    assert_eq!(manifest["tests"][1]["skipReason"]["kind"], "run_timed_out");

    let diagnostics = manifest["diagnostics"].as_array().unwrap();
    assert!(
        diagnostics
            .iter()
            .any(|d| d["code"] == "runtime.action.timed_out")
    );
    assert!(
        diagnostics
            .iter()
            .any(|d| d["origin"]["kind"] == "run" && d["code"] == "runtime.run.timed_out")
    );
    reportage(&dir)
        .args(["evidence", "verify"])
        .arg(&run_dir)
        .assert()
        .code(0);
}

#[test]
fn post_spawn_coverage_collection_error_preserves_action_ref_and_partial_evidence() {
    // Root can read mode-000 files, so permission errors only trigger for unprivileged users.
    let uid = StdCommand::new("id").arg("-u").output().unwrap();
    if uid.stdout.trim_ascii() == b"0" {
        return;
    }

    let dir = TempDir::new().unwrap();
    let script = write_script(
        &dir,
        "cov_err.repor",
        r#"case "coverage file unreadable after action exits" {
  $ printf 'kept-stdout'; printf 'ok' > "$REPORTAGE_COVERAGE_DIR/good" && printf 'no' > "$REPORTAGE_COVERAGE_DIR/locked" && chmod 000 "$REPORTAGE_COVERAGE_DIR/locked"
  assert {
    exit 0
  }
}
"#,
    );

    reportage(&dir).arg(script).assert().code(3);

    let (manifest, run_dir) = read_single_result_json(&dir);
    assert_eq!(manifest["status"], "error");
    assert_eq!(manifest["tests"][0]["steps"][0]["status"], "error");
    assert_eq!(manifest["tests"][0]["steps"][0]["actionRef"], "action-1");
    assert_eq!(manifest["tests"][0]["actions"][0]["exitCode"], 0);
    assert_eq!(
        manifest["tests"][0]["actions"][0]["coverageCollection"],
        "partial"
    );
    assert_eq!(
        std::fs::read(run_dir.join("test-1/action-1/stdout.bin")).unwrap(),
        b"kept-stdout"
    );
    assert_eq!(
        manifest["tests"][0]["actions"][0]["coverage"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    reportage(&dir)
        .args(["evidence", "verify"])
        .arg(&run_dir)
        .assert()
        .code(0);
}
