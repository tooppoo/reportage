use kdl::{KdlDocument, KdlNode};

use std::path::{Path, PathBuf};

use crate::model::WorkspacePath;
use crate::result::CoverageCollection;
use crate::shim::CommandName;
use crate::supervision::{TimeoutPolicy, parse_timeout_duration};

#[derive(Debug)]
pub struct ReportageConfig {
    pub commands: CommandsConfig,
    pub workspace: WorkspaceConfig,
    pub tests: TestsConfig,
    /// `reportage.coverage.collect`; enabled when the block or node is absent.
    pub coverage: CoverageCollection,
    pub timeouts: TimeoutPolicy,
}

/// Parsed `reportage.commands` block: registered command ids and their (still config-relative,
/// not yet resolved) `exec` targets. See docs/reference/configuration.md — Commands.
#[derive(Debug, Default)]
pub struct CommandsConfig {
    pub commands: Vec<CommandConfig>,
}

#[derive(Debug, Clone)]
pub struct CommandConfig {
    pub id: String,
    /// Config-file-relative path, not yet resolved to an absolute executable target.
    /// Resolution against the config file's directory happens at run setup time, not here.
    /// See docs/reference/configuration.md — Commands.
    pub exec: String,
}

/// A config-relative source path, distinct from a case-relative destination.
#[derive(Debug, Clone)]
pub struct WorkspaceSource(PathBuf);

impl WorkspaceSource {
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlacementMethod {
    Copy,
    Symlink,
}

#[derive(Debug)]
pub struct WorkspacePlacement {
    pub(crate) method: PlacementMethod,
    pub(crate) source: WorkspaceSource,
    pub(crate) destination: WorkspacePath,
}

/// A validated, conflict-free list of placements for each concrete case.
#[derive(Debug, Default)]
pub struct WorkspaceConfig {
    pub(crate) placements: Vec<WorkspacePlacement>,
}

#[derive(Debug)]
pub struct TestsConfig {
    pub paths: Vec<String>,
}

#[derive(Debug)]
pub enum ConfigError {
    ParseFailed(String),
    InvalidStructure(String),
    UnsupportedVersion(i128),
    InvalidPath(String),
    DuplicateCommandId(String),
    InvalidCommandId(String),
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::ParseFailed(msg) => write!(f, "config parse error: {msg}"),
            ConfigError::InvalidStructure(msg) => write!(f, "invalid config: {msg}"),
            ConfigError::UnsupportedVersion(v) => {
                write!(
                    f,
                    "unsupported config version {v}; this build supports version 1"
                )
            }
            ConfigError::InvalidPath(path) => write!(
                f,
                "invalid path '{path}': absolute paths and dot segments (. or ..) are forbidden"
            ),
            ConfigError::DuplicateCommandId(id) => {
                write!(f, "duplicate command id '{id}': command ids must be unique")
            }
            ConfigError::InvalidCommandId(reason) => {
                write!(f, "invalid command id: {reason}")
            }
        }
    }
}

impl std::error::Error for ConfigError {}

pub fn parse_config(source: &str) -> Result<ReportageConfig, ConfigError> {
    let doc: KdlDocument = source
        .parse()
        .map_err(|e: kdl::KdlError| ConfigError::ParseFailed(e.to_string()))?;

    let root = doc
        .get("reportage")
        .ok_or_else(|| ConfigError::InvalidStructure("missing 'reportage' root node".into()))?;

    let children = root.children().ok_or_else(|| {
        ConfigError::InvalidStructure("'reportage' node must have a block".into())
    })?;

    validate_version(children)?;
    let commands = parse_commands(children)?;
    let workspace = parse_workspace(children, !commands.commands.is_empty())?;
    let tests = parse_tests(children)?;
    let coverage = parse_coverage(children)?;
    let timeouts = parse_timeouts(children)?;

    Ok(ReportageConfig {
        commands,
        workspace,
        tests,
        coverage,
        timeouts,
    })
}

