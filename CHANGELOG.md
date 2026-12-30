# Changelog

All notable changes to Ranvier are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

---

## [Unreleased]

---

## [0.61.0] — 2026-12-31

0.61 only adds to 0.60: an application compiles as it is, and goes on with the executions in its journal.

### Added

- **Forms with files:** `Multipart<T>` reads one into a type, and `Parts<T>` gives large files while they arrive. Both are in
  the contract, and generated clients can send them. [Forms and files](site/src/content/docs/guides/uploads.md) says how.
- **WebSockets,** with the feature `websocket`: a handler that takes a `WebSocket` opens one. Pages of other sites cannot, a client
  that is gone is found, and the server says goodbye when it stops. [WebSockets](site/src/content/docs/guides/websockets.md)
  says when to take one.
- **A limit of requests:** `RateLimit` for each user, each address or all together, with a 429 and `retry-after` in the contract.
- **Which state somebody has seen:** `(ETag::of(version), Json(order))` answers a 304 if the client has it already, and `IfMatch`
  refuses a change of what somebody else has changed since, with a 412. [Changing the same
  thing](site/src/content/docs/guides/versions.md) shows both.
- **Tokens of another service,** with the feature `bearer`: `Bearer<Claims>` lets in whoever an issuer has signed in, such as one
  of OpenID Connect. Its keys are read anew by themselves. [Tokens of another
  service](site/src/content/docs/guides/tokens.md) says what is checked.
- **Another database:** `ShelfStore` keeps journals in whatever you implement `Shelf` for, which are two small traits.
  `testing::check_shelf` says whether yours does what it has to. [A database of your
  choice](site/src/content/docs/guides/another-database.md) has SQLite in a file as the example.
- **Studio with the account of your organisation:** people log in with an OpenID provider, and the file says which of them may do
  what. [In a browser](site/src/content/docs/guides/studio.md) shows how.
- A `BodyError` becomes a `Problem` with `?`.

### Changed

- `MemoryStore` is a `ShelfStore` with its texts in memory. It is used as before.

---

## [0.60.0] — 2026-12-30

0.60 is written anew. No type and no macro of 0.59 is there any more, and it does not read a journal of 0.59.
[Coming from 0.59](site/src/content/docs/guides/from-0-59.md) says what has another name, what means something else,
and what to do with executions that have not ended. It needs Rust 1.94, and PostgreSQL 15 for a journal.

### Added

- **An error says what became of the effect:** `Failure::refused`, `temporary`, `later` and `unknown` decide whether the
  steps before are undone, the step is tried again, or a person decides. Nothing with an effect is done twice on a guess.
- **Every execution has a journal,** in memory or in your PostgreSQL. Any process with a runner goes on with it.
  `start_in` starts one in your own transaction, and `step_tx` commits the effect of a step together with the journal.
- **`choose`, `each`, `all`, `wait_for`, `sleep`, `child`, `repeat_tx` and streams** as parts of a workflow, checked by the
  compiler.
- **Deciding about an execution that waits:** `explain`, `history` and `act`, with a second person for what could do harm,
  in the library, over HTTP (`ranvier-inspector`), in a terminal (`ranvier ops`), for an automated tool (`ranvier ops
  mcp`) and in a browser (Studio).
- **Changing what runs:** versions of a workflow with an upgrade for each, `check` before a deployment, going back, new
  limits without one, and a store that takes nothing new.
- **Schedules** that start once, however many processes there are.
- **Callers, tenants and encryption** of the values in the journal, with keys that can be changed and forgotten.
- **`ranvier-http`:** a handler is a function, and its signature is the contract that `ranvier-openapi` makes a document
  of. Policies, sessions, `Idempotency`, server-sent events, health, HTTPS, and an end that loses nothing.
- **`ranvier::testing`:** let the process die before and after each write, and pass the days that a workflow waits.
- **`startup::check`:** do not start in production with what is only for trying things out.
- **`ranvier new`** and `ranvier schematic diff` in the CLI.

### Changed

- **The core is one crate,** `ranvier`, in place of `ranvier-core`, `ranvier-runtime` and `ranvier-macros`. Everything,
  with the CLI, Studio and the site, is in this repository.
- **`ranvier-audit` keeps its log in your database** and proves that nobody has changed it. `ranvier-observe` makes one
  trace of an execution, also across processes and days.
- **The Inspector has no mode without credentials,** and nothing in common with the API of 0.59.

### Removed

- `ranvier-core`, `ranvier-runtime` and `ranvier-macros`: no new versions. The published ones stay on crates.io.
- `Axon`, `Transition`, `Bus`, `Outcome::Jump` and `Outcome::Emit`.
- The store in Redis.
- Studio as an application for the desktop, and the extension for VS Code.

---

## [0.59.0] — 2026-12-28

### Added

- **Route contracts (ranvier-http):** every method that registers a route takes a path or a `RouteSpec`. `RouteSpec::query::<T>()` and `path_params::<T>()` decode the request with `T` after the guards and put `Query<T>` and `Path<T>` on the Bus; a request that does not fit answers `400` before the workflow starts. The spec also has the operation id, summary, description, tags, further responses, and `internal()`. `HttpRouteDescriptor::contract()` returns all of it with the types of request and response.
- **Repeated query keys fill a `Vec`** in `Query<T>`. `ranvier-http` uses `serde_html_form` in place of `serde_urlencoded`.
- **`OpenApiDocument::check_file` and `write_file` (ranvier-openapi):** keep the document as a file and let a test compare it. The error names the places that differ.
- **`ErrorBody` (ranvier-http):** the type of the errors the framework answers with.

### Changed

