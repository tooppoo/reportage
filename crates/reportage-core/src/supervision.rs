use std::fmt;
use std::num::NonZeroU64;
use std::os::fd::OwnedFd;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::io::{Errno, FdFlags, fcntl_setfd};
use rustix::pipe::pipe;
use rustix::process::{Pid, Signal, kill_process_group, test_kill_process_group};

pub const DEFAULT_ACTION_TIMEOUT: Duration = Duration::from_secs(60);
pub const DEFAULT_TERMINATION_GRACE: Duration = Duration::from_secs(2);
pub const DEFAULT_TERMINATION_REAP: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeoutParseError {
    raw: String,
    reason: &'static str,
}

impl fmt::Display for TimeoutParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "invalid timeout '{}': {} (expected '<positive_integer>s' or '<positive_integer>ms')",
            self.raw, self.reason
        )
    }
}

impl std::error::Error for TimeoutParseError {}

pub fn parse_timeout_duration(raw: &str) -> Result<Duration, TimeoutParseError> {
    let (digits, unit_ms) = if let Some(digits) = raw.strip_suffix("ms") {
        (digits, true)
    } else if let Some(digits) = raw.strip_suffix('s') {
        (digits, false)
    } else {
        return Err(TimeoutParseError {
            raw: raw.to_string(),
            reason: "missing or unsupported unit suffix",
        });
    };

    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(TimeoutParseError {
            raw: raw.to_string(),
            reason: "magnitude must be a positive integer without sign, decimal, or whitespace",
        });
    }

    let value: u64 = digits.parse().map_err(|_| TimeoutParseError {
        raw: raw.to_string(),
        reason: "integer overflow",
    })?;
    let Some(nonzero) = NonZeroU64::new(value) else {
        return Err(TimeoutParseError {
            raw: raw.to_string(),
            reason: "timeout must be greater than zero",
        });
    };

    if unit_ms {
        Ok(Duration::from_millis(nonzero.get()))
    } else {
        // Ensure `as_millis()` fits in u64 for deterministic manifest `timeoutMs` serialization.
        if nonzero.get().checked_mul(1_000).is_none() {
            return Err(TimeoutParseError {
                raw: raw.to_string(),
                reason: "duration overflows supported millisecond range",
            });
        }
        Ok(Duration::from_secs(nonzero.get()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeoutOverride {
    Unlimited,
    Bounded(Duration),
}

impl TimeoutOverride {
    pub fn parse_cli(raw: &str) -> Result<Self, String> {
        if raw == "none" {
            return Ok(Self::Unlimited);
        }
        parse_timeout_duration(raw)
            .map(Self::Bounded)
            .map_err(|e| format!("{e}, or 'none' to disable"))
    }

    pub fn into_option(self) -> Option<Duration> {
        match self {
            Self::Unlimited => None,
            Self::Bounded(duration) => Some(duration),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeoutPolicy {
    pub action: Option<Duration>,
    pub run: Option<Duration>,
}

impl Default for TimeoutPolicy {
    fn default() -> Self {
        Self {
            action: Some(DEFAULT_ACTION_TIMEOUT),
            run: None,
        }
    }
}

impl TimeoutPolicy {
    pub fn with_overrides(
        mut self,
        action: Option<TimeoutOverride>,
        run: Option<TimeoutOverride>,
    ) -> Self {
        if let Some(action) = action {
            self.action = action.into_option();
        }
        if let Some(run) = run {
            self.run = run.into_option();
        }
        self
    }

    pub fn effective_configured_ms(self) -> Option<u64> {
        match (self.action, self.run) {
            (Some(a), Some(r)) => Some(duration_ms(a.min(r))),
            (Some(a), None) => Some(duration_ms(a)),
            (None, Some(r)) => Some(duration_ms(r)),
            (None, None) => None,
        }
    }
}

pub fn duration_ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis())
        .unwrap_or(u64::MAX)
        .max(1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminationBudgets {
    pub grace: Duration,
    pub reap: Duration,
}

impl Default for TerminationBudgets {
    fn default() -> Self {
        Self {
            grace: DEFAULT_TERMINATION_GRACE,
            reap: DEFAULT_TERMINATION_REAP,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelSignal {
    SigInt,
    SigTerm,
}

impl CancelSignal {
    pub const fn from_raw(sig: i32) -> Option<Self> {
        match sig {
            libc::SIGINT => Some(Self::SigInt),
            libc::SIGTERM => Some(Self::SigTerm),
            _ => None,
        }
    }

    pub const fn signal_number(self) -> i32 {
        match self {
            Self::SigInt => libc::SIGINT,
            Self::SigTerm => libc::SIGTERM,
        }
    }

    pub const fn exit_code(self) -> i32 {
        128 + self.signal_number()
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::SigInt => "SIGINT",
            Self::SigTerm => "SIGTERM",
        }
    }
}

struct CancellationInner {
    first_signal: AtomicI32,
    count: AtomicUsize,
    read_fd: OwnedFd,
    write_fd: OwnedFd,
}

#[derive(Clone)]
pub struct CancellationToken {
    inner: Arc<CancellationInner>,
}

impl fmt::Debug for CancellationToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CancellationToken")
            .field("signal", &self.cancelled_signal())
            .field("count", &self.signal_count())
            .finish()
    }
}

impl Default for CancellationToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancellationToken {
    pub fn new() -> Self {
        let (read_fd, write_fd) = pipe().expect("failed to allocate cancellation self-pipe");
        set_cloexec_nonblock(&read_fd);
        set_cloexec_nonblock(&write_fd);
        Self {
            inner: Arc::new(CancellationInner {
                first_signal: AtomicI32::new(0),
                count: AtomicUsize::new(0),
                read_fd,
                write_fd,
            }),
        }
    }

    pub fn cancel(&self, signal: CancelSignal) {
        let _ = self.inner.first_signal.compare_exchange(
            0,
            signal.signal_number(),
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
        self.inner.count.fetch_add(1, Ordering::SeqCst);
        let _ = rustix::io::write(&self.inner.write_fd, &[1u8]);
    }

    pub fn cancelled_signal(&self) -> Option<CancelSignal> {
        CancelSignal::from_raw(self.inner.first_signal.load(Ordering::SeqCst))
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled_signal().is_some()
    }

    pub fn signal_count(&self) -> usize {
        self.inner.count.load(Ordering::SeqCst)
    }

    fn drain_wakeup(&self) {
        let mut scratch = [0u8; 64];
        while matches!(rustix::io::read(&self.inner.read_fd, &mut scratch), Ok(n) if n > 0) {}
    }
}

static PROCESS_FIRST_SIGNAL: AtomicI32 = AtomicI32::new(0);
static PROCESS_SIGNAL_COUNT: AtomicUsize = AtomicUsize::new(0);
static PROCESS_WAKE_FD: AtomicI32 = AtomicI32::new(-1);

extern "C" fn handle_process_signal(sig: libc::c_int) {
    let _ = PROCESS_FIRST_SIGNAL.compare_exchange(0, sig, Ordering::SeqCst, Ordering::SeqCst);
    PROCESS_SIGNAL_COUNT.fetch_add(1, Ordering::SeqCst);
    let fd = PROCESS_WAKE_FD.load(Ordering::SeqCst);
    if fd >= 0 {
        let byte: u8 = 1;
        // Async-signal-safe wakeup so `poll()` breaks immediately without waiting for a timer tick.
        unsafe {
            let _ = libc::write(fd, (&raw const byte).cast::<libc::c_void>(), 1);
        }
    }
}

/// Installs process-wide `SIGINT` and `SIGTERM` handlers backed by a [`ProcessCancellation`].
///
/// Only the CLI binary calls this; library unit tests construct local [`CancellationToken`] values
/// so parallel test threads never share global signal state.
pub fn install_process_signal_handlers() -> CancellationToken {
    use std::os::fd::AsRawFd;

    let token = CancellationToken::new();
    PROCESS_FIRST_SIGNAL.store(0, Ordering::SeqCst);
    PROCESS_SIGNAL_COUNT.store(0, Ordering::SeqCst);
    PROCESS_WAKE_FD.store(token.inner.write_fd.as_raw_fd(), Ordering::SeqCst);

    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = handle_process_signal as *const () as libc::sighandler_t;
        libc::sigemptyset(&raw mut action.sa_mask);
        action.sa_flags = libc::SA_RESTART;
        libc::sigaction(libc::SIGINT, &raw const action, std::ptr::null_mut());
        libc::sigaction(libc::SIGTERM, &raw const action, std::ptr::null_mut());
    }

    token
}

fn sync_from_process_globals(token: &CancellationToken) {
    use std::os::fd::AsRawFd;

    if PROCESS_WAKE_FD.load(Ordering::SeqCst) == token.inner.write_fd.as_raw_fd() {
        let raw_sig = PROCESS_FIRST_SIGNAL.load(Ordering::SeqCst);
        if raw_sig != 0 {
            let _ = token.inner.first_signal.compare_exchange(
                0,
                raw_sig,
                Ordering::SeqCst,
                Ordering::SeqCst,
            );
        }
        let global_count = PROCESS_SIGNAL_COUNT.load(Ordering::SeqCst);
        let local_count = token.inner.count.load(Ordering::SeqCst);
        if global_count > local_count {
            token.inner.count.store(global_count, Ordering::SeqCst);
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ProcessGroupRegistry {
    pgids: Arc<Mutex<Vec<i32>>>,
}

impl ProcessGroupRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record_if_alive(&self, pgid: i32) {
        if pgid > 0 && process_group_alive(pgid) {
            let mut guard = self.pgids.lock().expect("pgid registry poisoned");
            guard.retain(|existing| process_group_alive(*existing));
            if !guard.contains(&pgid) {
                guard.push(pgid);
            }
        }
    }

    pub fn recorded_alive_pgids(&self) -> Vec<i32> {
        let mut guard = self.pgids.lock().expect("pgid registry poisoned");
        guard.retain(|pgid| process_group_alive(*pgid));
        guard.clone()
    }

    /// Terminates any surviving runner-created process groups in parallel under one bounded window.
    ///
    /// A second external signal during the grace window escalates immediately to `SIGKILL`.
    pub fn terminate_remaining(
        &self,
        budgets: TerminationBudgets,
        cancellation: &CancellationToken,
    ) {
        let alive = self.recorded_alive_pgids();
        if alive.is_empty() {
            return;
        }

        for &pgid in &alive {
            send_group_signal(pgid, Signal::TERM);
        }

        let grace_deadline = Instant::now() + budgets.grace;
        while Instant::now() < grace_deadline {
            cancellation.drain_wakeup();
            sync_from_process_globals(cancellation);
            if cancellation.signal_count() >= 2 {
                break;
            }
            if alive.iter().all(|&pgid| !process_group_alive(pgid)) {
                self.pgids.lock().expect("pgid registry poisoned").clear();
                return;
            }
            let wait = Duration::from_millis(10)
                .min(grace_deadline.saturating_duration_since(Instant::now()));
            poll_pipes(None, None, &cancellation.inner.read_fd, Some(wait));
        }

        let stubborn: Vec<i32> = alive
            .into_iter()
            .filter(|&pgid| process_group_alive(pgid))
            .collect();
        for &pgid in &stubborn {
            send_group_signal(pgid, Signal::KILL);
        }

        let reap_deadline = Instant::now() + budgets.reap;
        while Instant::now() < reap_deadline {
            if stubborn.iter().all(|&pgid| !process_group_alive(pgid)) {
                break;
            }
            std::thread::sleep(
                Duration::from_millis(10)
                    .min(reap_deadline.saturating_duration_since(Instant::now())),
            );
        }
        self.pgids.lock().expect("pgid registry poisoned").clear();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionStopReason {
    Completed,
    Signal,
    ActionTimedOut,
    RunTimedOut,
    Cancelled,
}

impl ActionStopReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Signal => "signal",
            Self::ActionTimedOut => "action_timed_out",
            Self::RunTimedOut => "run_timed_out",
            Self::Cancelled => "cancelled",
        }
    }

    pub const fn is_interrupted(self) -> bool {
        matches!(
            self,
            Self::ActionTimedOut | Self::RunTimedOut | Self::Cancelled
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanupStatus {
    Clean,
    EscalatedSigkill,
    Unreaped,
}

impl CleanupStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::EscalatedSigkill => "escalated_sigkill",
            Self::Unreaped => "unreaped",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionTermination {
    pub reason: ActionStopReason,
    pub cleanup: CleanupStatus,
    pub signal: Option<u32>,
    pub timeout_ms: Option<u64>,
}

#[derive(Debug)]
pub struct SupervisedOutput {
    pub exit_code: Option<u8>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub termination: ActionTermination,
}

#[derive(Debug, Clone)]
pub struct RunDeadline {
    pub started_at: Instant,
    pub limit: Duration,
}

impl RunDeadline {
    pub fn new(limit: Duration) -> Self {
        Self {
            started_at: Instant::now(),
            limit,
        }
    }

    pub fn deadline_at(&self) -> Instant {
        self.started_at + self.limit
    }

    pub fn is_expired(&self, now: Instant) -> bool {
        now >= self.deadline_at()
    }
}

#[derive(Debug, Clone)]
pub struct SupervisionContext {
    pub timeouts: TimeoutPolicy,
    pub run_deadline: Option<RunDeadline>,
    pub cancellation: CancellationToken,
    pub process_groups: ProcessGroupRegistry,
    pub budgets: TerminationBudgets,
}

impl Default for SupervisionContext {
    fn default() -> Self {
        Self {
            timeouts: TimeoutPolicy::default(),
            run_deadline: None,
            cancellation: CancellationToken::new(),
            process_groups: ProcessGroupRegistry::new(),
            budgets: TerminationBudgets::default(),
        }
    }
}

impl SupervisionContext {
    pub fn cancelled_signal(&self) -> Option<CancelSignal> {
        sync_from_process_globals(&self.cancellation);
        self.cancellation.cancelled_signal()
    }

    pub fn signal_count(&self) -> usize {
        sync_from_process_globals(&self.cancellation);
        self.cancellation.signal_count()
    }

    pub fn is_run_timed_out(&self) -> bool {
        self.run_deadline
            .as_ref()
            .is_some_and(|d| d.is_expired(Instant::now()))
    }

    pub fn run_interruption(&self) -> Option<crate::result::RunInterruption> {
        if let Some(sig) = self.cancelled_signal() {
            Some(crate::result::RunInterruption::Cancelled(sig))
        } else if self.is_run_timed_out() {
            let limit_ms = self
                .run_deadline
                .as_ref()
                .map(|d| duration_ms(d.limit))
                .or_else(|| self.timeouts.run.map(duration_ms))
                .unwrap_or(1);
            Some(crate::result::RunInterruption::RunTimedOut { limit_ms })
        } else {
            None
        }
    }
}

/// Cap per-stream reads per poll tick so continuous writers cannot starve deadline or signal checks.
const MAX_DRAIN_BYTES_PER_TICK: usize = 64 * 1024;

trait SupervisedChild {
    fn pgid(&self) -> i32;
    fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>>;
    fn group_alive(&self) -> bool;
    fn signal_group(&mut self, signal: Signal);
}

struct OsChild {
    child: Child,
    pgid: i32,
}

impl SupervisedChild for OsChild {
    fn pgid(&self) -> i32 {
        self.pgid
    }

    fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        self.child.try_wait()
    }

    fn group_alive(&self) -> bool {
        process_group_alive(self.pgid)
    }

    fn signal_group(&mut self, signal: Signal) {
        send_group_signal(self.pgid, signal);
    }
}

struct ActionMonitor<C> {
    child: C,
    stdout_pipe: Option<OwnedFd>,
    stderr_pipe: Option<OwnedFd>,
    stdout_buf: Vec<u8>,
    stderr_buf: Vec<u8>,
    exit_status: Option<ExitStatus>,
}

impl<C: SupervisedChild> ActionMonitor<C> {
    fn new(child: C, stdout_fd: OwnedFd, stderr_fd: OwnedFd) -> Self {
        Self {
            child,
            stdout_pipe: Some(stdout_fd),
            stderr_pipe: Some(stderr_fd),
            stdout_buf: Vec::new(),
            stderr_buf: Vec::new(),
            exit_status: None,
        }
    }

    fn observe(&mut self) -> std::io::Result<()> {
        drain_pipe(&mut self.stdout_pipe, &mut self.stdout_buf)?;
        drain_pipe(&mut self.stderr_pipe, &mut self.stderr_buf)?;
        if self.exit_status.is_none() {
            self.exit_status = self.child.try_wait()?;
            if self.exit_status.is_some() {
                drain_pipe(&mut self.stdout_pipe, &mut self.stdout_buf)?;
                drain_pipe(&mut self.stderr_pipe, &mut self.stderr_buf)?;
            }
        }
        Ok(())
    }

    fn is_naturally_complete(&self) -> bool {
        self.exit_status.is_some() && self.stdout_pipe.is_none() && self.stderr_pipe.is_none()
    }

    fn is_fully_terminated(&self) -> bool {
        self.is_naturally_complete() && !self.child.group_alive()
    }

    fn finish_natural(self, ctx: &SupervisionContext, timeout_ms: Option<u64>) -> SupervisedOutput {
        ctx.process_groups.record_if_alive(self.child.pgid());
        let status = self
            .exit_status
            .expect("natural completion requires exit_status");
        let (exit_code, reason, signal) = classify_natural_exit(status);
        SupervisedOutput {
            exit_code,
            stdout: self.stdout_buf,
            stderr: self.stderr_buf,
            termination: ActionTermination {
                reason,
                cleanup: CleanupStatus::Clean,
                signal,
                timeout_ms,
            },
        }
    }

    fn finish_interrupted(
        self,
        reason: ActionStopReason,
        cleanup: CleanupStatus,
        signal: u32,
        timeout_ms: Option<u64>,
    ) -> SupervisedOutput {
        SupervisedOutput {
            exit_code: self.exit_status.and_then(status_exit_u8),
            stdout: self.stdout_buf,
            stderr: self.stderr_buf,
            termination: ActionTermination {
                reason,
                cleanup,
                signal: Some(signal),
                timeout_ms,
            },
        }
    }

    fn abort_group(&mut self, budgets: TerminationBudgets) {
        self.stdout_pipe = None;
        self.stderr_pipe = None;
        self.child.signal_group(Signal::TERM);
        let grace_deadline = Instant::now() + budgets.grace;
        while Instant::now() < grace_deadline {
            if self.exit_status.is_none() {
                let _ = self.child.try_wait().map(|s| self.exit_status = s);
            }
            if self.exit_status.is_some() && !self.child.group_alive() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        self.child.signal_group(Signal::KILL);
        let reap_deadline = Instant::now() + budgets.reap;
        while Instant::now() < reap_deadline {
            if self.exit_status.is_none() {
                let _ = self.child.try_wait().map(|s| self.exit_status = s);
            }
            if self.exit_status.is_some() && !self.child.group_alive() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn poll(&self, wake_fd: &OwnedFd, max_wait: Option<Duration>) {
        poll_pipes(
            self.stdout_pipe.as_ref(),
            self.stderr_pipe.as_ref(),
            wake_fd,
            max_wait,
        );
    }
}

pub fn spawn_and_supervise(
    mut cmd: Command,
    ctx: &SupervisionContext,
) -> std::io::Result<SupervisedOutput> {
    // `Command::spawn` defaults stdin to inherited, unlike `Command::output` which connects `/dev/null`.
    // Putting each shell into its own process group isolates runner-owned descendants from the runner's foreground group.
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);

    let mut child = cmd.spawn()?;
    let pgid = i32::try_from(child.id()).unwrap_or(0);
    let stdout = child.stdout.take().expect("stdout was piped");
    let stderr = child.stderr.take().expect("stderr was piped");

    supervise_process(
        OsChild { child, pgid },
        OwnedFd::from(stdout),
        OwnedFd::from(stderr),
        ctx,
    )
}

fn supervise_process<C: SupervisedChild>(
    child: C,
    stdout_fd: OwnedFd,
    stderr_fd: OwnedFd,
    ctx: &SupervisionContext,
) -> std::io::Result<SupervisedOutput> {
    let mut monitor = ActionMonitor::new(child, stdout_fd, stderr_fd);
    if let Err(err) = monitor
        .stdout_pipe
        .as_ref()
        .map(set_nonblock)
        .transpose()
        .and_then(|_| monitor.stderr_pipe.as_ref().map(set_nonblock).transpose())
    {
        monitor.abort_group(ctx.budgets);
        return Err(err);
    }

    let started = Instant::now();
    let action_deadline = ctx.timeouts.action.map(|d| started + d);
    let run_deadline = ctx.run_deadline.as_ref().map(RunDeadline::deadline_at);
    let effective_deadline = match (action_deadline, run_deadline) {
        (Some(a), Some(r)) => Some(a.min(r)),
        (Some(a), None) => Some(a),
        (None, Some(r)) => Some(r),
        (None, None) => None,
    };
    let effective_timeout_ms =
        effective_deadline.map(|deadline| duration_ms(deadline.saturating_duration_since(started)));

    loop {
        if let Err(err) = monitor.observe() {
            monitor.abort_group(ctx.budgets);
            return Err(err);
        }

        if monitor.is_naturally_complete() {
            return Ok(monitor.finish_natural(ctx, effective_timeout_ms));
        }

        ctx.cancellation.drain_wakeup();
        if ctx.cancelled_signal().is_some() {
            return terminate_active(
                monitor,
                ActionStopReason::Cancelled,
                effective_timeout_ms,
                ctx,
            );
        }

        let now = Instant::now();
        if effective_deadline.is_some_and(|deadline| now >= deadline) {
            // Re-check non-blockingly right before sending SIGTERM so a child that already finished
            // at the deadline boundary is never misclassified as timed out.
            if let Err(err) = monitor.observe() {
                monitor.abort_group(ctx.budgets);
                return Err(err);
            }
            if monitor.is_naturally_complete() {
                return Ok(monitor.finish_natural(ctx, effective_timeout_ms));
            }

            let reason = if run_deadline.is_some_and(|at| Instant::now() >= at) {
                ActionStopReason::RunTimedOut
            } else {
                ActionStopReason::ActionTimedOut
            };
            return terminate_active(monitor, reason, effective_timeout_ms, ctx);
        }

        let mut max_wait = effective_deadline.map(|d| d.saturating_duration_since(now));
        if monitor.stdout_pipe.is_none() && monitor.stderr_pipe.is_none() {
            // Pipes already closed while `sh` is still alive: poll the wakeup pipe in short slices
            // until `try_wait` reaps `sh` or cancellation/deadline fires.
            let slice = Duration::from_millis(5);
            max_wait = Some(max_wait.map_or(slice, |rem| rem.min(slice)));
        }

        monitor.poll(&ctx.cancellation.inner.read_fd, max_wait);
    }
}

fn terminate_active<C: SupervisedChild>(
    mut monitor: ActionMonitor<C>,
    reason: ActionStopReason,
    timeout_ms: Option<u64>,
    ctx: &SupervisionContext,
) -> std::io::Result<SupervisedOutput> {
    // Any second external signal escalates immediately to SIGKILL even if timeout started the grace window;
    // the original `reason` is preserved once termination began.
    let immediate_kill = ctx.signal_count() >= 2;

    if !immediate_kill {
        monitor.child.signal_group(Signal::TERM);
        let grace_deadline = Instant::now() + ctx.budgets.grace;
        loop {
            if let Err(err) = monitor.observe() {
                monitor.abort_group(ctx.budgets);
                return Err(err);
            }
            if monitor.is_fully_terminated() {
                return Ok(monitor.finish_interrupted(
                    reason,
                    CleanupStatus::Clean,
                    libc::SIGTERM as u32,
                    timeout_ms,
                ));
            }

            ctx.cancellation.drain_wakeup();
            if ctx.signal_count() >= 2 {
                break;
            }
            let now = Instant::now();
            if now >= grace_deadline {
                break;
            }
            let wait = grace_deadline
                .saturating_duration_since(now)
                .min(Duration::from_millis(10));
            monitor.poll(&ctx.cancellation.inner.read_fd, Some(wait));
        }
    }

    monitor.child.signal_group(Signal::KILL);
    let reap_deadline = Instant::now() + ctx.budgets.reap;
    let cleanup = loop {
        if let Err(err) = monitor.observe() {
            monitor.abort_group(ctx.budgets);
            return Err(err);
        }
        if monitor.is_fully_terminated() {
            break CleanupStatus::EscalatedSigkill;
        }
        let now = Instant::now();
        if now >= reap_deadline {
            // Abandon remaining pipe handles so an uninterruptible descendant cannot stall the runner.
            monitor.stdout_pipe = None;
            monitor.stderr_pipe = None;
            ctx.process_groups.record_if_alive(monitor.child.pgid());
            break CleanupStatus::Unreaped;
        }
        let wait = reap_deadline
            .saturating_duration_since(now)
            .min(Duration::from_millis(10));
        monitor.poll(&ctx.cancellation.inner.read_fd, Some(wait));
    };

    Ok(monitor.finish_interrupted(reason, cleanup, libc::SIGKILL as u32, timeout_ms))
}

fn classify_natural_exit(status: ExitStatus) -> (Option<u8>, ActionStopReason, Option<u32>) {
    if let Some(code) = status_exit_u8(status) {
        (Some(code), ActionStopReason::Completed, None)
    } else {
        let sig = status.signal().and_then(|s| u32::try_from(s).ok());
        (None, ActionStopReason::Signal, sig)
    }
}

fn status_exit_u8(status: ExitStatus) -> Option<u8> {
    status.code().and_then(|c| u8::try_from(c).ok())
}

fn set_cloexec_nonblock(fd: &OwnedFd) {
    let _ = fcntl_setfd(fd, FdFlags::CLOEXEC);
    let _ = set_nonblock(fd);
}

fn set_nonblock(fd: &OwnedFd) -> std::io::Result<()> {
    let flags = fcntl_getfl(fd).map_err(std::io::Error::from)?;
    fcntl_setfl(fd, flags | OFlags::NONBLOCK).map_err(std::io::Error::from)?;
    Ok(())
}

fn drain_pipe(pipe_slot: &mut Option<OwnedFd>, out: &mut Vec<u8>) -> std::io::Result<()> {
    let Some(fd) = pipe_slot.as_ref() else {
        return Ok(());
    };
    let mut chunk = [0u8; 8192];
    let mut read_this_tick = 0usize;
    while read_this_tick < MAX_DRAIN_BYTES_PER_TICK {
        match rustix::io::read(fd, &mut chunk) {
            Ok(0) => {
                *pipe_slot = None;
                return Ok(());
            }
            Ok(n) => {
                out.extend_from_slice(&chunk[..n]);
                read_this_tick += n;
            }
            Err(Errno::AGAIN) => return Ok(()),
            Err(Errno::INTR) => continue,
            Err(err) => return Err(std::io::Error::from(err)),
        }
    }
    Ok(())
}

fn poll_pipes(
    stdout_fd: Option<&OwnedFd>,
    stderr_fd: Option<&OwnedFd>,
    wake_fd: &OwnedFd,
    timeout: Option<Duration>,
) {
    let mut fds = Vec::with_capacity(3);
    if let Some(fd) = stdout_fd {
        fds.push(PollFd::new(fd, PollFlags::IN | PollFlags::HUP));
    }
    if let Some(fd) = stderr_fd {
        fds.push(PollFd::new(fd, PollFlags::IN | PollFlags::HUP));
    }
    fds.push(PollFd::new(wake_fd, PollFlags::IN));

    let ts = timeout.map(|d| Timespec {
        tv_sec: i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
        tv_nsec: i64::from(d.subsec_nanos()),
    });
    let _ = poll(&mut fds, ts.as_ref());
}

pub fn process_group_alive(pgid: i32) -> bool {
    let Some(pid) = Pid::from_raw(pgid) else {
        return false;
    };
    match test_kill_process_group(pid) {
        Ok(()) => true,
        Err(Errno::PERM) => true,
        Err(_) => false,
    }
}

fn send_group_signal(pgid: i32, signal: Signal) {
    if let Some(pid) = Pid::from_raw(pgid) {
        let _ = kill_process_group(pid, signal);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_positive_second_and_millisecond_timeouts() {
        assert_eq!(
            parse_timeout_duration("1s").unwrap(),
            Duration::from_secs(1)
        );
        assert_eq!(
            parse_timeout_duration("60s").unwrap(),
            Duration::from_secs(60)
        );
        assert_eq!(
            parse_timeout_duration("250ms").unwrap(),
            Duration::from_millis(250)
        );
    }

    #[test]
    fn rejects_invalid_timeout_spellings() {
        for bad in [
            "",
            "0s",
            "0ms",
            "-5s",
            "+5s",
            "1.5s",
            "5 s",
            " 5s",
            "5s ",
            "5S",
            "5MS",
            "1m",
            "1m30s",
            "60",
            "none",
            "9999999999999999999s",
            "18446744073709551615s",
        ] {
            assert!(parse_timeout_duration(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn cli_override_accepts_none_and_bounded_durations() {
        assert_eq!(
            TimeoutOverride::parse_cli("none").unwrap(),
            TimeoutOverride::Unlimited
        );
        assert_eq!(
            TimeoutOverride::parse_cli("150ms").unwrap(),
            TimeoutOverride::Bounded(Duration::from_millis(150))
        );
        assert!(TimeoutOverride::parse_cli("0s").is_err());

        let policy = TimeoutPolicy::default().with_overrides(
            Some(TimeoutOverride::Unlimited),
            Some(TimeoutOverride::Bounded(Duration::from_secs(10))),
        );
        assert_eq!(policy.action, None);
        assert_eq!(policy.run, Some(Duration::from_secs(10)));
        assert_eq!(policy.effective_configured_ms(), Some(10_000));
    }

    #[test]
    fn cancel_signal_preserves_first_signal_and_counts_repeats() {
        let token = CancellationToken::new();
        assert!(!token.is_cancelled());
        assert_eq!(token.signal_count(), 0);

        token.cancel(CancelSignal::SigInt);
        token.cancel(CancelSignal::SigTerm);
        assert_eq!(token.cancelled_signal(), Some(CancelSignal::SigInt));
        assert_eq!(token.signal_count(), 2);
        assert_eq!(CancelSignal::SigInt.exit_code(), 130);
        assert_eq!(CancelSignal::SigTerm.exit_code(), 143);
        assert_eq!(CancelSignal::SigInt.name(), "SIGINT");
        assert_eq!(CancelSignal::SigTerm.name(), "SIGTERM");
    }

    #[test]
    fn kills_entire_process_group_including_pipe_holding_descendants_on_action_timeout() {
        let ctx = SupervisionContext {
            timeouts: TimeoutPolicy {
                action: Some(Duration::from_millis(80)),
                run: None,
            },
            budgets: TerminationBudgets {
                grace: Duration::from_millis(80),
                reap: Duration::from_millis(80),
            },
            ..SupervisionContext::default()
        };

        let mut cmd = Command::new("sh");
        // Shell exits immediately after printing partial stdout, while a background sleep keeps stdout/stderr open.
        cmd.args(["-c", "printf 'partial-out'; (sleep 30) &"]);
        let out = spawn_and_supervise(cmd, &ctx).unwrap();

        assert_eq!(out.stdout, b"partial-out");
        assert_eq!(out.exit_code, Some(0));
        assert_eq!(out.termination.reason, ActionStopReason::ActionTimedOut);
        assert_eq!(out.termination.cleanup, CleanupStatus::Clean);
        assert_eq!(out.termination.timeout_ms, Some(80));
        assert!(ctx.process_groups.recorded_alive_pgids().is_empty());
    }

    #[test]
    fn escalates_to_sigkill_when_process_ignores_sigterm() {
        let ctx = SupervisionContext {
            timeouts: TimeoutPolicy {
                action: Some(Duration::from_millis(60)),
                run: None,
            },
            budgets: TerminationBudgets {
                grace: Duration::from_millis(60),
                reap: Duration::from_millis(200),
            },
            ..SupervisionContext::default()
        };

        let mut cmd = Command::new("sh");
        cmd.args(["-c", "trap '' TERM; printf 'stubborn'; while :; do :; done"]);
        let out = spawn_and_supervise(cmd, &ctx).unwrap();

        assert_eq!(out.stdout, b"stubborn");
        assert_eq!(out.exit_code, None);
        assert_eq!(out.termination.reason, ActionStopReason::ActionTimedOut);
        assert_eq!(out.termination.cleanup, CleanupStatus::EscalatedSigkill);
        assert_eq!(out.termination.signal, Some(libc::SIGKILL as u32));
    }

    #[test]
    fn second_cancel_signal_escalates_immediately_without_waiting_full_grace() {
        let token = CancellationToken::new();
        let ctx = SupervisionContext {
            timeouts: TimeoutPolicy {
                action: Some(Duration::from_secs(10)),
                run: None,
            },
            cancellation: token.clone(),
            budgets: TerminationBudgets {
                grace: Duration::from_secs(5),
                reap: Duration::from_millis(200),
            },
            ..SupervisionContext::default()
        };

        let killer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            token.cancel(CancelSignal::SigInt);
            std::thread::sleep(Duration::from_millis(40));
            token.cancel(CancelSignal::SigInt);
        });

        let start = Instant::now();
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "trap '' TERM; sleep 30"]);
        let out = spawn_and_supervise(cmd, &ctx).unwrap();
        killer.join().unwrap();

        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(out.termination.reason, ActionStopReason::Cancelled);
        assert_eq!(out.termination.cleanup, CleanupStatus::EscalatedSigkill);
    }

    #[test]
    fn background_process_with_closed_stdio_survives_action_and_is_reaped_at_run_sweep() {
        let ctx = SupervisionContext {
            budgets: TerminationBudgets {
                grace: Duration::from_millis(100),
                reap: Duration::from_millis(100),
            },
            ..SupervisionContext::default()
        };

        let mut cmd = Command::new("sh");
        cmd.args(["-c", "sleep 30 </dev/null >/dev/null 2>&1 & echo $!"]);
        let out = spawn_and_supervise(cmd, &ctx).unwrap();
        assert_eq!(out.exit_code, Some(0));
        assert_eq!(out.termination.reason, ActionStopReason::Completed);

        let alive = ctx.process_groups.recorded_alive_pgids();
        assert_eq!(alive.len(), 1);

        ctx.process_groups
            .terminate_remaining(ctx.budgets, &ctx.cancellation);
        assert!(ctx.process_groups.recorded_alive_pgids().is_empty());
        assert!(!process_group_alive(alive[0]));
    }

    #[test]
    fn spontaneous_signal_death_records_null_exit_code_and_signal() {
        let ctx = SupervisionContext::default();
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "kill -KILL $$"]);
        let out = spawn_and_supervise(cmd, &ctx).unwrap();

        assert_eq!(out.exit_code, None);
        assert_eq!(out.termination.reason, ActionStopReason::Signal);
        assert_eq!(out.termination.signal, Some(libc::SIGKILL as u32));
        assert_eq!(out.termination.cleanup, CleanupStatus::Clean);
    }

    struct UnreapableFakeChild {
        signals: Vec<Signal>,
    }

    impl SupervisedChild for UnreapableFakeChild {
        fn pgid(&self) -> i32 {
            0
        }

        fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
            Ok(None)
        }

        fn group_alive(&self) -> bool {
            true
        }

        fn signal_group(&mut self, signal: Signal) {
            self.signals.push(signal);
        }
    }

    #[test]
    fn unreapable_child_returns_bounded_unreaped_status_without_hanging() {
        let (out_r, mut out_w) = pipe().unwrap();
        let (err_r, _err_w) = pipe().unwrap();
        let _ = rustix::io::write(&mut out_w, b"before-wedge");

        let ctx = SupervisionContext {
            timeouts: TimeoutPolicy {
                action: Some(Duration::from_millis(20)),
                run: None,
            },
            budgets: TerminationBudgets {
                grace: Duration::from_millis(20),
                reap: Duration::from_millis(20),
            },
            ..SupervisionContext::default()
        };

        let start = Instant::now();
        let out =
            supervise_process(UnreapableFakeChild { signals: vec![] }, out_r, err_r, &ctx).unwrap();

        assert!(start.elapsed() < Duration::from_secs(1));
        assert_eq!(out.stdout, b"before-wedge");
        assert_eq!(out.exit_code, None);
        assert_eq!(out.termination.reason, ActionStopReason::ActionTimedOut);
        assert_eq!(out.termination.cleanup, CleanupStatus::Unreaped);
        assert_eq!(out.termination.signal, Some(libc::SIGKILL as u32));
    }

    struct CompletedAtBoundaryChild {
        status: ExitStatus,
        calls: usize,
    }

    impl SupervisedChild for CompletedAtBoundaryChild {
        fn pgid(&self) -> i32 {
            0
        }

        fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
            self.calls += 1;
            if self.calls == 1 {
                Ok(None)
            } else {
                Ok(Some(self.status))
            }
        }

        fn group_alive(&self) -> bool {
            false
        }

        fn signal_group(&mut self, signal: Signal) {
            panic!("completed child at boundary must not receive {signal:?}");
        }
    }

    #[test]
    fn completion_before_sigterm_at_expired_deadline_stays_completed() {
        let status = Command::new("true").status().unwrap();
        let (out_r, out_w) = pipe().unwrap();
        let (err_r, err_w) = pipe().unwrap();
        drop(out_w);
        drop(err_w);

        let ctx = SupervisionContext {
            run_deadline: Some(RunDeadline {
                started_at: Instant::now() - Duration::from_secs(5),
                limit: Duration::from_secs(1),
            }),
            ..SupervisionContext::default()
        };

        let out = supervise_process(
            CompletedAtBoundaryChild { status, calls: 0 },
            out_r,
            err_r,
            &ctx,
        )
        .unwrap();
        assert_eq!(out.exit_code, Some(0));
        assert_eq!(out.termination.reason, ActionStopReason::Completed);
        assert_eq!(out.termination.timeout_ms, Some(1));
    }

    #[test]
    fn continuous_stdout_writer_does_not_starve_deadline_or_stderr() {
        let ctx = SupervisionContext {
            timeouts: TimeoutPolicy {
                action: Some(Duration::from_millis(80)),
                run: None,
            },
            budgets: TerminationBudgets {
                grace: Duration::from_millis(80),
                reap: Duration::from_millis(120),
            },
            ..SupervisionContext::default()
        };

        let start = Instant::now();
        let mut cmd = Command::new("sh");
        cmd.args([
            "-c",
            "printf 'stderr-marker' >&2; yes xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
        ]);
        let out = spawn_and_supervise(cmd, &ctx).unwrap();

        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(out.termination.reason, ActionStopReason::ActionTimedOut);
        assert_eq!(out.stderr, b"stderr-marker");
        assert!(!out.stdout.is_empty());
    }

    #[test]
    fn second_signal_during_timeout_grace_escalates_immediately_and_preserves_timeout_reason() {
        let token = CancellationToken::new();
        let ctx = SupervisionContext {
            timeouts: TimeoutPolicy {
                action: Some(Duration::from_millis(40)),
                run: None,
            },
            cancellation: token.clone(),
            budgets: TerminationBudgets {
                grace: Duration::from_secs(5),
                reap: Duration::from_millis(200),
            },
            ..SupervisionContext::default()
        };

        let killer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(90));
            token.cancel(CancelSignal::SigInt);
            std::thread::sleep(Duration::from_millis(30));
            token.cancel(CancelSignal::SigTerm);
        });

        let start = Instant::now();
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "trap '' TERM; while :; do sleep 1; done"]);
        let out = spawn_and_supervise(cmd, &ctx).unwrap();
        killer.join().unwrap();

        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(out.termination.reason, ActionStopReason::ActionTimedOut);
        assert_eq!(out.termination.cleanup, CleanupStatus::EscalatedSigkill);
        assert_eq!(ctx.cancelled_signal(), Some(CancelSignal::SigInt));
    }

    #[test]
    fn effective_timeout_ms_reflects_remaining_run_budget_on_subsequent_action() {
        let ctx = SupervisionContext {
            timeouts: TimeoutPolicy {
                action: Some(Duration::from_millis(800)),
                run: Some(Duration::from_millis(1_000)),
            },
            run_deadline: Some(RunDeadline {
                started_at: Instant::now() - Duration::from_millis(700),
                limit: Duration::from_millis(1_000),
            }),
            ..SupervisionContext::default()
        };

        let mut cmd = Command::new("sh");
        cmd.args(["-c", "true"]);
        let out = spawn_and_supervise(cmd, &ctx).unwrap();
        assert_eq!(out.termination.reason, ActionStopReason::Completed);
        let recorded = out.termination.timeout_ms.expect("timeout_ms must be set");
        assert!(
            recorded <= 350,
            "expected remaining run budget (~300ms), got {recorded}ms"
        );
    }

    #[test]
    fn trapped_sigterm_exiting_zero_keeps_timeout_reason() {
        let ctx = SupervisionContext {
            timeouts: TimeoutPolicy {
                action: Some(Duration::from_millis(60)),
                run: None,
            },
            budgets: TerminationBudgets {
                grace: Duration::from_millis(200),
                reap: Duration::from_millis(100),
            },
            ..SupervisionContext::default()
        };

        let mut cmd = Command::new("sh");
        cmd.args(["-c", "trap 'exit 0' TERM; sleep 10"]);
        let out = spawn_and_supervise(cmd, &ctx).unwrap();
        assert_eq!(out.exit_code, Some(0));
        assert_eq!(out.termination.reason, ActionStopReason::ActionTimedOut);
        assert_eq!(out.termination.cleanup, CleanupStatus::Clean);
    }

    #[test]
    fn terminate_remaining_escalates_immediately_on_second_signal() {
        let registry = ProcessGroupRegistry::new();
        let token = CancellationToken::new();
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "trap '' TERM; sleep 30 </dev/null >/dev/null 2>&1 &"]);
        let ctx = SupervisionContext {
            process_groups: registry.clone(),
            cancellation: token.clone(),
            ..SupervisionContext::default()
        };
        let out = spawn_and_supervise(cmd, &ctx).unwrap();
        assert_eq!(out.exit_code, Some(0));
        assert_eq!(registry.recorded_alive_pgids().len(), 1);

        let token_clone = token.clone();
        let killer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(40));
            token_clone.cancel(CancelSignal::SigInt);
            std::thread::sleep(Duration::from_millis(30));
            token_clone.cancel(CancelSignal::SigTerm);
        });

        let start = Instant::now();
        registry.terminate_remaining(
            TerminationBudgets {
                grace: Duration::from_secs(5),
                reap: Duration::from_millis(200),
            },
            &token,
        );
        killer.join().unwrap();
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(registry.recorded_alive_pgids().is_empty());
    }

    struct ExitedWithOpenPipeChild {
        status: ExitStatus,
        signals: Arc<Mutex<Vec<Signal>>>,
    }

    impl SupervisedChild for ExitedWithOpenPipeChild {
        fn pgid(&self) -> i32 {
            0
        }

        fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
            Ok(Some(self.status))
        }

        fn group_alive(&self) -> bool {
            self.signals.lock().unwrap().is_empty()
        }

        fn signal_group(&mut self, signal: Signal) {
            self.signals.lock().unwrap().push(signal);
        }
    }

    #[test]
    fn exited_child_holding_pipe_open_past_deadline_still_times_out() {
        let status = Command::new("true").status().unwrap();
        let (out_r, _out_w) = pipe().unwrap();
        let (err_r, err_w) = pipe().unwrap();
        drop(err_w);
        let signals = Arc::new(Mutex::new(Vec::new()));

        let ctx = SupervisionContext {
            timeouts: TimeoutPolicy {
                action: Some(Duration::from_millis(25)),
                run: None,
            },
            budgets: TerminationBudgets {
                grace: Duration::from_millis(20),
                reap: Duration::from_millis(20),
            },
            ..SupervisionContext::default()
        };

        let out = supervise_process(
            ExitedWithOpenPipeChild {
                status,
                signals: signals.clone(),
            },
            out_r,
            err_r,
            &ctx,
        )
        .unwrap();
        assert_eq!(out.exit_code, Some(0));
        assert_eq!(out.termination.reason, ActionStopReason::ActionTimedOut);
        assert!(signals.lock().unwrap().contains(&Signal::TERM));
    }

    struct FailingWaitChild {
        signals: Arc<Mutex<Vec<Signal>>>,
    }

    impl SupervisedChild for FailingWaitChild {
        fn pgid(&self) -> i32 {
            0
        }

        fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
            Err(std::io::Error::other("simulated wait failure"))
        }

        fn group_alive(&self) -> bool {
            self.signals.lock().unwrap().is_empty()
        }

        fn signal_group(&mut self, signal: Signal) {
            self.signals.lock().unwrap().push(signal);
        }
    }

    #[test]
    fn post_spawn_observe_error_aborts_owned_process_group() {
        let (out_r, _out_w) = pipe().unwrap();
        let (err_r, _err_w) = pipe().unwrap();
        let signals = Arc::new(Mutex::new(Vec::new()));
        let ctx = SupervisionContext {
            budgets: TerminationBudgets {
                grace: Duration::from_millis(20),
                reap: Duration::from_millis(20),
            },
            ..SupervisionContext::default()
        };

        let err = supervise_process(
            FailingWaitChild {
                signals: signals.clone(),
            },
            out_r,
            err_r,
            &ctx,
        )
        .unwrap_err();
        assert!(err.to_string().contains("simulated wait failure"));
        assert_eq!(*signals.lock().unwrap(), vec![Signal::TERM, Signal::KILL]);
    }

    #[test]
    fn unreapable_child_during_cancellation_returns_unreaped_with_timeout_ms() {
        let (out_r, _out_w) = pipe().unwrap();
        let (err_r, _err_w) = pipe().unwrap();
        let token = CancellationToken::new();
        token.cancel(CancelSignal::SigTerm);
        let ctx = SupervisionContext {
            timeouts: TimeoutPolicy {
                action: Some(Duration::from_millis(500)),
                run: None,
            },
            cancellation: token,
            budgets: TerminationBudgets {
                grace: Duration::from_millis(20),
                reap: Duration::from_millis(20),
            },
            ..SupervisionContext::default()
        };

        let start = Instant::now();
        let out =
            supervise_process(UnreapableFakeChild { signals: vec![] }, out_r, err_r, &ctx).unwrap();
        assert!(start.elapsed() < Duration::from_secs(1));
        assert_eq!(out.termination.reason, ActionStopReason::Cancelled);
        assert_eq!(out.termination.cleanup, CleanupStatus::Unreaped);
        assert_eq!(out.termination.timeout_ms, Some(500));
    }
}