fn parse_timeouts(children: &KdlDocument) -> Result<TimeoutPolicy, ConfigError> {
    let mut blocks = children
        .nodes()
        .iter()
        .filter(|node| node.name().value() == "timeouts");
    let Some(block) = blocks.next() else {
        return Ok(TimeoutPolicy::default());
    };
    if blocks.next().is_some() || !block.entries().is_empty() {
        return Err(ConfigError::InvalidStructure(
            "'timeouts' must be a single block without arguments or properties".into(),
        ));
    }
    let body = block
        .children()
        .ok_or_else(|| ConfigError::InvalidStructure("'timeouts' node must have a block".into()))?;

    let mut policy = TimeoutPolicy::default();
    let mut seen_action = false;
    let mut seen_run = false;

    for node in body.nodes() {
        let field = node.name().value();
        match field {
            "action" if !seen_action => seen_action = true,
            "run" if !seen_run => seen_run = true,
            "action" | "run" => {
                return Err(ConfigError::InvalidStructure(format!(
                    "'timeouts' must have at most one '{field}' node"
                )));
            }
            other => {
                return Err(ConfigError::InvalidStructure(format!(
                    "unknown node '{other}' in 'timeouts' block"
                )));
            }
        }
        if node.children().is_some() {
            return Err(ConfigError::InvalidStructure(format!(
                "'{field}' in 'timeouts' must not have a block"
            )));
        }
        let mut entries = node.entries().iter();
        let (Some(only), None) = (entries.next(), entries.next()) else {
            return Err(ConfigError::InvalidStructure(format!(
                "'{field}' in 'timeouts' must have exactly one duration string or #null argument"
            )));
        };
        if only.name().is_some() {
            return Err(ConfigError::InvalidStructure(format!(
                "'{field}' in 'timeouts' must not use named properties"
            )));
        }
        let parsed = if only.value().is_null() {
            None
        } else if let Some(raw) = only.value().as_string() {
            Some(parse_timeout_duration(raw).map_err(|e| {
                ConfigError::InvalidStructure(format!("'{field}' in 'timeouts': {e}"))
            })?)
        } else {
            return Err(ConfigError::InvalidStructure(format!(
                "'{field}' in 'timeouts' must be a duration string ('<positive_integer>s' or '<positive_integer>ms') or #null"
            )));
        };
        match field {
            "action" => policy.action = parsed,
            "run" => policy.run = parsed,
            _ => unreachable!(),
        }
    }

    Ok(policy)
}

/// Parses the optional `reportage.coverage` block: `collect #true` or `collect #false`.
///
/// Unknown nodes and malformed values are errors, like in `commands`: a typo that silently left collection on or off would misreport what a run measured.
/// See docs/reference/configuration.md — Coverage.
fn parse_coverage(children: &KdlDocument) -> Result<CoverageCollection, ConfigError> {
    let Some(coverage_node) = children.get("coverage") else {
        return Ok(CoverageCollection::default());
    };
    let coverage_children = coverage_node
        .children()
        .ok_or_else(|| ConfigError::InvalidStructure("'coverage' node must have a block".into()))?;

    let mut collect = None;
    for node in coverage_children.nodes() {
        if node.name().value() != "collect" {
            return Err(ConfigError::InvalidStructure(format!(
                "unknown node '{}' in 'coverage' block",
                node.name().value()
            )));
        }
        if collect.is_some() {
            return Err(ConfigError::InvalidStructure(
                "'coverage' must have at most one 'collect' node".into(),
            ));
        }
        let mut entries = node.entries().iter();
        let value = match (entries.next(), entries.next()) {
            (Some(only), None) if only.name().is_none() => only.value().as_bool(),
            _ => None,
        };
        collect = Some(value.ok_or_else(|| {
            ConfigError::InvalidStructure(
                "'collect' in 'coverage' must have exactly one boolean argument (#true or #false)"
                    .into(),
            )
        })?);
    }

    Ok(match collect {
        Some(false) => CoverageCollection::Disabled,
        Some(true) | None => CoverageCollection::Enabled,
    })
}

fn validate_version(children: &KdlDocument) -> Result<(), ConfigError> {
    let config_node = children
        .get("config")
        .ok_or_else(|| ConfigError::InvalidStructure("missing 'config' block".into()))?;

    let config_children = config_node
        .children()
        .ok_or_else(|| ConfigError::InvalidStructure("'config' node must have a block".into()))?;

    let version_node = config_children
        .get("version")
        .ok_or_else(|| ConfigError::InvalidStructure("missing 'version' in config block".into()))?;

    let version = version_node
        .entries()
        .iter()
        .find(|e| e.name().is_none())
        .and_then(|e| e.value().as_integer())
        .ok_or_else(|| {
            ConfigError::InvalidStructure("'version' must be an integer value".into())
        })?;

    if version != 1 {
        return Err(ConfigError::UnsupportedVersion(version));
    }

    Ok(())
}

