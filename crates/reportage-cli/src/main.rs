mod evidence;
mod render;

use std::io::Write;
use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};
use reportage_cli::references;
use reportage_core::{
    artifact::{ArtifactWriter, RunId},
    config, docs, evaluator,
    executor::ExecutionEnvironment,
    result::{CoverageCollection, ExecutionReport, NoCasesPolicy, RunInterruption},
    shim::{CommandName, CommandRegistry, ExecutableInvocation},
    shim_scaffold::{ScaffoldError, ScaffoldRequest, TemplateRegistry, scaffold},
    suite,
    supervision::{
        CancellationToken, ProcessGroupRegistry, RunDeadline, SupervisionContext,
        TerminationBudgets, TimeoutOverride, TimeoutPolicy, install_process_signal_handlers,
    },
};

use evidence::{Derived, View};
use render::{OutputRenderer, human::HumanRenderer, json::JsonRenderer};

/// Output format for the run result.
///
/// `Json` is the structured execution report described in issue #75: a single JSON document
/// on CLI stdout, projected from the always-written `result.json` artifact manifest (#102).
/// See `render::json` for the projection and the CLI-stdout-vs-captured-output contract.
#[derive(Clone, Copy, Default, clap::ValueEnum)]
enum OutputFormat {
    #[default]
    Human,
    Json,
}

#[derive(Parser)]
#[command(
    name = "reportage",
    about = "Run reportage test scripts",
    version,
    override_usage = "reportage [OPTIONS] [SUBCOMMAND]...",
    // Deliberately a pointer, not a URL list: help stays short and the URL set has a single
    // owner (`reportage references`). See docs/adr/20260708T180000Z_ai-documentation-discovery-core-path.md.
    after_help = "Documentation:\n  \
        Run `reportage references` to list versioned documentation URLs.\n  \
        Run `reportage references --format=json` for a machine-readable reference index."
)]
struct Cli {
    /// Tooling subcommand. When present, no test scripts are run: see each subcommand's own
    /// help for its behavior. A bare filename that happens to match a subcommand name (e.g. a
    /// script literally named `shim`) cannot be run positionally; pass its path with a `./`
    /// prefix or a directory component to disambiguate.
    #[command(subcommand)]
    command: Option<Commands>,

    /// Explicit script paths to execute. Cannot be combined with --config.
    scripts: Vec<PathBuf>,

    /// Path to the config file. Defaults to ./reportage.kdl when no scripts are given.
    /// Cannot be combined with explicit script paths.
    // Combining is a CLI usage error (exit 4), rejected by clap like any other malformed invocation.
    // See ADR 20261218T140000Z_reject-combined-config-and-scripts-as-usage-error.
    #[arg(long, conflicts_with = "scripts")]
    config: Option<PathBuf>,

    /// Output format for the run result: `human` (default) or `json`.
    #[arg(long, value_enum, default_value_t = OutputFormat::Human)]
    format: OutputFormat,

    /// Exit with code 2 when the selected input yields no cases to run, instead of the default
    /// no-op success (exit code 0). For CI, where a run that tested nothing usually means a broken
    /// selection. See docs/reference/exit-codes.md.
    #[arg(long = "fail-on-no-cases")]
    fail_on_no_cases: bool,

    /// Do not give actions a REPORTAGE_COVERAGE_DIR and do not record coverage files.
    /// Overrides `coverage { collect #true }` in the config file. See docs/reference/execution-model.md.
    #[arg(long = "no-coverage")]
    no_coverage: bool,

    /// Per-action execution timeout (`<positive_integer>s`, `<positive_integer>ms`, or `none`).
    /// Overrides `timeouts.action` in `reportage.kdl` (default: `60s`).
    #[arg(
        long = "action-timeout",
        value_name = "DURATION|none",
        value_parser = TimeoutOverride::parse_cli
    )]
    action_timeout: Option<TimeoutOverride>,

    /// Total run execution timeout (`<positive_integer>s`, `<positive_integer>ms`, or `none`).
    /// Overrides `timeouts.run` in `reportage.kdl` (default: `none`).
    #[arg(
        long = "run-timeout",
        value_name = "DURATION|none",
        value_parser = TimeoutOverride::parse_cli
    )]
    run_timeout: Option<TimeoutOverride>,

    /// Fixed artifact run id, for internal self-testing / development only.
    ///
    /// Not a public stable interface: hidden from `--help`, and not documented as a normal CLI feature.
    /// See docs/planning/TBD.md — "Self-test run ID control".
    // An unusable id, including one whose run directory already exists, is a CLI usage error (exit 4), rejected by clap before any script is read or run.
    #[arg(long = "debug-run-id", hide = true, value_parser = parse_debug_run_id)]
    debug_run_id: Option<RunId>,
}

