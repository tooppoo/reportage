# v0 Technical Selection

This document is the entry point for the current v0 technical choices.

Detailed specifications are split into:

- [Configuration](../reference/configuration.md)
- [Path Matching](../reference/path-matching.md)
- [Artifacts](../reference/artifacts.md)
- [Deferred Topics](../planning/TBD.md)

Current direction:

- Rust implementation
- KDL v2 configuration
- explicit config version under `reportage.config.version`
- project-local path-like config values with dot segments forbidden
- POSIX shell execution and PATH shims
- default artifact generation
- timeout deferred toward v0.1.x
- `--jobs` deferred toward v0.2.x

## Release units

The reportage CLI and the VS Code extension live in one repository but are released separately.

- A project tag (`X.Y.Z`) releases the CLI. It must not publish the extension.
- An extension tag (`vscode-X.Y.Z`) publishes the extension. It must not release the CLI.
- The `version` in [`editors/vscode/package.json`](../../editors/vscode/package.json) is the extension's own version, not the CLI's.

CI packages the extension on ordinary changes, so a syntax or example change that breaks it is caught without publishing it.