/// Parses the optional `reportage.commands` block.
///
/// Unknown nodes inside `commands` or inside an individual `command` block are config errors
/// rather than silently ignored: a typo'd node (e.g. `exex` instead of `exec`) would otherwise
/// leave a command unregistered, silently falling through to the ambient `PATH` instead of the
/// intended shim. See docs/reference/configuration.md — Commands.
/// Extracts `node`'s sole argument as a string, rejecting anything else: zero entries, more
/// than one entry (whether an extra positional value or a named property), or a named-only
/// entry. Without this, a stray extra token (e.g. `command "myapp" "extra"` or
/// `command "myapp" enabled=true`) would be silently accepted with the extra data dropped,
/// exactly the kind of typo the "unknown node" checks in `parse_commands` are meant to catch.
fn single_string_argument<'a>(node: &'a KdlNode, context: &str) -> Result<&'a str, ConfigError> {
    let mut entries = node.entries().iter();
    let (Some(only), None) = (entries.next(), entries.next()) else {
        return Err(ConfigError::InvalidStructure(format!(
            "'{context}' must have exactly one string argument"
        )));
    };
    if only.name().is_some() {
        return Err(ConfigError::InvalidStructure(format!(
            "'{context}' must have exactly one unnamed string argument"
        )));
    }
    only.value().as_string().ok_or_else(|| {
        ConfigError::InvalidStructure(format!("'{context}' must have a string value"))
    })
}

fn parse_commands(children: &KdlDocument) -> Result<CommandsConfig, ConfigError> {
    let Some(commands_node) = children.get("commands") else {
        return Ok(CommandsConfig::default());
    };

    let commands_children = commands_node
        .children()
        .ok_or_else(|| ConfigError::InvalidStructure("'commands' node must have a block".into()))?;

    let mut seen_ids = std::collections::HashSet::new();
    let mut commands = Vec::new();

    for node in commands_children.nodes() {
        if node.name().value() != "command" {
            return Err(ConfigError::InvalidStructure(format!(
                "unknown node '{}' in 'commands' block",
                node.name().value()
            )));
        }

        let id = single_string_argument(node, "command")?.to_string();

        CommandName::new(&id).map_err(|e| ConfigError::InvalidCommandId(e.to_string()))?;

        if !seen_ids.insert(id.clone()) {
            return Err(ConfigError::DuplicateCommandId(id));
        }

        let command_children = node.children().ok_or_else(|| {
            ConfigError::InvalidStructure(format!("'command \"{id}\"' must have a block"))
        })?;

        let mut exec: Option<String> = None;
        for exec_node in command_children.nodes() {
            if exec_node.name().value() != "exec" {
                return Err(ConfigError::InvalidStructure(format!(
                    "unknown node '{}' in 'command \"{id}\"' block",
                    exec_node.name().value()
                )));
            }
            if exec.is_some() {
                return Err(ConfigError::InvalidStructure(format!(
                    "'command \"{id}\"' must have exactly one 'exec' node"
                )));
            }

            let exec_value =
                single_string_argument(exec_node, &format!("exec in command \"{id}\""))?
                    .to_string();
            if exec_value.is_empty() {
                return Err(ConfigError::InvalidPath(exec_value));
            }
            validate_path_value(&exec_value)?;
            exec = Some(exec_value);
        }

        let exec = exec.ok_or_else(|| {
            ConfigError::InvalidStructure(format!("'command \"{id}\"' is missing 'exec'"))
        })?;

        commands.push(CommandConfig { id, exec });
    }

    Ok(CommandsConfig { commands })
}