#[derive(Subcommand)]
enum Commands {
    /// Coverage-integration shim tooling. See docs/reference/shim-scaffold.md.
    Shim(ShimArgs),

    /// List versioned documentation URLs for this reportage version.
    References(ReferencesArgs),

    /// Generate documentation for a product that is tested with reportage.
    ///
    /// Written for that product's own users: each case becomes the files they
    /// prepare, the commands they run, and the outcomes those commands are
    /// verified to produce. No Reportage syntax appears in the output; for
    /// reportage's own documentation, use `docs-reportage`. Sources are
    /// parsed, never executed. See docs/reference/docs-generation.md.
    Docs(DocsArgs),

    /// Generate Reportage-source documentation for reportage's own development.
    ///
    /// Every case is published as its original `.repor` source. Documentation
    /// for a product that merely uses reportage belongs to `docs`. Sources are
    /// parsed, never executed. See docs/reference/docs-generation.md.
    DocsReportage(DocsArgs),

    /// Inspect the evidence bundle of a finished run, without running anything.
    Evidence(EvidenceArgs),
}

#[derive(Parser)]
struct EvidenceArgs {
    #[command(subcommand)]
    command: EvidenceCommand,
}

#[derive(Subcommand)]
enum EvidenceCommand {
    /// Print which evidence each expectation of a saved run relied on.
    ///
    /// Reads result.json in the run directory and prints one JSON document to stdout. Nothing is
    /// executed or written, and no other file of the bundle is opened. The exit code says whether
    /// the bundle could be inspected, not whether the run passed: read `run.status` and each
    /// graph's `status` for that. The output repeats commands and script source text, which may
    /// contain secrets. See spec/output/evidence-graph/README.md.
    #[command(after_help = "Examples:\n  \
        reportage evidence graph .reportage/runs/<run-id>\n  \
        reportage evidence graph .reportage/runs/<run-id> --case test-1")]
    Graph(EvidenceGraphArgs),

    /// Print which observations of a saved run its expectations verified.
    ///
    /// Lists the stdout, stderr and exit code of every completed action with the expectations and
    /// bindings that refer to them. For a passed case, `findings` names the observations that no
    /// expectation compared. A finding is material for review, not an error, and never changes the
    /// exit code.
    ///
    /// `--format json` prints one document with everything. `--format human` prints only the
    /// findings that usually deserve attention: output that is not empty and no binding captured,
    /// and exit codes other than 0.
    ///
    /// Reads result.json in the run directory and prints to stdout. Nothing is executed or
    /// written, and no other file of the bundle is opened. The exit code says whether the bundle
    /// could be inspected, not whether the run passed: read `run.status` and each case's `status`
    /// in the JSON document for that. See spec/output/evidence-usage/README.md.
    #[command(after_help = "Examples:\n  \
        reportage evidence usage .reportage/runs/<run-id>\n  \
        reportage evidence usage .reportage/runs/<run-id> --format human\n  \
        reportage evidence usage .reportage/runs/<run-id> --case test-1")]
    Usage(EvidenceUsageArgs),

    /// Verify the internal integrity of every case in a saved run.
    ///
    /// Reads the canonical manifest and referenced raw evidence without executing or writing
    /// anything. Exit 0 means consistent, 2 inconsistent, 3 unable to complete verification.
    /// The saved run's outcome does not determine the exit code.
    Verify(EvidenceVerifyArgs),
}

#[derive(Parser)]
struct EvidenceVerifyArgs {
    /// Directory containing result.json.
    #[arg(value_name = "RUN_DIRECTORY")]
    run_directory: PathBuf,
    /// Output format.
    #[arg(long, value_enum, default_value_t = EvidenceVerifyFormat::Json)]
    format: EvidenceVerifyFormat,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum EvidenceVerifyFormat {
    Json,
    Human,
}

#[derive(Parser)]
struct EvidenceGraphArgs {
    #[command(flatten)]
    run: SavedRunArgs,