`ranvier-openapi` stays. The notice in 0.58 that it would be removed is withdrawn: the crate is designed anew so that Rust types and routes are the only source of the types of a frontend. See [MIGRATION](https://github.com/ranvier-rs/ranvier/blob/release/0.59/docs/MIGRATION.md).

- **Breaking — the output of a `*_json_out` route needs `schemars::JsonSchema` (ranvier-http):** the route records what it answers with.
- **Breaking — `ranvier-openapi` describes an operation only through its route:** `summary`, `json_request_schema`, `json_response_schema`, their `_from_` variants and `with_schematic` are gone. Use `RouteSpec` and `*_json_out`.
- **Breaking — `OpenApiGenerator::build()` returns a `Result`** and fails on two types with one name, operations a client cannot tell apart, parameter types that do not fit, and security schemes that are not defined. `build_json` and `build_pretty_json` are gone; use `into_value()` and `to_json()` of the document.
- **Breaking — the document is OpenAPI 3.1** and an opaque `OpenApiDocument`. The structs of its parts are gone, and `SecurityScheme` is opaque as well. Without an id of its own, an operation is named like `getUsersById`.
- **Breaking — errors are the `default` response:** `with_problem_detail_errors()` no longer claims `400`, `404` and `500` for every operation. `with_framework_errors()` and `with_errors::<T>()` are new.
- **Breaking — `HttpRouteDescriptor::body_schema` is a method only (ranvier-http).** The field is part of the contract.

### Removed

- **`swagger_ui_html` (ranvier-openapi):** the page ran a script of a CDN, without a fixed version, in the origin of the application.
- **`x-ranvier` in OpenAPI documents:** guards and schematics are internals; `route_descriptors()` still has the guards. Health endpoints and system routes are left out as well.

### Fixed

- **Nested types in OpenAPI documents:** their references pointed at places the document did not have, the version `3.0.3` did not fit the schemas, and a type used by two routes was written twice. Types are now in `components.schemas`, once each.

---

## [0.58.0] — 2026-12-28

### Removed

What 0.53 announced. The notice said "two minor releases and at least 90 days", which would have been 2027-03-13; the maintainer shortened it, and this release comes 15 days after 0.53.0. Stay on 0.57 if you still need one of these. Replacements are in [MIGRATION](https://github.com/ranvier-rs/ranvier/blob/release/0.59/docs/MIGRATION.md).

- **`ranvier-test` and `ranvier-compliance`:** no new versions. The published ones stay on crates.io.
- **`ranvier_runtime::llm`, `cluster` and `distributed`, and `ranvier_core::cluster`,** with their re-exports in the crate roots and the runtime prelude.
- **`ExecutionMode::Singleton` and `Axon::with_execution_mode`:** `ExecutionMode::Local` is the only mode left.

### Deprecated

- **`ranvier-openapi` and the facade's `openapi` feature:** notice only, no `#[deprecated]` attribute. They are removed in the minor release after the one that carries this notice. No application of the maintainer generates its contract. Keep the OpenAPI document next to the code, or generate it with a dedicated crate such as `utoipa`.

### Changed

- **Breaking — `Axon::schematic` is an `Arc<Schematic>` (ranvier-runtime):** an execution shares the description of its workflow instead of copying it, so its cost no longer grows with the number of nodes and the size of their schemas. Reading or serializing the field, `schematic()` and `bus.read::<Schematic>()` are unchanged. Use `axon.into_schematic()` or `axon.schematic().clone()` where the value itself is needed, `Arc::make_mut(&mut axon.schematic)` to change it, and check `bus.insert(axon.schematic)`: it still compiles, but inserts the `Arc`.
- **Route lookup (ranvier-http):** the request path is split once and routes are compared without allocating, so routes registered before the matching one cost a few nanoseconds each. Which route answers is unchanged: the first registered match.
- **PostgreSQL reads (ranvier-runtime):** loading a trace takes one round trip less.
- **`ranvier_inspector::layer()` (ranvier-inspector):** only the span fields the layer uses are formatted, and names already known to the metrics are not copied again. `RANVIER_INSPECTOR_STALL_THRESHOLD_MS` is read once, at the first node; it had no effect later before either.

---

## [0.57.0] — 2026-12-25

### Added

- **`HEAD` (ranvier-http):** a `HEAD` request is answered by the `GET` route of its path, without the body and with the `Content-Length` of the body; health endpoints answer it too. A `HEAD` route of its own still comes first. Until now it was a `404`.
- **Path values as they arrived (ranvier-http):** `PathParams::raw(name)` is the value before decoding, and `PathParams::decoded(name)` the value with every percent-encoding decoded once, `%2F` included. `get` is unchanged: it leaves a segment with an encoded separator undecoded, so it reads `a%2Fb` for both `a%2Fb` and `a%252Fb`.
- **Several events in one write (ranvier-runtime):** `PersistenceStore::append_batch` appends events and sets the completion as one unit, and `supports_append_batch` says whether a store has it. The built-in stores do; the defaults are `false` and `AppendBatchUnsupported`, so custom stores compile and are written to as before.

### Changed

- **Breaking — `405` for another method (ranvier-http):** a path that has routes for other methods only is a `405 Method Not Allowed` with an `Allow` header and the `ErrorMessage` extension instead of a `404`. A fallback still answers first; only its `404` is replaced.
- **Fewer writes per execution (ranvier-runtime):** with a store that has `append_batch`, the entry is stored together with the first effect intent, and the result of the last step together with the terminal event and the completion. An execution of one step takes two commits instead of five. The stored trace is the same, an intent is still acknowledged before its effect starts, and the result of every other step is still stored on its own. Two things are visible: an execution that stops before its first intent is acknowledged leaves no entry, and a lost acknowledgement of the last write is reported as `Unconfirmed { operation: Result }`, no longer as `Terminal` or `Complete`.
- **PostgreSQL appends (ranvier-runtime):** an append no longer reads the payloads of the trace's earlier events, and takes five round trips instead of eight.

### Fixed

- **Continuing a trace repeated finished steps (ranvier-runtime):** a trace that stopped directly behind a step with a compensation (`then_compensated`, `compensate_with`), before a `branch` marker or before a `parallel` section was run from its first step again, with the effects that were already recorded. It now continues behind the last recorded result. The same happened for a jump or a migration to such a node. Where no step can take over, the execution is `BlockedBeforeEffect { operation: RecoveryPayload }` and the trace is left as it is: between the branches of a `parallel` section and its join, at a jump to a compensation, a parallel branch or a join, and behind a step that ended the execution with something other than `Next`, whose outcome could be passed to the next step as its input. Earlier versions have the same defect; see [MIGRATION](https://github.com/ranvier-rs/ranvier/blob/release/0.59/docs/MIGRATION.md).
- **Saga compensation of a continued trace (ranvier-runtime):** with `SagaPolicy::Enabled`, a fault in a continued execution undoes the steps that earlier runs completed as well, with their recorded inputs. Only the steps of the current run were undone.
- **`parallel` as the last step (ranvier-runtime):** a trace that has the join but not its terminal event is completed with the recorded result.
- **`parallel` with a trace store (ranvier-runtime):** the join after the branches was written as a `Result` instead of a `Checkpoint` event. The built-in stores refuse a result without an intent, so an execution whose branches all succeeded was reported as `Unconfirmed { operation: Result }` and its trace stayed open.

---

## [0.56.0] — 2026-12-24

### Added

- **Tower layers (ranvier-http):** `HttpIngress::layer` takes any tower layer around the whole service, unmatched requests and health endpoints included; the layer added last is the outermost. `HttpIngress::fallback_service` answers what no route matched with a tower service such as `tower_http::services::ServeDir`. `RawIngressService` is a tower `Service` for any request body as well as a hyper one. New types `Body`, `BoxError` and `Route`.
- **Bus values from the request (ranvier-http):** `bus_from_extension::<T>()` copies a request extension set by a layer to the Bus of every route, and `RequestId` is always on the Bus (the `x-request-id` header, or a new UUID). `PeerAddr`, the address of the other end of the connection, is a request extension. `PathParams` no longer needs an injector.
- **Cookie credentials (ranvier-http, ranvier-openapi):** `AuthGuard::from_cookie(name)` and `or_cookie(name)`; `AuthGuard::with_security_scheme(name)` names the OpenAPI scheme. `OpenApiGenerator` gains `with_cookie_auth(name)` and `with_security_scheme(name, scheme)`, and `SecurityScheme` the fields `name` and `location` with the constructors `bearer`, `cookie` and `header`.

- **An effect whose outcome is unknown (ranvier-core, ranvier-runtime):** a transition that sent a request and got no answer returns `Outcome::effect_unknown()`. With a trace store the effect's intent stays open and the report is `Unconfirmed { operation: Result, effect: MayHaveRun }`, as for a timeout while the effect runs: no retry, DLQ delivery or compensation, and the trace is listed by `ranvier ops open`. Over HTTP it is a `409`. Until now a transition could only report such a call as a fault, which allowed a retry.
- **Errors in the application's format (ranvier-http):** `route_method_typed_with_error` maps the Axon's error on a route with a typed JSON body, route groups have both `*_with_error` registrations, and `ErrorMessage` is a response extension on every error Ranvier writes itself (guard rejection, unreadable or oversized body, deadline), so that one layer can rewrite them.

### Removed

- **Breaking — `ranvier-guard` crate:** `AuthGuard` and `IdempotencyGuard` are in `ranvier_http::guard`; the other thirteen guards are gone, as announced in 0.55. The [table of replacements](#0550--2026-12-23) is under 0.55.0. `ranvier::guard` of the facade points to the new module and needs only the `http` feature; the facade's `guard` feature is gone.
- **Breaking — `ranvier-std` crate**, with the facade's `std` feature and `ranvier::std`.
- **Breaking — `ranvier-http` surfaces:** HTTP/3 (`http3`), `htmx`, `askama`, multipart, WebSocket sessions (`ws`), pagination, static file and SPA serving, `request_id_layer`, `compression_layer`, and `PreflightConfig`. The features left are `validation`, `streaming` and `tls`.
- **Breaking — Inspector development-time routes (ranvier-inspector):** `/trace/public`, `/trace/internal`, `/events`, `/api/v1/events`, `/debug/*`, `/api/v1/breakpoints*`, `/api/v1/routes*`, `/api/v1/relay`, `/api/v1/metrics*`, `/api/v1/traces`, `/api/v1/traces/diff`, `/inspector/*` and `/quick-view*`, as announced in 0.55. The Inspector serves fifteen routes and no WebSocket. The VS Code extension works with Ranvier up to 0.55.
- **Breaking — Rust API behind those routes (ranvier-inspector):** modules `alert`, `breakpoint`, `payload`, `relay`, `routes` and `schema`; the trace registry (`get_trace_registry`, `ActiveTraceRegistry`, `TraceRecord`, `TraceRegistryConfig`); the `*_debug_control*` functions; and the `Inspector` methods `with_relay_target`, `with_routes`, `with_payload_capture`, `with_trace_registry_config`, `with_alert_dispatcher`, `with_public_projection`, `with_internal_projection` and `with_projection_files_from_env`. The environment variables `RANVIER_INSPECTOR_RELAY_*`, `RANVIER_INSPECTOR_METRICS_INTERVAL_MS`, `RANVIER_TRACE_PUBLIC_PATH` and `RANVIER_TRACE_INTERNAL_PATH` are no longer read.
- **Breaking — `ranvier_core::debug` (`DebugControl`):** an Axon no longer has pause points. `TimelineEvent::NodePaused` stays so that stored timelines can be read, and is no longer written.
- **Breaking — response fields (ranvier-inspector):** `inspector.state.v1` has no `live` field; `/healthz` has no `relay` object and no `routes.events` or `routes.quick_view`; `/metrics` has no `ranvier_event_buffer_*` and `ranvier_trace_registry_*` series.
- `StartupPolicyCode::InspectorRetentionUnbounded` is no longer reported: there is no trace or event buffer to bound. The code still parses, so an existing acknowledgement stays valid.

### Changed

- **Breaking — an Axon with a store records its executions (ranvier-runtime):** `Axon::with_persistence_store` was read only by the Inspector, and an execution was recorded only if the Bus held a `PersistenceHandle`; an Axon with nothing but its own store ran its effects without a trace. Now `execute`, `execute_cancellable` and streams record in the Axon's own store. A `PersistenceHandle` on the Bus still takes precedence, so an application that sets both is unchanged.
- **Breaking — guards run before the body (ranvier-http):** a guard rejection now comes before the body is read and parsed, so a request without a credential and with a broken body gets `401` instead of `400`. The body limit of a layer answers `413`, also for a body without `Content-Length`.
- **Breaking — a registered guard (ranvier-http):** `RegisteredGuard` is built with `RegisteredGuard::new(exec)` and `inject`, `extract` and `transform_body` instead of a struct literal, a body transform receives the response head as well, and a guard names its own label and security scheme.
- **Breaking — `IdempotencyGuard`:** only a `2xx` response is remembered, with its status and content type, and a key counts within one method, path and authenticated subject. Before, a stored failure was replayed as a `200`, and the same key could return another route's or another user's response.
- **Breaking — query values are percent-decoded (ranvier-http):** `QueryParams` returned `a%20b` where it now returns `a b`. Remove your own decoding.
- **Breaking — fault detail (ranvier-http):** a route without a typed body answers a fault as the typed ones do: a release build returns a generic `500` without the error text. Use a `*_with_error` route to map errors.
- **Breaking — `rerun_step` no longer needs an input (ranvier-runtime, ranvier-inspector):** `OperatorAction::RerunStep { input }` is an `Option<Value>`. Without one, the step runs again with the input recorded when it started; before, an operator had to copy that value out of the journal. Requests that carry `input` are unchanged.
- The log event of a faulted transition has its own tracing target, `ranvier_runtime::fault` (ranvier-runtime). An application whose faults are ordinary answers, such as a refused HTTP request, can turn it off with `ranvier_runtime::fault=off` and keep the runtime's other errors.
- `AuthGuard` sends `WWW-Authenticate: Bearer` only where a bearer header is accepted.
- An OpenAPI operation requires a security scheme only if the document defines it (ranvier-openapi).
- **Breaking — the Inspector runs on hyper and tower (ranvier-inspector):** Axum is no longer a dependency. In the public API of the `auth` and `approval` modules `axum::http::StatusCode` and `HeaderMap` are now those of `http` 1.x, and an error is `(http::StatusCode, serde_json::Value)` instead of `(StatusCode, axum::Json<Value>)`. Routes, status codes and JSON bodies are unchanged. The plain-text message of a malformed JSON body (400, 413, 415, 422) no longer names the path of the wrong field in front of serde's message, and access to `/api/v1/open` is checked before its query string.

### Fixed

- **An execution whose last step has a recorded result can end (ranvier-runtime).** If the process stopped between the last result and the terminal event, or an operator recorded that result with `record_ran`, every later execution of the trace was refused with `BlockedBeforeEffect { operation: Terminal }`, and the only way out was to give it up as a fault. Now it runs no step and records the end from the stored result. A trace that already has its terminal event, or ends with a recorded fault, is refused as before.
- **Node latency and stalls count from the first poll (ranvier-inspector):** `InspectorLayer` restarted a node's clock whenever its future was polled again, so an async node that waited showed only its last poll in `ranvier_node_latency_ms`, and a node that waited past the threshold might not be reported as stalled. A node's time is now measured from its first poll to its end.
- **Compensated nodes in telemetry (ranvier-runtime):** when a fault leads to compensation, the failed node's span now records `ranvier.outcome_kind`, so it counts as an error in the metrics, and its timeline exit event carries its duration instead of `0`.

---

## [0.55.0] — 2026-12-23

### Deprecated

Notices only: nothing below changes in 0.55 and no `#[deprecated]` attribute was added. Everything in this list is removed in 0.56, the next minor release (`VERSION_POLICY` deprecation window for notices from 0.55 on). Items announced in 0.53 keep their longer window. Streaming (`StreamingAxon`, `post_sse*`) and SSE are not deprecated.

- **Guards other than `AuthGuard` and `IdempotencyGuard` (ranvier-guard):** in 0.56 `ranvier-http` accepts tower layers around the whole service, and cross-cutting request handling moves there.

  | Guard | Use in 0.56 |
  |---|---|
  | `CorsGuard` | `tower_http::cors::CorsLayer` |
  | `CompressionGuard` | `tower_http::compression::CompressionLayer` |
  | `DecompressionGuard` | `tower_http::decompression::RequestDecompressionLayer` |
  | `RequestSizeLimitGuard` | `tower_http::limit::RequestBodyLimitLayer` |
  | `RequestIdGuard` | `tower_http::request_id::SetRequestIdLayer` and `PropagateRequestIdLayer` |
  | `SecurityHeadersGuard` | `tower_http::set_header::SetResponseHeaderLayer`, one per header |
  | `AccessLogGuard` | `tower_http::trace::TraceLayer` |
  | `TimeoutGuard` | `HttpIngress::timeout_layer`, which stays: it cancels cooperatively, so a stopped Axon still reports its durability. `tower_http`'s `TimeoutLayer` drops the running Axon without that report |
  | `RedirectGuard` | `tower_http::services::Redirect` or application code |
  | `ConditionalRequestGuard` | none for dynamic responses; `tower_http::services::ServeDir` for files |
  | `ContentTypeGuard` | none; typed JSON routes already reject a malformed body |
  | `IpFilterGuard` | none; filter at the proxy or in an application layer |
  | `RateLimitGuard`, `DistributedRateLimitGuard` | none; limit at the proxy or in an application layer |

- **`ranvier-guard` crate:** the two remaining guards move to `ranvier_http::guard`; 0.55 is the crate's last line. `ranvier::guard` of the facade keeps its name and then points there.
- **`ranvier-std` crate:** removed without a replacement, with the facade's `std` feature and `ranvier::std`. Write the step as an ordinary `Transition`.
- **`ranvier-http` surfaces:** HTTP/3 (`http3` feature), `htmx`, `askama` templates, `multer` multipart, WebSocket sessions (`HttpIngress::ws`), pagination (`PageParams`, `Paginated`), and `request_id_layer` / `compression_layer`. Static file and SPA serving (`serve_dir`, `serve_assets`, `serve_spa_shell`, `spa_fallback` and their options) is replaced by a fallback tower service such as `tower_http::services::ServeDir`.
- **Inspector development-time routes (ranvier-inspector):** `/trace/public`, `/trace/internal`, `/events` and `/api/v1/events`, `/debug/*`, `/api/v1/breakpoints*`, `/api/v1/routes*`, `/api/v1/relay`, `/api/v1/metrics*`, `/api/v1/traces`, `/api/v1/traces/diff`, `/inspector/*` and `/quick-view*`. These stay: `/healthz`, `/schematic`, `/metrics`, `/api/v1/state/:trace_id` (and `/resume`), `/api/v1/open`, `/api/v1/diagnosis/:trace_id`, `/api/v1/actions/:trace_id`, `/api/v1/approvals` (and approve/reject), `/api/v1/stalls`, `/api/v1/dlq`, `/api/v1/traces/stored` and `/api/v1/lineage/:trace_id`.
- **Rust API behind those routes (ranvier-inspector):** modules `alert`, `breakpoint`, `payload`, `relay`, `routes` and `schema`; the trace registry (`get_trace_registry`, `ActiveTraceRegistry`, `TraceRecord`, `TraceRegistryConfig`, ...); the `*_debug_control*` functions; and the `Inspector` methods `with_relay_target`, `with_routes`, `with_payload_capture`, `with_trace_registry_config`, `with_alert_dispatcher`, `with_public_projection`, `with_internal_projection` and `with_projection_files_from_env`. `AlertDispatcher` was never called by the Inspector; alert on the metrics of `ranvier-observe` instead. `inspector.state.v1` loses its `live` field, and `/metrics` loses the series that describe the removed buffers.
- **`ranvier_core::debug` (`DebugControl`):** its only callers are the removed `/debug/*` and breakpoint routes.
- **Axum types in `ranvier-inspector`'s public API:** the Inspector moves from Axum to hyper and tower; `axum::http` and `axum::Json` types become `http` types.
- **VS Code extension:** it depends on the removed Inspector routes and supports Ranvier up to 0.55.

### Added
- **Shared approval stores (ranvier-inspector, ranvier-runtime):** `approval::ApprovalStore` decides where pending operator-action requests are kept; `Inspector::with_approval_store` sets it. The in-memory `ApprovalQueue` stays the default. ranvier-runtime adds `PostgresApprovalStore` (table `{prefix}_approvals`, `ensure_schema()`) and `RedisApprovalStore` (one key per request plus a sorted index): requests survive a restart and are shared by every Inspector instance on the same store, and approval checks and removes a request atomically (one transaction, one script), so it is applied once. `approval::approval_store_contract` checks a custom store.

### Changed
- **Breaking — `chrono` replaced by `time` (ranvier-core, ranvier-audit, ranvier-compliance, ranvier-runtime):** chrono is unmaintained (RUSTSEC-2026-0543). Public timestamps are `ranvier_core::timestamp::Timestamp` (`time::OffsetDateTime` in UTC) and dates `timestamp::Date` (`time::Date`); `ranvier_core::timestamp` re-exports `time` and provides `now()`, `today()`, `parse_rfc3339`, `format_rfc3339`, `parse_date`, `unix_millis` and serde helpers. Affected fields: `Schematic::generated_at`, `StaticManifest::generated_at`, the `InterventionEvent` timestamps, `AuditEvent::timestamp`, `AuditQuery::time_range`, `RetentionPolicy::max_age` (`time::Duration`), and the compliance request/result timestamps. The serialized form is unchanged (RFC 3339 in UTC with `Z` and 0, 3, 6 or 9 fractional digits, as chrono wrote it), so stored Schematics, audit logs and their Merkle hashes stay valid. The audit PostgreSQL sink binds `time` values (sqlx feature `time` instead of `chrono`). chrono is no longer in the dependency graph, and the `deny.toml` exception is removed.
- **Breaking — dependency majors in public APIs:** `redis` 1.x (the Redis stores take a `redis::aio::ConnectionManager` and `redis_connection_config()` returns a 1.x `ConnectionManagerConfig`; build your manager with redis 1.x), `validator` 0.21 for `ranvier-http`'s `validation` feature (derive `Validate` with validator 0.21). Internal majors: `tokio-tungstenite` 0.30, `rcgen` 0.14, `tower-http` 0.7, `reqwest` 0.13, `sha2` 0.11; dev and bench: `criterion` 0.8, `jsonwebtoken` 12. Semver-compatible dependencies were refreshed within MSRV 1.93. Held back by MSRV 1.93: `parking_lot` 0.13 (needs 1.95), `sqlx` 0.9 (1.94), `sea-orm` 2 (1.94, docs examples only).
- `approval::ApprovalError` is `#[non_exhaustive]` and gained `StoreUnavailable` (`approval_store_unavailable`, 503). `PendingApproval` is serializable both ways; on approval the Inspector rebuilds the request from it (`to_request`) and applies the rerun-safe steps configured at that time.

---

## [0.54.0] — 2026-12-14

### Changed
- **Breaking — the shared Inspector token is refused in production (ranvier-inspector):** a Production-profile Inspector needs principal credentials (`with_principal_credential`, or `RANVIER_INSPECTOR_PRINCIPALS_FILE` read by `with_bearer_token_from_env`); without them it refuses to start (legacy path) or reports `INSPECTOR_AUTH_MISSING` (typed startup policy), and a request authenticated with the shared token gets 401 `shared_token_refused`. Development keeps accepting the shared token. Migrate each user, agent and proxy to its own credential before upgrading a production Inspector.
- **Breaking — `Intervention` and `InterventionEvent` gained fields/variants (ranvier-runtime, ranvier-core):** struct literals of `Intervention` must add `operator` (or `None`); exhaustive matches on `InterventionEvent` must handle `OperatorAction`; `ranvier_inspector::auth::Authenticated::Principal` has an `agent` field. PostgreSQL stores need one `ensure_schema()` call with 0.54, which adds the nullable `interventions.operator` column (existing rows stay valid; a 0.53 binary ignores the column). Until then the store refuses with a message naming the column.
- **Breaking — workflow version separate from the Schematic format (ranvier-core, ranvier-runtime):** `Axon::with_version` now sets the new field `Schematic::workflow_version` instead of overwriting `schema_version`, which stays the document format (`"2.0"`). Exported Schematics stay readable by the CLI, Inspector, Studio and the VSCode extension whatever version string is used. Traces and migrations use `Schematic::effective_version()` (the workflow version, or the format version when none is set), so traces recorded by earlier builds keep matching. Code that builds `Schematic` with a struct literal must add the field (or use `..Default::default()`).
- **Stable node ids (ranvier-runtime):** node ids are derived from the circuit name, the node's position and its role (a version 8 UUID from FNV-1a 128) instead of a random UUID per builder call. The same graph built by another process or deployment has the same ids, so `MigrationStrategy` `node_mapping` keys and intervention targets written against an exported Schematic match stored traces.
- **`CompleteOnOldVersion` is an explicit drain signal (ranvier-runtime):** the new version stops before any event with `execution.resumption.complete_on_old_version` (`old_version`, `current_version`) and leaves the trace for a deployment of the old version. Previously it was refused as `execution.resumption.unsupported_migration`.

### Added
- **Inspector principal credentials (ranvier-inspector):** `Inspector::with_principal_credential(principal, role, token)` and `RANVIER_INSPECTOR_PRINCIPALS_FILE` bind each bearer token to a principal and its highest `CredentialRole`. A request may claim `X-Ranvier-Role` up to that role (higher: 403 `role_exceeds_credential`; none: the credential's role), and the Inspector sets `X-Ranvier-Principal` after removing any client-sent value. An invalid credential file fails closed. `/healthz` reports `shared_token` and `principal_credentials`.

- **Operator actions (O3, ranvier-runtime, ranvier-inspector):** the persistence runbook's five reconciliation procedures as actions (`record_ran`, `rerun_step`, `give_up`, `complete`, `record_compensation`). `plan_operator_action` checks an action against the trace's state and builds an `OperatorBatch` (events, intervention, completion); `PersistenceStore::apply_operator_batch` writes it atomically on the expected revision (one transaction on PostgreSQL, one compare-and-set on Redis, one lock in memory). The default implementation returns `OperatorBatchUnsupported`, so custom stores keep compiling.
- **Inspector action and approval routes:** `POST /api/v1/actions/:trace_id` (dry run, request, or apply), `GET /api/v1/approvals`, `POST /api/v1/approvals/:id/approve` (with the request hash) and `/reject`. Writes need a principal credential; actions that need approval are single-use requests bound to the trace, revision, action hash and an expiry (15 minutes, `with_approval_ttl`). The requester cannot approve; `with_agent_credential` credentials can only request. `StateInspector::act` and `force_resume_as` are new trait methods with defaults.
- **`Inspector::with_ops_surface`:** serves the operations routes (open list, diagnosis, actions, approvals) in production, where they were not mounted before; startup is refused without principal credentials. Other internal routes stay hidden.
- **Audit of operator actions:** `InterventionEvent::OperatorAction` (requester, approver, revision, reason); `Intervention::operator` records who saved an intervention, and the runtime audits an applied intervention with it instead of `"System"`.


### Fixed
- **`replay_and_recover` uses the executor's checkpoint (ranvier-runtime):** mappers receive the latest non-`Enter` event at or before an operator's resume step, with its `Next`/`Branch`/`Jump` wrapper removed, as `Axon::execute` passes it. Previously they received the last event's payload as stored, so a mapper could pass the replay check and fail on resume.

---

## [0.53.0] — 2026-12-13

### Deprecated
- **`ranvier-test` and `ranvier-compliance`:** no longer developed; removal follows the deprecation window (two minor releases and at least 90 days). Use `ranvier-runtime` `AxonTestKit` with ordinary `#[tokio::test]` tests, and a dedicated data-protection library.
- **Experimental modules (ranvier-runtime, ranvier-core):** `llm`, `cluster` and `distributed` (runtime) and `cluster` (core), and the `ExecutionMode::Singleton` mode with `Axon::with_execution_mode` that depends on them. No provider for the cluster lock ships in the workspace. Call LLM clients from an ordinary `Transition`, and use your platform's lock or leader-election service directly. `ranvier-guard`'s distributed rate limiter is not affected.

### Added
- **Facade persistence features (ranvier):** `persistence-postgres` and `persistence-redis` forward to `ranvier-runtime`, so the PostgreSQL and Redis stores are reachable through the `ranvier` dependency alone.
- **`ranvier-observe` is published, facade feature `otlp` (ranvier, ranvier-observe):** the OTLP adapter is now a published crate, reachable as `ranvier::observe` with `features = ["otlp"]`. It adds `workflow::OtelTraceContext` and `workflow::WorkflowMetricsLayer` (below). Without the feature the facade's dependency graph is unchanged.
- **Workflow span attributes (ranvier-runtime):** the `Circuit` span carries `ranvier.schematic.version`, `ranvier.resumed`, `ranvier.resume.from_step` and `ranvier.persistence.report` (`recorded`, `unconfirmed`, `blocked_before_effect`, `not_requested`, `unpersisted`); `Node` spans carry `ranvier.step` and `ranvier.compensation`, and saga rollback handlers now run inside a `Node` span with `ranvier.compensation = true`. Payload values are never attributes.
- **Trace context across runs (ranvier-runtime):** `TraceContextProvider` and the Bus resource `TraceContextHandle`. With a handle on the Bus, each run records its W3C `traceparent` in its `Enter` event (`{"input": …, "traceparent": …}` for a step-0 run, `{"traceparent": …}` for a continued run), and a continued run passes the earlier runs' traceparents to `link_previous`. `ranvier-observe`'s `OtelTraceContext` turns them into span links. Without a handle nothing new is written. Readers look `Enter` payload keys up by name, so 0.52 continues traces written by 0.53; the store format version is unchanged.
- **Metric events (ranvier-runtime, ranvier-observe):** the runtime emits `tracing` events with target `ranvier.metrics` (`trace_context::METRIC_EVENT_TARGET`) when an effect's result write is unconfirmed (`ranvier.effect.unconfirmed`: `circuit`, `node`) and when an execution ends with an unconfirmed or blocking persistence write (`ranvier.persistence.write.unconfirmed`: `operation`, `boundary`). `WorkflowMetricsLayer` counts them on any OpenTelemetry `Meter`. Trace ids are never metric attributes.

- **Open-workflow list (ranvier-runtime):** `PersistenceStore::list_open(OpenTraceQuery) -> OpenTracePage` returns traces that are not completed, in trace-id order, with `circuit`, `older_than_ms`, `limit` (default 50, at most 500) and `cursor`. Each `OpenTraceSummary` carries the last event time, the revision and an `OpenReason` (`open`, `pending_intent`, `terminal_without_completion`, `invalid`). The method has a default that returns `ListOpenUnsupported`, so custom stores keep compiling; the in-memory, PostgreSQL (state-table query plus one load per candidate) and Redis (key SCAN plus one read per trace, cost proportional to the key count) stores implement it, and the runtime's wrapper forwards it.
- **Diagnosis (ranvier-runtime):** `diagnosis::diagnose(&PersistedTrace, &Schematic, &DiagnosisOptions) -> Diagnosis` (`ranvier.diagnosis.v1`): per-step state and effect (`applied`, `not_applied`, `unknown`), the stop cause (`interrupted`, `fault`, `cancelled`, `none`) and read-only next actions (`confirm_external`, `rerun_trace`, `complete`, `review_fault`, `investigate`). Labels come from the current Schematic by step number; another schematic version gives no labels. The fault payload is included only on request, and an application can declare steps safe to run again (`rerun_safe`), which changes only the recommendation. A regression test diagnoses the six stored incidents of the DIAG-CMP-01 experiment and matches its answer key.
- **Inspector endpoints (ranvier-inspector, ranvier-runtime):** `GET /api/v1/open` (`inspector.open.v1`, this Inspector's circuit) and `GET /api/v1/diagnosis/:trace_id`, with the same access rule as the state endpoint (operator or above). `StateInspector` gains `list_open` and `diagnose` with defaults, and the Axon implements both. `Inspector::with_diagnosis_fault_payload` (off by default; sensitive keys masked when on) and `Inspector::with_rerun_safe_steps`. New `StateQueryError::ListUnsupported` (`open_list_unsupported`, 501).
- **Open-workflow gauge (ranvier-observe):** `workflow::OpenTraceMonitor` pages through `list_open` on an interval (default 60 s, at most 5,000 traces per scan) and reports `ranvier.workflow.open` (`circuit`, `reason`).

### Changed
- **`Circuit` span starts earlier (ranvier-runtime):** the span now opens before the trace is loaded and the `Enter` event is written, and closes after the `ExecutionReport` is decided. Executions blocked before any effect (lost acknowledgement, pending intent, input mismatch, completed trace) therefore produce a `Circuit` span; previously they produced none. Span names and existing attributes are unchanged.

---

## [0.52.0] — 2026-12-01

### Changed
- **Example frontends on SvelteKit 3 (examples only, no crate change):** `examples/reference-fullstack-admin/frontend` and `examples/experimental/fullstack-demo/frontend` move to `@sveltejs/kit` 3.4 and `adapter-auto` 9: configuration lives in `vite.config.ts` (no `svelte.config.js`), `$lib` imports become `#lib` subpath imports, and the `cookie@0.7.2` override is gone (kit 3 uses cookie 2). This clears the four SvelteKit 2 advisories that had no 2.x fix; `npm audit` reports 0 for both.
- **Breaking — Schematic source metadata, schema version 2.0 (ranvier-core, ranvier-macros, ranvier-runtime):** `Node.source_location` is removed. A node now has `definition_source` (where the transition is defined: the function annotated with `#[transition]`/`#[streaming_transition]`, `None` for manual transitions and structural nodes) and `attachment_source` (the builder call site such as `.then(...)`, which is what `source_location` used to hold). There is no alias: tools must pick the field they mean and must not treat `attachment_source` as a definition. `Transition` and `StreamingTransition` gain a defaulted `definition_source()` method, so manual implementations still compile. `SCHEMA_VERSION` is `"2.0"`; readers still compare only the major, so `1.x` documents (and documents without `schema_version`, now read as legacy `1.0`) are rejected by `is_supported_schema_version`, the CLI and the VSCode extension instead of being read with their locations silently dropped. The same field is the default circuit version recorded in persisted traces: an Axon that does not call `with_version` now records `"2.0"`, so an unfinished trace persisted by 0.51 with the default `"1.0"` fails to resume with `execution.resumption.version_mismatch_failed`. Code that builds `Node` with a struct literal must replace `source_location` with the two fields.
- **Durable streaming under a configured store (ranvier-runtime, ranvier-http):** a stream initializer after a prefix that ends in `Next` now runs under a configured `PersistenceHandle` instead of being rejected. The whole stream is journaled as one effect of the stream node: an `Intent` (payload: prefix output) is acknowledged before the initializer runs; after the consumption terminal, a `Result` (`StreamCompleted`, `StreamTimedOut`, `StreamCancelled`, `StreamInitFailed`, `StreamInitCancelled`, `StreamAbandoned`; payload: terminal kind and item count, never the items), the `Terminal` and the optional completion are recorded. The prefix no longer writes its own `Terminal` in that case. Streams are never replayed: a stream dropped before EOF leaves its `Intent` open and a later invocation of the trace is blocked with `PendingIntent`.
- **SSE (ranvier-http):** the end record is written before `[DONE]`; an unacknowledged end record produces a `stream_durability_unconfirmed` error frame instead of `[DONE]`. A client disconnect records the stream as abandoned.
- **Compensation marker keys, version 2 (ranvier-runtime):** with an execution-trace store, a compensation marker is keyed by the `event_sequence` of its acknowledged `external-compensation` intent. Without a trace store, the key uses the fault step and kind. Every text field is framed by its byte length, so two compensations in the same trace, circuit and fault kind, or contexts that differ only in where `:` falls, no longer share a marker. Version 1 markers (`trace:circuit:fault_kind`) are neither read nor migrated: they are ignored.
- **Breaking — typed resume uses the stored checkpoint (ranvier-runtime):** when a persisted trace is continued, the resumed step's input is its stored checkpoint. Caller input no longer replaces it, even when the shapes match. A checkpoint that is missing or does not decode as the step's input type returns `BlockedBeforeEffect { operation: RecoveryPayload }` instead of an `execution.resumption.payload_error` emission. The first `Enter` event of a trace now records the caller input as `{"input": …}`. Continuing a trace with a different input, or one without a recorded input, returns `BlockedBeforeEffect { operation: ResumeInput }` before any event is written. To correct a stored value, use a manual intervention with `payload_override`. A trace that recorded only its entry marker restarts from the beginning. A registered version migration skips the input check, and `ResumeFromStart` still restarts with the caller input.
- **Breaking — interventions are bound to a revision (ranvier-runtime):** an `Intervention` now carries `expected_event_sequence`, the trace's event count when the jump was decided. `save_intervention` accepts it only when that equals the current event count, the trace has no terminal event and is not completed, and no other intervention is bound to that revision; `Axon::force_resume` binds the current count itself. The executor applies only the intervention bound to the current revision, so a jump runs once: previously the latest intervention was applied again every time the trace was loaded, re-running steps after a jump. The PostgreSQL interventions table gains an `expected_event_sequence` column and a unique key; `ensure_schema` refuses an interventions table created by an earlier build (no prior data is migrated).
- **Concurrent writers (ranvier-runtime):** every built-in store write is conditional on the trace's revision. A losing write leaves the trace unchanged and returns a `PersistenceConflict` (inside `anyhow::Error`) instead of an untyped error. Writes are never retried automatically. The PostgreSQL and single-node Redis adapters provide this across processes; `InMemoryPersistenceStore` within one process.
- **Timeout during an effect is unconfirmed (ranvier-runtime):** when `then_with_timeout` expires after the effect's intent was acknowledged, the effect may have run and its result is unrecorded. The execution now reports `Unconfirmed { operation: Result, effect: MayHaveRun }` and stops like a lost result acknowledgement: no DLQ delivery, Saga rollback, external compensation or terminal event. A timeout before the intent is acknowledged still blocks before the effect. Previously the timeout was handled like a business fault.
- **Cleanup budget for every execution (ranvier-runtime):** the bounded cleanup window that streaming supervision used now applies to ordinary executions when a `CleanupBudget` is in the Bus, with or without the `streaming` feature.
- **Fix — resuming at a timeout or retry step (ranvier-runtime):** steps added with `then_with_timeout` or `then_with_retry` now honour manual jumps and resumption like `then`. Previously, continuing a persisted trace at such a step ran the earlier steps again, repeating their effects, and a jump to such a step was not applied.
- **Breaking — store format check at startup (ranvier-runtime):** the PostgreSQL and Redis trace stores record the store format once (`{prefix}_format` table, `{prefix}:format` key). `PostgresPersistenceStore::ensure_schema()` and the new `RedisPersistenceStore::ensure_schema()` refuse, without writing anything, a store whose marker names another format or that holds version 1 data (rows in `{prefix}_state/_events/_interventions`; Redis keys `{prefix}:{trace_id}` while the store has no marker), and record the marker on a new store. Without `ensure_schema()`, each store instance runs the same check before its first operation; PostgreSQL then requires the marker. Version 1 data is not supported and not migrated: start on a new or emptied store. Previously only a trace whose ID also existed in the version 1 namespace was refused, and that lookup ran on every operation. Supported servers: PostgreSQL 16 or later, single-node Redis 7.4 or later.
- **Breaking — no legacy decoding (ranvier-runtime):** a stored trace without `format_version`, or an event without `event_type`, no longer decodes (it used to decode as version 1 / `LegacyUnknown` and be refused later); execution is still blocked before any effect, now as `BlockedBeforeEffect { operation: Load }`.
- **Redis compensation marker TTL (ranvier-runtime):** `RedisCompensationIdempotencyStore` applies the TTL in the same `SET … NX EX` command that creates the marker, so a marker can no longer be left without its configured expiry.
- **Supervised SSE routes (ranvier-http):** `post_sse` and `post_sse_typed` run the stream's prefix, initializer, producer and Saga cleanup under one `StreamSupervisor` per ingress (capacity `managed_task_capacity`). A client disconnect or an item that fails to encode now cancels the stream, and a stream that fails after it started now runs its prefix compensation (previously that compensation did not run). `[DONE]` is sent only when the source ended normally, no cleanup is incomplete and the end record is not unconfirmed; otherwise the stream ends with an error frame, including the new `stream_cleanup_incomplete` and `stream_settlement_timeout` codes. A stream whose compensation did not finish, or whose durability write was not acknowledged, is held for recovery review and keeps its custody slot; when the slots are full, new streams are refused before any request callback with `503` and `stream_recovery_capacity_exhausted`. The `Out` type parameter of both methods gains `Serialize + DeserializeOwned` bounds, which `then_stream` already requires.
- **Breaking — drain report (ranvier-http):** graceful shutdown and `RawIngressService::drain_tasks` also close stream admission and wait for running streams to the same deadline. `HttpTaskDrainReport` gains `streams_retained` and `streams_unsettled`; code that builds it with a struct literal must set them.
- **Supervised stream records (ranvier-runtime):** a supervised stream that ends because its consumer went away (`CancellationReason::ClientDisconnected`) is journaled as `StreamAbandoned` with the number of items taken from the source, like the SSE adapter's abandoned streams.
- **Breaking — execution returns a report (ranvier-runtime, ranvier-test):** `Axon::execute`, `Axon::execute_simple` and `AxonTestKit::run` return `ExecutionReport<Outcome<Out, E>>` instead of `Outcome<Out, E>`, and `TestAxon::run` returns `(ExecutionReport<Outcome<Out, E>>, Bus)`. The report says what the trace store acknowledged: `Unpersisted`, `NotRequested`, `Recorded` and `Unconfirmed { operation, .. }` carry the `result`; `BlockedBeforeEffect { operation, .. }` has none, because required persistence stopped the run before the next effect. There is deliberately no conversion to `Outcome`. Match the report instead; without a configured store, the outcome arrives as `Unpersisted { result, .. }`. `ExecutionReport::map_result` transforms the result and keeps the durability information. The public helper `persist_execution_event` now returns `StoreConfirmation` instead of `()`.
- **Breaking — Inspector relay configuration is validated (ranvier-inspector):** `Inspector::with_relay_target`, `RelayConfig::new` and `RelayState::new` return `Result<_, RelayConfigError>` (`InvalidEnvironment`, `InvalidTarget`, `InvalidBudget`, `ClientBuild`). Previously an invalid setting fell back to a default. Handle or propagate the error at startup.
- **Breaking — streaming execution returns a report (ranvier-runtime):** `StreamingAxon` gains the prefix output type: `StreamingAxon<In, Out, Item, E, Res>` (was `<In, Item, E, Res>`). `StreamingAxon::execute` returns `StreamInitializationReport<Out, ObservedStream<Item>, E>` instead of `Result<Pin<Box<dyn Stream>>, StreamingAxonError<E>>`, with the variants `Ready { prefix, value }`, `Rejected { prefix }` (the prefix ended without `Next`), `Failed` and `Cancelled`; `execute_cancellable` is new. `collect_into_vec` returns a `CollectedStreamingAxon` whose `execute` yields `StreamInitializationReport<Out, StreamConsumptionReport<Item>, E>` instead of an `Axon<In, Vec<Item>, String, Res>`; it can no longer be chained as an ordinary Axon. Code that names the type adds the prefix output type (usually `_`), and code that matched `Ok(stream)`/`Err(StreamingAxonError::…)` matches the report variants.
- **Breaking — SSE route generics (ranvier-http):** because of the extra `StreamingAxon` parameter, `post_sse` takes `<Out, Item, E>` (was `<Item, E>`) and `post_sse_typed` takes `<T, Out, Item, E>` (was `<T, Item, E>`). Calls without a turbofish are unaffected; with one, add a `_`, for example `post_sse_typed::<ChatRequest, _, _, _>`.
- **Breaking — `TestAxon::run_stream` (ranvier-test):** takes `<In, Out, Item, E, Res>` (was four parameters) and returns `StreamInitializationReport<Out, StreamConsumptionReport<Item>, E>` instead of `Result<Vec<Item>, StreamingAxonError<E>>`. Match `Ready { value, .. }` to reach the items.
- **Breaking — stored record fields (ranvier-runtime):** `PersistenceEnvelope` gains `event_sequence: u64` and `event_type: PersistenceEventType`, and `PersistedTrace` gains `format_version: u16`. Code that builds them with a struct literal (for example a custom `PersistenceStore` or test fixture) must set them.
- **Breaking — `FileAuditSink` auto traits (ranvier-audit):** the sink now serializes its file operations with an internal `tokio::sync::Mutex`, so it no longer implements `UnwindSafe` or `RefUnwindSafe`. Code that moves it into `std::panic::catch_unwind` must wrap it in `AssertUnwindSafe`.
- **Breaking — generated transition symbols (ranvier-macros):** for a function `greet`, `#[transition]` now generates a doc-hidden zero-sized type `__ranvier_transition_greet` (`#[streaming_transition]`: `__ranvier_stream_transition_greet`) and a value `greet` of that type with the function's visibility. The type derives `Clone` only (0.51 also derived `Default`). In 0.51 the generated struct itself was named `greet` and the body was kept as a renamed function `__ranvier_fn_greet`; neither exists now. `.then(greet)` and `.then_stream(greet)` are unchanged, but code that names `greet` as a type (`Arc<greet>`, `impl … for greet`, `greet::default()`) or calls `__ranvier_fn_greet` no longer compiles: use the value, or move the logic into a plain function that the annotated one calls. Node labels are still the source function name. See `docs/02_api_spec/macro_contract.md` section 4 in the workspace.
- **Breaking — transition attributes and signatures are validated (ranvier-macros):** `res = Type` is replaced by `resources = Type`, which is accepted only when there is no resource parameter. `#[transition]` no longer accepts `x` and `y` (diagram coordinates belong to tools). Unknown, malformed or repeated attribute keys, which 0.51 mostly ignored or let the last value win, are compile errors. `#[streaming_transition]`, which ignored every key except `res`, rejects `bus_allow`, `bus_deny` and `schema` because it cannot honour them yet. Function attributes other than `doc`, `cfg`, `cfg_attr` and the lint attributes (`allow`, `warn`, `deny`, `forbid`, `expect`) are rejected; 0.51 copied them onto the renamed function, so for example `#[tracing::instrument]` or `#[inline]` on a transition must be removed. Signatures outside the accepted parameter-role matrix are compile errors: non-`async`, `const`, `unsafe`, `extern` or generic functions, receivers, more than three parameters, duplicate or out-of-order roles, `&Bus` or owned `Bus` instead of `&mut Bus`, and a return type that is missing or not `Outcome<T, E>` (streaming: not a `Result` of a stream), where 0.51 fell back to `anyhow::Error` (streaming: `String`).
- **Breaking — the Bus parameter type is resolved (ranvier-macros):** a `#[transition]`/`#[streaming_transition]` parameter takes the Bus role when its type is `&mut` of a type named `Bus`, as before, but the generated binding now uses the type as written (`let bus: &mut Bus = bus;`). The compiler therefore checks that it is Ranvier's `Bus`: a parameter whose `Bus` is not in scope (it compiled in 0.51 because the written type was dropped) or names another type called `Bus` is now a compile error. Import `ranvier_core::Bus` (it is in every prelude). An import used only in transition signatures is no longer reported unused.
- **Fix — one-line transition bodies (ranvier-macros):** a body written on one line (`{ Outcome::Next(x) }`) expanded to `{ { … } }` and raised `unused_braces` in the user's crate, failing builds that deny warnings. The body's statements are now emitted directly.
- **Breaking — typed state query (ranvier-inspector, ranvier-runtime):** `StateInspector::get_state` returns `Result<StateSnapshot, StateQueryError>` instead of `Option<Value>`, and `GET /api/v1/state/:trace_id` answers with `{"kind":"inspector.state.v1","trace_id","revision","reconciliation","live","trace"}`. `revision` is the stored event count, the value an intervention binds to (`expected_event_sequence`); `reconciliation` is the `PersistedTrace::reconciliation()` class (`open`, `pending_intent`, `terminal_without_completion`, `completed` with `completion`, `completed_without_terminal`, `invalid`); `live` is the live debugger registration (`running`, `paused`, `not_registered`); `trace` is the stored trace as before. Failures are no longer folded into 404 or a `null` body: `trace_not_found` (404), `state_query_not_configured` (503), `state_store_unavailable` (503) and `state_invalid` (500), with body `{"kind":"inspector.state.error.v1","error","trace_id"}` and the internal reason only in the log. `StateSnapshot`, `StateReconciliation`, `StateCompletion` and `StateQueryError` are new and non-exhaustive. Error bodies also carry `live`, which needs no store; `live` can be `pause_requested` (a pause or step accepted, not yet taken at a node). Custom `StateInspector` implementations must return the new types.
- **Breaking — path parameters are percent-decoded (ranvier-http):** `PathParams` values (and `BusHttpExt::path_param`) are now decoded: `/items/a%3Ab` gives `id = "a:b"`. Matching still uses the raw segments, so an encoded `/` stays inside its parameter. A segment that is not valid percent-encoded UTF-8 is kept as it arrived. A segment whose decoded value would contain `/`, a backslash or NUL, or be `.` or `..`, is also kept as it arrived. Previously the raw text was passed on, so a relay that re-encoded a parameter double-encoded it (Studio Server sent `%253A` for a trace id with `:`). Code that decoded parameters itself must stop doing so, or `%2525` becomes `%`.
- **One trace id for observers (ranvier-runtime, ranvier-inspector):** every `Circuit` span carries the execution's trace id as `ranvier.trace_id`: the `PersistenceTraceId` when the caller set one, otherwise the invocation id (`<bus id>:<uuid>`). The Inspector's trace list shows that id instead of generating one, so a listed trace can be queried (`inspector.state.v1`) and debugged; each execution keeps its own record, so nested, concurrent or retried executions with the same id no longer overwrite or finish each other's record. With the `inspector` feature, a `DebugControl` in the Bus is registered with the Inspector under that id for the duration of the execution, only if no control is registered there yet, and only that registration is removed at the end (`register_debug_control_if_absent`, `unregister_debug_control_if_same`, `DebugControl::same_as` are new). The id is now a span field for every subscriber (logs, OpenTelemetry): do not use personal data as a `PersistenceTraceId`.
- **Breaking — interventions bind the caller's revision (ranvier-inspector, ranvier-runtime):** `StateInspector::force_resume` takes `expected_revision: Option<u64>` and returns `Result<u64, InterventionError>` (the bound revision) instead of `Result<(), String>`. `POST /api/v1/state/:trace_id/resume` accepts `expected_revision` (the `revision` read from `inspector.state.v1`); the intervention is bound to it and refused with 409 `stale_revision` if the trace has moved on, so a caller whose reply was lost can check `trace.interventions` for its revision instead of resubmitting. Success answers `{"kind":"inspector.intervention.v1","trace_id","target_node","expected_event_sequence"}`; failures answer `inspector.intervention.error.v1` with `trace_not_found` (404), `state_query_not_configured`/`state_store_unavailable` (503), `stale_revision`, `trace_finished`, `intervention_exists` or `concurrent_update` (409) instead of a 400 with the error text. `InterventionError` is new and non-exhaustive.
- **Breaking — Production Inspector requires a role (ranvier-inspector):** with the Production profile every role-checked route (`/schematic`, `/trace/public` and, where exposed, the internal routes) requires a valid `X-Ranvier-Role` (`viewer`, `operator`, `admin`) in addition to the bearer token, whatever `RANVIER_AUTH_ENFORCE` / `with_auth_enforcement` say; the health and startup policy reports show `role_header_enforced: true`. Clients of a Production Inspector (VSCode, Studio Server relay, custom tools) must send the header. `/metrics` and `/healthz` still need only the bearer token. The role is chosen by the client and not bound to the token, so it is not an authorization boundary. Per-trace tenant ownership is not part of 0.52.
- **Fix — Redis stores fail closed during an outage (ranvier-runtime):** the redis crate's `ConnectionManager` holds commands while it reconnects, without applying its timeouts to that wait, so an execution on `RedisPersistenceStore` or `RedisCompensationIdempotencyStore` blocked for the whole Redis outage instead of failing closed. Every operation of the built-in Redis stores is now limited to `REDIS_OPERATION_TIMEOUT` (10 s): a timed-out read blocks the execution before its effect (`BlockedBeforeEffect`), a timed-out write is handled like a lost acknowledgement (`Unconfirmed`). `connect` also uses `redis_connection_config()` (connect 2 s, response 5 s, 2 reconnect retries); it is public so that managers built for `with_prefix` can use the same bounds.
- **Fix — `AuditLog` is `Clone` (ranvier-audit):** `AuditLog<S>` implements `Clone` for any sink (the sink is shared through its `Arc`), so the documented `.then(AuditLog::new(..))` compiles; `Axon::then` requires `Clone`.
- **Transition metadata forwarding (ranvier-core):** `Arc<T>` and `Traced<T>` now forward every `Transition` metadata method to the wrapped transition: `label()`, `description()`, `position()`, `bus_access_policy()`, `input_schema()` and `definition_source()`. In 0.51 the default `label()` of the wrapper produced a type-name fragment such as `greet>` and `description()` was always `None`, and `Traced<T>` also dropped the wrapped transition's Bus policy and input schema (`Arc<T>` dropped `position()`). A shared or traced transition now keeps its name, Bus capability and schema in the Schematic.
- **Per-crate changelogs:** the `CHANGELOG.md` shipped in the `ranvier`, `ranvier-core`, `ranvier-http`, `ranvier-macros`, `ranvier-runtime`, `ranvier-std`, `ranvier-inspector` and `ranvier-openapi` packages now only points to this file. Their earlier content (a single 0.10.0 entry with broken formatting) is removed; this file is the only changelog.

### Added
- **Breaking:** `PersistenceOperation::ResumeInput` (ranvier-runtime).
- `PersistenceConflict` and `PersistenceConflictKind` (ranvier-runtime).
- `StoreFormatError` and `RedisPersistenceStore::ensure_schema()` (ranvier-runtime).
- `CleanupBudget`: an upper bound on the time one execution spends in Saga rollback, external compensation and cancellation cleanup (ranvier-runtime).
- `PersistedTrace::reconciliation()` and `TraceReconciliation`: read-only classification of a stored trace for operator reconciliation (ranvier-runtime).
- **Breaking:** `Intervention::expected_event_sequence: u64`. Code that builds `Intervention` with a struct literal must set it (ranvier-runtime).
- `StreamDurability`, `ObservedStream::durability()`, `ObservedStream::abandon()` and `StreamConsumptionReport::durability` (ranvier-runtime).
- **Breaking:** `CompensationContext::intent_sequence: Option<u64>`, the journal identity of the compensation, for use as a provider idempotency key. Code that builds `CompensationContext` with a struct literal must set it (ranvier-runtime).
- `Axon::execute_owned_child` and `execute_owned_child_cancellable` (streaming feature): run a nested Axon with its own resources inside a supervised stream. The stream keeps the child's resources and compensation handlers in custody until its compensation is settled. Outside a supervised stream nothing runs (`execution.owned_child_requires_supervisor`) (ranvier-runtime).
- `StreamReportHandle::release_settled_until`: release a supervised stream's custody when nothing needs reconciliation, and `StreamReportHandle::stream_end_durability` (ranvier-runtime).
- `StreamRecoveryHandle` and `StreamReportHandle::recovery_handle`: the recovery operations of a supervised stream without its typed report (ranvier-runtime).
- `StreamReportHandle::reconcile_next_local_compensation_until` also undoes compensation retained by an owned nested child, with that child's resources and handlers, in LIFO order (ranvier-runtime).
- `HttpIngress::on_stream_retained` and `RetainedStream`: receive SSE streams held for recovery review (ranvier-http).
- `validate_schematic_json`, `SchematicValidationError` (non-exhaustive; `class()` gives a stable string) and `MAX_SCHEMATIC_BYTES` (1 MiB): boundary validation for Schematic documents read from outside the process. Checks size, JSON shape including known node and edge kinds, `schema_version` major, duplicate node ids, finite `f32` positions and dangling edges, including inside `Subgraph` nodes; there is no node or edge count limit. A minor schema version may add optional fields only; a new node or edge kind needs a new major. A shared corpus (`core/tests/fixtures/schematic-corpus/`) pins the same verdicts for the CLI, the VSCode extension and Studio Server (ranvier-core).

### Removed
- **Breaking:** `PersistenceOperation::UnsupportedEffect`. Configured-store streaming no longer reports it.
- **Breaking:** `PersistenceOperation::CancellationCursor`, which the runtime never reported (ranvier-runtime).
- **Breaking:** `PersistenceEventType::LegacyUnknown` and `impl Default for PersistenceEventType` (ranvier-runtime).
- **Breaking:** the `ResourceRequirement` marker trait, including its prelude re-export (ranvier-core), and `#[derive(ResourceRequirement)]` (ranvier-macros). `Transition::Resources` is now bounded by `Send + Sync + 'static` only. Delete `impl ResourceRequirement for …` blocks, `derive(ResourceRequirement)` attributes and the imports; no replacement is needed.
- **Breaking:** the `#[route]` attribute and `ranvier_router!` macros (ranvier-macros). Register routes with the `Ranvier::http()` builder methods.
- **Breaking:** `StreamingAxonError` (ranvier-runtime). Streaming execution reports its outcome through `StreamInitializationReport` (see Changed).

### Fixed
- **Lost resume while pausing (ranvier-core):** `DebugControl::wait()` published `Paused` before registering as a waiter, so a `resume()` or `step()` in between was lost and the execution stayed paused while the state said `Running`. It now registers first. `DebugControl::pause_requested()` is new.
- **Stricter `schema_version` parsing (ranvier-core):** `is_supported_schema_version` trims ASCII whitespace only and accepts only 1–9 ASCII digits per component, so `+2.0`, a minor too large for `u64` or Unicode whitespace around the version are now unsupported, the same as in the TypeScript consumers.
- **Branch edges point at the branch node (ranvier-runtime):** `Axon::branch` wrote an edge whose `to` was the branch id rather than the id of the Synapse node it adds, so every schematic with a branch had a dangling edge. The edge now targets the node; the branch id stays in `EdgeType::Branch`.
- **Compensation nodes carry their metadata (ranvier-runtime):** the primary node added by `then_compensated` now records the transition's `input_schema`, and the compensation nodes added by `then_compensated` and `compensate_with` record the compensation transition's `input_schema` and Bus capability, like `then`, retries, timeouts and parallel branches already did. Compensation nodes can therefore appear in the Inspector's Bus capability view, and `ranvier schematic diff` reports the added fields once when comparing against a Schematic exported by 0.51.
- **Actionable error for `#[transition(schema)]` without the feature (ranvier-core):** without the `schema` feature, the expansion now fails with one error that names the feature to enable (`ranvier/schema`, or `ranvier-core/schema` for a direct dependency) instead of an unresolved `schemars` path (`E0433`).

### Not included
- Streaming children bound under a parent stream's custody, and the bounded recovery store with expiry and abandonment records, were never connected to a production path and are removed. Held SSE streams stay in memory until they are released or the process exits; after a restart, use the trace store and the reconciliation runbook. Nothing is replayed automatically.

---

## [0.51.1] — 2026-11 (`release/0.51`)

### Summary

**`ranvier-runtime` 0.51.1 — persistence patch for the 0.51 line.**
Published from the `release/0.51` branch (tag `v0.51.1`); only `ranvier-runtime` was republished.
The full entry and the list of issues that the patch does not fix are in the
[0.51.1 CHANGELOG](https://github.com/ranvier-rs/ranvier/blob/v0.51.1/docs/CHANGELOG.md) and
[0.51.x KNOWN_ISSUES](https://github.com/ranvier-rs/ranvier/blob/v0.51.1/docs/KNOWN_ISSUES.md).

### Fixed
- **Terminal and `Compensated` events were lost on PostgreSQL (ranvier-runtime):** execution-level events are now written after the highest step already stored for the trace instead of `start_step + 1`.
- **Resume used a serialization-failure placeholder as state (ranvier-runtime):** a bare JSON `null` payload is no longer used as resume state.

---

## [0.51.0] — 2026-06

### Summary

**Ranvier 0.51.0 — Production Readiness Hardening.**
Publishes the M401-M408 backend productization track: release contract convergence, typed failure semantics, operational policy hardening, truthful release gates, curated example support tiers, runtime boundary cleanup, and reproducible readiness evidence.

### Added
- **Release gate bundle:** Added a reproducible local release gate that checks recursive submodule state, capability registry version drift, `cargo check --workspace`, publishable crate clippy with `-D warnings`, CLI check/test, and Studio Server check/test.
- **Panic-surface classification:** Added a production panic-surface gate with an explicit allowlist for narrow impossible-by-construction builder states.
- **Readiness evidence:** Added production readiness evidence covering runtime, HTTP, audit, CLI, Studio Server, docs/web, and 1.0-entry go/no-go criteria.

### Changed
- **Version contract:** Promoted the workspace release line to 0.51.0 and aligned local dogfooding consumers with the same Ranvier crate contract.
- **Runtime boundary:** Kept runtime audit intervention logging behind the core audit logger port so operational audit adapters stay outside the runtime core dependency set.
- **Example support:** Classified examples into support tiers and updated CLI templates to target the latest published stable Ranvier line by default.

### Fixed
- **Reference Todo API auth:** CRUD routes now require a verified Bearer token, inject JWT claims through Bus, and fail explicitly when auth context is missing or invalid.
- **Reference Todo API panic paths:** Replaced official reference app `Mutex::lock().unwrap()` and response serialization `unwrap()` paths with recoverable `Outcome::Fault` errors.
- **Release metadata drift:** Aligned README, version policy, capability registry, status docs, and web mirrors with the 0.51.0 release line.

---

## [0.50.0] — 2026-04 (candidate)

### Summary

**Ranvier 0.50.0 candidate — Request Validation Board.**
Adds opt-in server-side DTO validation for typed JSON ingress without changing the parse-only `Json<T>` extractor or existing schema-only typed route helpers.

### Added
- **Validated typed JSON routes (ranvier-http, M389-M392):** Added the `validation` feature, `ValidatedJson<T>`, and `post_validated_json_out` / `put_validated_json_out` / `patch_validated_json_out` helpers for stable 422 field-error responses before transition execution.
- **Facade feature (ranvier-kit):** Added `validation` as a facade feature that enables `ranvier-http/validation` for application crates using the top-level `ranvier` crate.
- **OpenAPI demo validation sample:** Updated `openapi-demo` to derive `validator::Validate` and keep schema constraints visible for Orval/Zod consumers.

### Changed
- **Typed route compatibility:** Kept `post_typed_json_out` and `Json<T>` parse-only even when the validation feature is enabled, so Cargo feature unification does not silently tighten existing routes.
- **Validation ordering:** Guard execution and response extractors remain before semantic validation, while validated routes return field-level 422 errors before idempotency/cacheable transition execution.
- **Version metadata:** Bumped the workspace candidate line to 0.50.0 and synchronized example/catalog/status metadata while preserving v0.44.0 as the latest published crates.io baseline.

### Documentation
- Added runtime validation guidance to `ranvier-http` docs and DTO constraint propagation guidance for OpenAPI, Orval, and Zod in the OpenAPI extension docs.
- Archived M389-M392 completion evidence with exact validation commands and remaining release/publish boundaries.

---

## [0.44.0] — 2026-04

### Summary

**Ranvier 0.44.0 — Inspectable HTTP Surface Sprint.**
Makes HTTP route/guard intent more inspectable, aligns OpenAPI generation with runtime guard metadata, promotes canonical realtime reference examples for WebSocket/SSE operability, and closes the static-asset follow-up by evidence instead of expanding the surface prematurely.

### Added
- **Route/guard introspection (ranvier-http, M385):** `HttpRouteDescriptor` now carries effective guard metadata in execution order via `HttpGuardDescriptor` / `HttpGuardScope`, including global, group, and per-route scope plus optional security-scheme hints.
- **Guard-aware OpenAPI metadata (ranvier-openapi, M386):** OpenAPI operations now emit `x-ranvier.guards` metadata and automatically attach `security` requirements only when route descriptors explicitly advertise a supported scheme hint such as `bearerAuth`.
- **Canonical realtime release smoke (examples + scripts, M387):** Added board-owned realtime smoke coverage using `reference-chat-server` for WebSocket and `streaming-demo` for SSE, with reproducible operability evidence.

### Changed
- **OpenAPI parity examples (M386):** `openapi-demo` now acts as the primary generator/spec reference, `admin-crud-demo` remains the authenticated docs sanity check, and `request-governance-demo` is documented as the runtime `ProblemDetail` reference rather than an OpenAPI surface.
- **Realtime reference examples (M387):** `reference-chat-server` request wiring and `streaming-demo` health/readiness/graceful-shutdown surfaces were hardened so the examples match the recommended production boundary patterns.
- **Static asset boundary decision (M388):** Kept file-backed static delivery as the explicit `ranvier-http` edge surface and deferred richer hybrid mount abstractions because the existing policy set already covers the validated use cases.

### Fixed
- **OpenAPI auth hinting (M386):** `AuthGuard` no longer implies bearer auth by name alone; OpenAPI security output now follows the guard integration's explicit `security_scheme_hint`.
- **SSE response extraction (M387):** Successful SSE responses now run guard response extractors, preserving metadata such as request IDs on realtime endpoints.

### Documentation
- **Milestone closure evidence (M385-M388):** Added completion evidence and updated milestone references for guard visibility, OpenAPI parity, realtime operability, and hybrid/static deferment.

---

## [0.37.0] — 2026-03

### Summary

**Ranvier 0.37.0 — StreamingTransition Sprint.**
Introduces the StreamingTransition trait for producing item streams instead of single Outcome values. StreamingAxon runtime type, SSE HTTP endpoints (post_sse/post_sse_typed), stream timeouts (init/idle/total), ranvier-test streaming support, and CLI modernization.

### Added
- **StreamingTransition trait (ranvier-core, M306, feature: `streaming`):** New trait `StreamingTransition<From>` with `run_stream()` returning `Pin<Box<dyn Stream<Item>>>`. `StreamEvent<T>` protocol enum (Data/Error/Done), `StreamTimeoutConfig` (init/idle/total), `StreamError` struct. `NodeKind::StreamingTransition` variant in Schematic with `item_type` and `terminal` fields.
- **StreamingAxon runtime (ranvier-runtime, M307, feature: `streaming`):** `StreamingAxon<In, Item, E, Res>` type wrapping an Axon prefix + StreamingTransition terminal step. `Axon::then_stream()` and `then_stream_with_timeout()` terminal builder methods. `StreamingAxonError<E>` enum (PipelineFault, UnexpectedOutcome, StreamInitError, Timeout). `TimeoutStream` wrapper enforcing init/idle/total timeouts. `collect_into_vec()` collapses stream to `Axon<In, Vec<Item>, String, Res>`.
- **SSE HTTP endpoints (ranvier-http, M307, feature: `streaming`):** `post_sse(path, streaming_axon)` and `post_sse_typed::<T>(path, streaming_axon)` methods on HttpIngress. SSE frame format: `data: {json}\n\n` per item + `data: [DONE]\n\n` sentinel. Backpressure via bounded mpsc channel (default 64 items). Client disconnect detection.
- **streaming-demo example (M308):** LLM chat streaming demo with `ChatRequest -> ClassifyIntent -> SynthesizeStream` SSE pipeline + batch JSON comparison endpoint.
- **ranvier-test streaming (M308, feature: `streaming`):** `TestAxon::run_stream()` method, `assert_stream_items!` macro for count and content assertions.
- **Cookbook streaming patterns guide (docs, M308):** EN/KO guide covering StreamingTransition, StreamingAxon, SSE endpoints, timeouts, testing, feature flags.

### Changed
- **CLI modernization (M308):** Fullstack template updated to `Axon::typed` + `post_typed` + `bus_injector` pattern. Added `NodeKind::StreamingTransition` and `TimelineEvent::NodeTimeout` match arms.
- **CLI version:** 0.5.0 -> 0.6.0, ranvier-core dependency 0.30 -> 0.37.
- **Examples catalog:** 63 -> 64 entries (streaming-demo added).
- **Web documentation:** 104 pages indexed (was 102), 9889 words (was 9687).

---

## [0.36.0] — 2026-03

### Summary

**Ranvier 0.36.0 — API Discovery & Documentation Sprint.**
OpenAPI auto-schema extraction from `post_typed()` via schemars, path parameter auto-documentation, htmx Bus integration, pre-compressed static file serving, Range request support, 6 Cookbook practical guides (EN/KO), and DD-4 StreamingTransition architecture draft.

### Added
- **OpenAPI auto-schema extraction (ranvier-openapi, M296):** `post_typed::<T>()` / `put_typed()` / `patch_typed()` now capture `T: schemars::JsonSchema` request body schema automatically. Generates `requestBody` with `application/json` media type in OpenAPI spec.
- **OpenAPI path parameter auto-documentation (ranvier-openapi, M296):** Route paths with `:param` segments (e.g., `/api/orders/:id`) are automatically converted to OpenAPI `{param}` format with `PathParameter` objects (type: string, required: true).
- **OpenAPI response schema manual registration (ranvier-openapi, M296):** `DocumentedRoute` builder with `.response::<T>(status, description)` for annotating response types via schemars.
- **htmx Bus integration (ranvier-http, M297, feature: `htmx`):** `HxRequest`, `HxTarget`, `HxTrigger`, `HxCurrentUrl`, `HxBoosted` types auto-injected into Bus from htmx request headers. `HttpIngress::htmx_support()` registration method. Response headers (`HX-Redirect`, `HX-Refresh`, `HX-Retarget`) via `ResponseBusExtractor`.
- **Pre-compressed static file serving (ranvier-http, M297):** `serve_precompressed()` builder — prioritizes `.br` (Brotli) → `.gz` (Gzip) → original file with correct `Content-Encoding` header. Transparent to clients with `Accept-Encoding` negotiation.
- **Range request support (ranvier-http, M297):** `enable_range_requests()` builder — `Accept-Ranges: bytes` header, `Range: bytes=X-Y` parsing, 206 Partial Content responses with `Content-Range` header. Supports single-range requests for media streaming.
- **Cookbook guides (docs, M298):** 6 practical pattern guides (EN/KO = 12 files):
  - Guard Patterns — global/per-route, `guards![]`, custom Guard, auth patterns
  - HttpIngress Patterns — post vs post_typed, path params, bus_injector, serve_dir
  - Bus Patterns — access methods, newtype safety, DB pool sharing, testing
  - Saga Compensation — then_compensated, LIFO order, retry, PostgresPersistenceStore
  - LLM Pipeline — LlmTransition, parallel tools, PII filtering, conversation history
  - DB Migration — sqlx-cli/refinery setup, Ranvier tables, Docker Compose, CI/CD
- **DD-4 StreamingTransition Architecture draft (docs/discussion, M298):** Design decision document analyzing Option A (StreamingTransition trait — recommended), Option B (Outcome::Stream variant), Option C (HttpIngress SSE-only). Covers Schematic representation, Bus integration models, error handling strategies. Implementation target: v0.37.0.

### Changed
- **`openapi-demo` example:** Updated to demonstrate auto-schema extraction from `post_typed()` and path parameter documentation.
- **`docs-manifest.json`:** New "Cookbook" category with 6 entries between Guides and Integration.
- **Web documentation:** 100 pages indexed (was 88), 9311 words (was 5029).

---

## [0.35.0] — 2026-03

### Summary

**Ranvier 0.35.0 — Pipeline-First Middleware Sprint.**
New `ranvier-guard` crate (12th workspace crate) with 15 Guard Transition nodes that fully replace Tower middleware. `HttpIngress::guard()` API with automatic Bus↔HTTP wiring, per-route `guards![]` macro composition, and `GuardIntegration` trait for custom Guard registration.

### Added
- **`ranvier-guard` crate (new, M292):** Dedicated crate for Guard Transition nodes extracted from `ranvier-std`. Guards are `Transition<T, T>` nodes that intercept requests via Bus read/write, either passing through or faulting with typed rejections.
- **`GuardIntegration` trait + `HttpIngress::guard()` (ranvier-http, M292):** Infrastructure for registering Guards with automatic HTTP→Bus injection (BusInjector), Bus→HTTP response extraction (ResponseExtractor), and response body transformation (ResponseBodyTransformFn). OPTIONS preflight auto-handling when CorsGuard is registered.
- **5 existing Guards migrated (M292):** `CorsGuard`, `AccessLogGuard`, `SecurityHeadersGuard`, `IpFilterGuard`, `RateLimitGuard` — moved from `ranvier-std` to `ranvier-guard` with full GuardIntegration impls.
- **4 core new Guards (M293) — Tower complete replacement gate:**
  - `CompressionGuard`: Accept-Encoding negotiation (gzip/brotli/identity), writes `CompressionConfig` to Bus, ingress applies gzip compression via `ResponseBodyTransformFn`
  - `RequestSizeLimitGuard`: Content-Length validation (413 Payload Too Large), convenience constructors `max_2mb()` / `max_10mb()`
  - `RequestIdGuard`: X-Request-Id generation (UUID v4) or propagation, writes `RequestId` to Bus
  - `AuthGuard`: Bearer token / API key / custom validator authentication with `subtle::ConstantTimeEq` timing-safe comparison, `IamPolicy` enforcement (RequireRole/RequirePermission/Custom)
- **3 additional Guards (M294):**
  - `ContentTypeGuard`: Content-Type media type validation (415 Unsupported Media Type), `json()` / `form()` / `accept()` constructors
  - `TimeoutGuard`: Pipeline execution deadline, writes `TimeoutDeadline` to Bus, ingress enforces via `tokio::time::timeout()` (408 Request Timeout)
  - `IdempotencyGuard`: Duplicate request prevention with `IdempotencyCache` (Arc-shared TTL HashMap), cache hit skips circuit and returns cached response body
- **Per-route Guard API (ranvier-http, M294):** `get_with_guards()`, `post_with_guards()`, `put_with_guards()`, `delete_with_guards()`, `patch_with_guards()` methods with save/restore pattern for combining global + per-route Guards.
- **`guards![]` macro (ranvier-http, M294):** Convenience macro calling `GuardIntegration::register()` on each guard expression.
- **3 Tier 3 Guards (M295, feature-gated: `advanced`):**
  - `DecompressionGuard`: Gzip request body decompression via flate2
  - `ConditionalRequestGuard`: If-None-Match / If-Modified-Since → 304 Not Modified (RFC 7232)
  - `RedirectGuard`: 301/302 redirect rule matching with Location header
- **Example: `guard-integration-demo` (M292-M294):** Demonstrates all 12 default Guards (7 global + 3 per-route) with `guards![]` macro usage.

### Changed
- **Crate count:** 11 → 12 workspace crates (`ranvier-guard` added).
- **`ranvier-std`:** Guard nodes remain for backwards compatibility but `ranvier-guard` is the canonical location.
- **`ranvier` facade crate:** Re-exports `ranvier-guard` prelude.
- **Publish order:** T3 tier now includes `ranvier-guard` between `ranvier-std` and `ranvier-http`.

---

## [0.34.0] — 2026-03

### Summary

**Ranvier 0.34.0 — Developer Experience Sprint.**
Closure-based inline Transitions (`then_fn()`), typed HTTP body injection (`post_typed()`), Askama template rendering, static file serving enhancements (304/MIME/immutable cache), pipeline error context auto-injection, new `ranvier-test` utility crate.

### Added
- **`ClosureTransition<F>` + `Axon::then_fn()` (ranvier-runtime):** Lightweight closure wrapper implementing the `Transition` trait. Sync closures `Fn(In, &mut Bus) -> Outcome<Out, E>` can be chained with `then_fn("label", closure)` alongside traditional `#[transition]` macro steps. Eliminates boilerplate for simple data transformations.
- **`Axon::typed::<In, E>()` (ranvier-runtime):** Convenience constructor for pipelines with a typed input, creating `Axon<In, In, E>`. Pairs with `post_typed()` for end-to-end type-safe HTTP request handling.
- **`HttpIngress::post_typed::<T>()` / `put_typed()` / `patch_typed()` (ranvier-http):** Type-safe JSON body deserialization — request body auto-parsed as `T: DeserializeOwned` and passed as Axon input. Returns 400 Bad Request on parse failure.
- **`TemplateResponse<T>` (ranvier-http, feature-gated: `askama`):** Askama template wrapper implementing `IntoResponse`. Renders templates to `text/html` with 500 error fallback.
- **Static file serving enhancements (ranvier-http):**
  - `guess_mime()` expanded with 8 types: `.avif`, `.webp`, `.webm`, `.mp4`, `.map`, `.ts`, `.tsx`, `.yaml`
  - `directory_index("index.html")` — automatic index file serving on directory paths
  - 304 Not Modified — `If-None-Match` vs ETag comparison
  - `immutable_cache()` — hashed filename detection (`name.HASH.ext`) with 1-year immutable Cache-Control
- **`TransitionErrorContext` (ranvier-core):** Struct auto-injected into Bus on pipeline fault, capturing `pipeline_name`, `transition_name`, `step_index`. `tracing::error!` with structured fields on every fault.
- **`ranvier-test` crate (new):** Test utilities for Ranvier pipelines.
  - `TestBus::new().with(val)` — fluent Bus builder for test data injection
  - `TestAxon::run(axon, input, res, bus)` — single-call pipeline execution returning `(Outcome, Bus)`
  - `assert_outcome_ok!()` / `assert_outcome_err!()` — typed Outcome assertion macros
- **Example: `closure-transition-demo`** — Mixed closure + macro Transition pipeline with `post_typed()` usage.

### Changed
- **`reference-ecommerce-order` example:** `inventory_circuit()` converted from `#[transition]` macro to `then_fn()` closure, demonstrating ergonomic improvement.

---

## [0.33.0] — 2026-03

### Summary

**Ranvier 0.33.0 — Developer Confidence Sprint.**
Outcome variant dedicated example, Bus access pattern guide, `then_with_timeout()` resilience method, service call demo (HTTP client as Transition), production readiness checklist, v1.0 stabilization criteria draft, ranvier-runtime README overhaul.

### Added
- **`then_with_timeout()` (ranvier-runtime):** Axon-level execution time limit using `tokio::time::timeout`. Returns `Outcome::Fault` with user-provided error factory on timeout. `TimelineEvent::NodeTimeout` variant for observability. Complements existing `then_with_retry()`.
- **`TimelineEvent::NodeTimeout` (ranvier-core):** New timeline event variant capturing node_id, timeout_ms, and timestamp when a transition exceeds the configured duration.
- **Example: `outcome-variants-demo`** — Demonstrates all 5 Outcome variants (Next, Fault, Branch, Jump, Emit) with a ticket processing domain. Tier A canonical example.
- **Example: `resilience-patterns-demo`** — Demonstrates `then_with_retry()` with exponential backoff and `then_with_timeout()` with success/timeout scenarios. Combined pipeline with both resilience methods.
- **Example: `service-call-demo`** — HTTP client (reqwest) wrapped as a Transition with Outcome-based error mapping: 2xx → Next, 4xx → Branch, 5xx/network → Fault. Integration with `then_with_timeout()`.
- **Guide: `bus_access_patterns.md`** — Decision tree for Bus method selection (require/read/get/try_require), comparison table, anti-patterns.
- **Guide: `production_readiness_checklist.md`** — 7-category pre-deployment checklist (auth, security, observability, resilience, data, deployment, CI/CD) with 24+ items and GitHub Actions YAML template.
- **Discussion: `246_v1_stabilization_criteria.md`** — v1.0 stabilization criteria draft covering API compatibility, test coverage, production validation, community, and infrastructure targets.

### Changed
- **ranvier-runtime README.md** — Complete rewrite with Axon builder usage, resilience method reference, persistence store comparison table, and example links.
- **`state-persistence-demo`** — Added PostgresPersistenceStore production usage note in module docs.
- **`examples/README.md`** — Added `auth-transition`, `auth-tower-integration`, `resilience-patterns-demo`, `service-call-demo` to Tier B.

---

## [0.32.0] — 2026-03

### Summary

**Ranvier 0.32.0 — Security Hardening Sprint.**
SQL injection prevention, timing-attack-safe token comparison, XOR deprecation/feature-gate, RFC 6265 cookie parsing, `Sensitive<T>` release-mode redaction, Bus panic elimination, JWT secret enforcement in examples, studio-server JWT validation + CORS restriction, web security headers, privacy policy, SECURITY.md guide.

### Added
- **`SECURITY.md` — Comprehensive security guide** covering auth patterns, secret management, CORS, security headers, `Sensitive<T>` usage, Bus access policies, OWASP Top 10 mapping, and vulnerability reporting process.
- **CookieJar RFC 6265 compliance (ranvier-http):** Cookie name validation (`is_valid_cookie_name`), quoted-value handling (`unquote_cookie_value`), percent-decoding (`percent_decode_cookie`), `tracing::warn` for invalid cookie names. 6 new tests.
- **Studio-server JWT validation:** `jsonwebtoken` crate integration, `Claims` struct with `sub`/`role`, signature verification when `RANVIER_JWT_SECRET` is set, fallback to header-based role when not configured.
- **Studio-server CORS restriction:** `build_cors_layer()` replaces `CorsLayer::permissive()`, reads `RANVIER_CORS_ORIGINS` env var, defaults to localhost dev ports.
- **Web `_headers` file:** HSTS, X-Content-Type-Options, X-Frame-Options, Referrer-Policy, Permissions-Policy, Content-Security-Policy for Cloudflare Pages.
- **Web privacy policy pages:** EN/KO bilingual `/privacy` and KO-only `/ko/privacy` with GA data collection disclosure, cookie table, GDPR legal basis, data retention, user rights.
- **Examples README security notice:** Banner directing users to SECURITY.md before production deployment.

### Changed
- **`Sensitive<T>` serialization (ranvier-compliance):** Release builds serialize `"[REDACTED]"` instead of actual value; debug builds retain full serialization for development.
- **Bus policy violations no longer panic (ranvier-core):** `read()`, `read_mut()`, `has()`, `remove()` now use `tracing::error!` and return `None`/`false` instead of panicking. 2 new tests.
- **JWT secrets in examples:** 3 examples (`auth-jwt-role-demo`, `reference-todo-api`, `reference-ecommerce-order`) changed from hardcoded `const` to `LazyLock<String>` reading `JWT_SECRET` env var. `auth-tower-integration` removed `"default-secret-key"` fallback.
- **Web `svelte.config.js`:** `precompress: true`, `strict: true` for production hardening.
- **Web GA anonymize_ip:** Added `anonymize_ip: true` to gtag config.
- **Web footer:** Privacy policy links added to EN and KO pages.

### Security (Breaking Changes)
- **`XorEncryption` deprecated and feature-gated (ranvier-compliance):** Now behind `#[cfg(feature = "xor-demo")]` with `#[deprecated]` warning. Use AES-256-GCM (`aes-gcm` crate) for production encryption.
- **SQL injection prevention (ranvier-audit):** `PostgresAuditSink` validates table names with `[a-zA-Z_][a-zA-Z0-9_]{0,62}` regex at construction time.
- **Timing-attack-safe token comparison (ranvier-inspector):** `BearerAuth` uses `subtle::ConstantTimeEq` instead of `==` for bearer token validation.
- **Environment-aware error responses (ranvier-http):** `outcome_to_response()` uses `cfg!(debug_assertions)` — debug builds include `Debug` output, release builds return generic `"Internal server error"` JSON.

---

## [0.31.0] — 2026-03

### Summary

**Ranvier 0.31.0 — Framework philosophy formalized.**
"Opinionated Core, Flexible Edges" principle documentation, Transition vs Tower authentication examples, integration guides (Tower/actix/Axum), comprehensive auth comparison.

### Added
- **PHILOSOPHY.md** — "Opinionated Core, Flexible Edges" framework design principle (EN/KO)
  - Core Paradigm, Decision Framework, Decision Tree (6 sections)
  - Code examples: Transition-based vs Tower-based auth patterns
- **DESIGN_PRINCIPLES.md** — Architecture decision records (ADR format)
  - DP-1: Paradigm Test (23→10 crate consolidation rationale)
  - DP-2: Tower Separation (Hyper 1.0 native migration rationale)
  - DP-3: Opinionated Core (non-negotiable paradigm enforcement)
- **Examples: Authentication patterns (2 approaches)**
  - `examples/auth-transition/` — Transition/Outcome/Bus-based auth (Ranvier recommended)
    - JWT validation, role-based authorization, Bus context propagation
    - 4 demo scenarios, Schematic visualization, README EN/KO
  - `examples/auth-tower-integration/` — Tower Service layer integration (ecosystem compatibility)
    - Two implementations: AsyncAuthorizeRequest (recommended) + manual Layer/Service (educational)
    - Tower validates → stores in request.extensions → Ranvier handles business logic
    - README EN/KO with trade-offs analysis
- **Guides: `docs/guides/auth-comparison.md`** — Transition vs Tower comparison (EN/KO)
  - 7-feature comparison table (context propagation, Schematic visualization, ecosystem compatibility, testing, etc.)
  - Performance benchmark (both ~1-2μs overhead, negligible)
  - When to use which: Decision tree, migration paths
  - Real-world examples: E-commerce platform (Transition), SaaS migration (Tower)
- **Web: Integration Guides** (`ranvier.rs/guides/integration`)
  - Landing page: "Flexible Edges in Action" (EN/KO)
  - Tower integration guide: Service/Layer patterns, auth example walkthrough (EN/KO)
  - actix-web integration guide: Extractor + Transition patterns, code snippets (EN/KO)
  - Axum integration guide: State sharing, extractor usage, code snippets (EN/KO)

### Changed
- **README.md**: Philosophy section added (links to PHILOSOPHY.md)
- **Web navigation**: "Integration" menu item added (routes to `/guides/integration`)
- **Web code-blocks.ts**: Integration example code blocks (Tower, actix, Axum)
- **Example count**: 61 → 63 examples (added auth-transition, auth-tower-integration)

### Notes
- **No crate code changes**: Documentation and examples only (version bump for API contract formalization)
- **No crates.io publish**: Local workspace version 0.31.0 for Git tag, crate code unchanged from 0.30.0
- **Philosophy documentation as API contract**: PHILOSOPHY.md clarifies when to use Ranvier paradigm vs ecosystem tools

---

## [0.30.0] — 2026-03

### Summary

**Ranvier 0.30.0 — Framework DX completion.**
`Axon::simple()` convenience constructor, HttpIngress rustdoc grouping, `telemetry-otel-demo` example, web manual operations/deployment pages (EN/KO), remaining `unwrap()` → `expect()` conversions.

### Added
- **`Axon::simple::<E>(label)` convenience constructor (M244):** Reduces `Axon::<(), (), String>::new("name")` to `Axon::simple::<String>("name")` for the most common pipeline pattern (no input state, no resources). Method-level generic supports turbofish syntax.
- **HttpIngress rustdoc section headers (M244):** 36 public methods organized into 10 categories (Server Configuration, Policies & Intervention, Lifecycle Hooks, Middleware Layers, Introspection, Static Assets, WebSocket, Health & Readiness, Routing, Execution) via section-header comments.
- **`telemetry-otel-demo` example (M245):** Demonstrates `RanvierConfig` 4-layer loading, `init_logging()`, `TelemetryConfig` OTLP auto-initialization, and `Axon::simple()` convenience constructor.
- **Web manual operations page EN/KO (M246):** Configuration system, health & readiness, request pipeline, structured logging, telemetry & OTLP.
- **Web manual deployment page EN/KO (M246):** Docker multi-stage builds, Kubernetes manifests, environment configuration, health probes.

### Changed
- **Example count:** 60 → 61 examples (added telemetry-otel-demo).
- **`ranvier-http` README:** "Tower-native" → "Hyper 1.0 native" (accuracy fix).
- **Examples README:** Updated to v0.30.0, added `telemetry-otel-demo` to Tier B.

### Fixed
- **11 `debug.rs` `unwrap()` → `expect("debug mutex poisoned")` (M244):** All Mutex lock calls in `DebugControl` now use descriptive panic messages.

---

## [0.29.0] — 2026-03

### Summary

**Ranvier 0.29.0 — Level 4 "Production Ready" entry.**
Prometheus metrics endpoint, OTLP auto-export, AccessLogGuard, PostgresAuditSink, OpenAPI SecurityScheme + ProblemDetail, Docker/K8s deployment templates, operations guide (EN/KO), cross-crate integration tests.

### Added
- **Inspector Prometheus `/metrics` endpoint (M240):** Per-node invocations, errors, error rate, throughput, latency percentiles in Prometheus exposition format. BearerAuth protected.
- **`TelemetryConfig` in RanvierConfig (M240):** `[telemetry]` TOML section with `otlp_endpoint`, `otlp_protocol` (gRPC/HTTP), `service_name`, `sample_ratio`. Automatic TracerProvider initialization when endpoint is set; no-op otherwise.
- **`AccessLogGuard` standard node (M240):** Pass-through Guard Transition that reads `AccessLogRequest` from Bus, applies configurable path redaction, writes `AccessLogEntry` to Bus.
- **`PostgresAuditSink` (M241):** Feature-gated (`postgres`) sqlx-based audit event sink with hash chain integrity, migration SQL, `AuditSink` trait implementation (append/query/apply_retention). Connection pool configuration.
- **PII detection: 4 Korean patterns (M241):** 주민등록번호 (resident number), 사업자등록번호 (business number), 여권번호 (passport), 운전면허번호 (driver's license). Total: 13 PII categories.
- **OpenAPI `SecurityScheme` + `ProblemDetail` (M241):** `with_bearer_auth()` adds bearerAuth SecurityScheme. `with_problem_detail_errors()` adds RFC 7807 ProblemDetail schema and 400/404/500 error responses.
- **Docker multi-stage build template (M242):** 2-stage Dockerfile (rust:1.93 builder → debian:bookworm-slim runtime) with dependency caching, non-root user, HEALTHCHECK.
- **K8s deployment manifests (M242):** Deployment (readiness/liveness/startup probes, Prometheus annotations), Service (ClusterIP), ConfigMap (ranvier.toml), HPA (CPU/memory autoscaling).
- **Operations guide EN/KO (M242):** 8-section guide covering graceful shutdown, health checks, request ID, config loading, structured logging, Inspector observability, Prometheus scraping, OTLP export.
- **`production-operations-demo` example (M240):** Integrated demo combining config, health, metrics, access logging, and telemetry.
- **Cross-crate integration tests (M243):** 9 tests verifying audit×runtime×core, compliance×audit, std×runtime×core, openapi×http×core combinations.

### Changed
- **Compliance tests:** 0 → 25 tests covering Sensitive<T>, PiiDetector, ErasureSink, ClassificationLevel.
- **OpenAPI tests:** 4 → 12 tests covering SecurityScheme, ProblemDetail, multi-route consistency.
- **Inspector tests:** Added Prometheus text format, multi-circuit rendering, latency quantile, help/type line count tests.
- **Example count:** 59 → 60 examples (added production-operations-demo).

---

## [0.28.0] — 2026-03

### Summary

**Ranvier 0.28.0 — Documentation overhaul, example normalization, API quality, CLI template versioning.**
Macro-first Quickstart, comprehensive README rewrite, example learning DAG with Prerequisites/Next Steps, circuit factory inlining, production-path `unwrap()` → `expect()` conversion, and dynamic CLI template versioning.

### Added
- **`ranvier_core::VERSION` constant:** Compile-time crate version access via `env!("CARGO_PKG_VERSION")`. Used by CLI for dynamic template versioning.
- **Error Type Guide:** README table explaining when to use `String` (prototyping), custom enum (production), or `Never` (infallible transitions).
- **Bus Access Guide:** README table documenting `try_require()` (recommended), `read()` (optional), and `require()` (invariant) patterns.
- **Learning DAG:** `hello-world`, `reference-todo-api`, `reference-ecommerce-order` now include Prerequisites and Next Steps for guided learning progression.
- **Crate README expansion:** `ranvier-std` (Guard nodes table), `ranvier-audit` (Key Components), `ranvier-compliance` (Key Components + PII example), `ranvier-openapi` (Key Components + Swagger UI example).

### Changed
- **README.md rewritten:** Updated from v0.18.0/23 crates to v0.28.0/10 crates. Macro-first `#[transition]` Quickstart, "Under the Hood" manual impl section, 54 examples across 4 tiers, Built-in Production Features table.
- **`kit/README.md`:** Quickstart updated to `#[transition]` macro, version references 0.21→0.28, 10-crate architecture table.
- **`reference-todo-api`:** 6 single-transition circuit factory functions removed, inlined into `.route()` calls.
- **`reference-ecommerce-order`:** 3 simple factory functions inlined; `inventory_circuit()` (inline transition) and `order_pipeline_circuit()` (saga) retained.
- **`examples/README.md`:** Updated to v0.28.0, added 5 missing Tier B entries.
- **CLI template versioning (M238):** `ranvier new` Cargo.toml templates now derive crate version from `ranvier_core::VERSION` instead of hardcoded `"0.22"`. Template edition updated `2021` → `2024`, removed unnecessary `async-trait` dependency.

### Fixed
- **12 production-path `unwrap()` → `expect()`:** `runtime/axon.rs` (3: saga compensation registry lock, deserialization), `runtime/llm.rs` (1: prompt template guard), `http/ingress.rs` (6: Response builder), `http/body.rs` (1), `http/http3.rs` (1). All with descriptive panic messages.

---

## [0.27.0] — 2026-03

### Summary

**Ranvier 0.27.0 — Auth/Guard examples, ecosystem replacement coverage, CLI status page restoration.**
Completes the v0.21 crate consolidation (23→10) by providing replacement examples for all 13 removed crates. Adds Guard pipeline and IAM/JWT role-based access control examples, 6 ecosystem integration demos, Web Auth & Security manual pages, and restores CLI status page HTML generation.

### Added
- **Guard demo (M232):** `guard-demo` example showcasing 4 Guard nodes (CorsGuard, RateLimitGuard, SecurityHeadersGuard, IpFilterGuard) composed in an Axon `.then()` chain.
- **Auth JWT role demo (M232):** `auth-jwt-role-demo` example with `IamVerifier` implementation, `IamPolicy::RequireRole`, `Axon::with_iam()` boundary verification, and JWT token issuance.
- **Web Auth category (M233):** Auth & Security manual pages (EN/KO), `auth-security` learning path, example cards for guard-demo/auth-jwt-role/session-pattern.
- **Ecosystem replacement examples (M234):** `graphql-async-graphql-demo`, `grpc-tonic-demo`, `background-jobs-demo`, `distributed-lock-demo`, `db-sqlx-demo`, `typescript-codegen-demo` — covering all remaining gaps from removed crates.
- **CLI status page restoration (M235):** `ranvier status build` and `ranvier status from-schematic` now generate self-contained HTML status pages. Previously stubs since v0.21 crate consolidation.

### Changed
- **Example count:** 51 → 59 workspace examples.
- **CLI version:** 0.1.1 → 0.2.0.
- `multitenancy-demo` doc comments fixed: broken `session-demo` reference → `session-pattern`.

---

## [0.23.0] — 2026-03

### Summary

**Ranvier 0.23.0 — DX expansion: performance benchmarks, reference application, CLI scaffolding, WebSocket/SSE API testing.**
Quantitative performance baselines via criterion micro-benchmarks and Axum/Actix-web comparison servers, a complete multi-file Reference Todo API (CRUD + JWT auth + test collection), interactive CLI project scaffolding with 10 templates and dependency chooser, and WebSocket/SSE endpoint testing in the VSCode API Explorer.

### Added
- **Performance benchmarks (M218):** criterion micro-benchmarks for Axon latency, Bus operations, and Transition chain depth (1/3/10-step). Three Actix-web comparison servers alongside existing Axum servers for fair framework comparison. PowerShell benchmark runner script.
- **Reference Todo API (M219):** Complete multi-file example application with 6 transitions (login, CRUD), JWT auth module, typed error module, `Ranvier::http()` routing, and `.ranvier/collections/todo-crud.json` test collection with 12 requests and capture chaining.
- **CLI interactive scaffolding (M217):** `ranvier new` with `dialoguer`-based interactive template selection (10 templates), dependency chooser (DB: sqlx-postgres/sqlite, sea-orm; Auth: jwt; Observability: otlp, tracing), auto-generated `.ranvier/collections/` and `.env.example`.
- **WebSocket/SSE API testing (M216):** VSCode API Explorer with WebSocket bidirectional message panel (connect/disconnect, auto-reconnect, subprotocol headers, message filtering) and SSE stream panel (event type/data/id, filtering, Last-Event-ID reconnection).

### Changed
- **`bench` crate:** Added to workspace members. Removed stale `ranvier-auth`/`ranvier-guard` dependencies (consolidated in v0.21). Fixed `Infallible` → `ranvier_core::Never` across all scenario servers and benchmarks.

---

## [0.22.0] — 2026-03

### Summary

**Ranvier 0.22.0 — DX ergonomics, audit integrity, compliance depth, standard node library expansion.**
Derive macro for `ResourceRequirement`, Bus convenience API (`provide`/`require`), audit hash-chain integrity verification, compliance classification and PII detection, and 12 new standard library nodes including Bus-injectable guard transitions.

### Added
- **`#[derive(ResourceRequirement)]` (M212):** Proc-macro derive for the `ResourceRequirement` marker trait, eliminating manual `impl` boilerplate for Bus-injectable types.
- **`Bus::provide()` / `Bus::require()` / `Bus::try_require()` (M212):** Ergonomic convenience methods for dependency injection — `require()` panics with a helpful message naming the missing type.
- **`AuditChain` (M213):** Tamper-proof SHA-256 hash chain linking `AuditEvent` records via `prev_hash`. `verify()` detects modification and deletion.
- **`AuditQuery` builder (M213):** Fluent query API filtering by action, actor, target, and time range across any `AuditSink`.
- **`RetentionPolicy` (M213):** `max_age` / `max_count` retention with `ArchiveStrategy` (Delete or Archive callback). Implemented for `InMemoryAuditSink` and `FileAuditSink`.
- **`ClassificationLevel` (M214):** `Public` / `Internal` / `Confidential` / `Restricted` data classification enum for `Sensitive<T>`.
- **`EncryptionHook` trait (M214):** Pluggable encryption abstraction with `NoOpEncryption` and `XorEncryption` implementations.
- **`FieldNamePiiDetector` (M214):** Heuristic PII scanner detecting 9 categories (email, phone, SSN, credit card, name, address, DOB, IP, passport).
- **`ErasureRequest` / `ErasureSink` (M214):** GDPR right-to-erasure abstractions with `InMemoryErasureSink` implementation.
- **Validation nodes (M215):** `RequiredNode<T>`, `RangeValidator<T>`, `PatternValidator`, `SchemaValidator` — input validation as visible circuit transitions.
- **Transformation nodes (M215):** `MapNode`, `FilterTransformNode`, `FlattenNode`, `MergeNode` — data transformation as composable transitions.
- **Guard nodes (M215):** `CorsGuard`, `RateLimitGuard`, `SecurityHeadersGuard`, `IpFilterGuard` — Bus-injectable security guards replacing invisible middleware, visible in Schematic and Inspector Timeline.

### Changed
- **`Sensitive<T>` (M214):** Changed from tuple struct to named fields (`value`, `classification`). `Debug` output now shows classification level (e.g., `[REDACTED:Restricted]`).

---

## [0.21.0] — 2026-03

### Summary

**Ranvier 0.21.0 — Crate consolidation (23 → 10 crates), Hyper 1.0 native HTTP stack.**
Structural diet release: 13 thin-wrapper crates removed, paradigm types absorbed into core, tower/tower-http replaced with direct Hyper 1.0 usage. All removed crate functionality is preserved via external library direct usage with Transition-pattern examples.

### Changed
- **Crate consolidation:** 23 crates → 10 crates. Removed 13 crates that failed the paradigm test ("Does this crate operate on Transition/Outcome/Bus/Schematic?").
- **`ranvier-http` Hyper migration:** Removed `tower`, `tower-http`, `axum` dependencies. Now uses `hyper 1.0` directly with custom `BoxService` type-erasure, `flate2` compression, and `tokio::fs` static file serving.
- **`RanvierService` trait:** Changed from `tower::Service` to `hyper::service::Service` (`&self` call, no `poll_ready`).
- **10-crate publish DAG:** T0: core, macros → T1: audit, compliance, inspector, std → T2: runtime → T3: http → T4: openapi → T5: ranvier.

### Added
- **`ranvier-core::iam` module (M208):** `AuthContext` and `AuthScheme` absorbed from removed `ranvier-auth`. Bus-injectable authentication context.
- **`ranvier-core::tenant` module (M208):** `TenantId`, `TenantExtractor`, `TenantResolver`, `IsolationPolicy` absorbed from removed `ranvier-multitenancy`.
- **`matchit` routing (M210):** URL pattern matching via `matchit` crate (replaces tower/axum router internals).
- **`flate2` compression (M210):** Gzip response compression for static assets (replaces `tower_http::compression`).

### Removed
- **13 crates yanked from crates.io:** `ranvier-auth`, `ranvier-guard`, `ranvier-observe`, `ranvier-multitenancy`, `ranvier-graphql`, `ranvier-grpc`, `ranvier-synapse`, `ranvier-db`, `ranvier-redis`, `ranvier-session`, `ranvier-cluster`, `ranvier-job`, `ranvier-status`.
- **11 example demos removed:** Replaced by Transition-pattern alternatives and ecosystem integration examples.
- **Tower dependency:** `tower`, `tower-http`, `tower-layer`, `tower-service` removed from the dependency tree.

---

## [0.20.0] — 2026-03

### Summary

**Ranvier 0.20.0 — Inspector schema registry, request relay, and schema-aware macros.**
Introduces Inspector-side route discovery (`/api/v1/routes`), JSON Schema extraction (`/api/v1/routes/schema`, `/api/v1/routes/sample`), request relay API (`/api/v1/relay`), `#[transition(schema)]` macro attribute for compile-time schema generation, and `with_relay_target()` builder for Inspector relay configuration.

### Added
- **Schema Registry API:** `/api/v1/routes` endpoint enumerates all registered Axon routes with method, path, and transition metadata. `/api/v1/routes/schema` returns JSON Schema for route input/output types. `/api/v1/routes/sample` generates sample request payloads.
- **Request Relay API:** `/api/v1/relay` proxies requests through the Inspector to any registered route, capturing full circuit trace (timing, node transitions, outcomes) for debugging.
- **`#[transition(schema)]` macro attribute:** Generates `schema_for!(InputType)` under the `schemars` feature gate, enabling automatic JSON Schema extraction for transition input types.
- **`with_relay_target()` builder:** Configures the Inspector relay target URL, allowing Inspector-mediated request forwarding to the application server.

---

## [0.19.0] — 2026-03

### Summary

**Ranvier 0.19.0 — Example ergonomics, new demos, and VSCode DX.**
Introduces `Never` error type for infallible pipelines, 6 new example crates (47 total covering all 23 published crates), full crate README example link coverage, and VSCode code snippets + example commands.

### Added
- **`Never` type (M195):** `ranvier_core::Never` — serializable uninhabited error type replacing `std::convert::Infallible` for Axon pipelines. `InfallibleAxon` type alias updated.
- **New examples (M196–M197):** inspector-demo, audit-demo, compliance-demo, cluster-demo, status-demo, macros-demo. Total: 47 maintained examples.
- **Documentation sync (M198):** All 23 crate READMEs now have Examples sections. Manual docs, examples manifest, and web data fully synchronized.
- **VSCode snippets (M199):** 6 Rust snippets — `rvtransition`, `rv-transition`, `rvroute`, `rvaxon`, `rvbus`, `rvtest`.
- **VSCode example commands (M199):** `ranvier.loadExampleSchematic` and `ranvier.runExample` for browsing and running examples from the command palette.

---

## [0.18.0] — 2026-03

### Summary

**Ranvier 0.18.0 — crates.io release (23 crates).**
All 23 workspace crates published to crates.io at version 0.18.0. Inspector enrichment (v0.19 capability snapshot) landed: per-node metrics, payload capture, conditional breakpoints, and stall detection.

### Added
- **Inspector Metrics (M190–M191):** Sliding-window ring buffer collecting throughput, latency percentiles (p50/p95/p99), and error rate per node. REST query + WebSocket broadcast.
- **Payload Capture & DLQ (M192):** Configurable capture policy (off/hash/full) via `RANVIER_INSPECTOR_CAPTURE_PAYLOADS`. Dead letter queue inspection endpoints.
- **Conditional Breakpoints (M193):** JSON path `field op value` evaluator with CRUD REST API for setting breakpoints on node conditions.
- **Stall Detection (M193):** Threshold-based stall detector (`RANVIER_INSPECTOR_STALL_THRESHOLD_MS`, default 30s) with REST + WebSocket alerts.
- **Release Automation (M188):** `studio-tauri-release.yml` and `vscode-publish.yml` CI workflows.
- **E2E CI (M189):** `e2e-dogfooding.yml` workflow with 5 integration jobs.

---

## [0.17.0] — 2026-03

### Summary

**Ranvier 0.17.0 — VSCode Marketplace publish (v0.0.8), Studio stabilization, web manual guards.**

### Added
- **VSCode v0.0.8 (M184–M185):** Toolbox patterns, marketplace publish, limitation/boundary split rendering.
- **Web Manual Guards (M186–M187):** 14 verification scripts, manual drift detection, CI pilot workflow.
- **Studio Export Hardening (M35–M37):** Detached signature/checksum export, CI export verification smoke.
- **Capability Registry v0.17:** Limitation taxonomy refined (product_boundary vs implementation_gap).

### Changed
- CAPABILITY_REGISTRY.json: `cannot_do` items reduced from 11 to 3 (all `product_boundary`).

---

## [0.16.0] — 2026-03

### Summary

**Ranvier 0.16 — 1.0 Stable Release Preparation.**
API surface audit, CI hardening, community ecosystem documentation, and release preparation. All 23 crates version-synchronized at 0.16.0.

### Removed
- `static_gen::StaticNode` — use `StaticAxon` instead (deprecated since 0.14)
- `read_json_file`, `write_json_file` — internal utilities made `pub(crate)`

### Changed
- Minimum Supported Rust Version (MSRV): 1.93.0, Edition 2024
- Workspace-wide clippy lint configuration with `[lints] workspace = true` inheritance

### Added
- CONTRIBUTING.md with contribution guidelines
- PR template and issue templates (bug report, feature request)
- Plugin architecture design document
- Ecosystem integration guide (10 patterns)
- CI Architecture documentation
- Migration guide: 0.15 → 0.16

---

## [0.15.0] — 2026-02

### Summary

**Enterprise Production Readiness — Distributed execution, Saga patterns, DLQ, operational resilience.**

### Added
- **Distributed Execution (M170):** Redis-based distributed message bus, distributed locking, leader election, partitioned workflow execution
- **Enterprise DX Parity (M171):**
  - CLI: `ranvier state view/force-resume`, `ranvier deploy` (K8s/Docker scaffolding)
  - VSCode: Drag-and-drop circuit editor, step-through debugging
  - Studio: Multi-node fleet management, time-series diagnostics
- **Workflow Versioning (M172):** Schematic versioning, snapshot migration, event-sourcing replay, Studio "Active Intervention" panel
- **Operational Resilience (M173):** Dead-Letter Queues (DLQ), Saga compensation patterns, dynamic config reload, OIDC/OAuth2 IAM integration

---

## [0.14.0] — 2026-01

### Summary

**Security hardening, performance optimization, HTTP/3, GraphQL, enterprise features.**

### Added
- **Security Hardening (M161):** OWASP Top 10 compliance, DDoS protection (rate limiting, connection limits), input validation framework, SECURITY.md
- **Performance Optimization (M162):** Hot path profiling, memory allocation reduction, compilation time improvements
- **Advanced Observability (M163):** Custom metrics API (Counter, Gauge, Histogram), SLI/SLO tracking, span links, sampling, dashboard templates
- **HTTP/3 Support (M164):** QUIC transport, 0-RTT connection resumption, connection migration
- **GraphQL Ingress (M165):** `ranvier-graphql` crate with async-graphql, queries/mutations/subscriptions, DataLoader
- **Developer Tooling (M166):** VS Code Schematic visualization, `ranvier dev` hot reload, `ranvier trace` timeline replay
- **Enterprise Features (M167):** `ranvier-audit` (tamper-proof logging), `ranvier-multitenancy` (tenant isolation), `ranvier-compliance` (GDPR, HIPAA, SOC2), RBAC/ABAC

### Deprecated
- `static_gen::StaticNode` — use `StaticAxon` instead

---

## [0.13.0] — 2025-12

### Summary

**Performance benchmarks, SSE, Multipart, gRPC protocol extension.**

### Added
- **Cross-Framework Benchmarks (M157):** Performance comparison vs FastAPI, Express, Axum, Actix-web, Spring Boot
- **SSE Ingress (M158):** Server-Sent Events with `EventSource` bridge, keep-alive, retry, event IDs
- **Multipart Convenience (M159):** File upload extractor with size limits, streaming, automatic cleanup
- **gRPC Ingress (M160):** `ranvier-grpc` crate with tonic, unary/streaming RPCs, metadata bridge to Bus

---

## [0.12.0] — 2025-11

### Summary

**DX improvements — Router DSL, migration automation, CLI templates, OTel ops playbook.**

### Added
- **Router DSL (M151):** `HttpIngress::route_group(RouteGroup)` for large-scale route management
- **Migration Automation (M152):** `ranvier migrate --from 0.11 --to 0.12` with dry-run
- **CLI Templates (M153):** `ranvier new` templates (auth-service, crud-api, websocket-service, observability, event-driven)
- **OTel Ops Playbook (M154):** Vendor configs (Datadog, New Relic, Honeycomb, Jaeger, Tempo)
- **Adoption Resources (M155):** Quickstart guides, interactive tutorials, cookbook
- **Persistence Production Gate (M156):** Stabilized `PersistenceStore` API, ops runbook

---

## [0.11.0] — 2025-10

### Summary

**Enterprise readiness hardening — workflow persistence, OpenTelemetry interop, 1.0 governance.**

### Added
- **Workflow Persistence (M148):** `PersistenceStore` abstraction, PostgreSQL/Redis adapters, checkpoint/resume, compensation hooks (experimental)
- **OpenTelemetry Interop (M149):** OTLP exporter presets, attribute mapping, redaction controls (Public/Strict modes), Jaeger/Tempo/Datadog validation
- **1.0 Readiness RFC (M150):** API stability policy, support policy (MSRV, security patches), reliability gate, governance

---

## [0.10.0] — 2025-09

### Summary

**First stable release — API freeze, SemVer contract, enterprise adoption playbook.**

### Added
- Stabilized core Execution and Decision Engine APIs (Gate A)
- Typed fallback execution and error extraction in `ranvier-core`
- `ranvier-job` background job scheduling
- `ranvier-session` cache and session management backends
- Official extensions (`ranvier-auth`, `ranvier-guard`, `ranvier-openapi`) stabilized (Gate B)
- Graceful shutdown and lifecycle hooks
- Ecosystem reference examples (Gate C)
- **Enterprise Adoption Playbook (M146):** PoC scoring matrix, adoption decision framework
- **Macro Ergonomics Pack (M147):** Boilerplate reduction with explicit boundary preservation

### Changed
- API freeze enacted: no breaking changes in 0.10.x patches
- Promoted `v0.9.x` APIs to `v0.10.0`
- Transitioned static routing to decoupled `ranvier-http`

---

## [0.9.0] — 2025-08

### Summary

**API stabilization — performance baselines, background jobs, sessions.**

### Added
- **API Stabilization (M133):** Public API audit, `cargo-semver-checks` CI, MSRV 1.93 + Edition 2024
- **Performance Benchmarks (M134):** HTTP throughput, Axon latency, DB pipeline, memory profiling baselines
- **Documentation (M135):** Getting Started overhaul, migration guide (0.1→0.10), KO sync
- **ranvier-job (M136):** Background job scheduler with cron expressions + periodic tasks
- **ranvier-session (M137):** Session management with in-memory + Redis backends

---

## [0.7.0] — 2025-06

### Summary

**Web extension layer — auth, CORS, OpenAPI, WebSocket, observability.**

### Added
- **ranvier-auth:** JWT Bearer + API Key authentication, role-based authorization
- **ranvier-guard:** CORS layer, security headers (HSTS, CSP), rate limiting (token bucket)
- **ranvier-openapi:** Auto-generated OpenAPI 3.0 specs + embedded Swagger UI
- **Static File Serving:** `ServeDir` wrapper + SPA fallback
- **WebSocket:** HTTP → WebSocket upgrade, `EventSource`/`EventSink` bridge
- **ranvier-db:** Transaction isolation levels (`TxPgNode.with_isolation_level()`)
- **ranvier-observe:** W3C Trace Context, HTTP metrics, OTLP exporters
- **Schematic Diff (M144):** `ranvier schematic diff` CLI for structural change detection
- **Inspector Quick-View (M145):** Runtime circuit observation endpoints

---

## [0.5.0] — 2025-04

### Summary

**Production readiness — graceful shutdown, Tower middleware, test harness, Bus capability rules.**

### Added
- **Graceful Shutdown:** SIGTERM/SIGINT handling, connection draining, lifecycle hooks
- **Tower Middleware:** `.layer()` method for global + per-route middleware
- **Test Harness:** `TestApp`, `TestRequest`, `TestResponse` for integration tests
- **Health Checks:** Built-in `/health`, readiness/liveness probes
- **Request Validation:** `validator` crate integration, automatic 422 responses
- **Bus Capability Rules (M143):** Transition-scoped resource access control

---

## [0.2.0] — 2025-02

### Summary

**HTTP core — dynamic routing, request extractors, response mapping.**

### Added
- **Dynamic Routing:** Path parameters (`:id`, `*wildcard`)
- **Extractors:** `FromRequest` trait, `Json<T>`, `Query<T>`, `Path<T>`
- **Responses:** `IntoResponse` trait for Outcome→HTTP mapping
- **Convenience Methods:** `.get()`, `.post()`, `.put()`, `.delete()`
- **Error Handling:** Per-route error handler registration
- **Body Limits:** Automatic 400 Bad Request on parse errors

---

## [0.1.0] — 2025-01

### Summary

**Foundation — Decision Engine paradigm, core contracts, tooling infrastructure.**

### Added
- **Core Contracts:** `Transition<From, To>`, `Outcome<T, E>`, `Bus`, `Schematic`
- **Axon Execution Engine:** Linear and branching circuit execution
- **VS Code Plugin:** Circuit visualization, diagnostics, internationalization
- **Studio MVP:** Dual-surface architecture (remote server + desktop)
- **Inspector:** Quick-view baseline for runtime introspection
- **Documentation Hub:** Manual page structure, multilingual support (EN/KO)