fn parse_workspace(
    children: &KdlDocument,
    shims_registered: bool,
) -> Result<WorkspaceConfig, ConfigError> {
    let mut blocks = children
        .nodes()
        .iter()
        .filter(|node| node.name().value() == "workspace");
    let Some(block) = blocks.next() else {
        return Ok(WorkspaceConfig::default());
    };
    if blocks.next().is_some() || !block.entries().is_empty() {
        return Err(ConfigError::InvalidStructure(
            "'workspace' must be a single block without arguments or properties".into(),
        ));
    }
    let body = block.children().ok_or_else(|| {
        ConfigError::InvalidStructure("'workspace' node must have a block".into())
    })?;
    let mut placements: Vec<WorkspacePlacement> = Vec::new();
    for node in body.nodes() {
        let method = match node.name().value() {
            "copy" => PlacementMethod::Copy,
            "symlink" => PlacementMethod::Symlink,
            name => {
                return Err(ConfigError::InvalidStructure(format!(
                    "unknown node '{name}' in 'workspace' block"
                )));
            }
        };
        let mut source = None;
        let mut destination = None;
        for entry in node.entries() {
            let value = entry.value().as_string().ok_or_else(|| {
                ConfigError::InvalidStructure("workspace placement requires string paths".into())
            })?;
            match entry.name().map(|name| name.value()) {
                None if source.is_none() => source = Some(value),
                Some("to") if destination.is_none() => destination = Some(value),
                _ => return Err(invalid_placement()),
            }
        }
        let source = source.ok_or_else(invalid_placement)?;
        if node.children().is_some() {
            return Err(invalid_placement());
        }
        let source_path = placement_path(source)?;
        let destination = match destination {
            Some(path) => placement_path(path)?,
            None => source_path.clone(),
        };
        let source = WorkspaceSource(PathBuf::from(source_path.as_str()));
        let path = Path::new(destination.as_str());
        if shims_registered && path.starts_with("bin") {
            return Err(ConfigError::InvalidStructure(format!(
                "workspace destination '{}' conflicts with runner-owned 'bin' directory",
                destination.as_str()
            )));
        }
        for existing in &placements {
            let other = Path::new(existing.destination.as_str());
            if path.starts_with(other) || other.starts_with(path) {
                return Err(ConfigError::InvalidStructure(format!(
                    "workspace destinations '{}' and '{}' overlap",
                    existing.destination.as_str(),
                    destination.as_str()
                )));
            }
        }
        placements.push(WorkspacePlacement {
            method,
            source,
            destination,
        });
    }
    Ok(WorkspaceConfig { placements })
}

fn invalid_placement() -> ConfigError {
    ConfigError::InvalidStructure(
        "workspace placement requires exactly one source path, optional string 'to', and no block"
            .into(),
    )
}

fn placement_path(value: &str) -> Result<WorkspacePath, ConfigError> {
    if value.contains('\0') {
        return Err(ConfigError::InvalidStructure(
            "workspace paths must not contain NUL bytes".into(),
        ));
    }
    WorkspacePath::parse(value).map_err(|_| {
        ConfigError::InvalidStructure(format!(
            "invalid workspace path '{value}': empty, absolute paths and dot segments are forbidden"
        ))
    })
}

fn parse_tests(children: &KdlDocument) -> Result<TestsConfig, ConfigError> {
    let tests_node = children
        .get("tests")
        .ok_or_else(|| ConfigError::InvalidStructure("missing 'tests' block".into()))?;

    let tests_children = tests_node
        .children()
        .ok_or_else(|| ConfigError::InvalidStructure("'tests' node must have a block".into()))?;

    let paths: Result<Vec<String>, ConfigError> = tests_children
        .nodes()
        .iter()
        .filter(|n| n.name().value() == "path")
        .map(|n| {
            let value = n
                .entries()
                .iter()
                .find(|e| e.name().is_none())
                .and_then(|e| e.value().as_string())
                .ok_or_else(|| {
                    ConfigError::InvalidStructure("'path' must have a string value".into())
                })?;
            let path = value.to_string();
            validate_path_value(&path)?;
            Ok(path)
        })
        .collect();

    Ok(TestsConfig { paths: paths? })
}