    /// Output format.
    #[arg(long, value_enum, default_value_t = EvidenceGraphFormat::Json)]
    format: EvidenceGraphFormat,
}

/// Output format for `evidence graph`, a contract separate from the run report's.
#[derive(Clone, Copy, clap::ValueEnum)]
enum EvidenceGraphFormat {
    Json,
}

#[derive(Parser)]
struct EvidenceUsageArgs {
    #[command(flatten)]
    run: SavedRunArgs,

    /// Output format.
    #[arg(long, value_enum, default_value_t = EvidenceUsageFormat::Json)]
    format: EvidenceUsageFormat,
}

/// Output format for `evidence usage`, a contract separate from the run report's.
#[derive(Clone, Copy, clap::ValueEnum)]
enum EvidenceUsageFormat {
    Json,
    Human,
}

/// Which part of which saved run an `evidence` subcommand inspects.
#[derive(clap::Args)]
struct SavedRunArgs {
    /// Directory of the saved run: the one that contains result.json.
    #[arg(value_name = "RUN_DIRECTORY")]
    run_directory: PathBuf,

    /// Print only the case with this id, as recorded in `tests[].id` of result.json (e.g. `test-1`).
    /// Every case is printed when omitted.
    #[arg(long, value_name = "TEST_ID")]
    case: Option<String>,
}

#[derive(Parser)]
struct ReferencesArgs {
    /// Output format for the reference index: `human` (default) or `json`.
    #[arg(long, value_enum, default_value_t = ReferencesFormat::Human)]
    format: ReferencesFormat,
}

/// Output format for the `references` subcommand.
///
/// A separate enum from the run result's [`OutputFormat`] on purpose: both spell `--format=json`,
/// but the reference index document (`spec/output/references-index/schema.json`) and the run
/// report document (`spec/output/json-report/schema.json`) are independent contracts. See issue #137.
#[derive(Clone, Copy, Default, clap::ValueEnum)]
enum ReferencesFormat {
    #[default]
    Human,
    Json,
}

/// The argument surface shared by `docs` and `docs-reportage`.
///
/// One struct, not two: the presentation options (`--format`, `--layout`,
/// `--title`, `--index-file-name`) and the source selection / output directory
/// policy are independent of which projection a subcommand generates, so both
/// keep the same contract by construction. See
/// docs/adr/20260907T230710Z_reportage-source-documentation-subcommand.md.
#[derive(Parser)]
struct DocsArgs {
    /// Glob patterns selecting `.repor` source files, resolved relative to the
    /// current working directory. Quote patterns to keep the shell from
    /// expanding them.
    #[arg(value_name = "PATTERN", required = true)]
    patterns: Vec<String>,

    /// Directory the generated documentation is written into. Created
    /// (recursively) when missing.
    #[arg(long = "out-dir", value_name = "DIR")]
    out_dir: PathBuf,

    /// Generated document format.
    #[arg(long, value_enum, default_value_t = DocsFormat::Plain)]
    format: DocsFormat,

    /// Generated document layout.
    #[arg(long, value_enum, default_value_t = DocsLayout::SingleFile)]
    layout: DocsLayout,

    // `Option<String>` rather than a clap `default_value`: the default is
    // projection-specific (see `docs::render::default_document_title`), so an
    // explicitly empty `--title ''` must stay distinguishable from an omitted
    // one, which a default value would collapse.
    /// Document title, applied to every format. Defaults to `Documentation`
    /// for `docs` and `Reportage Documentation` for `docs-reportage`.
    ///
    /// Used verbatim: never rejected, trimmed, or escaped, even when empty or
    /// containing Markdown syntax; see docs/reference/docs-generation.md —
    /// Input text policy.
    #[arg(long, value_name = "STRING")]
    title: Option<String>,

