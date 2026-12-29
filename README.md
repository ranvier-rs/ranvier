# Ranvier

**Know how far a stopped workflow got, and act on it safely.**

Ranvier is a Rust library for business workflows of several steps: it runs them, keeps a journal of what
happened, and undoes finished steps when a later one fails. When an execution stops, it says how far it got and
what can safely be done next. A thin HTTP server comes with it.

> **This branch is the next release, 0.60, while it is being written.** Nothing here can be used yet. The
> published release is [0.59](https://github.com/ranvier-rs/ranvier/tree/v0.59.0); read its
> [Known Issues](KNOWN_ISSUES.md).

| Crate | What it is |
|---|---|
| `ranvier` | Steps, the state machine, the runner and the stores |
| `ranvier-http` | Routes, extractors, responses and their contracts. It does not need `ranvier` |
| `ranvier-openapi` | OpenAPI 3.1 documents from the contracts |
| `ranvier-inspector` | The HTTP API for operations: list, diagnose, settle |
| `ranvier-observe` | Traces and metrics of executions, for OpenTelemetry and Prometheus |
| `ranvier-audit` | Who did what, in PostgreSQL, and proof that nobody has changed it since |
| `ranvier-cli` | The command `ranvier`: new projects, operations, workflow definitions |

[Studio](studio) is an application made with them: people look after the executions of several services in a browser. It
comes as a container image.

[Changes](CHANGELOG.md) · [Security](SECURITY.md) · [Contributing](CONTRIBUTING.md) · [Rules of behavior](docs/spec/README.md)

Licensed under [Apache-2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your option.