fn validate_path_value(path: &str) -> Result<(), ConfigError> {
    if path.starts_with('/') {
        return Err(ConfigError::InvalidPath(path.to_string()));
    }
    for segment in path.split('/') {
        if segment == "." || segment == ".." {
            return Err(ConfigError::InvalidPath(path.to_string()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace_config(body: &str) -> Result<ReportageConfig, ConfigError> {
        parse_config(&format!(
            "reportage {{ config {{ version 1; }}; {body}; tests {{ path \"a.repor\"; }}; }}"
        ))
    }

    #[test]
    fn workspace_placements_preserve_paths_and_methods() {
        let config = workspace_config(
            r#"workspace {
            copy "scripts/generator"
            symlink "public/data" to="expected/data"
            copy "models" to="expected/models"
        }"#,
        )
        .unwrap();
        let entries = &config.workspace.placements;
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].method, PlacementMethod::Copy);
        assert_eq!(entries[0].source.as_path(), Path::new("scripts/generator"));
        assert_eq!(entries[0].destination.as_str(), "scripts/generator");
        assert_eq!(entries[1].method, PlacementMethod::Symlink);
        assert_eq!(entries[1].source.as_path(), Path::new("public/data"));
        assert_eq!(entries[1].destination.as_str(), "expected/data");
        assert!(
            workspace_config("workspace {}")
                .unwrap()
                .workspace
                .placements
                .is_empty()
        );
        assert!(
            parse_config("reportage { config { version 1; }; tests { path \"a.repor\"; }; }")
                .unwrap()
                .workspace
                .placements
                .is_empty()
        );
    }

    #[test]
    fn workspace_rejects_invalid_structure_and_paths() {
        for block in [
            "workspace",
            "workspace \"unexpected\" {}",
            "workspace {}; workspace {}",
            "workspace { link \"a\"; }",
            "workspace { copy; }",
            "workspace { copy 1; }",
            "workspace { copy \"a\" \"b\"; }",
            "workspace { copy \"a\" other=\"b\"; }",
            "workspace { copy \"a\" to=1; }",
            "workspace { copy \"a\" to=\"b\" to=\"c\"; }",
            "workspace { copy \"a\" {}; }",
            "workspace { copy \"\"; }",
            "workspace { copy \"/absolute\"; }",
            "workspace { copy \"a/../b\"; }",
            "workspace { symlink \"a\" to=\"\"; }",
            "workspace { symlink \"a\" to=\"/outside\"; }",
            "workspace { symlink \"a\" to=\"./a\"; }",
            r#"workspace { copy "a\u{0}"; }"#,
        ] {
            assert!(workspace_config(block).is_err(), "{block}");
        }
    }

    #[test]
    fn overlapping_destinations_are_rejected_in_either_order() {
        // Component-wise containment, including redundant slash spelling.
        for (left, right) in [("a", "a"), ("a", "a/b"), ("a//b", "a/b/"), ("a/b", "a/b/c")] {
            for (left, right) in [(left, right), (right, left)] {
                let block = format!(
                    r#"workspace {{ copy "first" to="{left}"; symlink "second" to="{right}"; }}"#
                );
                assert!(workspace_config(&block).is_err(), "{block}");
            }
        }
        assert!(
            workspace_config(r#"workspace { copy "a" to="parent/a"; symlink "b" to="parent/b"; }"#)
                .is_ok()
        );
    }

    #[test]
    fn registered_shims_reserve_their_bin_directory() {
        let commands = r#"commands { command "tool" { exec "tool.sh"; }; }"#;
        for destination in ["bin", "bin/tool", "bin/sub/file"] {
            let block =
                format!(r#"{commands}; workspace {{ symlink "source" to="{destination}"; }}"#);
            assert!(workspace_config(&block).is_err(), "{block}");
        }
        assert!(workspace_config(r#"workspace { copy "bin"; }"#).is_ok());
        assert!(
            workspace_config(&format!(r#"{commands}; workspace {{ copy "binary"; }}"#)).is_ok()
        );
    }

    #[test]
    fn parse_minimal_config() {
        let src = r#"
reportage {
  config {
    version 1
  }
  tests {
    path "examples/**/*.repor"
  }
}
"#;
        let config = parse_config(src).unwrap();
        assert_eq!(config.tests.paths, vec!["examples/**/*.repor"]);
    }

    #[test]
    fn multiple_path_entries() {
        let src = r#"
reportage {
  config {
    version 1
  }
  tests {
    path "e2e/**/*.repor"
    path "tests/**/*.repor"
  }
}
"#;
        let config = parse_config(src).unwrap();
        assert_eq!(config.tests.paths.len(), 2);
    }

    #[test]
    fn unsupported_version_is_error() {
        let src = r#"
reportage {
  config {
    version 2
  }
  tests {
    path "e2e/**/*.repor"
  }
}
"#;
        let err = parse_config(src).unwrap_err();
        assert!(matches!(err, ConfigError::UnsupportedVersion(2)));
    }

    #[test]
    fn dot_segment_in_path_is_error() {
        let src = r#"
reportage {
  config {
    version 1
  }
  tests {
    path "./e2e/**/*.repor"
  }
}
"#;
        let err = parse_config(src).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidPath(_)));
    }

    #[test]
    fn double_dot_segment_in_path_is_error() {
        let src = r#"
reportage {
  config {
    version 1
  }
  tests {
    path "../e2e/**/*.repor"
  }
}
"#;
        let err = parse_config(src).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidPath(_)));
    }

    #[test]
    fn absolute_path_is_error() {
        let src = r#"
reportage {
  config {
    version 1
  }
  tests {
    path "/tmp/**/*.repor"
  }
}
"#;
        let err = parse_config(src).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidPath(_)));
    }

    #[test]
    fn missing_reportage_root_is_error() {
        let src = r#"
config {
  version 1
}
"#;
        let err = parse_config(src).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidStructure(_)));
    }

    // --- commands ---

    #[test]
    fn minimal_config_without_commands_has_empty_commands() {
        let src = r#"
reportage {
  config {
    version 1
  }
  tests {
    path "e2e/**/*.repor"
  }
}
"#;
        let config = parse_config(src).unwrap();
        assert!(config.commands.commands.is_empty());
    }

    #[test]
    fn one_command_is_parsed() {
        let src = r#"
reportage {
  config {
    version 1
  }
  commands {
    command "myapp" {
      exec "target/debug/myapp"
    }
  }
  tests {
    path "e2e/**/*.repor"
  }
}
"#;
        let config = parse_config(src).unwrap();
        assert_eq!(config.commands.commands.len(), 1);
        assert_eq!(config.commands.commands[0].id, "myapp");
        assert_eq!(config.commands.commands[0].exec, "target/debug/myapp");
    }

    #[test]
    fn multiple_commands_are_parsed() {
        let src = r#"
reportage {
  config {
    version 1
  }
  commands {
    command "myapp" {
      exec "target/debug/myapp"
    }
    command "other" {
      exec "target/debug/other"
    }
  }
  tests {
    path "e2e/**/*.repor"
  }
}
"#;
        let config = parse_config(src).unwrap();
        assert_eq!(config.commands.commands.len(), 2);
    }

    #[test]
    fn duplicate_command_id_is_error() {
        let src = r#"
reportage {
  config {
    version 1
  }
  commands {
    command "myapp" {
      exec "target/debug/myapp"
    }
    command "myapp" {
      exec "target/debug/other"
    }
  }
  tests {
    path "e2e/**/*.repor"
  }
}
"#;
        let err = parse_config(src).unwrap_err();
        assert!(matches!(err, ConfigError::DuplicateCommandId(id) if id == "myapp"));
    }

    #[test]
    fn missing_exec_is_error() {
        let src = r#"
reportage {
  config {
    version 1
  }
  commands {
    command "myapp" {
    }
  }
  tests {
    path "e2e/**/*.repor"
  }
}
"#;
        let err = parse_config(src).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidStructure(_)));
    }

    #[test]
    fn multiple_exec_is_error() {
        let src = r#"
reportage {
  config {
    version 1
  }
  commands {
    command "myapp" {
      exec "target/debug/myapp"
      exec "target/debug/other"
    }
  }
  tests {
    path "e2e/**/*.repor"
  }
}
"#;
        let err = parse_config(src).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidStructure(_)));
    }

    #[test]
    fn non_string_command_id_is_error() {
        let src = r#"
reportage {
  config {
    version 1
  }
  commands {
    command 123 {
      exec "target/debug/myapp"
    }
  }
  tests {
    path "e2e/**/*.repor"
  }
}
"#;
        let err = parse_config(src).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidStructure(_)));
    }

    #[test]
    fn non_string_exec_is_error() {
        let src = r#"
reportage {
  config {
    version 1
  }
  commands {
    command "myapp" {
      exec 123
    }
  }
  tests {
    path "e2e/**/*.repor"
  }
}
"#;
        let err = parse_config(src).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidStructure(_)));
    }

    #[test]
    fn empty_command_id_is_error() {
        let src = r#"
reportage {
  config {
    version 1
  }
  commands {
    command "" {
      exec "target/debug/myapp"
    }
  }
  tests {
    path "e2e/**/*.repor"
  }
}
"#;
        let err = parse_config(src).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidCommandId(_)));
    }

    #[test]
    fn command_id_with_slash_is_error() {
        let src = r#"
reportage {
  config {
    version 1
  }
  commands {
    command "bin/myapp" {
      exec "target/debug/myapp"
    }
  }
  tests {
    path "e2e/**/*.repor"
  }
}
"#;
        let err = parse_config(src).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidCommandId(_)));
    }

    #[test]
    fn command_id_dot_is_error() {
        let src = r#"
reportage {
  config {
    version 1
  }
  commands {
    command "." {
      exec "target/debug/myapp"
    }
  }
  tests {
    path "e2e/**/*.repor"
  }
}
"#;
        let err = parse_config(src).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidCommandId(_)));
    }

    #[test]
    fn command_id_dot_dot_is_error() {
        let src = r#"
reportage {
  config {
    version 1
  }
  commands {
    command ".." {
      exec "target/debug/myapp"
    }
  }
  tests {
    path "e2e/**/*.repor"
  }
}
"#;
        let err = parse_config(src).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidCommandId(_)));
    }

    #[test]
    fn command_id_with_nul_is_error() {
        // `\u{0000}` here is literal source text (not a Rust escape), left for the KDL parser
        // to interpret as its own unicode escape, producing an actual NUL byte in the parsed
        // command id.
        let src = "reportage {\n  config {\n    version 1\n  }\n  commands {\n    command \"tool\\u{0000}name\" {\n      exec \"target/debug/myapp\"\n    }\n  }\n  tests {\n    path \"e2e/**/*.repor\"\n  }\n}\n";
        let err = parse_config(src).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidCommandId(_)));
    }

    #[test]
    fn absolute_exec_path_is_error() {
        let src = r#"
reportage {
  config {
    version 1
  }
  commands {
    command "myapp" {
      exec "/usr/bin/myapp"
    }
  }
  tests {
    path "e2e/**/*.repor"
  }
}
"#;
        let err = parse_config(src).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidPath(_)));
    }

    #[test]
    fn dot_segment_exec_path_is_error() {
        let src = r#"
reportage {
  config {
    version 1
  }
  commands {
    command "myapp" {
      exec "./target/debug/myapp"
    }
  }
  tests {
    path "e2e/**/*.repor"
  }
}
"#;
        let err = parse_config(src).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidPath(_)));
    }

    #[test]
    fn unknown_node_in_commands_block_is_error() {
        let src = r#"
reportage {
  config {
    version 1
  }
  commands {
    typo "myapp" {
      exec "target/debug/myapp"
    }
  }
  tests {
    path "e2e/**/*.repor"
  }
}
"#;
        let err = parse_config(src).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidStructure(_)));
    }

    #[test]
    fn unknown_node_in_command_block_is_error() {
        let src = r#"
reportage {
  config {
    version 1
  }
  commands {
    command "myapp" {
      exec "target/debug/myapp"
      typo "oops"
    }
  }
  tests {
    path "e2e/**/*.repor"
  }
}
"#;
        let err = parse_config(src).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidStructure(_)));
    }

    #[test]
    fn command_with_extra_positional_argument_is_error() {
        let src = r#"
reportage {
  config {
    version 1
  }
  commands {
    command "myapp" "unexpected-extra-arg" {
      exec "target/debug/myapp"
    }
  }
  tests {
    path "e2e/**/*.repor"
  }
}
"#;
        let err = parse_config(src).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidStructure(_)));
    }

    #[test]
    fn command_with_named_property_is_error() {
        let src = r#"
reportage {
  config {
    version 1
  }
  commands {
    command "myapp" enabled=#true {
      exec "target/debug/myapp"
    }
  }
  tests {
    path "e2e/**/*.repor"
  }
}
"#;
        let err = parse_config(src).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidStructure(_)));
    }

    #[test]
    fn exec_with_extra_positional_argument_is_error() {
        let src = r#"
reportage {
  config {
    version 1
  }
  commands {
    command "myapp" {
      exec "target/debug/myapp" "unexpected-extra-exec-arg"
    }
  }
  tests {
    path "e2e/**/*.repor"
  }
}
"#;
        let err = parse_config(src).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidStructure(_)));
    }

    #[test]
    fn empty_exec_path_is_error() {
        let src = r#"
reportage {
  config {
    version 1
  }
  commands {
    command "myapp" {
      exec ""
    }
  }
  tests {
    path "e2e/**/*.repor"
  }
}
"#;
        let err = parse_config(src).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidPath(_)));
    }

    fn coverage_config(block: &str) -> Result<ReportageConfig, ConfigError> {
        parse_config(&format!(
            "reportage {{\n  config {{\n    version 1\n  }}\n  {block}\n  tests {{\n    path \"e2e/**/*.repor\"\n  }}\n}}\n"
        ))
    }

    #[test]
    fn coverage_collection_defaults_to_enabled() {
        let config = coverage_config("").unwrap();
        assert_eq!(config.coverage, CoverageCollection::Enabled);
        let config = coverage_config("coverage {\n  }").unwrap();
        assert_eq!(config.coverage, CoverageCollection::Enabled);
    }

    #[test]
    fn coverage_collect_takes_a_boolean() {
        let off = coverage_config("coverage {\n    collect #false\n  }").unwrap();
        assert_eq!(off.coverage, CoverageCollection::Disabled);
        let on = coverage_config("coverage {\n    collect #true\n  }").unwrap();
        assert_eq!(on.coverage, CoverageCollection::Enabled);
    }

    #[test]
    fn malformed_coverage_block_is_error() {
        for block in [
            "coverage",
            "coverage {\n    collect \"false\"\n  }",
            "coverage {\n    collect\n  }",
            "coverage {\n    collect #false #true\n  }",
            "coverage {\n    collect enabled=#false\n  }",
            "coverage {\n    collect #false\n    collect #false\n  }",
            "coverage {\n    colect #false\n  }",
        ] {
            let err = coverage_config(block).unwrap_err();
            assert!(
                matches!(err, ConfigError::InvalidStructure(_)),
                "{block}: {err}"
            );
        }
    }

    #[test]
    fn timeouts_default_to_60s_action_and_unlimited_run() {
        let config = coverage_config("").unwrap();
        assert_eq!(config.timeouts, TimeoutPolicy::default());
        let empty_block = coverage_config("timeouts {\n  }").unwrap();
        assert_eq!(empty_block.timeouts, TimeoutPolicy::default());
    }

    #[test]
    fn timeouts_accept_bounded_durations_and_null_unlimited() {
        let bounded =
            coverage_config("timeouts {\n    action \"250ms\"\n    run \"120s\"\n  }").unwrap();
        assert_eq!(
            bounded.timeouts.action,
            Some(std::time::Duration::from_millis(250))
        );
        assert_eq!(
            bounded.timeouts.run,
            Some(std::time::Duration::from_secs(120))
        );

        let unlimited =
            coverage_config("timeouts {\n    action #null\n    run #null\n  }").unwrap();
        assert_eq!(unlimited.timeouts.action, None);
        assert_eq!(unlimited.timeouts.run, None);

        let action_exceeds_run =
            coverage_config("timeouts {\n    action \"60s\"\n    run \"5s\"\n  }").unwrap();
        assert_eq!(
            action_exceeds_run.timeouts.effective_configured_ms(),
            Some(5_000)
        );
    }

    #[test]
    fn malformed_timeouts_block_is_error() {
        for block in [
            "timeouts",
            "timeouts \"60s\" {}",
            "timeouts {}\n  timeouts {}",
            "timeouts {\n    case \"10s\"\n  }",
            "timeouts {\n    action\n  }",
            "timeouts {\n    action 60\n  }",
            "timeouts {\n    action #false\n  }",
            "timeouts {\n    action \"60s\" \"10s\"\n  }",
            "timeouts {\n    action value=\"60s\"\n  }",
            "timeouts {\n    action \"60s\" {}\n  }",
            "timeouts {\n    action \"60s\"\n    action \"10s\"\n  }",
            "timeouts {\n    run \"60s\"\n    run \"10s\"\n  }",
            "timeouts {\n    action \"0s\"\n  }",
            "timeouts {\n    run \"1.5s\"\n  }",
            "timeouts {\n    run \"none\"\n  }",
        ] {
            let err = coverage_config(block).unwrap_err();
            assert!(
                matches!(err, ConfigError::InvalidStructure(_)),
                "{block}: {err}"
            );
        }
    }
}