    /// Name of the generated index document. Omitted, the name is `index` and
    /// the extension follows `--format` (`index.txt`, `index.md`); given, the
    /// value is used verbatim, extension included. Must be a single file name;
    /// see docs/reference/docs-generation.md — Index file name.
    #[arg(long = "index-file-name", value_name = "NAME")]
    index_file_name: Option<String>,
}

/// Document format for the documentation generation subcommands.
///
/// A separate enum from the run result's [`OutputFormat`] and
/// [`ReferencesFormat`] on purpose: `--format` here selects the generated
/// document serialization (issue #170), not a CLI stdout format.
#[derive(Clone, Copy, Default, clap::ValueEnum)]
enum DocsFormat {
    #[default]
    Plain,
    Markdown,
}

/// Document layout for the documentation generation subcommands: how many
/// files are generated under `--out-dir`.
#[derive(Clone, Copy, Default, clap::ValueEnum)]
enum DocsLayout {
    #[default]
    SingleFile,
}

#[derive(Parser)]
struct ShimArgs {
    #[command(subcommand)]
    command: ShimCommand,
}

#[derive(Subcommand)]
enum ShimCommand {
    /// Render a builtin template into a shim file. See docs/reference/shim-scaffold.md.
    Scaffold(ScaffoldArgs),
}

#[derive(Parser)]
struct ScaffoldArgs {
    /// Name of the builtin template to render.
    #[arg(long)]
    template: Option<String>,

    /// Value embedded into the rendered template as its entry point. Not checked against the
    /// filesystem; see docs/reference/shim-scaffold.md — Template model.
    #[arg(long = "entry-point")]
    entry_point: Option<String>,

    /// Destination path for the generated shim file.
    #[arg(long)]
    out: Option<String>,

