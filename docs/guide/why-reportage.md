# Why reportage? / Why not reportage?

## Evidence First

At end-to-end boundaries, what matters is the behavior a user or another system can observe: inputs, commands, process results, files and generated artifacts. reportage makes those observations and the expectations about them explicit in an executable scenario.

Its primary value is a reviewable connection between what the test requires and the evidence the system actually produced. Each case has an isolated workspace; shell actions capture stdout, stderr and exit codes; assertion blocks compare concrete observations at the current checkpoint. The canonical run manifest and raw evidence files provide the retained record.

For example:

<!-- BEGIN EXAMPLE: examples/getting-started/hello.repor -->
```reportage
case "greeting from a file" {
  write <"message.txt"> "Hello, reportage!\n"
  $ cat message.txt
  assert {
    exit 0
    stdout text equals "Hello, reportage!\n"
    stderr empty
  }
}
```
<!-- END EXAMPLE -->

The setup, action and expectations are visible in one place. An exit code of 0 establishes the command completed successfully; the stdout and stderr expectations separately verify its output. The [Getting started guide](getting-started.md) runs this exact scenario and shows how to investigate an expectation failure.

Choose reportage when this structure makes a test easier to review and reproduce across different runtimes. The recorded graph and usage analysis can help you trace expectations to the observations they use and see which observations remain unchecked. The test's expectations determine the behavior verified. Evidence collection by itself does not establish that every meaningful behavior has been checked. See [Philosophy](../design/philosophy.md#observable-evidence-first) for the design rationale.

## CLI, services and HTTP

Reportage currently runs POSIX shell commands. It is particularly suited to testing CLIs, command-line workflows and files produced at process boundaries. A shell action can invoke any available program, including an HTTP client, a database client or an application-specific service script. For an HTTP example, see the runnable [curl scenario](../../examples/curl-as-action.repor): the response is captured as process output and checked with the ordinary stdout expectations.

Structured responses can also be inspected with external tools in shell actions. Supply those tools and any required services as part of the test environment. Generic service lifecycle commands, dedicated HTTP assertions, and a JSON-query assertion language are deferred topics; see [planning](../planning/TBD.md). The examples here use executable shell actions and existing expectations.

When using a published release, consult the documentation listed by `reportage references`. [Getting started](getting-started.md#install-and-find-your-versions-documentation) describes the relationship between releases and this development branch.

## Coverage-aware execution

Coverage is an additional observation about how the system executed. Runtime-specific coverage tools perform the instrumentation. reportage supplies action-scoped artifact collection and a PATH-shim mechanism through which adapters can invoke the target with its coverage settings.

The scenario can remain independent of the runtime and coverage implementation. A case can be useful with coverage collection disabled, and adapter coverage capabilities vary between runtimes. Coverage artifacts record execution reach; the case's assertions establish which observed outcomes satisfied its expectations.

See [Coverage artifacts](../reference/artifacts.md#coverage-artifacts), [Shims](../reference/shims.md) and [Shim scaffold](../reference/shim-scaffold.md) to connect existing tools.

## Choosing the right testing tool

| Need | A suitable approach |
| --- | --- |
| Reviewable scenarios with process, file and output expectations across runtimes | reportage |
| Shared business-readable specifications in a product vocabulary | [Cucumber](https://github.com/cucumber) |
| Rich browser interaction, selectors, cross-browser testing and visual diagnostics | [Playwright](https://github.com/microsoft/playwright) or [Cypress](https://github.com/cypress-io/cypress) |
| API request collections, interactive request editing and API-client workflows | [Hurl](https://github.com/Orange-OpenSource/hurl), [Bruno](https://github.com/usebruno/bruno) or [Postman](https://www.postman.com/) |
| A few straightforward CLI smoke tests | [Bats](https://github.com/bats-core) or shell scripts |
| Internal APIs, mocks, fine-grained behavior and local invariants | Your language's native unit and integration test runner |

These approaches can coexist. Use the one that exposes the evidence relevant to the behavior under test. Native Windows shell execution requires a different tool or a POSIX environment such as WSL.