    /// Overwrite an existing regular file at `--out`. Has no effect when `--out` is a
    /// directory or a symlink: those are always rejected. See docs/reference/shim-scaffold.md — Output
    /// path policy.
    #[arg(long)]
    force: bool,
}

/// Runs `reportage shim scaffold` and always terminates the process: this subcommand renders a
/// template to a file and exits, without going through the script-execution/report/artifact
/// pipeline the rest of the CLI uses. See docs/reference/shim-scaffold.md.
///
/// `--template`/`--entry-point`/`--out` are `Option<String>` at the clap layer (not
/// `required = true`) specifically so that an omitted flag and an explicitly empty value
/// (`--template ''`) collapse to the same empty string and get one validation path in
/// `reportage_core::shim_scaffold::scaffold`, matching the "empty or unspecified" acceptance
/// criteria for each argument.
fn run_shim_scaffold(args: &ScaffoldArgs) -> ! {
    let request = ScaffoldRequest {
        template: args.template.clone().unwrap_or_default(),
        entry_point: args.entry_point.clone().unwrap_or_default(),
        out: PathBuf::from(args.out.clone().unwrap_or_default()),
        force: args.force,
    };

    match scaffold(&request, &TemplateRegistry::builtin()) {
        Ok(()) => std::process::exit(0),
        Err(ScaffoldError::Io(e)) => {
            eprintln!("error: failed to generate shim: {e}");
            std::process::exit(3);
        }
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    }
}

/// Runs `reportage references` and always terminates the process: like `run_shim_scaffold`, this
/// is a tooling subcommand that must stay outside the script-execution/report/artifact pipeline.
/// It only prints the documentation URL index and exits 0. See `references` (module) and issue #137.
fn run_references(args: &ReferencesArgs) -> ! {
    match args.format {
        ReferencesFormat::Human => references::render_human(),
        ReferencesFormat::Json => references::render_json(),
    }
    std::process::exit(0);
}

/// Runs a documentation generation subcommand and always terminates the process: like the
/// other tooling subcommands, documentation generation never enters the
/// script-execution/report/artifact pipeline — sources are parsed but never executed, and no
/// `.reportage/` artifact is written.
///
/// Shared by `docs` and `docs-reportage`, which differ only in the `projection` they ask for:
/// everything around it — request validation, error reporting, mutation reporting, exit codes —
/// is one code path, so the two subcommands cannot drift apart on anything but the projection.
///
/// Error details go to stderr in a deterministic order, one `error:` line each; the success
/// path reports every written document on stdout so file mutations are always visible.
/// Exit codes 0/2/3/4 follow the documentation generation table in docs/reference/exit-codes.md.
fn run_docs(args: &DocsArgs, projection: docs::DocumentProjection) -> ! {
    let request = docs::GenerateRequest {
        patterns: args.patterns.clone(),
        out_dir: args.out_dir.clone(),
        projection,
        format: match args.format {
            DocsFormat::Plain => docs::DocumentFormat::Plain,
            DocsFormat::Markdown => docs::DocumentFormat::Markdown,
        },
        layout: match args.layout {
            DocsLayout::SingleFile => docs::DocumentLayout::SingleFile,
        },
        title: args
            .title
            .clone()
            .unwrap_or_else(|| docs::render::default_document_title(projection).to_string()),
        index_file_name: args.index_file_name.clone(),
    };

    match docs::generate(Path::new("."), &request) {
        Ok(report) => {
            for path in &report.written {
                println!("generated: {}", path.display());
            }
            std::process::exit(0);
        }
        Err(e) => {
            for message in e.messages() {
                eprintln!("error: {message}");
            }
            let code = match e.class() {
                docs::ErrorClass::RequestValidation => 2,
                docs::ErrorClass::Infrastructure => 3,
            };
            std::process::exit(code);
        }
    }
}

/// Runs an `evidence` subcommand and always terminates the process. Exit codes follow the
/// `evidence` table in docs/reference/exit-codes.md.
fn run_evidence(view: View, args: &SavedRunArgs) -> ! {
    let printed = match evidence::inspect_run(&args.run_directory, view, args.case.as_deref()) {
        Ok(printed) => printed,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    };
    if let Err(e) = writeln!(std::io::stdout(), "{printed}") {
        eprintln!("error: failed to write to stdout: {e}");
        std::process::exit(3);
    }
    std::process::exit(0);
}

enum InvocationMode {
    /// One or more explicit script paths; no config file required.
    ExplicitScripts(Vec<PathBuf>),
    /// Discover test files via a config file.
    Config(PathBuf),
}

fn main() {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) => match e.kind() {
            clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion => {
                e.print().expect("error writing help");
                std::process::exit(0);
            }
            _ => {
                e.print().expect("error writing error");
                std::process::exit(4);
            }
        },
    };

    // Tooling subcommands (`reportage shim scaffold ...`, `reportage references`,
    // `reportage docs`, `reportage docs-reportage`, `reportage evidence`) exit here and never reach the
    // script-execution/report/artifact pipeline below: they are not test runs, and the
    // artifact-writing exit codes (2/3) further down have no meaning for them.
    match &cli.command {
        Some(Commands::Shim(shim_args)) => match &shim_args.command {
            ShimCommand::Scaffold(args) => run_shim_scaffold(args),
        },
        Some(Commands::References(references_args)) => run_references(references_args),
        Some(Commands::Docs(docs_args)) => run_docs(docs_args, docs::DocumentProjection::Product),
        Some(Commands::DocsReportage(docs_args)) => {
            run_docs(docs_args, docs::DocumentProjection::ReportageSource)
        }
        Some(Commands::Evidence(evidence_args)) => match &evidence_args.command {
            EvidenceCommand::Verify(args) => {
                let report = evidence::verify::verify(&args.run_directory);
                let code = report.exit_code();
                let printed = match args.format {
                    EvidenceVerifyFormat::Json => serde_json::to_string_pretty(&report).unwrap(),
                    EvidenceVerifyFormat::Human => report.human(),
                };
                let written = if code == 0 {
                    writeln!(std::io::stdout(), "{printed}")
                } else {
                    writeln!(std::io::stderr(), "{printed}")
                };
                std::process::exit(if written.is_ok() { code } else { 3 });
            }
            EvidenceCommand::Graph(args) => {
                let EvidenceGraphFormat::Json = args.format;
                run_evidence(View::Json(Derived::Graph), &args.run)
            }
            EvidenceCommand::Usage(args) => {
                let view = match args.format {
                    EvidenceUsageFormat::Json => View::Json(Derived::Usage),
                    EvidenceUsageFormat::Human => View::UsageText,
                };
                run_evidence(view, &args.run)
            }
        },
        None => {}
    }

    let mode = determine_mode(&cli);
    let cancellation = install_process_signal_handlers();

    // The flag can only turn collection off; without it, the config value (or the default) decides.
    let coverage_override = cli.no_coverage.then_some(CoverageCollection::Disabled);
    let timeout_overrides = (cli.action_timeout, cli.run_timeout);

    let mut result = match mode {
        // Explicit script mode never reads a config file, so no commands are ever registered
        // here. Config-based command registration requires `--config` or the default config
        // mode. See docs/reference/configuration.md — Commands.
        InvocationMode::ExplicitScripts(scripts) => run_scripts(
            scripts,
            &CommandRegistry::default(),
            coverage_override.unwrap_or_default(),
            TimeoutPolicy::default().with_overrides(timeout_overrides.0, timeout_overrides.1),
            cancellation,
            &reportage_core::workspace::WorkspaceSetup::default(),
        ),
        InvocationMode::Config(config_path) => run_with_config(
            config_path,
            coverage_override,
            timeout_overrides,
            cancellation,
        ),
    };
    if cli.fail_on_no_cases {
        result.no_cases = NoCasesPolicy::Fail;
    }

    let writer = match &cli.debug_run_id {
        Some(run_id) => match ArtifactWriter::for_fixed_run(Path::new(".reportage"), run_id) {
            Ok(writer) => writer,
            // `parse_debug_run_id` saw no such directory, so it appeared while the scripts ran: a runtime error, not a usage error.
            Err(e) => {
                eprintln!("error: {e}");
                std::process::exit(3);
            }
        },
        None => ArtifactWriter::for_run(Path::new(".reportage")),
    };
    let manifest = writer.write_with_manifest(&result).unwrap_or_else(|e| {
        // Artifact generation is required by default; write failures are runtime infrastructure errors, not optional conditions the caller can ignore.
        // Continuing here would let CI report success with no artifact evidence.
        // See docs/reference/artifacts.md and ADR 20260627T100400Z_generate-artifacts-by-default.
        eprintln!("error: failed to write artifacts: {e}");
        std::process::exit(3);
    });

    // `--format=json` must print only the single JSON document to CLI stdout; nothing else
    // (human log, ANSI color, progress output) may share stdout with it. See `render::json`.
    match cli.format {
        OutputFormat::Human => HumanRenderer.render(&result, manifest, writer.run_dir()),
        OutputFormat::Json => JsonRenderer.render(&result, manifest, writer.run_dir()),
    }

    std::process::exit(result.exit_code());
}

fn parse_debug_run_id(raw: &str) -> Result<RunId, Box<dyn std::error::Error + Send + Sync>> {
    let run_id = RunId::new(raw)?;
    ArtifactWriter::for_fixed_run(Path::new(".reportage"), &run_id)?;
    Ok(run_id)
}

fn determine_mode(cli: &Cli) -> InvocationMode {
    // clap rejects --config together with scripts, so a given --config always means config mode.
    match (&cli.config, cli.scripts.is_empty()) {
        (Some(config_path), _) => InvocationMode::Config(config_path.clone()),
        (None, false) => InvocationMode::ExplicitScripts(cli.scripts.clone()),
        (None, true) => InvocationMode::Config(PathBuf::from("reportage.kdl")),
    }
}

/// Runs one or more explicitly-specified scripts through the pre-execution validation phase.
fn run_scripts(
    scripts: Vec<PathBuf>,
    commands: &CommandRegistry,
    coverage: CoverageCollection,
    timeouts: TimeoutPolicy,
    cancellation: CancellationToken,
    workspace: &reportage_core::workspace::WorkspaceSetup,
) -> ExecutionReport {
    let (validated, file_errors) = suite::load_and_validate(&scripts);

    if !file_errors.is_empty() {
        return ExecutionReport {
            cases: vec![],
            file_errors,
            no_cases: NoCasesPolicy::default(),
            coverage,
            interruption: None,
        };
    }

    let supervision = SupervisionContext {
        timeouts,
        run_deadline: timeouts.run.map(RunDeadline::new),
        cancellation,
        process_groups: ProcessGroupRegistry::new(),
        budgets: TerminationBudgets::default(),
    };
    let env = ExecutionEnvironment {
        coverage,
        supervision,
        ..ExecutionEnvironment::default()
    };
    let mut all_cases = Vec::new();
    for file in validated {
        let run = evaluator::evaluate_with_workspace(
            &file.script,
            &env,
            &file.source_path,
            commands,
            workspace,
        );
        all_cases.extend(run.cases);
    }

    let mut interruption = env.supervision.run_interruption();

    env.supervision
        .process_groups
        .terminate_remaining(env.supervision.budgets, &env.supervision.cancellation);

    // Re-check external cancellation after end-of-run cleanup so a SIGINT/SIGTERM received
    // while sweeping surviving background process groups still overrides the final outcome.
    if let Some(sig) = env.supervision.cancelled_signal() {
        interruption = Some(RunInterruption::Cancelled(sig));
    }

    ExecutionReport {
        cases: all_cases,
        file_errors: vec![],
        no_cases: NoCasesPolicy::default(),
        coverage,
        interruption,
    }
}

/// Loads and validates a config file, discovers test files, then runs them.
fn run_with_config(
    config_path: PathBuf,
    coverage_override: Option<CoverageCollection>,
    timeout_overrides: (Option<TimeoutOverride>, Option<TimeoutOverride>),
    cancellation: CancellationToken,
) -> ExecutionReport {
    let config_source = match std::fs::read_to_string(&config_path) {
        Ok(s) => s,
        Err(e) => {
            // A config that cannot be read is input that cannot be used, like an unreadable script: exit 2.
            // See docs/reference/exit-codes.md.
            eprintln!("error: cannot read config '{}': {e}", config_path.display());
            std::process::exit(2);
        }
    };

    let config = match config::parse_config(&config_source) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    };

    let base_dir = config_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();

    let commands = match resolve_command_registry(&config.commands, &base_dir) {
        Ok(registry) => registry,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(e.exit_code());
        }
    };

    let discovered = match suite::discover_files(&base_dir, &config.tests.paths) {
        Ok(files) => files,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    };

    run_scripts(
        discovered,
        &commands,
        coverage_override.unwrap_or(config.coverage),
        config
            .timeouts
            .with_overrides(timeout_overrides.0, timeout_overrides.1),
        cancellation,
        &reportage_core::workspace::WorkspaceSetup::new(base_dir, config.workspace),
    )
}

/// Resolves each configured command's `exec` value into an absolute [`ExecutableInvocation`]
/// target and builds the [`CommandRegistry`] used for this config-driven run.
///
/// `exec` is resolved relative to `base_dir` (the config file's directory) via a lexical
/// absolutization ([`std::path::absolute`]): it does not touch the filesystem, so it neither
/// requires the target executable to already exist nor resolves symlinks in the path. See
/// docs/reference/configuration.md — Commands.
/// Why a configured command could not be registered.
#[derive(Debug)]
enum CommandRegistryError {
    /// The configured `exec` target is not a usable executable path (for example, a non-UTF-8 path).
    /// This is invalid configuration: exit 2.
    InvalidTarget(String),
    /// Making the `exec` path absolute failed because the working directory could not be read.
    /// This is runtime infrastructure: exit 3.
    Environment(String),
}

impl CommandRegistryError {
    fn exit_code(&self) -> i32 {
        match self {
            CommandRegistryError::InvalidTarget(_) => 2,
            CommandRegistryError::Environment(_) => 3,
        }
    }
}

impl std::fmt::Display for CommandRegistryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CommandRegistryError::InvalidTarget(msg) | CommandRegistryError::Environment(msg) => {
                f.write_str(msg)
            }
        }
    }
}

fn resolve_command_registry(
    config: &config::CommandsConfig,
    base_dir: &Path,
) -> Result<CommandRegistry, CommandRegistryError> {
    let mut entries = Vec::with_capacity(config.commands.len());
    for command in &config.commands {
        // Command ids are already validated by `config::parse_config`.
        let name = CommandName::new(command.id.clone())
            .expect("command id was already validated during config parsing");

        let relative = base_dir.join(&command.exec);
        let absolute = std::path::absolute(&relative).map_err(|e| {
            CommandRegistryError::Environment(format!(
                "failed to resolve exec path '{}' for command '{}': {e}",
                command.exec, command.id
            ))
        })?;

        let invocation = ExecutableInvocation::new(absolute, vec![]).map_err(|e| {
            CommandRegistryError::InvalidTarget(format!(
                "invalid exec target for command '{}': {e}",
                command.id
            ))
        })?;

        entries.push((name, invocation));
    }
    Ok(CommandRegistry::new(entries))
}
