# kxed getting-started guide

This guide builds a chat backend, `chat-backend`, from an empty directory: one binary that serves HTTP routes, WebSocket, background tasks, periodic Cron tasks and stateful room entities. Each section adds one capability to the same project, and by the end you hold a process that runs.

All code uses the convenience facade `kxed`. The application declares only the `kxed` dependency (the one exception is the garde derive under the `validate` feature: it always expands to `::garde` and has no attribute to change that path, so the application also depends directly on the same `garde` version, see section 2) and takes Tokio, axum, serde and metrics from the facade: types and macros come from `use kxed::prelude::*;`, and names outside the prelude use the `kxed::` prefix, for example `kxed::serde_json::json!` and `kxed::axum::http::HeaderMap`; `StatusCode` is in the prelude. Depending directly on `kxed-core` and the capability crates is for plugin authors, see [`PLUGIN.md`](../PLUGIN.md). Task, Event and Resident types are grouped by capability in the `kxed::task`, `kxed::event` and `kxed::resident` modules, and the facade root re-exports all three modules, so `kxed::TaskService` and `kxed::task::TaskService` are the same type. This guide and the examples always write the root path, such as `kxed::TaskService`; the module paths are only for browsing rustdoc by capability, and each module's docs list which method returns which error. The same three names are also the attribute macros `#[kxed::task]`, `#[kxed::event]` and `#[kxed::resident]`: macros and modules live in different namespaces, so `use kxed::task;` brings in both, and `#[task]` and `task::TaskService` do not conflict. The Task storage module is written `kxed::task::storage`.

This guide answers "how". Capability boundaries, state machines and capacity contracts live in [`MODEL.md`](MODEL.md), [`SPEC.md`](../SPEC.md) and [`RESIDENT.md`](../RESIDENT.md); this guide links to them without repeating them. It is the English translation of the [Chinese guide](../GUIDE.md). Unfamiliar terms are defined in the Chinese [glossary](../GLOSSARY.md). For a single-process application, ten terms are enough to start: facade (the `kxed` crate, default assembly and re-exports), `Reject` (why a delivery was not admitted; the target handler did not run), `CallFailure` (the shared failure classification trait), `NotExecuted` (certainly not executed, safe to resend), `Indeterminate` (may have executed, resend only when idempotent), Resident (a stateful long-lived entity activated on at most one process, with calls run strictly in order), topic (a named connection group joined with `Ws::join`, the target of `broadcast`), `Uid` (the application-defined user identifier bound with `Ws::bind` and addressed by `push`), declared identity (the cross-process name of a `#[task]`, `#[dispatch]`, `#[event]` or durable subscriber) and durable mode (Task with a shared TaskStore installed, so records survive a process and are taken over by lease).

Sections 1 to 12 each end with executable verification commands. They assume the process runs with `cargo run` in another terminal, and that `127.0.0.1:8080/tcp` is not taken by another program. Restart the process after changing code before verifying. `<n>` in the expected output stands for a positive integer, such as a counter that grows with uptime or a process pid. When the result differs from the expectation, see section 13.

The gate step `cargo xtask guide-check` rebuilds the project from the Chinese guide, builds it, runs these verification commands one by one and compares the output line by line with the expected output written here. The `run`, `exec`, `input` and `output` markers on code block info strings are for that tool; the rules are in [CONTRIBUTING](../../CONTRIBUTING.md).

## 1. Starting point

kxed is pinned to Rust `1.98.1`.

```bash
cargo new chat-backend
cd chat-backend
```

`Cargo.toml` has a single dependency. Its full content is:

```toml
[package]
name = "chat-backend"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

`edition` keeps the 2024 that `cargo new` generates; `rust-version` is the one line added by hand.

kxed is not published on crates.io, so the dependency is the git dependency from the [README quick start](README.md#quick-start). Official plugins are selected through features on the git dependency, for example `kxed = { git = "https://github.com/StringKe/kxed.git", features = ["security", "session"] }`; the feature names and configuration entry points of every official plugin are in the [official plugin index](../../plugins/README.md). This guide uses SQLite only and needs no patch table; switching to a PostgreSQL or MySQL feature requires copying the `[patch.crates-io]` table from [Dependency patches](README.md#dependency-patches), and without it the build fails with `REQUIRES_KXED_PATCH_CRATES_IO_IN_ROOT_CARGO_TOML`. This guide needs the `seaorm-sqlite`, `seaorm-migration` and `search` features only in section 10, `auth` in section 11, and `multipart`, `static-files`, `i18n` and `http2` in section 12; add them when you get there.

`src/main.rs`:

```rust
use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/", get(index));
        })
        .run()
        .await
}

async fn index() -> &'static str {
    "chat backend\n"
}
```

`App::new()` is the composition root. It assembles the built-in capabilities such as Task, Event and Resident together with the HTTP and WebSocket listeners automatically; the application does not register them. `run()` starts the process, waits for SIGINT or SIGTERM and then walks the full reverse shutdown path. With zero configuration HTTP listens on `127.0.0.1:8080`; changing ports is covered in section 7. `/healthz`, `/readyz` and `/metrics` are reserved by the framework, and registering any of these paths makes startup fail. Process-level defaults such as the logging variables, `kxed::Result`, the listeners and the panic strategy are collected in the [appendix](#appendix-process-defaults); the first sections run without reading it.

### Verification

```bash run
cargo run
```

In another terminal:

```bash exec
curl --fail http://127.0.0.1:8080/
curl --fail --silent http://127.0.0.1:8080/healthz; echo
curl --fail --silent http://127.0.0.1:8080/readyz; echo
```

Expected output:

```text output
chat backend
ok
ready
```

## 2. HTTP routes

Handlers and extractors are axum's: handlers use axum extractors and return anything that implements `IntoResponse`. kxed adds two things: `AppCtx` for typed state and typed config, and `AppErr` for errors that carry a status code. `AppCtx` is a `FromRequestParts` extractor and can appear anywhere in the parameter list; only `Json`, which consumes the body, must come last. This section first gets two handlers running; the route table, middleware, `AppCtx` and `AppErr` in full are in the [routing and error reference](#routing-and-error-reference) after the verification.

Create `src/web.rs`:

```rust
use kxed::prelude::*;

/// The application's own typed configuration: `NAMESPACE` claims the `chat` section, `defaults`
/// gives every default value, and `validate` checks the range when the section is read.
#[derive(Deserialize)]
pub(crate) struct ChatConfig {
    pub(crate) max_text_bytes: usize,
}

impl ConfigSection for ChatConfig {
    const NAMESPACE: &'static str = "chat";

    fn defaults() -> kxed::serde_json::Value {
        kxed::serde_json::json!({ "max_text_bytes": 256 })
    }

    fn validate(&self) -> Result<(), kxed::ConfigError> {
        if (1..=4096).contains(&self.max_text_bytes) {
            Ok(())
        } else {
            Err(kxed::ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "max_text_bytes must be in 1..=4096".to_owned(),
            })
        }
    }
}

#[derive(Serialize)]
pub(crate) struct ConfigView {
    environment: String,
    max_text_bytes: usize,
}

pub(crate) async fn show_config(ctx: AppCtx) -> Result<Json<ConfigView>, AppErr> {
    let repository = ctx.require_state::<kxed::ConfigRepository>()?;
    let chat = ctx.config::<ChatConfig>()?;
    Ok(Json(ConfigView {
        environment: repository.environment().to_owned(),
        max_text_bytes: chat.max_text_bytes,
    }))
}

#[derive(Deserialize)]
pub(crate) struct EchoRequest {
    text: String,
}

#[derive(Serialize)]
pub(crate) struct EchoResponse {
    text: String,
    bytes: usize,
}

pub(crate) async fn echo(
    ctx: AppCtx,
    Json(request): Json<EchoRequest>,
) -> Result<Json<EchoResponse>, AppErr> {
    let chat = ctx.config::<ChatConfig>()?;
    if request.text.len() > chat.max_text_bytes {
        return Err(AppErr::bad_request(format!(
            "text exceeds {} bytes",
            chat.max_text_bytes
        )));
    }
    Ok(Json(EchoResponse {
        bytes: request.text.len(),
        text: request.text,
    }))
}
```

`Deserialize` and `Serialize` come from the prelude. The application does not depend on serde directly; the code generated by the prelude derives finds serde through the facade, and other `#[serde(..)]` attributes work as usual.

Add the module declaration at the top of `src/main.rs` and mount the two routes:

```rust
mod web;
```

```rust
        .routes(|router| {
            router
                .route("/", get(index))
                .route("/config", get(web::show_config))
                .route("/echo", post(web::echo));
        })
```

### Verification

```bash exec
curl --fail http://127.0.0.1:8080/config; echo
curl --fail -H 'content-type: application/json' -d '{"text":"one two"}' http://127.0.0.1:8080/echo; echo
TEXT=$(head -c 300 /dev/zero | tr '\0' x)
curl --silent --output /dev/null --write-out '%{http_code}\n' \
  -H 'content-type: application/json' -d "{\"text\":\"$TEXT\"}" http://127.0.0.1:8080/echo
```

Expected output:

```text output
{"environment":"local","max_text_bytes":256}
{"text":"one two","bytes":7}
400
```

### Routing and error reference

The route table is `kxed::Router`, not `axum::Router`: `App::routes` hands it to the closure as `&mut`, and its methods return `&mut Router`, so calls chain, but you cannot write `Router::new().route(..)` and pass the router by value.

| Task | How to write it on `kxed::Router` |
|---|---|
| Register a route | `route(path, get(h))`, or the shorthands `get(path, h)` and `post(path, h)`; `route` takes axum's `MethodRouter` |
| WebSocket | `ws(path, handler)`, the same as `App::ws` |
| tower or axum middleware | `map_axum(\|routes\| routes.layer(..))`; the closure receives a `kxed::AxumRouter` (that is, `axum::Router`), on which axum's `layer`, `route_layer` and `fallback` are called |
| Mount a group of sub-routes | `nest_axum(prefix, axum_router)` |
| Merge an existing axum router | `merge_axum(axum_router)`, or `axum_router(axum_router)` on `App` |
| Response for unmatched paths | `fallback(handler)` |

axum's `layer` wraps only the routes registered when it is called, so `map_axum` goes after the routes. The facade re-exports `kxed::tower_http` with the `trace`, `timeout` and `limit` layers by default; compression and static files are behind the `compression` and `static-files` features. SSE, file uploads, static files, TLS and HTTP/2 are covered in section 12. The following adds `Cache-Control: no-store` to the business route responses and mounts a group of axum routes under `/admin`:

```rust
use kxed::axum::extract::Request;
use kxed::axum::middleware::{from_fn, Next};
use kxed::axum::response::Response;

async fn no_store(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        kxed::axum::http::header::CACHE_CONTROL,
        kxed::axum::http::HeaderValue::from_static("no-store"),
    );
    response
}

App::new().routes(|router| {
    router
        .route("/", get(index))
        .nest_axum("/admin", kxed::AxumRouter::new().route("/stats", get(stats)))
        .map_axum(|routes| routes.layer(from_fn(no_store)));
});
```

All handlers (HTTP, WebSocket, business TCP, business UDP, Task, Event, Resident) and `metrics_renderer` run on the same Tokio workers, and so does Fabric I/O. A future must not do blocking I/O, synchronous database queries, long lock holds or heavy CPU work within one poll; hand such work to `PluginTasks::spawn_blocking`, `tokio::task::spawn_blocking` (which `tokio::fs` also uses) or an async driver. A timeout can only cancel a future at an `.await`; it cannot preempt a poll that never yields, and a blocking handler slows down heartbeats, probes and other connections on the same worker. How the two kinds of `spawn_blocking` differ at shutdown is in the [appendix](#appendix-process-defaults).

| `AppCtx` method | Returns | Use |
|---|---|---|
| `state::<T>()` | `Option<Arc<T>>` | Typed state put into `AppState` by `App::provide` or by a Plugin through `PluginRun::provide` in `start`. The framework provides `kxed::ConfigRepository`, `kxed::TaskService` and `kxed::HttpDrainSignal` |
| `require_state::<T>()` | `Result<Arc<T>, AppErr>` | 500 with code `state_missing` when missing; handlers use `?` directly |
| `config::<T>()` | `Result<Arc<T>, ConfigError>` | Parses a `ConfigSection`; defaults come from `T::defaults()`, and the result is cached by type |
| `identity()` | `Option<Arc<Identity>>` | Identity for the primary guard of the current route; always `None` without an authentication plugin |
| `identity_for(guard)` | `Option<Arc<Identity>>` | Identity for a given guard; one request can carry identities for several guards |
| `request_context()` | `Option<&RequestContext>` | Request id, cancellation and request-scoped state |

Other contexts follow one rule: `TaskCtx`, `MapCtx`, `ReduceCtx` and `ResidentCtx` provide `state` and `require_state` directly, while `Ws`, `Tcp` and `Udp` do not; every other method of the table (including `config`) is called on the `AppCtx` returned by `ctx.app()` in any context, for example `ctx.app().config::<T>()` or `ws.app().require_state::<T>()`.

Business state can be injected at assembly time with `App::new().provide(value)` and read back in handlers with `ctx.require_state::<T>()?`. Resources that need startup, health checks or shutdown work (connection pools, background services) are provided by a Plugin, see [`PLUGIN.md`](../PLUGIN.md) section 1; this guide writes a table-creating Plugin only in section 10.

| `AppErr` constructor | HTTP status |
|---|---|
| `AppErr::internal(detail)` | 500 with the fixed body `internal error`; `detail` only goes to the `error`-level log `handler internal error` (fields `error`, `at` for the call site, and `suppressed`), at most once per call site every 10 seconds |
| `AppErr::from(String)`, `AppErr::from(&str)` | Same as `internal`; the location of `?` is the rate-limited call site |
| `AppErr::new(status, m)` | Given by `status`; to send a 500 message to the client write `AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, m)` |
| `AppErr::bad_request(m)`, `not_found(m)`, `conflict(m)`, `unprocessable(m)` | 400, 404, 409, 422; identical to `AppErr::new(<that status>, m)` and without a code, chain `with_code` when one is needed |
| `AppErr::unauthorized()`, `AppErr::forbidden()` | 401 `unauthorized`, 403 `forbidden`; `Authenticated<G>`, `ctx.grants()` and `require_*`, and the rejections of the authentication and authorization plugin middleware all use these two, and business "not signed in" and "no permission" errors use them too. The exceptions are `AuthError::Unauthorized` from a handler calling the authentication service directly, whose code is `auth_unauthorized`, and the Security layer's CSRF and WebSocket Origin 403s, which carry only the status code |
| `AppErr::authentication_unavailable()`, `AppErr::authorization_unavailable()` | 503 `authentication_unavailable`, `authorization_unavailable`: the authentication store or the role and permission dependency failed, which is distinct from not signed in or no permission |
| `AppErr::from(reject)` | `Reject::Busy`/`Closed`/`PeerDead` give 503, `NoRoute` 404, `TooLarge` 413, `Encode` 500; the codes are `busy`, `closed`, `peer_dead`, `no_route`, `too_large`, `encode` |
| `AppErr::from(io_error)` | 500 with the fixed body `internal error`; the original text only goes to an `error`-level log, at most once per `ErrorKind` per process every 10 seconds, with `suppressed` counting the lines left out in that window |
| `AppErr::from(config_error)` | 500, same as above, rate-limited per `ConfigError` variant; configuration diagnostics include the source file path, and `ctx.config::<T>()?` in a handler takes this path |
| `AppErr::from(task_error)` | Errors from Task submission, status, results and Cron, see section 4 |
| `AppErr::from(resident_error)` | Resident call errors, see section 6 |

| `AppErr` method | Effect |
|---|---|
| `with_code(code)` | Machine-readable error code using only `[a-z0-9_]`, written to the `error` field of the JSON response |
| `with_retry_after(duration)` | Writes a `Retry-After` header, rounded up to seconds and at least 1 second, for any status code |
| `with_detail(key, value)` | Extra field in the JSON response, flat alongside `error` and `message`; setting the same key again overwrites it; `error`, `message` and `fields` are reserved, and passing a reserved key panics in debug builds |
| `with_field_error(field, message)` | Field-level error, grouped by field in the JSON response as `"fields": {"<field>": ["<message>", ..]}`; may be called several times for the same field |
| `status()`, `code()`, `retry_after()`, `detail(key)`, `field_errors()` | Read the values above back; `field_errors()` returns `(field, message)` in insertion order |

The response body takes one of two forms depending on whether a code, a detail or a field error is present:

| Condition | Response |
|---|---|
| No code, detail or field error | `text/plain` with the message as the body |
| A code, a detail or a field error | A flat `application/json` object, for example `{"error":"busy","message":"delivery capacity is exhausted"}`; `error` is omitted without a code and `fields` without field errors |
| Status 503 without `with_retry_after` | Adds `Retry-After: 1` |
| Status 401 | Adds `WWW-Authenticate: Bearer realm="kxed"` |

The `m` of `AppErr::new` is sent to the client verbatim as the body, and the caller is responsible for keeping paths, addresses and internal error text out of it; the text of `AppErr::internal` and of `String` conversions never reaches the body. When a `String` used as the business error of a Resident or dispatch is converted to `AppErr` through `?`, the client likewise sees only `internal error`; business errors meant for clients use an `AppErr` with a status code or a custom error enum.

Errors produced by the framework always carry a code; business `AppErr` values may or may not carry one, and clients can tell the two apart by that. The exception is the 500 with the fixed body `internal error` (`AppErr::internal` and the `String`, io and configuration error conversions): it carries no code, and `CallFailure::code()` returns `app_error`. `AppErr` implements `From<Reject>`, so handlers can use `?` directly on framework calls that return `Result<_, Reject>`. The prelude and the root path `kxed::StatusCode` both export `StatusCode`; it is the same type as `kxed::axum::http::StatusCode` and `kxed_core::StatusCode`.

Errors of the official plugins also implement `CallFailure` and a conversion to `AppErr`, so handlers use `?` directly: `CacheError`, `SearchError`, `AuthError`, `PasswordVerifyError`, `AuthorizationError`, `CsrfError` and `ObjectStoreError` (store unavailable or timed out 503 `object_store_unavailable`, object missing 404 `object_store_not_found`, anything else 500 `object_store_error`, all with fixed response text). SeaORM's `DbErr` and tower-sessions' `session::Error` are third-party types, and the orphan rule forbids a direct conversion to `AppErr`. Put `.db()` before `?` on a SeaORM result, for example `txn.commit().await.db()?`: `DbResultExt::db` turns `DbErr` into `DbError`, and `?` then converts it into `AppErr` or a business error enum with `From<DbError>`; session errors use `.map_err(SessionError::from)?` (`kxed::plugins::seaorm::{DbError, DbResultExt}`, `kxed::plugins::session::SessionError`). Both use fixed response text; the original `DbErr` and session error text can carry connection strings, SQL or session contents and never reaches the response:

| Error | HTTP status and code |
|---|---|
| No connection could be acquired or opened, or the server refused with a connection-class error (shutdown, idle disconnect, read-only node) | 503 `database_unavailable` |
| Lock wait timeout, deadlock, serialization conflict, statement timeout, resource exhaustion, SQLite `BUSY`/`LOCKED` | 503 `database_busy` |
| Connection lost during execution (`io`, `tls`, `protocol`, `worker_crashed`); the statement may have taken effect | 504 `database_connection_lost` |
| Unique constraint violation, foreign key violation | 409 `database_duplicate`, `database_foreign_key` |
| `DbErr::RecordNotFound`, `DbErr::RecordNotUpdated` | 404 `database_not_found` |
| Any other `DbErr` | 500 `database_error` with body `internal error`; the log records only the `ErrorCause` `kind` and the database error code |
| Session store failure or timeout | 503 `session_unavailable` |
| Session record encode or decode failure, value not matching the requested type | 500 `session_invalid` with body `internal error` |

A 503 statement definitely did not take effect: when a handler inside a transaction returns the error, the transaction rolls back with it. A handler that has already committed a write and then gets a 503 on a later statement would repeat that write on a verbatim retry, so such a handler must change the status to something other than 503 itself. `DbError::cause()` returns the same `ErrorCause` for handlers that need to branch on the database error code.

Structural validation of request bodies is handled by the facade feature `validate`: write the handler parameter as `kxed::extract::Valid<Json<T>>` (likewise `Form` and `Query`) and declare the rules on `T` with the derive from `kxed::garde`. Validation failure returns 422 with code `validation_failed`. The per-field messages are in the `fields` of the response, and the same errors are repeated in the `violations` array with a stable rule code and its parameters, for example `{"field":"username","rule":"length_min","params":{"min":"3"},"message":".."}`; clients branch on `rule` instead of comparing text. When the `I18nPlugin` from section 12 is registered, the messages are rendered in the negotiated language from Fluent keys such as `validation-length-min`; the key and parameter conventions are in [the validation messages section of plugins/i18n](../../plugins/i18n/README.md#校验文案). The garde derive expands to references to `::garde`, so applications using it must depend directly on the same version of `garde` (currently 0.23) in `Cargo.toml`. This guide validates by hand and does not enable that feature; the complete form is `POST /signup` in [examples/http-features](../../examples/http-features/README.md).

### Automated tests

The curl commands above are manual checks. Automated tests use the facade's `testing` feature: write `kxed = { git = "https://github.com/StringKe/kxed.git", features = ["testing"] }` under `[dev-dependencies]` and start the whole `App` on a temporary loopback port with `kxed::testing::TestApp`.

```rust
#[kxed::tokio::test]
async fn echo_counts_bytes() {
    let app = App::new().routes(|router| {
        router.route("/echo", post(web::echo));
    });
    let running = kxed::testing::TestApp::start(app).await.unwrap();
    let response = running
        .post("/echo")
        .json(&kxed::serde_json::json!({ "text": "one two" }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    running.shutdown().await.unwrap();
}
```

| `TestApp` method | Effect |
|---|---|
| `start(app)` | Uses `RuntimeConfig::ephemeral()` when `runtime_config` was not called: every listener binds `127.0.0.1:0` and Task storage is an in-memory SQLite |
| `url(path)` | The full URL |
| `get(path)`, `post(path)`, `request(method, path)` | Return a `reqwest::RequestBuilder`; `kxed::testing::reqwest` re-exports the same crate |
| `ws(path)`, `ws_with(path, headers)` | WebSocket handshake returning `TestWs` with `send_text`, `send_binary`, `recv_text`, `recv_binary` and `close`; receives wait 5 seconds; a rejected handshake returns `TestWsError::Rejected`, whose `.status()` reads the status code |
| `tcp(name)`, `udp(name)` | Connect to the business TCP or UDP listener named `name`, returning `TestTcp` and `TestUdp` that frame with the defaults |
| `shutdown()` | Walks the full shutdown path |

The HTTP client sends no `Origin` and ignores proxy environment variables; WebSocket sends a same-origin `Origin` by default, and an `Origin` in the `headers` of `ws_with` overrides it. In an application with SecurityPlugin, write requests carrying a cookie must add `.header(ORIGIN, running.url(""))` explicitly, or the CSRF check returns 403. One test process runs only one `App` at a time, and parallel tests queue up.

To test multi-process behaviour use `kxed::testing::TestCluster` (Unix only): `TestCluster::builder(binary).nodes(3).start()` starts 3 processes from the same binary, every listener binds `127.0.0.1:0`, Task storage shares one SQLite file, and `expected_nodes` equals the process count. `node(i)` returns the address file written by that process, and `kill`, `stop`, `resume`, `restart` and `wait_live_nodes` inject faults and wait for membership to converge. On Linux `stop` waits until the node holds no write lock on the shared SQLite file before freezing it; other systems freeze immediately, and a freeze inside the write-lock window stalls Task writes on the other nodes until `resume`.

## 3. WebSocket

`App::ws(path, handler)` registers a WebSocket route on the HTTP listener. The handler signature is:

```text
Fn(Ws) -> Future<Output = Result<(), AppErr>> + Send + 'static
```

`Ws` is the read and write handle of this connection. To write to it from another task, clone `sink()` and take it along. The connection stays on the accepting process and is never forwarded between processes.

A non-upgrade GET on the same path returns `426 Upgrade Required`. Without `server.websocket.bind`, WebSocket upgrades on the HTTP port; once it is configured, all registered WebSocket routes move to that dedicated listener and the HTTP port no longer accepts upgrades.

| `Ws` method | Notes |
|---|---|
| `recv().await -> Result<Option<WsFrame>, AppErr>` | Reads the next frame; `None` means the peer has left and a bad frame returns a 400 `Err`; details follow the table |
| `WsFrame::json::<T>() -> Result<T, AppErr>` | Text and binary frames are both decoded as JSON; failure is 400 |
| `send_text(impl Into<Utf8Bytes>) -> Result<(), Reject>` | Non-blocking attempt; a full queue returns `Reject::Busy`; `String`, `&str` and Axum's `Utf8Bytes` can be passed directly without another UTF-8 check |
| `send_bytes(Bytes) -> Result<(), Reject>` | Same as above for binary frames |
| `send_text_wait(..).await -> Result<(), Reject>` | The only waiting send; waits up to 1 second and is cut short when the connection ends |
| `bind(Uid)` / `unbind()` | Registers the connection in Presence so that `push(uid, event)` can find it |
| `join(&str)` / `leave(&str)` | In-process topic membership, the delivery surface of `broadcast(topic, event)` |
| `close()` | Requests that the connection close |
| `WsExt::send::<E: Event>(event)` | Sends one typed Event to this connection only |
| `sink() -> &Arc<dyn ConnectionSink>` | The underlying write surface, which can be cloned and held across tasks |
| `app() -> &AppCtx` | The process `AppCtx` for plugin-provided state; `Ws` also implements `AsRef<AppCtx>` and can call `submit`, `emit`, `resident`, `push` and `broadcast` directly; every entry point is in section 9, [Cross-capability calls at a glance](#cross-capability-calls-at-a-glance) |
| `identity()` | Identity authenticated on the HTTP upgrade request; `None` without an authentication plugin |

How `recv` ends and fails:

- `None` means the peer has left: a close frame, a disconnect without a close frame, RST, a liveness timeout (`TimedOut`) or an unreachable route. The handler is then cancelled at its next suspension point and can only do synchronous cleanup.
- At process shutdown the handler is stopped directly, without a guarantee of seeing `None` first.
- A client that loses power or network without sending FIN is disconnected by the liveness limits listed below, after which `recv` ends.
- Ping and Pong are answered and swallowed in the background even while the handler is not in `recv`, provided there is no unread prefetched data frame: a handler that stops calling `recv` after receiving a data frame does not answer later Pings.
- Oversized frames, protocol violations and invalid UTF-8 return a 400 `Err`. When the handler passes it out with `?`, the framework logs it only at DEBUG, while 5xx is logged at ERROR; the level table is in `docs/SPEC.md` section 14.

The framework already enforces first-frame and read-idle deadlines, so handlers need no timeout around `recv`; the deadlines and when a connection is dropped are in [Connection liveness](#connection-liveness) at the end of this section.

`ConnectionSink` is owned by `kxed-core`, and `Ws::sink()` is its only source. A plugin that depends only on `kxed-core` registers WebSocket routes through `WsRoutes::ws(path, handler)` with the same `Fn(Ws)` signature; the differences are in [`PLUGIN.md`](../PLUGIN.md) section 6.

`push(uid, event)` and `broadcast(topic, event)` locate target connections across processes, while `send*` writes only to the current connection. `broadcast` does not wait for remote processes and returns `Result<(), BroadcastError>` immediately: `Rejected(reject)` means no connection or process accepted the frame, classified like the inner `Reject`; `PartiallyDelivered(reject)` means some members on this process or on others already received it while the rest were rejected (for example a connection's send queue was full). What was delivered is not rolled back; it belongs to `Indeterminate` and converts to 504 with code `broadcast_partially_delivered`. broadcast is best effort, so a handler usually logs and carries on; do not wrap it in `CallRetry` or let the client resend the whole request, or connections that already received it receive it again. `push` must be awaited and returns `Result<(), PushError>`. With multiple processes, once the process holding the uid is known, `push` only hands the frame to the bounded send queue toward it and does not wait for confirmation, so `Ok` does not mean the remote connection or the client has received it; only during convergence, while this process has no route for the uid yet, does it fan out to the candidate processes and wait at most 1 second for confirmation. Notifications that must be confirmed need a client receipt, or a durable Task or `emit_durable` instead. `PushError::Unconfirmed` is a confirmation timeout or disconnect during convergence; the frame may already have been delivered, so the caller must not resend it as is or the user may receive it twice. `Rejected` means it was certainly not delivered:

```rust
ctx.push(Uid(Bytes::from("alice")), ChatPosted { .. }).await?;
```

Business TCP and business UDP are registered as named listeners: the handler of `App::tcp("game", TcpService::new(handler))` receives the `Tcp` of one connection, and the handler of `App::udp("game", UdpService::new(handler))` receives the `Udp` of one datagram. Both provide `app()` and implement `AsRef<AppCtx>`; business TCP has no authentication layer, and identity is established by the business protocol itself.

`reply` and `reply_bytes` on `Udp` answer only the source of this datagram, and `bind(uid)` binds only this source. UDP source addresses can be spoofed, so until the source is bound, replies to it are limited to 3 times the inbound datagram bytes in total; beyond that they return `Reject::TooLarge` and count in `kxed_udp_reply_reject_total{reason="amplification"}`. A business protocol authenticates before calling `bind`, after which this budget no longer applies. Framing, listener configuration and the UDP contract are in [`SPEC.md`](../SPEC.md) section 6.

Create `src/ws.rs`:

```rust
use kxed::prelude::*;

#[derive(Deserialize)]
struct Join {
    room: String,
    user: String,
}

#[derive(Deserialize)]
struct Incoming {
    text: String,
}

/// `#[event]` generates the `Event` implementation and codec registration; changing the field shape
/// requires raising the version with `#[event(version = N)]`, or old and new processes reject this Event during a rolling upgrade.
#[event]
pub(crate) struct ChatPosted {
    room: String,
    user: String,
    text: String,
}

/// The first frame is a join; every later frame is one message.
pub(crate) async fn chat(mut socket: Ws) -> Result<(), AppErr> {
    let Some(first) = socket.recv().await? else {
        return Ok(());
    };
    let join: Join = first.json()?;
    let topic = format!("room:{}", join.room);
    socket.bind(Uid(Bytes::from(join.user.clone())))?;
    socket.join(&topic)?;
    socket.send_text(format!("joined {}", join.room))?;

    while let Some(frame) = socket.recv().await? {
        let incoming: Incoming = frame.json()?;
        let event = ChatPosted {
            room: join.room.clone(),
            user: join.user.clone(),
            text: incoming.text,
        };
        if let Err(error) = socket.broadcast(&topic, event) {
            kxed::tracing::warn!(%error, %topic, "room broadcast was not fully delivered");
        }
    }
    Ok(())
}
```

Add the module declaration to `src/main.rs`:

```rust
mod ws;
```

Insert one step into the `App` builder chain after `.routes(...)` and before `.run()`. Every `App` builder method returns `Self`, so any position in the chain is equivalent:

```rust
        .ws("/ws", ws::chat)
```

`ChatPosted` needs no registration on `App`. `#[event]` and `#[on]` are recorded through inventory, and `EventPlugin` validates every declaration in the binary at startup, so codec conflicts, duplicate declarations and version mismatches fail before startup.

An Event sent to a WebSocket client arrives in a fixed envelope: `{"kind":"<name>","body":{<fields>}}`. `kind` is the name written in `#[event(name = "chat.posted")]`, or the type name when none is given, `ChatPosted` here. Two Events with the same `kind` in one binary make startup fail, and the error names both declarations; giving one of them a `name` fixes it. A broadcast is delivered to every connection on the topic, including the one that sent the message.

`kind` is only the name on the WebSocket. When an Event crosses processes, the envelope is matched by a different name, the declaration identity, which defaults to `<crate name>::TypeName`: renaming the Event type or the crate changes the identity, and during a rolling upgrade old and new processes drop each other's Events of that kind. When renaming an Event that is already in production, write both `name` and `identity` to pin the old values. The table in section 4 lists the default names of every kind of declaration.

This section only broadcasts the Event straight to connections. Publishing an Event with `emit` and subscribing to it with `#[on]` builds on the room from section 6, see [Event subscriptions](#event-subscriptions) in section 6.

### Verification

The part that needs no extra tool:

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/ws
```

Expected output:

```text output
426
```

The full round trip needs a WebSocket client such as `websocat`:

```bash exec
websocat ws://127.0.0.1:8080/ws
```

Once connected, type the two lines below one at a time, pressing Enter after each to send one frame:

```text input
{"room":"lobby","user":"alice"}
{"text":"hello"}
```

Two lines are expected back:

```text output
joined lobby
{"kind":"ChatPosted","body":{"room":"lobby","user":"alice","text":"hello"}}
```

### Connection liveness

The first-frame and read-idle deadlines the framework enforces:

| Protocol | Condition | Behaviour | Configuration and metrics |
|---|---|---|---|
| WebSocket | No inbound frame for `server.websocket.read_idle_timeout` (default 60 seconds); Pong counts as inbound | Closes the connection; `recv` ends | The server sends a Ping every `min(15s, read_idle_timeout / 4)`, even with outbound traffic; counted in `kxed_connection_read_timeout_total{protocol="websocket",reason="read_idle"}` |
| Business TCP | The handler waits in `Tcp::recv` for the first frame longer than `server.tcp.first_frame_timeout` (default 10 seconds) | Closes the connection; `recv` returns `None` | `kxed_connection_read_timeout_total{protocol="tcp",reason="first_frame"}` |
| Business TCP | The handler waits in `Tcp::recv` for further data longer than `server.tcp.read_idle_timeout` (default 5 minutes) | Closes the connection; `recv` returns `None` | `reason="read_idle"`; timed only while the handler waits in `recv` |

Besides the read-idle deadlines, the connection liveness limits below hold whether or not the handler is in `recv`:

- A business TCP peer that silently disappears with no unacknowledged outbound data is disconnected by TCP keepalive within about 60 seconds on every platform.
- A WebSocket peer that silently disappears sends no Pong, so the read-idle deadline disconnects it, 60 seconds by default on every platform. The read pump only counts time while waiting on the socket; when a handler stops calling `recv` after a data frame, the pump stops on that frame, and the outbound check below detects the departure instead.
- When the handler only pushes and no longer calls `recv`, the outbound writer detects the departure: the periodic WebSocket Ping fails to write once the peer has closed or the close handshake has completed, disconnecting within about 30 seconds; the business TCP writer reads any pending socket error (RST or keepalive timeout) after 15 idle seconds and disconnects within 15 seconds of the error appearing.
- `Tcp::recv` ends the connection on FIN, and replies produced afterwards are dropped. A protocol where the client sends a request and then waits for the reply must not `shutdown(Write)` first.
- Half-close only exists for push-only handlers that never call `recv`: after the client closes normally (FIN), the connection still holds its slot. If the handler keeps pushing, the client's RST lets the next write or idle check end the connection; if it never pushes, Linux clients are disconnected after about 75 to 90 seconds (`tcp_fin_timeout` defaults to 60 seconds, plus the keepalive probe and at most 15 seconds of idle check).
- A client that only calls `shutdown(Write)` and keeps reading is a normal half-close, and the connection stays open.
- When the framework cannot write to the socket within 60 seconds (the peer is gone or no longer reads), every platform closes the connection; a client that is online but never reads is disconnected as well.
- When data is already in the kernel send buffer but the peer stops acknowledging, Linux and Android disconnect within 60 seconds through `TCP_USER_TIMEOUT`; other platforms (including macOS) wait for the next write to trigger the previous item or for the kernel retransmission timeout, usually several minutes.

## 4. Background tasks

Task is the only background work model in kxed: immediate, scheduled, delayed, periodic and distributed computation all go through it. It is declared with `#[task]` on a non-generic struct.

**Declaring is registering.** `#[task]` generates a `TaskSpec` implementation and submits a `TaskDeclaration` into inventory; at startup `TaskPlugin` registers every declaration from inventory into `TaskService`. `App` has no Task registration call and needs none.

Once the first Task declaration exists, `cargo run` creates the default Task storage file `kxed-tasks.sqlite` and its `-wal` and `-shm` files in the working directory; add `kxed-tasks.sqlite*` to `.gitignore`. An application without any Task declaration does not open Task storage.

Every parameter can be omitted. The shortest form is `#[task] struct SendEmail { .. }`, a normal Task whose output is `()` and whose error is `AppErr`.

The `/digest` route below submits a Task, waits for the result, and writes it into the response. Create `src/jobs.rs`:

```rust
use kxed::prelude::*;

#[task(output = u32, max_input = 4096, max_result = 256)]
pub(crate) struct WordCount {
    text: String,
}

impl NormalTask for WordCount {
    async fn run(self, _: &TaskCtx) -> Result<u32, AppErr> {
        u32::try_from(self.text.split_whitespace().count())
            .map_err(|_| AppErr::internal("text has too many words"))
    }
}

#[derive(Deserialize)]
pub(crate) struct DigestRequest {
    text: String,
}

#[derive(Serialize)]
pub(crate) struct DigestResponse {
    words: u32,
}

pub(crate) async fn digest(
    ctx: AppCtx,
    Json(request): Json<DigestRequest>,
) -> Result<Json<DigestResponse>, AppErr> {
    let handle = ctx
        .submit(WordCount { text: request.text }, TaskOptions::default())
        .await?;
    let outcome = handle.result().await?;
    match outcome.as_ref() {
        TaskOutcome::Succeeded(words) => Ok(Json(DigestResponse { words: *words })),
        other => Err(AppErr::internal(format!(
            "word count did not succeed: {:?}",
            other.status()
        ))),
    }
}
```

Add the module declaration to `src/main.rs`:

```rust
mod jobs;
```

Add one route to the routes closure:

```rust
        .routes(|router| {
            router
                .route("/", get(index))
                .route("/config", get(web::show_config))
                .route("/echo", post(web::echo))
                .route("/digest", post(jobs::digest));
        })
```

This example uses the default durable assembly: a successful submission means the database has confirmed admission, not that the handler has finished. `tasks.storage.url` and `tasks.storage.namespace` name the data source, and instances sharing a work queue use the same values; the default is a SQLite file in the process working directory, and the backend never changes with the number of processes. Normal, Map, MapReduce, delayed and Cron tasks use the same API, and a restart recovers unfinished tasks, graph state and schedule cursors, see the [Task storage protocol](../../capabilities/task/STORAGE.md). Business side effects still need stable business keys for idempotency.

### Verification

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"one two three"}' http://127.0.0.1:8080/digest; echo
```

Expected output:

```text output
{"words":3}
```

The rest of this section is the Task reference: declaration parameters and cross-process names, submission and results, retries, error codes, dead letters and queues, mail and one-off admin commands. Look things up there when you need them.

### Declaration parameters and cross-process names

| Parameter | Values | When omitted |
|---|---|---|
| `mode` | `"normal"`, `"map"`, `"map_reduce"` | `normal` without `child`; `map` with only `child`; `map_reduce` with both `child` and `output` |
| `error` | Error type, `Serialize + DeserializeOwned + Send + Sync`; with `retry = "at_least_once"` the retried error type must also implement `CallFailure` (`AppErr` or `#[derive(kxed::CallFailure)]`), otherwise compilation fails; in `map` and `map_reduce` the child is what gets retried, so the child's `error` is checked | `AppErr` |
| `output` | Output type; forbidden in `map` mode, which is fixed to `MapReport` | `()` for `normal`; required for `map_reduce` |
| `child` | Child Task type, used by `map` and `map_reduce` | None |
| `max_input`, `max_result` | usize byte limits of the encoded input and result; `max_input` ranges from 1 to `kxed::limits::MAX_TASK_INPUT_BYTES` (63,001) and `max_result` from `kxed::limits::MIN_ENCODED_RESULT_BYTES` (64) to `kxed::limits::MAX_TASK_RESULT_BYTES` (64,504). Out-of-range values fail at startup with an error naming the identity, the declared value and the limit. The limits are what one cross-process frame leaves after the execution envelope and apply at N=1 too; put larger data in object storage or the database and pass a reference | `kxed::limits::DEFAULT_TASK_INPUT_BYTES` and `kxed::limits::DEFAULT_TASK_RESULT_BYTES`, both 16 KiB |
| `identity` | 1..=256 bytes of visible ASCII without whitespace | `<crate name>::TypeName` |
| `aliases` | List of old identities, for example `aliases = ["chat_backend::Digest"]` | None |
| `version` | u32 | `1`; raise it explicitly when the payload shape changes |
| `dead_letter` | Valueless flag, normal mode only, requires durable storage | No dead letter |
| `priority` | `"high"`, `"normal"`, `"low"` | `"normal"` |
| `queue` | 1..=64 bytes of ASCII letters, digits, `-`, `_` or `.`, normal mode only, must be configured in `tasks.queues` | `default` |
| `retry` | `"at_least_once"` or `"none"`; used by submissions and Cron occurrences that do not call `with_retry`, see [Retries and error classes](#retries-and-error-classes) below | `"none"`, no retries |

Omitting a parameter and writing its default explicitly give the same shape fingerprint. `dead_letter`, `priority`, `queue` and `retry` are not part of the shape fingerprint. `#[task]` adds the serde derives automatically, so `#[derive(Serialize, Deserialize)]` is not needed.

`identity` is how durable records find their Task. The default is the crate name (`CARGO_CRATE_NAME`) plus the type name, so moving the type to another module of the same crate keeps it; renaming the crate or the type changes it, and records already in storage no longer find a handler. The default lib and `src/main.rs` both use the package name as crate name, while `src/bin/*.rs`, integration tests and examples each have their own crate name, so durable Tasks in production should still write an explicit `identity`. Two declarations with the same name in different modules of one crate make startup fail, and the error names both locations; giving one of them an explicit `identity` fixes it. The macro also computes a fingerprint from the field shape, and Tasks whose shapes differ between processes are never dispatched to each other.

When renaming the type or crate, put the old identity into `aliases`: unfinished records under the old identity are claimed and run by the new declaration, and an alias must have the same `version` as the new declaration. Two declarations claiming the same alias, or an alias equal to the declaration's own identity, fail before startup. At startup `TaskPlugin` surveys storage once, writes a warning per group of unfinished records that no declaration or alias claims, and puts the count into the gauge `kxed_task_unregistered_identity_records`, without refusing to start.

On the wire, Tasks, dispatches and Resident messages are told apart by a 64-bit key derived from the identity, and the macros no longer accept `kind`. Two declarations with the same key make startup fail with both locations in the error; giving one of them an explicit `identity` fixes it.

The cross-process names of each kind of declaration and their defaults:

| Declaration | Cross-process name | Default | Effect of renaming the type |
|---|---|---|---|
| `#[task]` | `identity` | `<crate name>::TypeName` | Unfinished durable records under the old identity are no longer claimed; take them over with `aliases` |
| `#[dispatch]` | `identity` | `<crate name>::function_name` | Old and new processes reject each other during a rolling upgrade |
| `#[event]` | `identity`, plus the WebSocket envelope name `name` | identity as above; `name` is the type name | Old and new processes drop each other's Events of that kind; when `name` changes, clients see a new `kind` |
| `#[resident]` | `namespace` | The type name | A new namespace is a new kind of entity; pin it with `namespace = "OldName"` |
| `#[handles]` | Message name | The last segment of the message type name | It becomes a different message, and the old owner rejects it with `NotRegistered` |
| `#[on(E, durable)]` | Persistent identity `identity` | `<crate name>::function_name` | In-flight delivery records no longer find their subscriber, retry with backoff and then move to the dead letters; bring them back with `aliases`, then `requeue_dead` |

Before a release, run `KXED_CONFIG_CHECK=1` once with the old binary and once with the new one and compare the `identity:` part of the reports. All six declarations in the table above are there: a Resident is a `resident <namespace>` line, a message is a `message <namespace>/<message name>` line, and a durable subscriber is a `durable <persistent identity>` line. A Task or durable line that disappears or changes name is a declaration whose old durable records will no longer find a handler, so bring it back with `aliases`; when a Resident or message line changes, follow the last column of the table.

The default persistent identity of a durable subscriber follows the same rule as `#[task]`, so moving it to another module of the same crate does not change it; two durable subscribers with the same function name in different modules of one crate fail at startup, the error names both declaring paths, and an explicit `identity` on one of them resolves it. Renaming the function or the crate takes three steps: pin its persistent identity with `identity = ".."`, put the old name from the `durable` line of the check report into `aliases`, and after the release replay the deliveries that went to the dead letters during the rename with `requeue_dead`. The example renames `on_paid` to `send_receipt` and puts the old default identity `chat_backend::on_paid` into `aliases`:

<!-- not compiled: shows only the attribute; the complete OrderPaid and durable subscriber are in src/paid.rs of examples/mailer -->
```rust,ignore
#[on(OrderPaid, durable, identity = "billing.on_paid", aliases = ["chat_backend::on_paid"])]
async fn send_receipt(ctx: &AppCtx, event: OrderPaid) -> Result<(), AppErr> { .. }
```

When you only add `identity` and keep the function name and the crate name, `aliases` are usually not needed and old records still find the subscriber; the matching order and the exception for same-named functions are in [SPEC section 7.9](../SPEC.md#79-event).

The `Identity` returned by `ctx.identity()` is the authenticated identity and has nothing to do with the declaration identity here.

### Submission and results

Submissions can start from any context through the extension trait `AppCtxTasks`, which the prelude imports anonymously (its methods are available; the named path is `kxed::AppCtxTasks`):

| Method | Trigger | Returns |
|---|---|---|
| `ctx.submit(task, options)` | Immediate | `Result<TaskHandle<T>, TaskSubmitError>` |
| `ctx.submit_at(task, when, options)` | Absolute time `SystemTime` | Same as above |
| `ctx.submit_after(task, delay, options)` | Relative delay `Duration`; `Duration::ZERO` is an error | Same as above |
| `ctx.schedule_cron(task, schedule, options)` | Periodic | `Result<CronHandle<T>, CronScheduleError>` |
| `ctx.submit_in(&conn, task, trigger, options)` | Admitted inside the caller's sea-orm connection or transaction; always available through the `kxed` facade, and when depending on `kxed-task` directly it needs one SQL storage feature (`storage-sqlite`, `storage-postgres` or `storage-mysql`) | Same as `submit` |

After `use kxed::prelude::*`, `AppCtx`, `Ws`, `Tcp`, `Udp`, `ResidentCtx` and the three Task contexts `TaskCtx`, `MapCtx` and `ReduceCtx` can all call `submit`, `submit_at`, `submit_after`, `schedule_cron`, `emit`, `resident`, `push` and `broadcast` directly. The exception is the default per-process subscriber `#[on(E)]`: calling `submit`, `submit_at`, `submit_after` or `schedule_cron` inside it returns `ForbiddenOrigin` (500 `task_forbidden_origin`); `#[on(E, once)]` and `#[on(E, durable)]` are not restricted, see [Event subscriptions](#event-subscriptions) in section 6. Task contexts are passed to handlers by reference, for example publishing an Event from a Task:

```rust
impl NormalTask for Heartbeat {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        ctx.emit(HeartbeatBeat { origin: format!("{:?}", ctx.origin()) })?;
        Ok(())
    }
}
```

In tests, `Running::app()` gives a `&AppCtx`; call `.clone()` when ownership is needed. `MapCtx` produces children with `emit_child(key, child)` and `emit_children`; `emit` always publishes an Event. The prelude imports these extension traits anonymously; the named paths such as `kxed::AppCtxTasks` remain available. Without `TaskPlugin`, before the startup barrier or after drain, submissions return `TaskSubmitError::Closed`.

Task handlers read services provided by business plugins through `ctx.require_state::<YourService>()?`, the same spelling as in an HTTP handler and in `ResidentCtx`, and typed config through `ctx.app().config::<YourConfig>()`; Map and Reduce work the same way. These dependencies come from the process that actually executes the task: after adding instances, each instance uses its own connection pool and service, and business handlers need no change. A Task does not inherit the HTTP request or the authorized identity; business identifiers such as tenants and accounts go into the task input and are validated and used by the handler.

The audit actor travels with the task: a Task submitted in an HTTP handler runs as the submitter, `current_actor()` and `ctx.actor()` inside the handler both return the submitter, and audit columns record it; Cron occurrences run as `cron`, and submissions without an actor scope run as `system`. In `otel` builds the Task record also carries the trace context of the submission, and the executing `task.run` span belongs to the same trace as the submitting request.

Every `submit` method takes the options as a required argument, so the call site shows whether this submission carries an idempotency key, a retry policy or a time limit; there is no shorter form. When nothing needs changing, submit with `TaskOptions::default()`: its result limit follows the declared `max_result` of the Task, so the call site does not repeat that number. Append `with_max_result(bytes)` only when this submission must tighten the result limit below the declaration; the argument must be at least `64` and at most the declared `max_result`, and an out-of-range value returns `TaskOptionsError` at submission. The other optional settings are chained the same way: `with_timeout`, `with_deadline` (mutually exclusive with the former), `with_retry`, `with_idempotency_key`, `with_cancellation`, `with_affinity`, `with_priority`.

`TaskHandle<T>` has four methods: `id()` returns the opaque `TaskId`, `status().await` returns a `TaskStatus`, `result().await` waits for the final state and returns `Arc<TaskOutcome<T::Output, T::Error>>`, and `cancel().await` requests cancellation. Dropping a handle does not cancel the Task.

| `TaskStatus` | Meaning |
|---|---|
| `Scheduled`, `Queued`, `Running`, `Mapping`, `WaitingChildren`, `Reducing` | Not final |
| `Succeeded`, `Failed`, `Cancelled`, `DeadlineExceeded`, `Lost`, `Dead` | Final; `is_terminal()` is true |

The variants of `TaskOutcome` match the final states: `Succeeded(O)`, `Failed(TaskFailure<E>)`, `Cancelled`, `DeadlineExceeded`, `Lost`. `Dead` is the failure final state of a `dead_letter` declaration; `TaskHandle::status()` reads `Dead` while the result is still `TaskOutcome::Failed`. `TaskFailure::Business(E)` is the `Err` returned by the handler itself; the other variants are timeout, panic, codec, oversized result, retries exhausted, certainly not executed (`NotExecuted`), unknown result (`Indeterminate`), unreadable record (`Unreadable`) and no available executor. `TaskFailure::business_error()` extracts the business error from `Business`, `Map`, `Reduce` and `RetryExhausted`.

### Retries and error classes

Pick the form by what you want:

| You want | Write |
|---|---|
| A failure ends the Task, no retries | Nothing; this is the default |
| Business errors and 500s are retried too, and what is left goes to a person (sending mail, calling an external API) | Declare `#[task(dead_letter, retry = "at_least_once")]` and give every submission `with_idempotency_key`; the error type is the default `AppErr` or a `#[derive(kxed::CallFailure)]` enum (any other type fails to compile), and 4xx and `Settled` errors are not retried and go straight to the dead letters |
| Retry only attempts that certainly did not run, or choose your own count and interval | `with_retry(RetryPolicy::fixed(..))` or `exponential(..)` at submission, plus `with_retryable_failures(&[..])` as needed |

The details follow; the full map of the class names is in the [glossary's failure classification table](../GLOSSARY.md#失败分类).

There are no retries by default. `#[task(retry = "at_least_once")]` makes `RetryPolicy::at_least_once()` the default policy of that Task: 10 attempts with exponential backoff from 500ms, opting into `RetryableFailure::AT_LEAST_ONCE`, the same preset as durable subscriptions. Submissions and Cron occurrences that do not call `with_retry` use the declared policy; `with_retry` overrides it, and passing `RetryPolicy::none()` turns retries off. Map and MapReduce children use the retry policy in effect for the root and ignore the `retry` declared on the child type. `RetryPolicy::fixed(max_attempts, backoff)` and `RetryPolicy::exponential(max_attempts, initial)` by default retry only attempts that certainly never ran the handler; classes that may already have produced side effects must be opted in with `with_retryable_failures(&[..])`, and the set passed in replaces the default set entirely. `exponential` waits `initial × 2^(n-1)` before the n-th retry, capped at 1 hour; both policies add up to 25% jitter. Like the `with_*` methods of `TaskOptions`, the `RetryPolicy` constructors return the value directly, and out-of-range attempts, backoff and attempt timeouts are reported as `TaskOptionsError` by `validate` and at submission.

| `RetryableFailure` | Meaning | Default for `fixed` and `exponential` |
|---|---|---|
| `NotExecuted` | The affinity target refused, shut down, or the request was never delivered; the handler certainly did not run | Retried |
| `Indeterminate` | The request reached the remote side but the result is unknown; the handler may have run | Not retried |
| `AttemptTimeout` | The local attempt deadline expired; the handler may have produced side effects | Not retried |
| `Business` | The handler returned `Err(E)` | Not retried |
| `Panic` | The handler panicked | Not retried |
| `Codec` | Encoding or decoding the input or result failed | Not retried |

Opting into any class other than `NotExecuted` with `max_attempts > 1` also requires `with_idempotency_key`, or `TaskOptions` validation fails; the same holds for a policy written on the declaration, and the submission returns `RetryRequiresIdempotency`. Once `Business` is opted in, `NormalTask::should_retry(&error)` decides which business errors are retried; returning `false` marks an error as permanent, and the outcome is `TaskFailure::Business` rather than `RetryExhausted`. The default calls the same decision as [durable subscriptions](#event-subscriptions), `CallFailure::retry_class()`: for the default `AppErr` and `#[derive(CallFailure)]` error enums, `Settled` errors (4xx, business rejections) are not retried, while 503, 502, 504, framework errors with a retry class and unclassified 500s (`AppErr::internal`, including one wrapped in a `transparent` variant) are retried; a Task declaring `retry = "at_least_once"` requires the retried error type to implement `CallFailure` just like a durable subscription (for `map` and `map_reduce` that is the child's error type), otherwise it does not compile; when only the submission opts `Business` in with `with_retry`, the macro cannot see the policy and error types that do not implement `CallFailure` are always retried, so add `#[derive(kxed::CallFailure)]` when a Task must tell a rejection from a transient failure. Override `should_retry` to change the decision and fall back to `error.retry_class() != FailureClass::Settled` for the remaining cases; what `class()`, `retry_class()` and `may_have_executed()` each answer, and how the two retry gates and the same-named variants line up, is listed in the [glossary's failure classification table](../GLOSSARY.md#失败分类).

### Errors from submitting and reading results

The errors of submission (`submit` and friends), `status()`, `result()`, `cancel()` and `TaskService::lookup` all convert to `AppErr`, so handlers can use `?` directly. Status codes are split by whether a retry could run the work twice; the rules are shared with other capabilities and summarized in "Cross-capability calls at a glance" at the end of section 9:

| Status | code | Meaning |
|---|---|---|
| 503 with `Retry-After: 1` | `task_closed`, `task_no_executor`, `task_admission_timeout`, `task_results_full`, `task_storage_unavailable`, `task_storage_overloaded`, `task_owner_unavailable` | Certainly not written or not executed; the client can back off and retry |
| 504 | `commit_unknown`, with an extra `task_id` in the response (`schedule_id` for Cron) | The storage commit outcome is unknown and the Task may have been admitted. The client queries by `task_id` instead of resubmitting directly |
| 504 | `task_timeout` | A control operation timed out and may have taken effect |
| 413 | `task_too_large` | The input or the declared result exceeds the configured limit |
| 400 | `task_invalid_trigger`, `task_invalid_page`, `task_invalid_key`, `task_invalid_idempotency_key`, `task_invalid_affinity_key`, `task_invalid_deadline`, `task_invalid_id` | The trigger, page parameters, key, idempotency key, affinity key, deadline or id text supplied by the request is invalid; `IdempotencyKey::new`, `CronSchedule::parse`, `TaskId::from_str` and friends can use `?` directly in a handler |
| 409 | `task_idempotency_conflict`, `task_cancelled` | The idempotency key is taken by a submission with different content, or the submission was cancelled beforehand |
| 404 | `task_not_found` | The id never existed, the record was reclaimed, or the type or version does not match the declaration |
| 410 | `task_result_expired` | The final result is past `tasks.results.ttl` while the record is still within its grace period |
| 500 | `task_internal` | Internal errors such as storage corruption, codec failures or option values fixed in code; the body is fixed to `internal error` and the original text only goes to the log |
| 500 | `task_forbidden_origin` | A Task or Cron schedule was submitted inside a per-process subscriber `#[on(E)]`; move it to `#[on(E, once)]`, `#[on(E, durable)]` or the emitting side |

To let clients retry submissions safely, take a stable idempotency key from the request (for example the `Idempotency-Key` header) and put it into `with_idempotency_key`; repeated submissions with the same key get back the same `TaskId`.

`status()` does not block and returns a snapshot of the current state; `result()` waits until the final state. Calling `status()` right after submission usually gives `Queued` or `Running`; use `TaskStatus::is_terminal()` to check whether it has finished. To let the HTTP request return immediately and the caller come back later, give the caller `handle.id()` and later call `lookup::<T>(id)` on `TaskService` to get a typed handle again.

### Dead letters, priorities and queues

A Task whose failures need manual handling declares `dead_letter`. Exhausted retries, non-retryable business errors, panics, attempt timeouts, codec failures and loss after exhausted takeovers all put it into `Dead`, kept for `tasks.dead_letter_retention` (default `7d`); `Cancelled` and `DeadlineExceeded` do not become dead letters. The operations entry points are on `TaskService`:

```rust
#[task(dead_letter)]
pub(crate) struct ChargeCard {
    order: u64,
}

async fn replay(ctx: AppCtx) -> Result<(), AppErr> {
    let service = ctx.require_state::<kxed::TaskService>()?;
    let page = service.dead_letters(kxed::DeadLetterQuery::default()).await?;
    for letter in page.letters {
        service.requeue_dead(letter.id).await?;
    }
    Ok(())
}
```

`dead_letters` pages by the time of dead-lettering; `identity` filters one kind of declaration, `limit` takes 1..=256 (default 64), and `next` is the cursor of the next page. `requeue_dead(id)` atomically deletes the dead letter and admits a new `TaskId` with the same declaration, input, idempotency key and priority, with attempts starting from 0 and without the original deadline; the old id reads as not found afterwards. `purge_dead(ids)` expires up to 256 dead letters immediately, and terminal-record reclamation deletes them. In-memory mode has no dead letters, and a `dead_letter` declaration fails to register in in-memory mode. For the full version that wraps these three methods in token-protected operations HTTP routes, see the [task-queues example](../../examples/task-queues/README.md).

`TaskService::backlog()` counts the backlog: the unfinished records in the shared storage per declaration (identity and version) and per state, the same answer on every process. The whole count is bounded by `tasks.storage.startup_timeout` and returns `TaskControlError::Timeout` when it runs over; in-memory mode returns an empty list. The `kxed_task_*` metrics only cover the local process, so use this for the cluster backlog. The operations routes of the task-queues example include it as well.

Priority is declared with `#[task(priority = "high")]` and overridden per submission with `TaskOptions::default().with_priority(kxed::TaskPriority::Low)`; the override is not part of the idempotency fingerprint. Within one queue, higher priority is claimed and run first, and equal priorities go by due time; sustained high-priority traffic keeps low priority waiting, so use queues when isolation is needed. Cron occurrences use the declared priority, and `schedule_cron` returns `TaskOptionsError::CronPriority` when its options give a different priority.

A queue isolates the concurrency of one kind of Task from other Tasks, for example so that report exports cannot take every execution slot:

```toml
[queues.reports]
concurrency = 2
```

This goes into `config/tasks.toml`, and the declaration writes `#[task(queue = "reports")]`. Tasks in the same queue run at most `concurrency` at a time on each process (including inbound remote executions), and other queues keep running when its slots are used up. A process with `consume = false` does not claim this queue from storage, while local submissions are still bound by its concurrency. The environment variable form is `KXED__TASKS__QUEUES__REPORTS__CONCURRENCY=2`: the variable name is upper case and the whole key is lowercased on load, so a queue name with upper-case letters or `.` can only be configured in a file, and one with `-` only through Compose or Kubernetes env entries; see the `tasks.queues.<name>.concurrency` row in the [configuration reference](../CONFIGURATION.md). Declaring a queue that is not configured makes `TaskPlugin` refuse to start during registration.

### Sending transactional mail

The framework ships no mail client; receipts and notifications are sent by the application with a mature SMTP library (for example lettre) or a mail service SDK, see the scope in [SPEC section 1.1](../SPEC.md#11-能力边界). Prefer sending from a `#[on(E, durable)]` subscriber: a durable subscription is itself a durable Task with built-in exponential backoff retries (10 attempts, starting at 500ms) that opt in `Business`; failures are routed by `retry_class()`, and exhausted or non-retryable deliveries go to the dead letters. An SMTP 4xx reply means the server did not take the message, so it returns 503 (`NotExecuted`) and is retried with backoff; a dropped connection or an interrupted read or write may come after the server took the message, so it returns 502 `mail_interrupted` (`Indeterminate`), is also retried with backoff, and the fixed `Message-ID` lets the receiving side recognize the duplicate; an invalid address or a permanent rejection by the server (5xx replies) returns a 4xx, which is `Settled` and goes straight to the dead letters without another send. Build the mail client in main and put it into AppState with `App::provide(mailer)`. The complete compiled version lives in the [mailer example](../../examples/mailer/README.md): `send_receipt` in `src/mail.rs` sends the receipt with lettre 0.11 and maps the SMTP result to `AppErr` by the rules above, and `src/tests.rs` runs a minimal SMTP server to verify four outcomes: accepted, permanently rejected, temporarily rejected with 4xx, and disconnected after DATA. The guide project does not use lettre.

When mail goes through a durable subscription, the `#[on(OrderPaid, durable)]` handler takes the mailer from `ctx` and calls `send_receipt`, and the publisher sends `OrderPaid` with `emit_durable`; the rules for subscriptions and `emit_durable` are in [Event subscriptions](#event-subscriptions) in section 6, and the complete code is `src/paid.rs` in the mailer example. To resend safely after `CommitUnknown`, the publisher uses `emit_durable_with_key(IdempotencyKey::new(format!("order:{customer}:{order_id}"))?, OrderPaid { .. })`, and resending the same order for the same user does not deliver twice. At least once means a message the SMTP server accepted can be sent again when the acknowledgement is lost on the way back; SMTP has no idempotency key, so build a fixed `Message-ID` from `ctx.durable_delivery_key()` and the receiving side can recognize the duplicate. When duplicates are not acceptable, record the sent state by order number in the business database and check it before sending; when the mail service API supports an idempotency key, pass the order number. `src/paid.rs` in the mailer example uses this form: `POST /orders/{order}/paid` publishes the event, and the tests verify that the receipt is sent by the subscriber with a `Message-ID` taken from the delivery key.

Mail can also be sent from a Normal Task, but a Normal Task neither retries nor dead-letters by default: a single SMTP 503 settles as `Failed(Business)` and the mail is never sent. To get the same outcomes as the durable subscription, declare `#[task(dead_letter, retry = "at_least_once")]`: `at_least_once` is the same preset as the durable delivery (10 attempts with exponential backoff from 500ms, opting in `NotExecuted`, `Indeterminate`, `AttemptTimeout`, `Business` and `Panic`; only `Codec` is not retried), and both are updated together when the framework adds a class. It opts in classes that may already have run, so every submission needs `with_idempotency_key`, otherwise it returns `RetryRequiresIdempotency`. When a submission instead chooses only part of the set with `with_retryable_failures`, without `Indeterminate` an attempt handed to another process at N>1 whose result is unknown settles directly as `Failed(Indeterminate)`, and without `Panic` one handler panic ends the Task; the durable subscription retries with backoff in both cases. `run` calls the same `send_receipt`: errors returning 503 or 502 are retried by `retry_class()`, and a 4xx goes to the dead letters on the first attempt. `POST /orders/{order}/receipt` in the mailer example is this alternative: `SendReceipt` declares `dead_letter` and `retry = "at_least_once"`, and `queue_receipt` only adds the idempotency key, made of the JWT subject plus the order number. On both paths the recipient comes from the `email` claim of the JWT, never from the request body, otherwise any client could make the service send mail to any address.

### One-off admin commands

Commands such as migrations, seeds, dead letter replay and manual Task submission share the configuration and the Task storage of the service processes, but must not claim Tasks, scan Crons, host Residents or join the cluster the way a service process does. Branch on the command line in main and call `App::run_command(loader, command)` in the command branch:

<!-- not compiled: the branch in main; the command body is defined by the application -->
```rust,ignore
#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    let app = App::new().version(env!("CARGO_PKG_VERSION"));
    match std::env::args().nth(1).as_deref() {
        Some("replay-dead-letters") => {
            let replayed = app.run_command(ConfigLoader::new(), replay_dead_letters).await?;
            println!("replayed {} dead letters", replayed.len());
            Ok(())
        }
        _ => app.run().await,
    }
}
```

The compilable, tested version is in the [admin commands of the plugin-stack example](../../examples/plugin-stack/README.md#管理命令): `compose()` returns the routes and plugins shared by the service process and the command, and `touch-note <id>` submits one Task through `run_command` and exits; the body of the `replay-dead-letters` command above is `async fn replay_dead_letters(ctx: AppCtx) -> kxed::Result<Vec<TaskId>>` in `src/command.rs` of the [task-queues example](../../examples/task-queues/README.md#运行), which lists every dead letter page by page before calling `requeue_dead` on each.

`run_command` overrides these keys on top of `loader` before starting: `tasks.execution.enabled`, `tasks.scheduling.enabled`, `residents.hosting.enabled` and `server.public.enabled` become `false`; `fabric.seeds` is emptied and `fabric.placement.expected_nodes` and `quorum` become 1; Fabric and HTTP bind `127.0.0.1:0`; no management listener is opened and `server.addr_file` is not written. `App::cron` declarations are not scheduled in the command process, and `App::http_bind`, `ws_bind` and `management_bind` are ignored. `command` receives an `AppCtx` and takes `TaskService` and other runtime state from it; when it returns the entry point shuts down, and a failed command shuts down first and then returns the command's error. Tasks submitted and Crons scheduled by the command land in the shared storage and are executed by the service processes.

`run_command` loads its own configuration, so the `App` of the command branch does not call `runtime_config`. An application section that the service process reads in main is not read by the command branch, so register it with `kxed::config_section!(AppConfig)`; otherwise startup under `config.strict` reports an unclaimed namespace. With `KXED_CONFIG_CHECK=1` it prints the check report for the overridden configuration and exits without running the command: 0 when the check passes, 78 when the configuration fails to load or the check fails. Plugins registered by the application start as usual; whether plugins with background work (for example the Search sync relay) are registered in the command branch is up to the application.

## 5. Cron

Cron is the fourth Task trigger, not a separate mechanism: every due occurrence creates a new Task instance that follows exactly the same execution, retry and result path as `submit`.

`CronSchedule::parse` accepts 5, 6 or 7 fields. Five fields are `minute hour day month weekday`; six fields add seconds at the front; seven fields add the year at the end. `"0/5 * * * * *"` runs every 5 seconds.

Five-field weekdays follow crontab numbering: 0 and 7 are Sunday and 1 is Monday, so `"0 9 * * 1-5"` is 9:00 UTC on weekdays. To schedule in local time, prefix a zone: `"CRON_TZ=Asia/Shanghai 0 9 * * 1-5"` is 9:00 Shanghai time on weekdays, and `"CRON_TZ=America/New_York 0 9 * * *"` stays at 9:00 New York time across daylight saving changes. A local time skipped when clocks spring forward does not fire that day, and a local time repeated when clocks fall back fires once; keep plans that must run daily out of 01:00-03:00 local time. Day of month and day of week cannot both be restricted: `"0 0 1,15 * 1"` is rejected, because crontab combines them with "or" while the engine uses "and"; when "or" is needed, schedule two plans. Six and seven fields accept weekday names `SUN`-`SAT` only, for example `"0 0 9 * * MON-FRI"`; a number makes `parse` return `TriggerError::CronSyntax`, because the same `1` is Monday in crontab and Sunday in six- and seven-field cron, so adding a seconds field to a five-field expression cannot silently move it to another day. In six and seven fields both restrictions combine with "and". The seven-field string returned by `normalized()` uses engine numbering for weekdays (1 is Sunday); read it back with `CronSchedule::parse_normalized`.

`App::cron(task, schedule, options)` registers a schedule at assembly time, with the Task's `identity` as the schedule name. To run several schedules of the same Task type, name each one with `App::cron_named(name, task, schedule, options)`; names are 1..=256 bytes, the same limit as an identity, and a duplicate name under one Task type fails startup. The name length and the Cron options are checked at registration: the options' priority must equal the priority the Task declares, and they cannot carry an absolute deadline or a cancellation token. The `KXED_CONFIG_CHECK=1` preflight and `start` report these errors with the same message, without waiting for startup. A runnable version with two named schedules for one Task type is in the [task-queues example](../../examples/task-queues/README.md#声明).

The schedule is declared by name after every plugin is ready and before startup completes; on failure startup rolls back and `run()` returns an error naming the Task identity. Errors that need the storage to show up, such as a payload over the limit or unavailable storage, appear at this step.

Two switches decide whether this process schedules and whether it executes:

| Config key | Environment variable | Default | When turned off |
|---|---|---|---|
| `tasks.scheduling.enabled` | `KXED__TASKS__SCHEDULING__ENABLED` | `true` | This process stops scanning durable Cron and claiming Map/MapReduce roots. Now, At, After and Cron can still be submitted; admitted records wait for a process with the matching capability |
| `tasks.execution.enabled` | `KXED__TASKS__EXECUTION__ENABLED` | `true` | This process stops claiming Normal tasks and Map children. Other execution instances claim them from the same storage; with no executor for the moment, records stay in the database |

The two switches are independent. At and After for durable Normal tasks are claimed by execution instances by their due time in the database and do not depend on scheduling. Running this guide's Cron at N=1 needs both switches on, one to create occurrences and one to execute Tasks. A standalone TaskPlugin without storage uses in-memory scheduling; its capability and failure semantics are in the [Task contract](../SPEC.md).

Append a heartbeat Task and metrics rendering to the end of `src/jobs.rs`:

```rust
use std::sync::atomic::{AtomicU64, Ordering};

static HEARTBEATS: AtomicU64 = AtomicU64::new(0);

#[task]
pub(crate) struct Heartbeat;

impl NormalTask for Heartbeat {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        HEARTBEATS.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

/// Custom metrics are appended after the framework `/metrics` output, still in Prometheus text format.
pub(crate) fn render_metrics() -> String {
    format!(
        "# TYPE chat_heartbeats_total counter\nchat_heartbeats_total {}\n",
        HEARTBEATS.load(Ordering::Relaxed)
    )
}
```

The `metrics_renderer` closure is called synchronously on an async worker for every scrape, and no timeout can preempt it: it should only read counters in memory, with no blocking I/O, database queries or long lock holds; otherwise a scrape occupies a worker that Fabric and other business handlers share, and everything slows down together.

The framework does not compensate for failed occurrences automatically; a business that needs compensation decides it itself, using the occurrence as the idempotency key.

### Downtime backlog and overlap

In durable mode the schedule cursor lives in the database. When the whole cluster, or every scheduling process, comes back after a stop, the default `CronMisfire::CatchUp` replays the backlog: every occurrence that fell due during the stop fires, at most 32 per schedule per round, until the cursor reaches the current time. The 5-second heartbeat above replays about 17280 times after a one-day stop. A schedule that should not replay declares a misfire policy on its `CronSchedule`:

| Spelling | After recovery |
|---|---|
| Default, `CronMisfire::CatchUp` | Replays every missed occurrence |
| `.with_misfire(CronMisfire::Latest)` | Merges the backlog into one run at the last due time |
| `.with_misfire(CronMisfire::Skip)` | Skips the backlog; the last due time still fires when it is no more than `tasks.cron.misfire_grace` (default 1 minute) late |

When the previous occurrence of a schedule has not finished and the next one falls due, the default `CronOverlap::Allow` fires anyway, so several processes may run different occurrences of one schedule at the same time. `.with_overlap(CronOverlap::Skip)` skips occurrences that fall due before the previous one finishes; `.with_overlap(CronOverlap::Queue)` holds the cursor and handles the backlog with the misfire policy once the previous one finishes. The check reads the task state of the most recent occurrence of this incarnation; queued, running and waiting for a retry all count as unfinished. After `with_overlap` is added to an existing schedule, the new incarnation keeps the old cursor, and the first check cannot see an occurrence of the old incarnation that is still running, so the two may overlap once. For example `CronSchedule::parse("0 0 * * * *")?.with_misfire(CronMisfire::Latest).with_overlap(CronOverlap::Skip)` is an hourly report that replays only the latest hour after a stop and skips a run while the previous one is still going.

Both policies are stored in the schedule template in the database, and every process sharing the store follows the same copy. A policy is part of the schedule content: a named schedule that changes only its policy keeps its cursor and handles the backlog with the new policy; a content schedule with a different policy gets a different id. The serde form of `CronSchedule` carries only the expression, not the policies. Explicit in-memory mode without storage accepts only the default policies and returns `TriggerError::CronPolicyNeedsStorage` for others; in-memory mode jumps to the current time when it falls more than 32 occurrences behind, see [SPEC section 7.5](../SPEC.md#75-trigger-和-cron-occurrence).

### Changing or cancelling a schedule

Schedules have two kinds of id. `App::cron` and `TaskService::declare_cron(name, task, schedule, options)` create named schedules, whose id is derived from the Task's `identity`, `version` and the schedule name, independent of the content: after you change the expression, payload or options and redeploy, startup atomically replaces the old schedule with the new one under the same id, the old schedule stops firing, and there is no cancelled intermediate state; when the content is unchanged nothing is written, so declaring on every startup is safe. The new schedule starts from the first trigger after the replacement, and occurrences the old expression had backlogged are not caught up. During a rolling deployment of old and new versions, the content declared by the most recently started process wins. A changed `version` is a separate schedule namespace: schedules of the old version are no longer scanned by any process, so they never fire. Explicit in-memory mode without storage replaces by name as well, but its id is derived from the name together with the content: changed content gets a new id, and the old schedule with the same name is cancelled after the new one is published; with several processes, each keeps only the most recently declared schedule of a name.

After you remove an `App::cron` or `App::cron_named` line and redeploy, a process with scheduling capability cancels the schedule that line created when it starts. This startup reconciliation only touches named schedules created by `App::cron`; schedules created at runtime with `ctx.declare_cron` and `ctx.schedule_cron` are left alone, and admin commands and processes with `tasks.scheduling.enabled` turned off do not reconcile. If the storage is unavailable during reconciliation, it writes one warn and does not block startup; the next startup reconciles again. A cancelled named schedule is recreated on the next startup by an `App::cron` line that is still there. During a rolling deployment an old-version process that restarts reconciles against its old declarations; to keep it from cancelling an `App::cron` the new version just added, raise the deployment setting `tasks.cron.generation` (environment variable `KXED__TASKS__CRON__GENERATION`) on every release, for example to the release number: a process of an older generation neither rewrites nor cancels schedules of a higher generation. Rolling back to the previous artifact needs no rebuild: with the old generation, the schedules the new version declared keep firing unchanged and the old processes do not overwrite them with the old plans; to make the old declarations take effect again and retire the schedules the new version added, give the rolled-back processes a generation higher than the current one. Without it the generation is 0 and within one generation the most recently started process wins, so after a release that adds an `App::cron`, check with `ctx.cron_schedules` in a service process that the new schedule is still there and roll the new-version processes once more if it is not, see [SPEC section 7.5](../SPEC.md#75-trigger-和-cron-occurrence). Reconciliation writes one warn carrying the current generation when it cancels schedules; the reference deployments only carry the placeholder generation `1`, and the release and rollback steps for each of them are in [EC2](../../deploy/ec2/README.md), [Kubernetes](../../deploy/k8s/README.md) and [Compose](../../deploy/compose/README.md). Reconciliation treats the `App::cron` lines of the starting process as the complete set: when two different binaries share one Task store and both compile in the same Task type, they cancel each other's schedules, so give them different `tasks.storage.namespace` values. Explicit in-memory mode without storage does not reconcile: during a rolling deployment of several processes, an old process that is still running announces the removed schedule to the new processes and it keeps firing; after removing an `App::cron` line, start again only after every process has stopped, or list the schedules with `ctx.cron_schedules` in a service process and `cancel` each one through `ctx.lookup_schedule`. Admin commands do not join the cluster and cannot see these schedules.

`ctx.schedule_cron(task, schedule, options)` creates content schedules, whose id is derived from `identity`, `version`, the normalized expression, the payload and the options. Calling it again with the same content gives the same schedule; changed content makes a different schedule, the old one is still in the database and fires alongside the new one, so cancel it to stop it. `CronHandle` has `id()` and `cancel()`; after a restart, when the old handle is gone, call `ctx.lookup_schedule::<T>(id)` with the saved id to get the handle back and then `cancel()`. After a named schedule is replaced, `cancel()` on a handle obtained before the replacement returns `Superseded`; to cancel the current schedule, call `ctx.declare_cron` or `ctx.lookup_schedule` again.

`ctx.cron_schedules::<T>(after, limit)` lists the schedules under `T`'s current declaration that will still fire, paged in ascending id order with `limit` in 1..=256; each row is a `CronScheduleInfo` with `id`, `name` (named schedules only), `expression` and `next_due`. Content schedules that `App::cron` created before it switched to named schedules are not cancelled automatically; find them with it, then `lookup_schedule` and `cancel()`. The example below walks the pages with the `after` cursor until a page comes back empty and cancels every content schedule of `Heartbeat`:

```rust
async fn cancel_stale_heartbeats(ctx: AppCtx) -> Result<(), AppErr> {
    let mut after = None;
    loop {
        let page = ctx.cron_schedules::<jobs::Heartbeat>(after, 256).await?;
        let Some(last) = page.last() else {
            return Ok(());
        };
        after = Some(last.id);
        for schedule in page {
            if schedule.name.is_none() {
                ctx.lookup_schedule::<jobs::Heartbeat>(schedule.id).await?.cancel().await?;
            }
        }
    }
}
```

At this point the full content of `src/main.rs` is:

```rust
mod jobs;
mod web;
mod ws;

use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    // Parse our own config section before startup, so invalid values fail before any listener binds.
    let runtime = App::exit_on_config_error(RuntimeConfig::load())?;
    App::exit_on_config_error(runtime.repository().section::<web::ChatConfig>())?;

    let app = App::new()
        .runtime_config(runtime)
        .routes(|router| {
            router
                .route("/", get(index))
                .route("/config", get(web::show_config))
                .route("/echo", post(web::echo))
                .route("/digest", post(jobs::digest));
        })
        .ws("/ws", ws::chat)
        .cron(
            jobs::Heartbeat,
            CronSchedule::parse("0/5 * * * * *")?,
            TaskOptions::default(),
        )
        .metrics_renderer(jobs::render_metrics);
    app.run().await
}

async fn index() -> &'static str {
    "chat backend\n"
}
```

### Verification

```bash exec
sleep 7
curl --silent http://127.0.0.1:8080/metrics | grep '^chat_heartbeats_total'
```

Expected output (`<n>` is a count that grows with uptime and is at least `1`):

```text output
chat_heartbeats_total <n>
```

## 6. Resident: stateful rooms

A chat room needs an object like "the current message count of this room": calls must be serialized, state must be rebuildable from storage, and only one instance in the whole cluster may change it at any moment. That is a Resident.

`#[resident(...)]` goes on the `impl Resident for Type { .. }` block written by the business, which contains only `activate`, `tick` and `deactivate`; the macro fills in the associated types, constants and message dispatch. Each message is a separate type with an `impl Handles<Message> for Type` marked `#[handles]`, which declares the `Reply` of that message and implements `handle`. `#[handles]` registers the message on this Resident, and an impl without it fails to compile.

| Parameter | Required | Notes |
|---|---|---|
| `max_call`, `max_reply` | No | Encoded byte limits, 16 KiB each when omitted (the same default as `#[task]`), at most `65024` (64 KiB minus 512 bytes reserved for the frame header) |
| `error` | No | Business error type shared by every message, `Serialize + DeserializeOwned + Clone`; `AppErr` when omitted |
| `namespace` | No | Defaults to the type name. It is the only identity of the entity kind and the source of the wire key; changing it means a different kind of entity |
| `tick` | No | humantime string such as `tick = "5s"`; omitted means no periodic callback |
| `idle` | No | humantime string; `"0s"` keeps the entity resident until it migrates or the process exits; when omitted the process-level `residents.idle_timeout` (default `5m`) applies |
| `version` | No | Defaults to `1`; when the owner's version differs the caller gets `NotRegistered`. Raise it when changing the `error` type |

On the wire each message is identified by the last segment of its type name, and `#[handles(message = "Say")]` can pin it explicitly. Renaming a message type means a different message, and during a rolling upgrade old owners answer the new name with `NotRegistered`. The shapes of the message and the reply each count toward the fingerprint, so changing fields also requires a new message name or a higher `version`.

`activate` is the only rebuild entry point. The framework never moves memory between processes: when ownership moves to another process, the old owner deactivates with `Relocated` and the new owner runs `activate` again, where the business reads state back from its own storage. `deactivate` decides whether to persist, and `ctx.fence()` is a monotonically increasing 64-bit token that lets the storage layer use `UPDATE ... SET fence = $fence ... WHERE fence <= $fence` as an optimistic lock against split brain; the fence does not change within one activation, so equal values must pass, and only a larger fence in storage means another owner has taken over. With real storage, `activate` must first run a conditional update that only writes the fence and then read the state back (for example a single `UPDATE` with `RETURNING`); otherwise a late write from the predecessor still succeeds, or lands between the read and the fence bump, and is overwritten on the new owner's next save. The full SQL is in [`examples/resident-sql`](../../examples/resident-sql/README.md).

`tick` and every `handle` share one actor loop, so they own `&mut self` exclusively, never run concurrently with calls, and fire only on the current owner. The first tick waits a full interval, ticks missed while the process was stalled are not replayed, and a tick does not reset the idle timer.

Create `src/rooms.rs`:

```rust
use kxed::prelude::*;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// This guide uses an in-process table instead of real storage. It is not shared across processes; a real
/// business uses a database or other cluster-readable storage here, so `activate` can rebuild state on a new owner.
static STORE: LazyLock<Mutex<HashMap<String, RoomState>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Clone, Default)]
struct RoomState {
    posts: u64,
    last: String,
}

fn load(room: &str) -> RoomState {
    STORE
        .lock()
        .expect("room store lock")
        .get(room)
        .cloned()
        .unwrap_or_default()
}

fn save(room: &str, state: &RoomState) {
    STORE
        .lock()
        .expect("room store lock")
        .insert(room.to_owned(), state.clone());
}

pub(crate) struct ChatRoom {
    room: String,
    state: RoomState,
    unsaved: u64,
}

/// Writes one message; the reply is the message count after the write.
#[derive(Deserialize, Serialize)]
pub(crate) struct Say(String);

#[derive(Deserialize, Serialize)]
pub(crate) struct Snapshot;

#[derive(Deserialize, Serialize)]
pub(crate) struct RoomSnapshot {
    posts: u64,
    last: String,
    unsaved: u64,
}

#[resident(
    namespace = "chat.room",
    max_call = 1024,
    max_reply = 1024,
    idle = "10m",
    tick = "5s",
)]
impl Resident for ChatRoom {
    async fn activate(ctx: &ResidentCtx) -> Result<Self, AppErr> {
        let room = ctx.id().as_str().to_owned();
        let state = load(&room);
        Ok(ChatRoom {
            room,
            state,
            unsaved: 0,
        })
    }

    async fn tick(&mut self, _ctx: &ResidentCtx) -> Result<(), AppErr> {
        if self.unsaved > 0 {
            save(&self.room, &self.state);
            self.unsaved = 0;
        }
        Ok(())
    }

    async fn deactivate(&mut self, _reason: kxed::DeactivateReason) {
        save(&self.room, &self.state);
        self.unsaved = 0;
    }
}

#[handles]
impl Handles<Say> for ChatRoom {
    type Reply = u64;

    async fn handle(&mut self, Say(text): Say, _ctx: &ResidentCtx) -> Result<u64, AppErr> {
        self.state.posts += 1;
        self.state.last = text;
        self.unsaved += 1;
        Ok(self.state.posts)
    }
}

#[handles]
impl Handles<Snapshot> for ChatRoom {
    type Reply = RoomSnapshot;

    async fn handle(&mut self, _: Snapshot, _ctx: &ResidentCtx) -> Result<RoomSnapshot, AppErr> {
        Ok(RoomSnapshot {
            posts: self.state.posts,
            last: self.state.last.clone(),
            unsaved: self.unsaved,
        })
    }
}

#[derive(Deserialize)]
pub(crate) struct SayRequest {
    text: String,
}

#[derive(Serialize)]
pub(crate) struct SayResponse {
    posts: u64,
}

pub(crate) async fn say(
    ctx: AppCtx,
    Path(room): Path<String>,
    Json(request): Json<SayRequest>,
) -> Result<Json<SayResponse>, AppErr> {
    let posts = append(&ctx, &room, request.text).await?;
    Ok(Json(SayResponse { posts }))
}

/// The write entry shared by HTTP and WebSocket; returns the message count after the write.
pub(crate) async fn append(ctx: &AppCtx, room: &str, text: String) -> Result<u64, AppErr> {
    Ok(room_ref(ctx, room)?.call(Say(text)).await?)
}

pub(crate) async fn snapshot(
    ctx: AppCtx,
    Path(room): Path<String>,
) -> Result<Json<RoomSnapshot>, AppErr> {
    Ok(Json(room_ref(&ctx, &room)?.call(Snapshot).await?))
}

fn room_ref(ctx: &AppCtx, room: &str) -> Result<ResidentRef<ChatRoom>, AppErr> {
    Ok(ctx.resident::<ChatRoom>(ResidentId::new(room)?)?)
}
```

Add `mod rooms;` to `src/main.rs` and two room routes to the routes closure. At this point the full content of `src/main.rs` is:

```rust
mod jobs;
mod rooms;
mod web;
mod ws;

use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    // Parse our own config section before startup, so invalid values fail before any listener binds.
    let runtime = App::exit_on_config_error(RuntimeConfig::load())?;
    App::exit_on_config_error(runtime.repository().section::<web::ChatConfig>())?;

    let app = App::new()
        .runtime_config(runtime)
        .routes(|router| {
            router
                .route("/", get(index))
                .route("/config", get(web::show_config))
                .route("/echo", post(web::echo))
                .route("/digest", post(jobs::digest))
                .route("/rooms/{room}", get(rooms::snapshot))
                .route("/rooms/{room}/say", post(rooms::say));
        })
        .ws("/ws", ws::chat)
        .cron(
            jobs::Heartbeat,
            CronSchedule::parse("0/5 * * * * *")?,
            TaskOptions::default(),
        )
        .metrics_renderer(jobs::render_metrics);
    app.run().await
}

async fn index() -> &'static str {
    "chat backend\n"
}
```

`ctx.resident::<R>(id)` comes from the extension trait `AppCtxResidents`, which the prelude imports anonymously (named path `kxed::AppCtxResidents`), and returns `ResidentError::Closed` when the process has no Resident service or the service has drained or closed. `ResidentRef` has no lifetime and can be cloned and held across awaits. `call(message)` returns the reply declared for that message type, so `call(Say(..))` yields a `u64` directly with no other reply variants to match; `call` uses `residents.call_timeout` (default `5s`) as its deadline, `call_until(message, deadline)` sets one explicitly, and `notify(message)` delivers without waiting for a reply.

Callers write no retry loops. `Unavailable` and `Busy` during membership changes are absorbed by `residents.call_retry` (default 3 attempts) within the same call deadline; retries never extend the call past its deadline.

At `N=1` the candidate set is always the local process: a room activates locally on its first call and ticks in this process. At `N>1` the same code applies unchanged: the owner of each `(namespace, id)` is chosen by HRW over the placement view, and only the owner activates it and fires its ticks. Placement is valid only when the participating processes see the same membership view: when the number of members agreeing with the local view fingerprint is below quorum (derived from `fabric.placement.expected_nodes`, see section 8), activations and calls all return `ResidentCallError::Unavailable`, and the framework never creates a second owner for the sake of availability.

`ResidentCallError` and `ResidentError` both convert to `AppErr`, so handlers can use `?` directly. Business errors pass through their own conversion to `AppErr`: in this example the error type is the default `AppErr`, so the status and code returned from `handle` reach the HTTP client unchanged, while `AppErr::internal` still gives the client only `internal error`. Framework errors convert as in the table below, with a code in the response:

| `ResidentCallError` | Status | code | Meaning |
|---|---|---|---|
| `Unavailable`, `Busy`, `Superseded`, `Closed`, `NotRegistered` | 503 with `Retry-After: 1` | `resident_unavailable`, `resident_busy`, `resident_superseded`, `resident_closed`, `resident_not_registered` | The handler certainly did not run; back off and retry. `NotRegistered` appears during a rolling upgrade, when the owner does not yet know the type, version or message name |
| `Timeout` | 504 | `resident_timeout` | The owner may have executed; the result is unknown |
| `Interrupted`, `ReplyUndeliverable` | 502 | `resident_interrupted`, `resident_reply_undeliverable` | The owner may have executed; the result is unknown |
| `TooLarge` | 413 | `resident_too_large` | The call or reply exceeds the declared byte limit |
| `Codec`, `Panic` | 500 | `resident_codec`, `resident_panic` | Codec failure or the handler panicked |

The `ResidentError` returned by `ctx.resident` converts with the same codes: `Closed`, `Unavailable` and `Busy` give 503, `NotRegistered` (the type is not declared locally, an assembly error) gives 500.

The framework never resends a call that may have executed; whether to retry is the business's decision based on idempotency. Outside HTTP use `class()`: `Unavailable`, `Busy`, `Superseded`, `Closed` and `NotRegistered` are `FailureClass::NotExecuted`, matching 503; `Timeout`, `Interrupted`, `ReplyUndeliverable` and `Panic` are `Indeterminate`; `Business` is the executed `Settled`, and `may_have_executed` is still true; for `Activate` the `handle` did not run, `class()` comes from the business error's own `CallFailure`, and a business 503 is resent by `CallRetry`. `is_retryable()` and `may_have_executed()` have a single implementation in `CallFailure`; for `Activate` they also take the business error's answer, matching the `AppErr` produced by `?`. The framework's own automatic retries cover only `Unavailable` and `Busy`. The full placement, takeover gate and fault-tolerance boundaries are in [`RESIDENT.md`](../RESIDENT.md).

The full file tree of the project at this point:

```text
chat-backend/Cargo.toml
chat-backend/src/main.rs     App 组装、退出信号、GET /
chat-backend/src/web.rs      ChatConfig、GET /config、POST /echo
chat-backend/src/ws.rs       ChatPosted event、WS /ws
chat-backend/src/jobs.rs     WordCount 与 Heartbeat Task、POST /digest、Cron 排程、自定义指标
chat-backend/src/rooms.rs    ChatRoom Resident、GET /rooms/{room}、POST /rooms/{room}/say
```

In the tree above, `main.rs` holds App assembly, the exit signal and `GET /`; `web.rs` holds `ChatConfig`, `GET /config` and `POST /echo`; `ws.rs` holds the `ChatPosted` event and `WS /ws`; `jobs.rs` holds the WordCount and Heartbeat Tasks, `POST /digest`, Cron scheduling and custom metrics; `rooms.rs` holds the ChatRoom Resident, `GET /rooms/{room}` and `POST /rooms/{room}/say`.

### Verification

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"hello"}' http://127.0.0.1:8080/rooms/lobby/say; echo
sleep 6
curl --fail http://127.0.0.1:8080/rooms/lobby; echo
curl --silent http://127.0.0.1:8080/metrics | grep -E '^kxed_resident_tick_total|^kxed_placement_primed'
```

Expected output (`<n>` is the `tick` count, which grows with uptime and is at least `1`):

```text output
{"posts":1}
{"posts":1,"last":"hello","unsaved":0}
kxed_resident_tick_total <n>
kxed_placement_primed 1
```

`unsaved` is greater than `0` before a `tick` persists the room and returns to zero afterwards, so the commands above `sleep 6` past one tick interval before reading the snapshot.

### Event subscriptions

The WebSocket in section 3 broadcasts messages directly, and the room never learns about them. Now connect the two: every WebSocket message is first written into the room Resident, the message count after the write becomes the sequence number `seq`, and then `ChatPosted` is published as an Event. Broadcasting and counting are left to two subscribers:

| Subscription | Where it runs | Use in this example |
|---|---|---|
| `#[on(ChatPosted)]` | Once on every process | Per-process counting, the equivalent of each process's own cache |
| `#[on(ChatPosted, once)]` | Once, on the process that emitted | Broadcast to the topic; a broadcast already fans out to connections on other processes, so it runs only once |
| `#[on(ChatPosted, durable)]` | At least once through a durable Task, triggered only by `emit_durable` | Not used here, see [SPEC section 7.9](../SPEC.md#79-event) |

A subscriber is an `async fn` that takes the event itself, or `(ctx: &AppCtx, event)`; the last segment of the first parameter's type must be `AppCtx`, so `&kxed::AppCtx` works and a type alias does not. It returns `()` or `Result<(), E>`, and `Err` counts as one failed delivery. `emit` itself does not wait for subscribers to finish and returns `Result<(), Reject>`. When there are subscribers but none of them accepted the event (every local subscriber queue is full and no peer accepted it), it returns `Reject::Busy`, which becomes 503 `busy` through `?`, and the drop is counted in `kxed_event_drop_total`. One process and many processes get the same outcome, so a load test on one process already exercises the overload branch. It returns `Ok` as soon as this process or any peer accepted the event, and also when there are no subscribers at all. Use `emit_durable` for events that must be delivered.

A default subscriber `#[on(E)]` cannot admit Tasks: `ctx.submit`, `submit_at`, `submit_after` and `schedule_cron` compile, but at run time return `TaskSubmitError::ForbiddenOrigin` or `CronScheduleError::ForbiddenOrigin`, which becomes 500 `task_forbidden_origin` through `?`; the error text says that neither `#[on(E)]` nor a subscriber triggered by its emit may submit, and points to `#[on(E, durable)]` and the emitting side. A default subscriber runs once on every process, so submitting there would turn one emit into N Tasks. `#[on(E, once)]` runs once on the emitting process and `#[on(E, durable)]` is itself a durable Task, so both may submit Tasks, call `schedule_cron` and `emit_durable`, for example a durable subscriber that submits a receipt Task when an order event arrives. A `once` subscriber keeps the origin of the side that emitted the Event, so a `once` subscriber triggered by an emit inside a default subscriber also returns `ForbiddenOrigin`. The error type of a durable subscriber must implement `CallFailure` and is judged by `retry_class()`: every 4xx, a `Settled` variant of `#[derive(CallFailure)]` and a `Settled` converted from a framework error go straight to the dead letters; 503, 502, 504, a 500 without a recorded class such as `AppErr::internal` (which is what an SMTP timeout becomes through `.map_err(AppErr::internal)?`, and still is after being wrapped in a `transparent` variant or converted again through `app_err_of`), and any other error not classified `Settled` are retried with backoff. `emit`, `resident`, `push` and `broadcast` are not subject to this rule, but in a default subscriber they also run once on every process; work that must run once goes into a `once` or `durable` subscriber or onto the emitting side. The full rules are in [SPEC section 7.9](../SPEC.md#79-event).

A durable subscriber runs at least once, so its side effects must be deduplicated. When the subscriber takes a `ctx: &AppCtx` parameter, `ctx.durable_delivery_key()` returns the stable key of this delivery: it is the same on every retry of one event for one subscriber, so it can serve as the primary key of a dedup table or as the idempotency key of a downstream service. The publisher may need to resend too: every `emit_durable` call is a new event, so resending after `CommitUnknown` or `PartiallyAdmitted` runs the subscribers that were already admitted again. When the event has a stable business identifier such as an order number, use `emit_durable_with_key(IdempotencyKey::new(format!("order:{order_id}"))?, event)` instead; resending with the same key and content does not deliver again, and `emit_durable_in_with_key` is the transactional form. Each durable delivery record is a Task input, so the payload limit is about 2.5 KiB smaller than for a plain `emit`: the event payload plus the identity and the subscriber name must fit `kxed::limits::MAX_TASK_INPUT_BYTES` (63,001 bytes). When any subscriber's record does not fit, `emit_durable` returns `Encode(Reject::TooLarge)` (413) before submitting anything, and no subscriber is admitted; keep large attachments in object storage and carry a reference in the event.

Delivery records find their subscriber by its persistent identity, which defaults to `<crate name>::function_name`, the same rule as `#[task]`: moving it to another module of the same crate keeps it, while renaming the function or the crate leaves in-flight records without a subscriber. Pin the identity of a durable subscriber already in production with `#[on(E, durable, identity = "billing.on_paid")]`; while the function name stays the same, in-flight records written under the former default identity still find it. The rename procedure is in the rename table of section 4.

`ChatPosted` gains a `seq` field, so its shape changes and it explicitly writes `version = 2`: during a rolling upgrade old and new processes reject the other version of this Event instead of decoding misaligned fields.

The full content of `src/ws.rs` is:

```rust
use crate::rooms;
use kxed::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};

static FANNED_OUT: AtomicU64 = AtomicU64::new(0);
static SEEN: AtomicU64 = AtomicU64::new(0);

#[derive(Deserialize)]
struct Join {
    room: String,
    user: String,
}

#[derive(Deserialize)]
struct Incoming {
    text: String,
}

#[event(version = 2)]
pub(crate) struct ChatPosted {
    room: String,
    user: String,
    text: String,
    seq: u64,
}

/// The first frame is a join; every later frame is one message.
pub(crate) async fn chat(mut socket: Ws) -> Result<(), AppErr> {
    let Some(first) = socket.recv().await? else {
        return Ok(());
    };
    let join: Join = first.json()?;
    socket.bind(Uid(Bytes::from(join.user.clone())))?;
    socket.join(&format!("room:{}", join.room))?;
    socket.send_text(format!("joined {}", join.room))?;

    while let Some(frame) = socket.recv().await? {
        let incoming: Incoming = frame.json()?;
        let seq = rooms::append(socket.app(), &join.room, incoming.text.clone()).await?;
        socket.emit(ChatPosted {
            room: join.room.clone(),
            user: join.user.clone(),
            text: incoming.text,
            seq,
        })?;
    }
    Ok(())
}

#[on(ChatPosted, once)]
async fn fan_out(ctx: &AppCtx, event: ChatPosted) {
    FANNED_OUT.fetch_add(1, Ordering::Relaxed);
    let topic = format!("room:{}", event.room);
    if let Err(error) = ctx.broadcast(&topic, event) {
        kxed::tracing::warn!(%error, %topic, "room broadcast was not fully delivered");
    }
}

#[on(ChatPosted)]
async fn count(_event: ChatPosted) {
    SEEN.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn render_metrics() -> String {
    format!(
        "# TYPE chat_posts_fanned_out_total counter\nchat_posts_fanned_out_total {}\n# TYPE chat_posts_seen_total counter\nchat_posts_seen_total {}\n",
        FANNED_OUT.load(Ordering::Relaxed),
        SEEN.load(Ordering::Relaxed)
    )
}
```

`metrics_renderer` can be registered only once, so the two sets of counters are concatenated. The full content of `src/main.rs` is:

```rust
mod jobs;
mod rooms;
mod web;
mod ws;

use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    // Parse our own config section before startup, so invalid values fail before any listener binds.
    let runtime = App::exit_on_config_error(RuntimeConfig::load())?;
    App::exit_on_config_error(runtime.repository().section::<web::ChatConfig>())?;

    let app = App::new()
        .runtime_config(runtime)
        .routes(|router| {
            router
                .route("/", get(index))
                .route("/config", get(web::show_config))
                .route("/echo", post(web::echo))
                .route("/digest", post(jobs::digest))
                .route("/rooms/{room}", get(rooms::snapshot))
                .route("/rooms/{room}/say", post(rooms::say));
        })
        .ws("/ws", ws::chat)
        .cron(
            jobs::Heartbeat,
            CronSchedule::parse("0/5 * * * * *")?,
            TaskOptions::default(),
        )
        .metrics_renderer(|| format!("{}{}", jobs::render_metrics(), ws::render_metrics()));
    app.run().await
}

async fn index() -> &'static str {
    "chat backend\n"
}
```

Continuing from the verification above, send one WebSocket message to the same room:

```bash exec
websocat ws://127.0.0.1:8080/ws
```

```text input
{"room":"lobby","user":"alice"}
{"text":"hello again"}
```

Two lines are expected back; HTTP already wrote one message, so the sequence number is 2:

```text output
joined lobby
{"kind":"ChatPosted","body":{"room":"lobby","user":"alice","text":"hello again","seq":2}}
```

```bash exec
sleep 1
curl --silent http://127.0.0.1:8080/metrics | grep '^chat_posts'
```

Expected output; with a single process each subscriber runs once:

```text output
chat_posts_fanned_out_total 1
chat_posts_seen_total 1
```

## 7. Configuration

`ConfigLoader` assembles configuration into an immutable `ConfigRepository`. `ConfigSection` gives the framework, official plugins and business code a typed namespace, defaults and startup validation.

The override order from lowest to highest is fixed (the second-to-last line is the `KXED__*` variables of the process environment):

```text
ConfigLoader::with_default
-> config/**/*.toml
-> config/environments/<KXED_ENV>/**/*.toml
-> .env
-> .env.<KXED_ENV>
-> 进程环境里的 KXED__* 变量
-> ConfigLoader::with_override
```

The default environment is `local`; `KXED_ENV` selects the environment directory name and `KXED_CONFIG_DIR` selects the configuration directory (default `config` under the working directory). Both variables can be set in the process environment or in `.env` in the working directory, and the process environment wins. When `config/` exists but neither the `config/environments/<env>` directory nor the `.env.<env>` file named by `KXED_ENV` exists, startup fails, so a misspelled environment name never silently falls back to the default configuration.

The file path is the namespace: `config/server.toml` is `server`, and `config/plugins/mail.toml` is `plugins.mail`. Environment variables use double underscores for nesting, so `KXED__SERVER__HTTP__BIND` maps to `server.http.bind`. Lists are comma-separated text in environment variables, for example `KXED__FABRIC__SEEDS=10.0.0.2:7901,10.0.0.3:7901`; lists of objects use zero-based indexes, for example `KXED__AUTH__GUARD_PATHS__0__PREFIX=/admin`.

Invalid values, non-UTF-8 text and unknown typed fields fail closed when the section is parsed. A namespace that no section claims also makes startup fail: a misspelled first segment such as `KXED__SERVR__HTTP__BIND` is never silently ignored. The check runs before any plugin starts, and a namespace is claimed only in three ways:

- Sections the framework reads while loading.
- Sections the application reads itself before `run()`. A section read lazily only in handlers through `ctx.config::<T>()` does not count, so read it once in `main`; a section a Plugin happens to read in `build` or `start` does not count either.
- Sections registered with `config_section!` that have no owner or whose owner plugin is registered or declared.

This guide calls `RuntimeConfig::load()` and then `section::<ChatConfig>()` in `main`, which both claims `chat` and makes its errors happen before any listener binds. To keep configuration nobody reads, set `KXED__CONFIG__STRICT=false`, which only writes a warning. The full rules are in the [configuration reference](../CONFIGURATION.md).

Before a release you can check the configuration without starting the process: `KXED_CONFIG_CHECK=1 cargo run` makes `run()` load and validate all configuration, print `config check: PASS` or `FAIL` with each error, and exit with code 0 on success or 78 otherwise. It binds no ports and connects to no database or Redis.

The check applies the same judgement as startup to sections, `App` registration, routes and listeners, TLS, exposure, process-local data surfaces, unclaimed namespaces and the plugin dependency graph; a PASS does not guarantee that `start` succeeds, and the full list of checked items and of what the check does not cover is in the [configuration reference's config check](../CONFIGURATION.md#配置预检). One of them shapes `main`: code before `run()` still executes during the check, so database connections and migrations do not go before `run()`; hand plugins that need a database connection to be constructed to `App::plugins_with(|config| async { .. })`, whose closure the check does not run, as shown in [the Fly tutorial wiring](../FLY-GUIDE.md#接线).

Once the application registers its own section with `kxed::config_section!`, the check and startup parse and validate it whenever it has a configured value, even if `main` never reads it, and the check reports the `cluster_consistent` keys it declares. This guide reads `ChatConfig` in `main`, so both the check and real startup already claim `chat` and it needs no registration; the result goes through `App::exit_on_config_error`, so in check mode an error prints a FAIL report and exits 78, while a plain `?` makes the check exit 1 with no report.

The `cluster_consistent` lines of the report are fingerprints of the keys that must match across the cluster; run it on each machine and compare the fingerprints to find configuration drift without exposing values. The key list is in [cluster-consistent keys](../CONFIGURATION.md#集群一致键) and the cross-machine comparison commands are in [scaling steps](../SCALING.md#扩容步骤).

The configuration this project uses:

| Config key | Environment variable | Default | Read by |
|---|---|---|---|
| `server.http.bind` | `KXED__SERVER__HTTP__BIND` | `127.0.0.1:8080` | HTTP and WebSocket upgrades; also serves `/healthz`, `/readyz` and `/metrics` when management is not configured |
| `server.management.bind` | `KXED__SERVER__MANAGEMENT__BIND` | Empty | Separate listener for the operations endpoints; required when HTTP or WebSocket binds a non-loopback address |
| `server.tcp.listeners.<name>.bind` | `KXED__SERVER__TCP__LISTENERS__<NAME>__BIND` | `server.tcp.bind`, that is `127.0.0.1:9443` | Business TCP listener registered by `App::tcp(name, ..)`; a configured name without a registration fails startup |
| `server.udp.listeners.<name>.bind` | `KXED__SERVER__UDP__LISTENERS__<NAME>__BIND` | `server.udp.bind`, that is `127.0.0.1:9444` | Business UDP listener registered by `App::udp(name, ..)` |
| `server.public.enabled` | `KXED__SERVER__PUBLIC__ENABLED` | `true` | When off, only the three operations endpoints remain |
| `tasks.execution.enabled` | `KXED__TASKS__EXECUTION__ENABLED` | `true` | The Task handlers of section 4 |
| `tasks.scheduling.enabled` | `KXED__TASKS__SCHEDULING__ENABLED` | `true` | The Cron timer of section 5 |
| `residents.hosting.enabled` | `KXED__RESIDENTS__HOSTING__ENABLED` | `true` | Whether the room entities of section 6 can live on this process |
| `residents.call_timeout` | `KXED__RESIDENTS__CALL_TIMEOUT` | `5s` | Default deadline of `ResidentRef::call` |
| `residents.idle_timeout` | `KXED__RESIDENTS__IDLE_TIMEOUT` | `5m` | Idle reclamation time when a declaration omits `idle` |
| `fabric.cluster.bind` | `KXED__FABRIC__CLUSTER__BIND` | Empty: `127.0.0.1:0` without `fabric.seeds`, `127.0.0.1:7900` with seeds | Inter-process TCP |
| `fabric.gossip.bind` | `KXED__FABRIC__GOSSIP__BIND` | Same IP as the cluster bind with the port plus 1; also 0 when the cluster port is 0 | Inter-process gossip UDP |
| `fabric.seeds` | `KXED__FABRIC__SEEDS` | Empty | Comma-separated gossip addresses of other processes |
| `fabric.placement.expected_nodes` | `KXED__FABRIC__PLACEMENT__EXPECTED_NODES` | Empty | Cluster size; required when `seeds` is non-empty, and the Resident placement quorum is `expected_nodes / 2 + 1` |
| `chat.max_text_bytes` | `KXED__CHAT__MAX_TEXT_BYTES` | `256` | `ChatConfig` from section 2 of this guide |
| `database.url` | `KXED__DATABASE__URL` | Empty | `SeaOrmPlugin` in section 10 |
| `search.sync.enabled` | `KXED__SEARCH__SYNC__ENABLED` | `false` | The Search outbox and relay in section 10 |

A process with `#[resident]` declarations requires `tasks.execution.enabled` to be `true` while `residents.hosting.enabled` is `true`; when Task execution is off but hosting stays on, the `KXED_CONFIG_CHECK=1` config check exits with 78 and a real start fails with the same error. To make a process only a caller of rooms, set `residents.hosting.enabled` to `false` explicitly.

There are two equivalent ways to change the port. Write `config/server.toml`:

```toml
[http]
bind = "127.0.0.1:9000"
```

Or set the environment variable, which takes precedence over the file:

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:9000 cargo run
```

The verification below and section 8 use the default port, so do not leave this `config/server.toml` behind.

### Verification

```bash exec
mkdir -p config
printf 'max_text_bytes = 64\n' > config/chat.toml
```

Restart the process:

```bash run
cargo run
```

```bash exec
curl --fail http://127.0.0.1:8080/config; echo
```

Expected output:

```text output
{"environment":"local","max_text_bytes":64}
```

Now override the same key with an environment variable and restart the process:

```bash run
KXED__CHAT__MAX_TEXT_BYTES=32 cargo run
```

```bash exec
curl --fail http://127.0.0.1:8080/config; echo
```

Expected output:

```text output
{"environment":"local","max_text_bytes":32}
```

## 8. Running several processes

Starting two processes from the same binary takes only configuration, not code changes. The multi-process concepts come in three layers. Running this section on one machine needs only the four settings of the first layer; everything else has defaults. Before running several processes, read seeds, expected_nodes, quorum, degraded, readiness, takeover settled and in-process admission in the [glossary's deployment and operations section](../GLOSSARY.md#部署与运维); the list matches the must-read list at the top of the glossary. The internal mechanisms needed only when debugging placement (HRW, takeover span, view fingerprint) are in its [framework internals section](../GLOSSARY.md#框架内部机制); the checks of this section do not depend on them.

First layer, the four settings two processes on one machine must have:

| Setting | How this section sets it | When it is missing or wrong |
|---|---|---|
| `fabric.seeds` | Each process lists the other's gossip address. The gossip address defaults to the same IP as the cluster bind with the port plus 1, so on one machine only the cluster bind is needed | Without it each process runs as a single process; with a wrong address the process starts as a cluster member but never reaches the other, the placement view stays degraded and room calls return `Unavailable` |
| `fabric.placement.expected_nodes` | The number of processes in the cluster; the Resident placement quorum is derived from it | Non-empty `seeds` without it fails startup |
| Shared Task storage | Both processes point `tasks.storage.url` at the same data source with the same `tasks.storage.namespace` | A relative path or in-memory SQLite makes `TaskPlugin` refuse to start |
| Per-process listener addresses | Each process has its own HTTP bind and Fabric cluster bind; an application with business TCP or UDP listeners also gives each process its own `server.tcp.listeners.<name>.bind` and `server.udp.listeners.<name>.bind` | Both processes compete for one port and the one started later fails to bind |

Second layer, behavior you will see after startup that needs no configuration:

| Behavior | What happens |
|---|---|
| Takeover gate | After startup a process hosting Residents answers `/readyz` with 503 and the reason line `reason: resident takeover pending`; about 7.5 seconds after startup (the takeover wait) the gate opens, `/readyz` turns 200 and stays latched |
| Quorum and `Unavailable` | Quorum is `expected_nodes / 2 + 1`; when fewer members than quorum agree with the local view, the placement view is degraded and room calls fail closed with 503 `Unavailable` |
| HRW placement | Each room is active on one owner process only, and room requests sent to another process are forwarded to the owner transparently |
| Process-local data is not shared | An in-process `HashMap`, and Task storage, Session, Cache, rate limiting, authentication storage, Search and object storage that fall back to in-process implementations, each keep one copy per process; when started with seeds, any of these in-process implementations not acknowledged in `fabric.allow_process_local` fails startup |

Third layer, needed only for production, cross-machine deployment or troubleshooting:

| Concept | When you need it | See |
|---|---|---|
| `fabric.allow_process_local` | A kind of data really should be kept per process | Below in this section, [scaling guide](../SCALING.md#进程内数据的判定) |
| `fabric.psk` and advertise | Fabric endpoints leave loopback, bind to `0.0.0.0` or sit behind NAT | Below in this section, [configuration reference](../CONFIGURATION.md#最少配置), [Fabric key rotation](../FABRIC-TRANSPORT.md#密钥轮换) |
| `ctx.fence()` | Resident state lives in external storage and late writes from the previous owner must be rejected | [`examples/resident-sql`](../../examples/resident-sql/README.md) |
| Redis backends and `cluster-backends` | Session, Cache and rate limiting must be shared across processes | Below in this section |
| `fabric.detector.*` | Tuning the window from a lost process to a converged placement view | [Configuration keys](../CONFIGURATION.md#配置键) |
| degraded reasons and the live process limit | Troubleshooting `Unavailable`, or a cluster beyond 32 live processes | [RESIDENT section 5.3](../RESIDENT.md#53-租约与-degraded), [scaling guide](../SCALING.md#扩容步骤) |

Run `cargo build` once first, then open two terminals, so the two `cargo run` commands do not fight over the same target lock. Keep both terminals in the project directory, because configuration files are resolved from the working directory.

Both processes must explicitly use the same Task data source and namespace. On one machine this guide has both processes open the same SQLite file: the commands below give an absolute path with `KXED__TASKS__STORAGE__URL="sqlite://$PWD/tasks.sqlite?mode=rwc"` and the namespace with `KXED__TASKS__STORAGE__NAMESPACE=chat`.

The framework decides whether storage is shared from configuration alone: in a process configured with `fabric.seeds`, `TaskPlugin` refuses to start during build when `tasks.storage.url` is a relative path or in-memory SQLite; when one copy per process is really intended, list `task_storage` in `fabric.allow_process_local`, written as `KXED__FABRIC__ALLOW_PROCESS_LOCAL=task_storage` in the environment; every name this key accepts is listed in the [scaling guide's process-local data rules](../SCALING.md#进程内数据的判定).

Across hosts, use a PostgreSQL, MySQL, TiDB, Redis or Valkey data source reachable by both and enable the `task-postgres`, `task-mysql` (also used for TiDB) or `task-redis` feature. Persistence and runtime requirements for Redis/Valkey are in [Task Redis storage](../../capabilities/task/REDIS.md). The number of processes never chooses a data source for the application, and SQLite WAL files cannot live on a network file system.

The two processes use Fabric ports 7920/7921 and 7910/7911 and stay off 7900/7901: other kxed processes on the same host take those two by default when they join a cluster, and the [full-backend example](../../examples/full-backend/README.md) configuration binds them explicitly.

Process A:

```bash run
KXED__SERVER__HTTP__BIND=127.0.0.1:8080 \
KXED__FABRIC__CLUSTER__BIND=127.0.0.1:7920 \
KXED__FABRIC__SEEDS=127.0.0.1:7911 \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
KXED__TASKS__STORAGE__URL="sqlite://$PWD/tasks.sqlite?mode=rwc" \
KXED__TASKS__STORAGE__NAMESPACE=chat \
  cargo run
```

Process B:

```bash run
KXED__SERVER__HTTP__BIND=127.0.0.1:8081 \
KXED__FABRIC__CLUSTER__BIND=127.0.0.1:7910 \
KXED__FABRIC__SEEDS=127.0.0.1:7921 \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
KXED__TASKS__STORAGE__URL="sqlite://$PWD/tasks.sqlite?mode=rwc" \
KXED__TASKS__STORAGE__NAMESPACE=chat \
  cargo run
```

The Resident placement quorum is derived from `expected_nodes` as `expected_nodes / 2 + 1`: 2 for 2 processes, 2 for 3, 3 for 4 and 3 for 5. Non-empty `seeds` without `expected_nodes` fails startup with `fabric.placement.expected_nodes is required when fabric.seeds is configured and fabric.placement.quorum is not`. A two-process deployment has quorum 2 and no placement fault tolerance: with only one process running, or either process unreachable, the placement view is degraded and room calls return `Unavailable`. Scaling changes only two things, the number of processes and `expected_nodes`. Durable Cron is coordinated through the shared database and does not depend on this quorum.

In this local guide every Fabric endpoint is on loopback, so no PSK is needed and the framework encrypts with the loopback default key. Across machines, give every process the same `KXED__FABRIC__PSK` of at least 32 bytes, since a missing PSK fails startup as soon as any bind or advertise address leaves loopback; set `KXED__FABRIC__CLUSTER__ADVERTISE` and `KXED__FABRIC__GOSSIP__ADVERTISE` only when the bind is `0.0.0.0` or behind NAT. Cluster ports should be restricted to a private network; the boundaries are in [`SECURITY.md`](../../SECURITY.md).

What stays the same:

- Handlers, business types and application structure are identical; the code has no node identity and no leader election.
- HTTP, WebSocket, business TCP and business UDP still run where they are received and are never forwarded between processes. `/echo` on 8080 runs on A, and on 8081 runs on B.
- A WebSocket connection stays on the accepting process, and the framework fans the `ChatPosted` broadcast out to connections on other processes that joined the same topic.
- `#[on(ChatPosted)]` runs once on every process, and `#[on(ChatPosted, once)]` only on the process that emitted, so the topic broadcast is sent once.

What changes:

- Tasks submitted to the shared database are claimed automatically by processes with the execution capability according to available capacity; tasks with an affinity key are routed by the framework to the matching execution surface.
- Admission of Cron occurrences and the advance of the cursor commit in the same database transaction. Concurrent scheduling never creates duplicate occurrences, and their handlers may run on different processes; failover still requires idempotent business side effects.
- The owner of each room `(chat.room, id)` is chosen by HRW, and only the owner activates it and fires its ticks. Room requests sent to 8081 are routed transparently to the owner, and the business never sees a `NodeId`.
- When the placement view is degraded or quorum does not hold, room calls return `Unavailable`. Ordinary durable Tasks and Cron keep working while the shared database is reachable.
- In-process things are not shared. `STORE` in this guide's `src/rooms.rs` is an in-process `HashMap`: after room ownership moves, the new owner's `activate` reads the empty table of its own process. A real business must replace it with a database and write conditionally with `ctx.fence()`; see [`examples/resident-sql`](../../examples/resident-sql/README.md).

- Likewise, `CachePlugin` and `SessionPlugin` fall back to in-process implementations without Redis, keeping one copy per process at N>1: a process configured with `fabric.seeds` fails to start that way. To share them, add `cache-redis` and `session-redis` to the features in `Cargo.toml` (or add `cluster-backends` once: it compiles the Redis backends of the enabled Session, Cache and rate limiting, plus Redis Task storage), register `RedisPlugin` and set `redis.url`; the default `auto` of `cache.backend` and `session.backend` then selects Redis. When splitting per process is really intended, list `cache` and `session` in `fabric.allow_process_local`. A process that started alone and was joined to a cluster later only writes one warning and sets `kxed_cache_degraded` and `kxed_session_store_degraded` to 1.
- The in-process implementations of authentication storage, Search and object storage follow the same rule; the shared option for each is in the [scaling guide's process-local data rules](../SCALING.md#进程内数据的判定).

Stateful Livecell pages are the exception, but the exception takes the form of Pinned addressing plus a transparent proxy, not sticky sessions; see [`LIVECELL.md`](../LIVECELL.md) section 8.

### Verification

A process hosting Residents returns 503 from `/readyz` with the reason line `reason: resident takeover pending` until the takeover gate opens for the first time. The gate waits about 7.5 seconds after startup (the takeover wait) before allowing new cold activations, so that an old owner that left before startup cannot still hold a room; once open it stays latched, and later lease recovery never sends `/readyz` back to 503. So once both processes return 200 from `/readyz`, call the room directly:

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"hello"}' http://127.0.0.1:8080/rooms/lobby/say; echo
sleep 6
curl --fail http://127.0.0.1:8080/rooms/lobby; echo
curl --fail http://127.0.0.1:8081/rooms/lobby; echo
```

Expected output; both ports read the same state from the same owner:

```text output
{"posts":1}
{"posts":1,"last":"hello","unsaved":0}
{"posts":1,"last":"hello","unsaved":0}
```

Now send one message over the WebSocket of process A and compare how often the two subscribers ran on the two processes:

```bash exec
websocat ws://127.0.0.1:8080/ws
```

```text input
{"room":"lobby","user":"alice"}
{"text":"hello again"}
```

Two lines are expected back:

```text output
joined lobby
{"kind":"ChatPosted","body":{"room":"lobby","user":"alice","text":"hello again","seq":2}}
```

```bash exec
sleep 1
curl --silent http://127.0.0.1:8080/metrics | grep '^chat_posts'
curl --silent http://127.0.0.1:8081/metrics | grep '^chat_posts'
```

Expected output: the first two lines are process A and the last two process B. The default subscription runs once on each process, and the `once` subscription only on A, where the event was emitted:

```text output
chat_posts_fanned_out_total 1
chat_posts_seen_total 1
chat_posts_fanned_out_total 0
chat_posts_seen_total 1
```

Stop process B with Ctrl-C in its terminal, wait for the placement view to converge (the window is set by `fabric.detector.*`), and call process A again:

<!-- guide-check: stop 127.0.0.1:8081 -->

```bash exec
sleep 10
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/rooms/lobby
```

Expected output: the live processes drop to 1, below `quorum = 2`, and the room call fails closed:

```text output
503
```

## 9. Result dispatch: waiting for one function result

Some computations need a result on the spot but should not occupy the accepting process, for example message moderation, quoting and risk scoring. Such calls use Result dispatch:

| Need | Choice |
|---|---|
| Wait for one function result and know why it failed | Result dispatch |
| Run in the background with query, cancel, retry and persistence | Task (section 4) |
| Notify without waiting for a result | Event (published in section 3, subscribed in section 6 [Event subscriptions](#event-subscriptions)) |
| Modify the state of one entity in only one process | Resident (section 6) |

`#[dispatch]` goes on an `async fn`, and calling the function is one dispatch. The first parameter must be the context `ctx: &AppCtx` (any parameter name; the type path may carry a prefix such as `&kxed::AppCtx`, its last segment must be `AppCtx`, and a type alias is rejected). `async fn f(ctx: &AppCtx, x: T)` is called as `f(&ctx, x).await`; the generated public function takes `&impl AsRef<AppCtx>` as its first parameter, so `Ws`, `Tcp`, `Udp`, `TaskCtx`, `MapCtx`, `ReduceCtx` and `ResidentCtx` can be passed directly, the other parameters match the declaration, and the function cannot be taken as a fn pointer. A missing first parameter fails compilation with `#[dispatch] requires the first parameter to be the context; write ctx: &AppCtx`; a first parameter passed by value, a `&mut`, a type alias, or one whose last segment is not `AppCtx` fails with ``#[dispatch] first parameter must be `&AppCtx`, found `<actual type>`; the type path must end in `AppCtx`, a type alias is not accepted``. The call passes the caller's context and routes through the runtime it belongs to; when that runtime is not running, the call returns 503 `dispatch_unavailable`, and the call deadline is the `dispatch.timeout` of the selected route. Inside the function body the first parameter is the executing process's context, and neither local nor remote execution carries the caller's request identity. At `N=1` the function runs in this process. At `N>1` the framework picks a process with the execution capability, and a process with `tasks.execution.enabled = false` only makes calls and never executes. Business code contains no node identity.

The other parameters and the return value are postcard-encoded, so their types must implement `Serialize` and `Deserialize`. The return value must be `Result<T, E>`, where `E` also implements `From<kxed::DispatchError>`; to resend with `CallRetry` below, `E` also implements `kxed::CallFailure` (together with the `Debug`, `Display` and `std::error::Error` it requires). Errors have two sources:

- A business error is the `Err(E)` the function returns itself. The executing process sends it back unchanged, and the caller gets the same enum value.
- A framework error is a routing, transport or timeout failure of type `DispatchError`, converted into `E` through `From<DispatchError>`.

Declare the classes of an error enum per variant with `#[derive(kxed::CallFailure)]` instead of writing `code`, `class` and `may_have_executed` by hand: a business variant marked `#[call_failure(code = "..")]` defaults to `Settled` with `may_have_executed()` true, because the function only returns it after running; add `executed = false` to a variant rejected before any work, and write `class = not_executed` for one that can be resent. A variant marked `#[call_failure(transparent, from)]` takes the class of the inner `DispatchError` and generates `From<DispatchError>`. `status = 422` declares the status code used when converting into `AppErr`; once any variant writes it, the derive generates a `From<ReviewError> for AppErr` that keeps the classification, so a handler just uses `?`. `message = ".."` generates `Display` and `std::error::Error`, where `{word}` reads a named field and `{0}` a tuple field.

`E = AppErr` also works: an `AppErr` converted from a framework error keeps the status code, code and class, so the 500 of `dispatch_panic` is still `Indeterminate` with `may_have_executed()` true. A business error the function builds with `AppErr::new` has no such record and is classified by status code: a 4xx is `Settled` with `may_have_executed()` false; a 500 also has `class()` `Settled`, but its `retry_class()` is `Indeterminate` and `may_have_executed()` is true, because a 500 cannot tell a deterministic error from a failure after side effects were committed. Use an error enum like the one above when callers must treat business errors as executed; with `status` added, its conversion into `AppErr` keeps that classification too.

This section adds moderation to chat messages: a message containing a blocked word returns the business error `text_blocked`.

Create `src/review.rs`:

```rust
use kxed::prelude::*;

const BLOCKED: [&str; 2] = ["spam", "scam"];

#[derive(Serialize, Deserialize)]
pub(crate) struct Review {
    words: usize,
    reviewed_by: u32,
}

/// A business error is a settled outcome of an executed function, so a resend gives the same result; framework errors keep the `DispatchError` classification.
#[derive(Debug, Serialize, Deserialize, kxed::CallFailure)]
pub(crate) enum ReviewError {
    #[call_failure(code = "text_blocked", status = 422, message = "text contains {word}")]
    Blocked { word: String },
    #[call_failure(transparent, from)]
    Dispatch(DispatchError),
}

/// A read-only check: running it again has no side effects, so callers may resend it after a timeout.
#[dispatch]
pub(crate) async fn review(_ctx: &AppCtx, text: String) -> Result<Review, ReviewError> {
    if let Some(word) = text.split_whitespace().find(|word| BLOCKED.contains(word)) {
        return Err(ReviewError::Blocked {
            word: word.to_owned(),
        });
    }
    Ok(Review {
        words: text.split_whitespace().count(),
        reviewed_by: std::process::id(),
    })
}

#[derive(Deserialize)]
pub(crate) struct ReviewRequest {
    text: String,
}

pub(crate) async fn check(
    ctx: AppCtx,
    Json(request): Json<ReviewRequest>,
) -> Result<Json<Review>, AppErr> {
    Ok(Json(review(&ctx, request.text).await?))
}
```

`Review::reviewed_by` records the pid of the executing process, to observe which process ran the call.

When `DispatchError` converts to `AppErr` it carries a code, `dispatch_` plus the snake_case variant name, for example `dispatch_no_executor` for `NoExecutor`. `class()` tells whether the call can be resent:

| `DispatchError` | Status | Class |
|---|---|---|
| `Unavailable`, `NoExecutor` | 503, 503 | `NotExecuted`; resend after backing off. `NoExecutor` means no process accepts new work right now, and a resend succeeds once an executing process joins |
| `TooLarge`, `Encode`, `Decode`, `NotRegistered` | 413, 500, 500, 500 | `Settled`; a resend gives the same result |
| `Timeout`, `Interrupted`, `ReplyUndeliverable`, `ReplyUndecodable`, `ReplyEncode`, `Panic`, `Failed` | 504, 502, 502, 502, 500, 500, 500 | `Indeterminate`; the function may have run, so only idempotent calls can be resent |

Resending needs no hand-written loop. `CallRetry` decides by class: `NotExecuted` is always resent, `Indeterminate` only when declared idempotent, and `Settled` never; after the n-th failure it waits `backoff × n`. The constructor is a `const fn`, so it can be a constant:

```rust
const REVIEW_RETRY: kxed::CallRetry = kxed::CallRetry::new(3)
    .backoff(std::time::Duration::from_millis(100))
    .idempotent(true);

let reviewed = REVIEW_RETRY.run(|| review(&ctx, text.clone())).await;
```

`run` returns `Result<Retried<T>, Retried<E>>`, where `Retried` carries the `value` and the number of calls made in `attempts`. The complete version is `QUOTE_RETRY` in the [result-dispatch example](../../examples/result-dispatch/README.md).

Add the module declaration to `src/main.rs`:

```rust
mod review;
```

Add one route to the routes closure:

```rust
                .route("/review", post(review::check))
```

The full content of `src/main.rs` is given at the end of section 10.

### Verification

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"see you at noon"}' http://127.0.0.1:8080/review; echo
curl --silent -H 'content-type: application/json' -d '{"text":"cheap spam here"}' http://127.0.0.1:8080/review; echo
```

Expected output (`<n>` is the pid of the executing process, which is this process when there is only one):

```text output
{"words":4,"reviewed_by":<n>}
{"error":"text_blocked","message":"text contains spam"}
```

With two processes started as in section 8, a review sent to 8080 may run on process B, and `reviewed_by` is then B's pid; the business error of the second request is still the same `text_blocked` across processes. Deployments where a gateway only makes calls and workers do the executing, and the complete code that resends by code, are in the [result-dispatch example](../../examples/result-dispatch/README.md).

### Cross-capability calls at a glance

Every outbound call starts from a context; `AppCtx` and the other contexts in the context table of [SPEC section 5.1](../SPEC.md#51-http), such as `Ws`, `Tcp` and `Udp`, can call these directly. The outcomes in the tables below that appear only with several processes, or become common there, are collected in the [scaling guide](../SCALING.md#跨进程才出现的结局). The prelude anonymously imports the extension traits in the table below and the failure classification trait `CallFailure`; the classification enum and the resend tool are at the root paths `kxed::FailureClass` and `kxed::CallRetry`:

| Entry | Methods | Error types |
|---|---|---|
| `AppCtxTasks` | `submit`, `submit_at`, `submit_after`, `schedule_cron`, `declare_cron`, `cron_schedules`, `lookup_schedule`, `submit_in` | `TaskSubmitError`, `CronScheduleError`, `CronReadError`, `CronLookupError` |
| `AppCtxEvents` | `emit(event)` | `Reject` |
| `AppCtxDurableEvents` | `emit_durable(event).await`, `emit_durable_with_key(key, event).await`, `emit_durable_in(&txn, event).await`, `emit_durable_in_with_key(&txn, key, event).await`; `durable_delivery_key()` inside a durable subscriber | `EmitDurableError` |
| `AppCtxResidents` | `resident::<R>(id)`, then `ResidentRef::call`, `call_until`, `notify` | `ResidentError`, `ResidentCallError<E>` |
| `AppCtxPush` | `push(uid, event).await`, `broadcast(topic, event)` | `PushError`, `BroadcastError` |
| `AppCtxPresence` | `is_online(&uid)`, `is_online_local(&uid)`, `online_count()`, `local_topic_member_count(topic)`, reading this process's copy of the Presence table; the cluster view is eventually consistent; `local_topic_member_count` counts only this process's connections that joined the topic, so two connections of one uid count as 2; `topic_members(topic, limit).await` asks every live process once and returns the deduplicated cluster-wide member uids, with `truncated` and `unreachable` telling whether the list is complete | none; after the runtime stops everyone reads as offline; `topic_members` returns `TopicMembersError` when the topic is empty or longer than 1024 bytes, or `limit` is outside 1..=1024 (`Settled`); `?` converts it to 400 with code `presence_invalid_topic` or `presence_invalid_limit`; all in-flight queries of this process share at most 64 peer asks, and when fewer than min(peer count, 8) remain it returns `Busy` (`NotExecuted`), which `?` converts to 503 with code `presence_topic_members_busy`, retry with backoff; a single-process query has no peers to ask, reads only this process and is never `Busy` |
| `#[dispatch]` functions | `f(&ctx, ..)` | Business error `E`; framework errors `DispatchError` converted in through `From<DispatchError>` |
| `TaskHandle`, `CronHandle`, `TaskService::lookup` | `status`, `result`, `cancel`, `lookup`, `lookup_schedule`, `occurrences` | `TaskStatusError`, `ResultReadError`, `TaskControlError`, `TaskLookupError`, `CronLookupError`, `CronControlError`, `CronReadError` |
| `MapCtx` | `emit_child`, `emit_children`, `seal`; `ChildKey::new` | `MapEmitError`, `TaskKeyError` |

`CallFailure` requires `code()` and `class()`. `code()` is the stable machine code written to the `error` field of the response; `class()` returns a `FailureClass`, serialized in snake_case: `not_executed` means certainly not executed, so resending as is may succeed; `indeterminate` means possibly executed with an unknown result; `settled` means the outcome is final and a resend gives the same result. `is_retryable()` defaults to `NotExecuted` and `may_have_executed()` to `Indeterminate`; executed business errors belong to `Settled` and override `may_have_executed()` to true; `#[derive(kxed::CallFailure)]` generates these methods and the `retry_class()` below per variant, as shown at the start of this section. An `AppErr` converted from a framework error keeps the source's `class()` and `may_have_executed()`, also across processes; an `AppErr` built with `AppErr::new` is classified by status code: 503 is `NotExecuted`, 502 and 504 are `Indeterminate`, and everything else is `Settled`. Durable retries (Task business errors, durable subscriptions, Fly `resource_error_of`) use `retry_class()`, which defaults to `class()`; the two differ for two kinds of errors: an `AppErr` 5xx without a recorded class (`AppErr::internal` and io errors) and an unclassified library error of the seaorm `DbError` (500 `database_error`) have `class()` `Settled` but `retry_class()` `Indeterminate`, and `may_have_executed()` follows `retry_class()` and is true; a `DbError` gives the same answers before and after `?` turns it into an `AppErr`. A hand-written implementation that wraps another `CallFailure` must delegate `retry_class()` to it. Conversion to `AppErr` derives the status code from the class:

| Class | HTTP status | Examples |
|---|---|---|
| `NotExecuted` | 503, with `Retry-After: 1` added by the response layer | `Reject::Busy`, `Closed`, `PeerDead` (for `broadcast` only `BroadcastError::Rejected` belongs here); `task_closed`, `task_no_executor`, `task_owner_unavailable`, `task_storage_unavailable`, `task_storage_overloaded`; `resident_unavailable`, `resident_busy`, `resident_superseded`, `resident_closed`; `dispatch_unavailable`, `dispatch_no_executor` |
| `Indeterminate` | 504, 502 or 500, never 503 | `commit_unknown` (504), `task_timeout` (504), `resident_timeout` (504), `resident_interrupted` (502), `resident_panic` (500), `dispatch_timeout` (504), `dispatch_interrupted` (502), `push_unconfirmed` (504), `broadcast_partially_delivered` (504) |
| `Settled` | The fixed status of each error | `no_route` (404), `too_large` and `task_too_large` (413), `task_not_found` (404), `task_result_expired` (410), `task_idempotency_conflict` (409), `task_invalid_trigger`, `task_invalid_idempotency_key`, `task_invalid_affinity_key`, `task_invalid_deadline`, `task_invalid_id` (400), `encode`, `task_internal` and `task_forbidden_origin` (500) |

The codes of `ResidentCallError::Business` and `Activate` are `resident_business` and `resident_activate`. `Business` belongs to `Settled`; for `Activate` the `handle` did not run, and its class comes from the business error's own `CallFailure` (a business 503 is `NotExecuted`, so `CallRetry` resends it). The HTTP response still passes through the business error's own conversion to `AppErr`. During shutdown each entry returns a closed error: Task returns `TaskSubmitError::Closed` before the startup barrier and after drain; Event returns `Reject::Closed` before the startup barrier and after `EventPlugin` drains, while `emit` still works between `begin_shutdown` and drain; after the Resident service drains or closes, `ctx.resident` returns `ResidentError::Closed`.

## 10. Search: full-text search

`LIKE '%rust%'` on a business table has no relevance ranking and is slow on large data. The Search plugin hands searching to an engine while the authoritative data stays in the business table:

- At query time the engine returns ordered primary keys, and the rows are read back from the business table. Stale or deleted copies in the engine never reach users.
- Business code depends only on the `Search` handle; changing engines is a configuration change.
- On writes, the business row and a change record (outbox) commit in the same transaction. A background relay writes changes into the engine, and changes are not lost while the engine is temporarily unreachable.

This section stores chat messages in a SQLite archive table and searches them by keyword and room. The engine is the default `database`: it queries the business table directly, writes are searchable immediately, and on SQLite it does case-insensitive substring matching.

Add the SeaORM SQLite driver, the SeaORM migration framework and the Search features to `Cargo.toml`. Its full content is:

```toml
[package]
name = "chat-backend"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["seaorm-sqlite", "seaorm-migration", "search"] }
```

`SeaOrmPlugin` connects to the business database at `database.url`.

Create `config/database.toml`:

```toml
url = "sqlite://chat.sqlite?mode=rwc"
```

`search.sync.enabled` is off by default. Once on, the plugin creates the outbox table and runs the relay in the background. With the database engine the relay writes nothing, but after switching to an external engine the same code is already recording changes.

Create `config/search.toml`:

```toml
[sync]
enabled = true
```

Add `chat.sqlite` and its `-wal` and `-shm` files to `.gitignore` as well.

The archive module has five parts:

- `entity` is the SeaORM entity `messages`.
- `Searchable` declares `text` as full-text searchable and `room` as filterable. Field names are both the keys of the document JSON and the column names of the business table. `document()` returns the document written to the engine; returning `None` removes the row from the index.
- `Migrator` is the migration list of the SeaORM migration framework. Every migration has a unique name, executed migrations are recorded in the `seaql_migrations` table and are not repeated on restart; later schema changes append a new migration instead of editing a released one.
- `ArchivePlugin` depends on `SearchPlugin`, runs the migrations at startup with `migrate_serialized` and then calls `prepare` to create the index. When the processes of section 8 start at the same time, only the process holding the migration lock runs the migrations, and the others see them recorded when they get the lock; on SQLite the lock is the write lock of an IMMEDIATE transaction, and on PostgreSQL, MySQL or TiDB the same line uses a database lock, see [Business table migrations of the SeaORM plugin](../../plugins/seaorm/README.md#业务表迁移). A failed migration fails startup.
- `archive` inserts a message and calls `record` to write the outbox in one transaction; `find` builds a `SearchRequest` and reads the rows back.

Create `src/archive.rs`:

```rust
use kxed::axum::http::StatusCode;
use kxed::plugin::{Plugin, PluginDeclaration, PluginError, PluginResult, PluginRun};
use kxed::plugins::search::{
    Filter, IndexSchema, Scope, Search, SearchPlugin, SearchRequest, Searchable, Total,
};
use kxed::plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, DatabaseConnection, DbErr, EntityTrait, Schema, Select,
    TransactionTrait,
};
use kxed::plugins::seaorm::sea_orm_migration::async_trait::async_trait;
use kxed::plugins::seaorm::sea_orm_migration::{
    MigrationName, MigrationTrait, MigratorTrait, SchemaManager,
};
use kxed::plugins::seaorm::{migrate_serialized, DbResultExt, MigrationLock};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};

pub(crate) mod entity {
    use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "messages")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub room: String,
        pub author: String,
        pub text: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub(crate) use entity::Entity as Message;

impl Searchable for Message {
    const INDEX: &'static str = "messages";
    type Doc = Value;

    fn key(model: &entity::Model) -> String {
        model.id.to_string()
    }

    fn document(model: &entity::Model) -> Option<Value> {
        Some(json!({
            "id": model.id,
            "room": model.room,
            "author": model.author,
            "text": model.text,
        }))
    }

    fn schema() -> IndexSchema {
        IndexSchema::of::<Message>(Self::INDEX)
            .searchable(["text"])
            .filterable(["room"])
    }

    fn visible() -> Select<Message> {
        Message::find()
    }
}

pub(crate) struct ArchivePlugin;

impl Plugin for ArchivePlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.require::<SearchPlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let db = ctx.require_state::<DatabaseConnection>()?;
        migrate(&db)
            .await
            .map_err(|error| PluginError::context("messages migration failed", error))?;
        let search = ctx.require_state::<Search>()?;
        search
            .prepare::<Message>()
            .await
            .map_err(|error| PluginError::context("messages index setup failed", error))
    }
}

async fn migrate(db: &DatabaseConnection) -> Result<(), DbErr> {
    migrate_serialized::<Migrator>(db, MigrationLock::new("chat.migrations")).await
}

pub(crate) struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(CreateMessages)]
    }
}

struct CreateMessages;

impl MigrationName for CreateMessages {
    fn name(&self) -> &str {
        "m20261007_000001_create_messages"
    }
}

#[async_trait]
impl MigrationTrait for CreateMessages {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let schema = Schema::new(manager.get_database_backend());
        manager.create_table(schema.create_table_from_entity(Message)).await
    }
}

#[derive(Deserialize)]
pub(crate) struct NewMessage {
    room: String,
    author: String,
    text: String,
}

#[derive(Serialize)]
pub(crate) struct Archived {
    id: i64,
}

/// The business row and the outbox row commit in one transaction, so a rollback also rolls back the change record.
pub(crate) async fn archive(
    ctx: AppCtx,
    Json(input): Json<NewMessage>,
) -> Result<(StatusCode, Json<Archived>), AppErr> {
    let db = ctx.require_state::<DatabaseConnection>()?;
    let search = ctx.require_state::<Search>()?;
    let txn = db.begin().await.db()?;
    let model = entity::ActiveModel {
        room: Set(input.room),
        author: Set(input.author),
        text: Set(input.text),
        ..Default::default()
    }
    .insert(&txn)
    .await
    .db()?;
    search.record::<Message, _>(&txn, &model).await?;
    txn.commit().await.db()?;
    Ok((StatusCode::CREATED, Json(Archived { id: model.id })))
}

#[derive(Deserialize)]
pub(crate) struct SearchQuery {
    q: String,
    room: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct Hit {
    id: i64,
    room: String,
    author: String,
    text: String,
}

#[derive(Serialize)]
pub(crate) struct Hits {
    total: Option<u64>,
    items: Vec<Hit>,
}

/// Messages have no tenant, so this uses `Scope::global()`; tenant data uses `Scope::tenant`, which adds the tenant condition when reading rows back.
pub(crate) async fn find(
    ctx: AppCtx,
    Query(query): Query<SearchQuery>,
) -> Result<Json<Hits>, AppErr> {
    let search = ctx.require_state::<Search>()?;
    let mut request = SearchRequest::new(Scope::global()).text(query.q);
    if let Some(room) = query.room {
        request = request.filter(Filter::eq("room", room));
    }
    let page = search.search::<Message>(request).await?;
    let total = match page.total {
        Total::Exact(count) => Some(count),
        Total::AtLeast(_) | Total::Unknown => None,
    };
    let items = page
        .models
        .into_iter()
        .map(|model| Hit {
            id: model.id,
            room: model.room,
            author: model.author,
            text: model.text,
        })
        .collect();
    Ok(Json(Hits { total, items }))
}
```

`App` registers three Plugins in order. `SearchPlugin` builds the engine named by `search.engine` and publishes the `Search` state, and `with_sync` tells the relay which entity the index name `messages` belongs to.

At this point the full content of `src/main.rs` is:

```rust
mod archive;
mod jobs;
mod review;
mod rooms;
mod web;
mod ws;

use kxed::plugins::search::sync::SyncRegistry;
use kxed::plugins::search::SearchPlugin;
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    // Parse our own config section before startup, so invalid values fail before any listener binds.
    let runtime = App::exit_on_config_error(RuntimeConfig::load())?;
    App::exit_on_config_error(runtime.repository().section::<web::ChatConfig>())?;

    let app = App::new()
        .runtime_config(runtime)
        .plugin(SeaOrmPlugin::new())
        .plugin(SearchPlugin::new().with_sync(SyncRegistry::new().register::<archive::Message>()))
        .plugin(archive::ArchivePlugin)
        .routes(|router| {
            router
                .route("/", get(index))
                .route("/config", get(web::show_config))
                .route("/echo", post(web::echo))
                .route("/digest", post(jobs::digest))
                .route("/rooms/{room}", get(rooms::snapshot))
                .route("/rooms/{room}/say", post(rooms::say))
                .route("/review", post(review::check))
                .route("/archive", post(archive::archive))
                .route("/archive/search", get(archive::find));
        })
        .ws("/ws", ws::chat)
        .cron(
            jobs::Heartbeat,
            CronSchedule::parse("0/5 * * * * *")?,
            TaskOptions::default(),
        )
        .metrics_renderer(|| format!("{}{}", jobs::render_metrics(), ws::render_metrics()));
    app.run().await
}

async fn index() -> &'static str {
    "chat backend\n"
}
```

### Verification

Starting from a fresh `chat.sqlite`, write three messages:

```bash exec
curl --fail -H 'content-type: application/json' -d '{"room":"lobby","author":"alice","text":"Rust async runtime"}' http://127.0.0.1:8080/archive; echo
curl --fail -H 'content-type: application/json' -d '{"room":"dev","author":"bob","text":"rust error handling"}' http://127.0.0.1:8080/archive; echo
curl --fail -H 'content-type: application/json' -d '{"room":"lobby","author":"carol","text":"lunch at noon"}' http://127.0.0.1:8080/archive; echo
```

Expected output:

```text output
{"id":1}
{"id":2}
{"id":3}
```

Search by keyword, then add a room filter:

```bash exec
curl --fail 'http://127.0.0.1:8080/archive/search?q=rust'; echo
curl --fail 'http://127.0.0.1:8080/archive/search?q=rust&room=lobby'; echo
```

Expected output; the database engine on SQLite orders by primary key:

```text output
{"total":2,"items":[{"id":1,"room":"lobby","author":"alice","text":"Rust async runtime"},{"id":2,"room":"dev","author":"bob","text":"rust error handling"}]}
{"total":1,"items":[{"id":1,"room":"lobby","author":"alice","text":"Rust async runtime"}]}
```

With several processes the database engine only requires every process to connect to the same database: the two processes of section 8 open the same `chat.sqlite` in the same directory, and across hosts it becomes PostgreSQL or MySQL, where PostgreSQL ranks relevance with `to_tsvector`. The memory engine keeps one copy per process, and `SearchPlugin` refuses to start at `N>1`. To switch to an external engine such as Elasticsearch or OpenSearch, enable the matching feature, change `search.engine`, and import existing data once with `Search::import`; the steps are in the [search example](../../examples/search/README.md), and each engine's configuration keys in the [Search README](../../plugins/search/README.md).

## 11. Authentication: login and protected routes

So far every route is public. This section adds a login entry: after the username and password check out, it issues a revocable token; `/me` only accepts requests carrying that token, and `/me/logout` revokes it.

`AuthPlugin` does three things: it recognizes the token in the `Authorization: Bearer` header and puts the identity into the request, rejects requests without an identity according to the path policy, and publishes `AuthSessions` for issuing and revoking tokens. The account table and password hashes belong to the application: the plugin only provides `PasswordVerifier` to check Argon2id hashes, and calls the application's `AuthSessionValidator` on every authentication to confirm the account is still valid, so deleting an account invalidates its tokens immediately.

Add `auth` to the `features` in `Cargo.toml`. Its full content is:

```toml
[package]
name = "chat-backend"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["seaorm-sqlite", "seaorm-migration", "search", "auth"] }
```

`auth.default_policy` defaults to `required`: every path not listed in `auth.anonymous_paths` needs an identity. The earlier routes of this guide should stay public, so switch the default to anonymous and list only paths starting with `/me` as requiring login.

Create `config/auth.toml`:

```toml
default_policy = "anonymous"
required_paths = ["/me"]
```

The password hash in the code below was generated in advance. To generate your own, use `kxed::plugins::auth::argon2`, re-exported by the facade: import `Argon2` and `PasswordHasher`, then call `Argon2::default().hash_password(password.as_bytes())?.to_string()`. The default parameters are the `m=19456,t=2,p=1` in the hash, and the salt is random on every call.

Create `src/auth.rs`:

```rust
use kxed::axum::http::StatusCode;
use kxed::plugins::auth::{
    AuthFuture, AuthPrincipal, AuthSessionValidator, AuthSessions, LoginOptions,
    PasswordVerifier, StoredAuthSession,
};
use kxed::prelude::*;
use std::sync::Arc;

struct Account {
    id: &'static str,
    name: &'static str,
    password_hash: &'static str,
}

/// Demo account table; the password is `correct horse battery`. A real application keeps accounts and Argon2id hashes in a database.
const ACCOUNTS: [Account; 1] = [Account {
    id: "1",
    name: "alice",
    password_hash: "$argon2id$v=19$m=19456,t=2,p=1$mJfhhg2fcfZQEdxdBPkEWg$KVeOODDsOGTKIEa8avz/Q0fvdUhm+Yc5+gHIYc1ZpRw",
}];

/// Asked on every token authentication: once an account is deleted, the tokens it was issued stop working.
pub(crate) struct Accounts;

impl AuthSessionValidator for Accounts {
    fn valid<'a>(&'a self, session: &'a StoredAuthSession) -> AuthFuture<'a, bool> {
        Box::pin(async move {
            Ok(ACCOUNTS
                .iter()
                .any(|account| account.id == session.principal.subject))
        })
    }
}

#[derive(Deserialize)]
pub(crate) struct Login {
    name: String,
    password: String,
}

pub(crate) async fn login(ctx: AppCtx, Json(login): Json<Login>) -> Result<String, AppErr> {
    let Some(account) = ACCOUNTS.iter().find(|account| account.name == login.name) else {
        return Err(rejected());
    };
    let verifier = ctx.require_state::<PasswordVerifier>()?;
    let matched = verifier
        .verify(
            kxed::SecretString::from(login.password),
            account.password_hash.to_owned(),
        )
        .await?;
    if !matched {
        return Err(rejected());
    }
    let issued = sessions(&ctx)?
        .issue_token(AuthPrincipal::new(account.id), LoginOptions::default())
        .await?;
    Ok(issued.token.expose_secret().to_owned())
}

pub(crate) async fn me(ctx: AppCtx) -> Result<String, AppErr> {
    let identity = ctx.identity().ok_or_else(rejected)?;
    Ok(format!("{}\n", identity.subject()))
}

pub(crate) async fn logout(ctx: AppCtx) -> Result<StatusCode, AppErr> {
    let identity = ctx.identity().ok_or_else(rejected)?;
    sessions(&ctx)?.revoke_current(&identity).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn sessions(ctx: &AppCtx) -> Result<Arc<AuthSessions>, AppErr> {
    ctx.require_state::<AuthSessions>()
}

/// An unknown username and a wrong password get the same answer, so the response never reveals which usernames exist.
fn rejected() -> AppErr {
    AppErr::new(StatusCode::UNAUTHORIZED, "invalid credentials")
}
```

The account id is numeric text such as `"1"`: the subject of the token is also the actor id in audit columns, and `audit.actor_id_type` defaults to `bigint`. `MemoryAuthStore` keeps token records in process memory, which suits a single process; at N>1 each process keeps its own copy, so a token issued on A is not recognized on B, and it must be replaced by `SqlAuthStore` (feature `auth-sqlite`, `auth-postgres` or `auth-mysql`) on a shared database. A process started with `fabric.seeds` refuses to start `AuthPlugin` unless `fabric.allow_process_local` lists `auth`. Browser cookie login, the boundary between JWT and stateful tokens, and the revocation contract are in [`AUTH.md`](../AUTH.md).

At this point the full content of `src/main.rs` is:

```rust
mod archive;
mod auth;
mod jobs;
mod review;
mod rooms;
mod web;
mod ws;

use kxed::plugins::auth::{AuthPlugin, MemoryAuthStore};
use kxed::plugins::search::sync::SyncRegistry;
use kxed::plugins::search::SearchPlugin;
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::prelude::*;
use std::sync::Arc;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    // Parse our own config section before startup, so invalid values fail before any listener binds.
    let runtime = App::exit_on_config_error(RuntimeConfig::load())?;
    App::exit_on_config_error(runtime.repository().section::<web::ChatConfig>())?;

    let app = App::new()
        .runtime_config(runtime)
        .plugin(SeaOrmPlugin::new())
        .plugin(SearchPlugin::new().with_sync(SyncRegistry::new().register::<archive::Message>()))
        .plugin(archive::ArchivePlugin)
        .plugin(AuthPlugin::new().with_store(
            Arc::new(MemoryAuthStore::new(1024)?),
            Arc::new(auth::Accounts),
        ))
        .routes(|router| {
            router
                .route("/", get(index))
                .route("/config", get(web::show_config))
                .route("/echo", post(web::echo))
                .route("/digest", post(jobs::digest))
                .route("/rooms/{room}", get(rooms::snapshot))
                .route("/rooms/{room}/say", post(rooms::say))
                .route("/review", post(review::check))
                .route("/archive", post(archive::archive))
                .route("/archive/search", get(archive::find))
                .route("/login", post(auth::login))
                .route("/me", get(auth::me))
                .route("/me/logout", post(auth::logout));
        })
        .ws("/ws", ws::chat)
        .cron(
            jobs::Heartbeat,
            CronSchedule::parse("0/5 * * * * *")?,
            TaskOptions::default(),
        )
        .metrics_renderer(|| format!("{}{}", jobs::render_metrics(), ws::render_metrics()));
    app.run().await
}

async fn index() -> &'static str {
    "chat backend\n"
}
```

### Verification

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/me
curl --silent --output /dev/null --write-out '%{http_code}\n' -H 'content-type: application/json' -d '{"name":"alice","password":"wrong"}' http://127.0.0.1:8080/login
TOKEN=$(curl --fail --silent -H 'content-type: application/json' -d '{"name":"alice","password":"correct horse battery"}' http://127.0.0.1:8080/login)
curl --fail -H "authorization: Bearer $TOKEN" http://127.0.0.1:8080/me
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST -H "authorization: Bearer $TOKEN" http://127.0.0.1:8080/me/logout
curl --silent --output /dev/null --write-out '%{http_code}\n' -H "authorization: Bearer $TOKEN" http://127.0.0.1:8080/me
```

Expected output, in order: not logged in, wrong password, the subject read after login, successful revocation, and the same token after revocation:

```text output
401
401
1
204
401
```

## 12. HTTP extras: SSE, uploads, static files, TLS and HTTP/2

The routes so far are plain request and response. This section adds five HTTP capabilities to the chat backend: browsers subscribe to room announcements with Server-Sent Events (SSE), upload files with multipart, read static files from `/assets`, get messages in the request's language, and talk HTTP/2. In-process TLS only changes configuration and is described at the end of the section.

SSE needs no feature; uploads, static files, localized messages, HTTP/2 and TLS are behind the facade features `multipart`, `static-files`, `i18n`, `http2` and `tls`. Turning one on in configuration without compiling its feature fails startup. The contracts are in [SPEC section 5.1](../SPEC.md#51-http), and a standalone runnable version is the [http-features example](../../examples/http-features/README.md).

Add `multipart`, `static-files`, `i18n` and `http2` to the `features` of `Cargo.toml`; the full content is:

```toml
[package]
name = "chat-backend"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["seaorm-sqlite", "seaorm-migration", "search", "auth", "multipart", "static-files", "i18n", "http2"] }
```

### SSE: subscribing to room announcements

`kxed::sse::Sse::from_topic(&ctx, topic)` turns the `broadcast`s on a topic into a `text/event-stream` response with one frame per Event, and `data` is the same JSON a WebSocket client receives. It shares topics with the WebSocket of section 3: a room a WebSocket connection `join`s can also be subscribed to over SSE.

Create `src/feed.rs`:

```rust
use kxed::axum::http::StatusCode;
use kxed::prelude::*;
use kxed::sse::{Sse, TopicStream};

#[event]
pub(crate) struct Announcement {
    room: String,
    text: String,
}

#[derive(Deserialize)]
pub(crate) struct AnnounceRequest {
    text: String,
}

/// Subscribes to the room topic: broadcasts to it are sent as `data` with the same JSON as a WebSocket frame.
/// On shutdown a `kxed.drain` frame comes first and the response then ends; a browser `EventSource` reconnects to another process after `retry`.
pub(crate) async fn events(
    ctx: AppCtx,
    Path(room): Path<String>,
) -> Result<Sse<TopicStream>, AppErr> {
    Ok(Sse::from_topic(&ctx, &topic(&room))?)
}

pub(crate) async fn announce(
    ctx: AppCtx,
    Path(room): Path<String>,
    Json(request): Json<AnnounceRequest>,
) -> Result<StatusCode, AppErr> {
    let topic = topic(&room);
    ctx.broadcast(
        &topic,
        Announcement {
            room,
            text: request.text,
        },
    )?;
    Ok(StatusCode::ACCEPTED)
}

fn topic(room: &str) -> String {
    format!("room:{room}")
}
```

Without new events a comment frame goes out every 15 seconds so proxies do not drop the idle connection. For a slow client the process buffers at most 64 events, then drops new frames and counts them in `kxed_http_sse_dropped_total`. To push a stream you produce yourself, use `Sse::new(&ctx, stream)` where `stream` yields `Result<kxed::sse::Event, E>`. SSE responses are not bound by `server.http.handler_timeout`; on shutdown they send `event: kxed.drain` and `retry: 1000` first and then end normally, which is not an exit error. Like a WebSocket, every SSE stream holds one per-source slot of `server.connections.max_per_source` and one global slot of `server.connections.max`; past the per-source quota the response is 429 (code `source_busy`, with `Retry-After: 1`), and when the global limit is full it is 503. Behind a proxy, put the proxy's network into `server.connections.exempt_sources`.

### File uploads

Take `kxed::extract::Multipart` as the handler parameter and read the fields one by one. The whole request body is bound by `server.http.max_body_bytes` (2 MiB by default), and above it the framework answers 413 and closes the connection. The size of a single field and the number of fields are counted by the handler in its read loop.

Create `src/uploads.rs`:

```rust
use kxed::axum::http::StatusCode;
use kxed::extract::{Multipart, MultipartError};
use kxed::prelude::*;

/// The request total is bound by `server.http.max_body_bytes`; the size of one field and the field count are counted by the handler in its read loop.
pub(crate) const MAX_FIELD_BYTES: usize = 64 * 1024;
pub(crate) const MAX_FIELDS: usize = 8;

#[derive(Serialize)]
pub(crate) struct ReceivedField {
    name: String,
    file_name: Option<String>,
    bytes: usize,
}

#[derive(Serialize)]
pub(crate) struct Received {
    fields: Vec<ReceivedField>,
}

/// Reads each field chunk by chunk and returns 413 as soon as it passes the limit, without loading the whole field into memory.
pub(crate) async fn receive(mut form: Multipart) -> Result<Json<Received>, AppErr> {
    let mut fields = Vec::new();
    while let Some(mut field) = form.next_field().await.map_err(malformed)? {
        if fields.len() == MAX_FIELDS {
            return Err(too_large(
                "upload_too_many_fields",
                format!("at most {MAX_FIELDS} fields"),
            ));
        }
        let name = field.name().unwrap_or_default().to_owned();
        let file_name = field.file_name().map(str::to_owned);
        let mut bytes = 0;
        while let Some(chunk) = field.chunk().await.map_err(malformed)? {
            bytes += chunk.len();
            if bytes > MAX_FIELD_BYTES {
                return Err(too_large(
                    "upload_field_too_large",
                    format!("field {name} exceeds {MAX_FIELD_BYTES} bytes"),
                ));
            }
        }
        fields.push(ReceivedField {
            name,
            file_name,
            bytes,
        });
    }
    Ok(Json(Received { fields }))
}

/// Parse failures and bodies over `max_body_bytes` both land here, with the 400 or 413 status axum gives.
fn malformed(error: MultipartError) -> AppErr {
    AppErr::new(error.status(), error.body_text())
}

fn too_large(code: &'static str, message: String) -> AppErr {
    AppErr::new(StatusCode::PAYLOAD_TOO_LARGE, message).with_code(code)
}
```

To keep a file, write each `chunk` to object storage or a local directory instead of reading the whole field into memory first. With multiple processes, write uploads to storage every process can read, such as the S3-compatible store of the `object-store` feature.

### Static files

Static files need no route; list the mount points in `static_files.mounts`: `route` is the URL prefix and `dir` the directory, with relative paths resolved against the process working directory. Responses carry a strong ETag and `Cache-Control: public, max-age=3600` and support conditional requests; path traversal and symlinks pointing outside the directory return 404. Mounts pass through the same Security and Auth layers as business routes, and a missing directory or a prefix that conflicts with a business route fails startup.

Create `config/static_files.toml`:

```toml
[[mounts]]
route = "/assets"
dir = "public"
```

Create `public/app.css`:

```css
body { margin: 0; }
```

With multiple processes every process must see the same directory content, so ship it in the same release artifact.

### Localized messages for plain HTTP endpoints

Plain HTTP and JSON handlers get localized messages from the facade feature `i18n`; Livecell is not needed. At startup `I18nPlugin` reads the Fluent catalog `<locale>/*.ftl` under `i18n.dir` (default `locales`), and startup fails when the directory is missing, an FTL file has errors, or a negotiable locale has no directory. The handler argument `RequestLocale` negotiates in the order `kxed_locale` cookie, then `Accept-Language` (tried from the highest q value down), and falls back to `i18n.default_locale` (default `en`) when neither is negotiable; when the account stores a language preference, `prefer(Some(tag))` negotiates again with the preference after the cookie and before the header.

With `i18n.supported` left empty, every subdirectory of `locales/` is a negotiable locale and the default locale `en` must have a directory too, so create both the English and the Chinese directory. Run in the project root:

```bash exec
mkdir -p locales/en locales/zh-CN
printf 'greeting = Hello, { $name }\n' > locales/en/main.ftl
printf 'greeting = 你好，{ $name }\n' > locales/zh-CN/main.ftl
```

Create `src/greeting.rs`:

```rust
use kxed::plugins::i18n::{MessageArg, RequestLocale};
use kxed::prelude::*;

#[derive(Serialize)]
pub(crate) struct Greeting {
    locale: String,
    text: String,
}

/// The message follows the language negotiated for the request; `name` is interpolated by Fluent.
pub(crate) async fn greet(locale: RequestLocale, Path(name): Path<String>) -> Json<Greeting> {
    let text = locale.t_with("greeting", &[("name", MessageArg::from(name))]);
    Json(Greeting {
        locale: locale.locale().to_string(),
        text,
    })
}
```

A key that is missing is looked up in the default locale and then in `en`; when neither has it, the key itself is returned and counted in `kxed_i18n_missing_total` on `/metrics`. The top-level `error` code of an error response does not change with the language, so clients branch on it and only `message` carries localized text; the rules are in the i18n row of [SPEC section 1.1](../SPEC.md#11-能力边界). When users switch language in the UI, `RequestLocale::switch_cookie` writes the `kxed_locale` cookie; the complete example is `POST /locale` in [examples/http-features](../../examples/http-features/README.md), and the configuration keys are in [`plugins/i18n/README.md`](../../plugins/i18n/README.md). With `validate` enabled as well, the field errors of `Valid<..>` are rendered in the negotiated language from `validation-<rule>` (underscores in the rule code become hyphens, for example `validation-length-min`), see request body validation in section 2 and [the validation messages section](../../plugins/i18n/README.md#校验文案). Livecell pages use the same negotiation and fallback rules, see [`LIVECELL.md`](../LIVECELL.md#界面语言).

### HTTP/2 and TLS

HTTP/2 applies only to the public HTTP port and is turned on by `server.http.h2.enabled`. Under TLS it is negotiated through ALPN; in plaintext it also needs `server.http.h2.h2c = true` and only supports clients that send the HTTP/2 preface directly (prior knowledge), not `Upgrade: h2c`. HTTP/1 clients keep working, and WebSocket still uses the HTTP/1 upgrade.

In-process TLS needs the facade feature `tls` (aws-lc-rs) or `tls-ring` (ring), plus `server.tls.enabled`, `server.tls.cert_path` and `server.tls.key_path`. Certificates are hot-reloaded by polling the file contents every `server.tls.reload_interval` (30 seconds by default), and only new connections use a new certificate. The management port is always plaintext. To try it locally with a self-signed certificate:

```bash
openssl req -x509 -newkey rsa:2048 -nodes -days 7 -subj '/CN=localhost' \
  -addext 'subjectAltName=DNS:localhost' -keyout /tmp/chat-tls.key -out /tmp/chat-tls.crt
KXED__SERVER__TLS__ENABLED=true \
KXED__SERVER__TLS__CERT_PATH=/tmp/chat-tls.crt \
KXED__SERVER__TLS__KEY_PATH=/tmp/chat-tls.key \
KXED__SERVER__HTTP__H2__ENABLED=true \
  cargo run
```

The process stays in the foreground; query it from another terminal:

```bash
curl --cacert /tmp/chat-tls.crt --write-out '%{http_version}\n' https://localhost:8080/
```

This needs `tls` added to `features` first; the verification of this guide does not compile it. Terminating TLS at a reverse proxy or load balancer works as well, see [`deploy/`](../../deploy/README.md).

Static file mounts and certificate reloads read files on Tokio's blocking pool. When the directory or certificate sits on a hung network volume, the runtime of `#[kxed::tokio::main]` keeps waiting for those reads after `run()` returns and the process cannot stop. Applications that enable `static-files` or `tls` therefore make `main` a synchronous function that calls `App::run_blocking()`: after shutdown completes it waits at most 10 more seconds and returns. The `main` below uses this form from here on.

At this point the full content of `src/main.rs` is:

```rust
mod archive;
mod auth;
mod feed;
mod greeting;
mod jobs;
mod review;
mod rooms;
mod uploads;
mod web;
mod ws;

use kxed::plugins::auth::{AuthPlugin, MemoryAuthStore};
use kxed::plugins::i18n::I18nPlugin;
use kxed::plugins::search::sync::SyncRegistry;
use kxed::plugins::search::SearchPlugin;
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::prelude::*;
use std::sync::Arc;

fn main() -> kxed::Result<()> {
    // Parse our own config section before starting: invalid values fail before any listener binds.
    let runtime = App::exit_on_config_error(RuntimeConfig::load())?;
    App::exit_on_config_error(runtime.repository().section::<web::ChatConfig>())?;

    let app = App::new()
        .runtime_config(runtime)
        .plugin(SeaOrmPlugin::new())
        .plugin(SearchPlugin::new().with_sync(SyncRegistry::new().register::<archive::Message>()))
        .plugin(archive::ArchivePlugin)
        .plugin(AuthPlugin::new().with_store(
            Arc::new(MemoryAuthStore::new(1024)?),
            Arc::new(auth::Accounts),
        ))
        .plugin(I18nPlugin::new())
        .routes(|router| {
            router
                .route("/", get(index))
                .route("/config", get(web::show_config))
                .route("/echo", post(web::echo))
                .route("/digest", post(jobs::digest))
                .route("/rooms/{room}", get(rooms::snapshot))
                .route("/rooms/{room}/say", post(rooms::say))
                .route("/rooms/{room}/events", get(feed::events))
                .route("/rooms/{room}/announce", post(feed::announce))
                .route("/review", post(review::check))
                .route("/archive", post(archive::archive))
                .route("/archive/search", get(archive::find))
                .route("/login", post(auth::login))
                .route("/me", get(auth::me))
                .route("/me/logout", post(auth::logout))
                .route("/uploads", post(uploads::receive))
                .route("/greeting/{name}", get(greeting::greet));
        })
        .ws("/ws", ws::chat)
        .cron(
            jobs::Heartbeat,
            CronSchedule::parse("0/5 * * * * *")?,
            TaskOptions::default(),
        )
        .metrics_renderer(|| format!("{}{}", jobs::render_metrics(), ws::render_metrics()));
    app.run_blocking()
}

async fn index() -> &'static str {
    "chat backend\n"
}
```

### Verification

This section starts with plaintext h2c turned on:

```bash run
KXED__SERVER__HTTP__H2__ENABLED=true KXED__SERVER__HTTP__H2__H2C=true cargo run
```

Read the static file, upload one text field and one file, then request the home page with the HTTP/2 preface directly:

```bash exec
curl --fail http://127.0.0.1:8080/assets/app.css
curl --fail -F title=report -F file=@public/app.css http://127.0.0.1:8080/uploads; echo
curl --silent --http2-prior-knowledge --output /dev/null --write-out '%{http_version}\n' http://127.0.0.1:8080/
```

Expected output:

```text output
body { margin: 0; }
{"fields":[{"name":"title","file_name":null,"bytes":6},{"name":"file","file_name":"app.css","bytes":20}]}
2
```

Greet in the language from the request header, then pick English with the `kxed_locale` cookie, which wins over the header:

```bash exec
curl --fail --silent -H 'accept-language: en;q=0.5, zh-CN' http://127.0.0.1:8080/greeting/Ada; echo
curl --fail --silent -H 'accept-language: zh-CN' --cookie 'kxed_locale=en' http://127.0.0.1:8080/greeting/Ada; echo
```

Expected output:

```text output
{"locale":"zh-CN","text":"你好，Ada"}
{"locale":"en","text":"Hello, Ada"}
```

Subscribe to the `lobby` event stream in the background, post an announcement, let the subscriber disconnect after 3 seconds, and pick out the event line:

```bash exec
curl --silent --no-buffer --max-time 3 http://127.0.0.1:8080/rooms/lobby/events > events.txt &
sleep 1
curl --fail --silent -H 'content-type: application/json' -d '{"text":"maintenance at noon"}' http://127.0.0.1:8080/rooms/lobby/announce
wait
grep '^data:' events.txt
```

Expected output:

```text output
data: {"kind":"Announcement","body":{"room":"lobby","text":"maintenance at noon"}}
```

### gRPC

gRPC services are served on the same public HTTP port and share admission, connection slots and shutdown with the business routes, as long as HTTP/2 is on: a plaintext deployment sets `server.http.h2.enabled` and `server.http.h2.h2c`, a TLS deployment enables `tls` as in the HTTP/2 and TLS subsection. The chat backend of this guide does not use gRPC; the complete project, compiled and tested, is the [grpc example](../../examples/grpc/README.md). The four steps are below.

First, dependencies and code generation. The kxed dependency enables the facade feature `grpc`, which implies `http2` and provides `kxed::grpc::status`. The example's build script compiles the `.proto` with protox, a pure Rust compiler, and hands the result to `tonic_prost_build::compile_fds`, which generates the messages, the server and the client, so the build needs no local protoc. The dependencies are `tonic` 0.14 (with `codegen` and `router`), `tonic-prost` and `prost` 0.14; the build dependencies are `protox` and `tonic-prost-build`.

Second, turn the generated server into an axum router and mount it with `App::axum_router`:

<!-- not compiled: GreeterServer and GreeterService are generated from and defined by the grpc example -->
```rust,ignore
let grpc = tonic::service::Routes::new(GreeterServer::new(GreeterService)).into_axum_router();
let app = App::new().runtime_config(runtime).axum_router(grpc);
```

Third, get `AppCtx` inside the service method. A generated trait method receives only `tonic::Request<T>` and has no axum extractors; the framework puts `RequestContext` into the request extensions at admission and tonic carries the extensions into `tonic::Request`, so `AppCtx::from_extensions(request.extensions())` gets it in one line; outside the framework pipeline it returns 503 with code `request_context_unavailable`:

<!-- not compiled: the method signature comes from the trait tonic generates -->
```rust,ignore
use kxed::grpc::status;

async fn archive(&self, request: Request<ArchiveRequest>) -> Result<Response<ArchiveReply>, Status> {
    let ctx = AppCtx::from_extensions(request.extensions()).map_err(status)?;
    let name = request.into_inner().name;
    let handle = ctx.submit(ArchiveGreeting { name }, TaskOptions::default()).await.map_err(status)?;
    Ok(Response::new(ArchiveReply { task_id: handle.id().to_string() }))
}
```

This `AppCtx` is the same one an HTTP handler receives: it carries the request id and identity of this request, reads the state put in by `App::provide` and by plugins, and can submit Tasks, publish Events, call Residents and push. The service struct does not hold an `AppCtx`: state is ready only after startup, and the identity differs per request.

Fourth, turn errors into gRPC statuses. `?` cannot convert `AppErr` or `TaskSubmitError` into `tonic::Status` directly, so write `.map_err(kxed::grpc::status)?`. `status` accepts any error that converts into `AppErr`; the message is the same as in the HTTP response, the code goes into the metadata key `kxed-error`, `Retry-After` into `retry-after` (1 for a 503 without an explicit backoff), each `with_detail` field into `kxed-<key>` (underscores become hyphens, for example `kxed-task-id`), and field errors as JSON into `kxed-fields`; a value that is not visible ASCII is written as binary metadata under the same name plus `-bin`. The gRPC code is decided by the `CallFailure` class first and then by the HTTP status:

| `AppErr` | gRPC code | What the client does |
|---|---|---|
| Class `NotExecuted` (503, for example `task_storage_unavailable`, `authentication_unavailable`) | `UNAVAILABLE` | Certainly not executed; back off by `retry-after` and resend unchanged |
| Class `Indeterminate` (502, 504, for example `commit_unknown` when the submit outcome is unknown; also a 500 that recorded this class) | `UNKNOWN` | May have executed; look it up by `kxed-task-id` or `kxed-schedule-id` first instead of resubmitting. `DEADLINE_EXCEEDED` is not used because clients often resend it as a plain timeout |
| 400, 422 | `INVALID_ARGUMENT` | Fix the request |
| 401, 403 | `UNAUTHENTICATED`, `PERMISSION_DENIED` | Sign in again or use another identity |
| 404 | `NOT_FOUND` | |
| 409 | `ABORTED` | Tell a duplicate submit from a state conflict by `kxed-error` |
| 412 | `FAILED_PRECONDITION` | |
| 413, 429 | `RESOURCE_EXHAUSTED` | For 429, back off by `retry-after` |
| 408, a settled 504 | `DEADLINE_EXCEEDED` | |
| 501 | `UNIMPLEMENTED` | |
| Other 4xx | `FAILED_PRECONDITION` | |
| Other 5xx (including `AppErr::internal` and io errors) | `INTERNAL` | The message is fixed to `internal error`; the original text stays in the server log |

By default `server.http.grpc.streaming = false`: the whole request body stays within `server.http.grpc.max_message_bytes` and `handler_timeout` applies as usual, which suits unary calls and short server streams. In this mode an oversized request is refused before the handler with HTTP 413 and no `grpc-status`, outside the table above: a tonic client sees `INTERNAL` or `UNKNOWN` with `413` in the message. It certainly did not run, so it can be resent once the request is smaller; do not treat it as the `UNKNOWN` row of the table and go looking it up. Client streams, bidirectional streams and long server streams need `server.http.grpc.streaming = true`; then `handler_timeout` does not apply, each message is checked against the limit frame by frame, and an oversized one gets `RESOURCE_EXHAUSTED`. The full rules are in the gRPC row of [SPEC section 1.1](../SPEC.md#11-能力边界).

### Server-side templates

To render HTML pages or mail bodies on the server, enable the facade feature `templates` and register `TemplatesPlugin`. At startup it loads MiniJinja templates from `templates.dir` (default `templates`; a relative path resolves against the process working directory), and a missing directory fails both the config check and startup.

A handler imports `AppCtxTemplates` and calls `render_template`; the returned `Rendered` is the response:

<!-- not compiled: TemplatesPlugin needs the templates directory to exist; the complete project is the http-features example -->
```rust,ignore
use kxed::plugins::templates::{AppCtxTemplates, Rendered, TemplatesPlugin};

async fn welcome(ctx: AppCtx, Query(query): Query<WelcomeQuery>) -> Result<Rendered, AppErr> {
    ctx.render_template("welcome.html", kxed::serde_json::json!({ "name": query.name }))
}

let app = App::new().plugin(TemplatesPlugin::new()).routes(|router| {
    router.route("/welcome", get(welcome));
});
```

`.html`, `.htm` and `.xml` templates are HTML-escaped automatically, and the response `Content-Type` follows the same template name; a render failure returns 500 and the template name and error details go only to the log. The runnable version is `GET /welcome` in the [http-features example](../../examples/http-features/README.md); filters, development hot reload and the extension rules are in the [templates README](../../plugins/templates/README.md).

### Per-account rate limits

`security.rate_limit` counts by source before authentication. When an expensive endpoint such as an export or an SMS send needs a limit per signed-in account, use the `RateLimiter` that `SecurityPlugin` publishes, inside the handler: define the quota as a process-wide constant, take the key from the authenticated identity's subject, and `?` turns an exceeded limit into 429 with code `rate_limited` and `Retry-After`:

<!-- not compiled: needs the security and auth features; the complete project is the plugin-stack example -->
```rust,ignore
use kxed::plugins::security::{RateLimiter, RateQuota};
use std::sync::LazyLock;

static EXPORT_QUOTA: LazyLock<RateQuota> =
    LazyLock::new(|| RateQuota::new("notes-export", 1, 2).expect("valid export quota"));

async fn export_notes(ctx: AppCtx) -> Result<StatusCode, AppErr> {
    let identity = ctx.identity().ok_or_else(AppErr::unauthorized)?;
    ctx.require_state::<RateLimiter>()?.check(&EXPORT_QUOTA, identity.subject()).await?;
    Ok(StatusCode::ACCEPTED)
}
```

The counting backend is the same as the HTTP layer's; across processes only the Redis backend gives one global quota. The runnable, tested version is `POST /private/notes/export` in the [plugin-stack example](../../examples/plugin-stack/README.md), and the rules are in [per-principal limits in handlers](../../plugins/security/README.md#handler-内按主体限流).

## 13. Troubleshooting

Start with the process's own output: errors returned by `main` go to stderr, while warn, error and configuration-source logs go to stdout. `run()` installs this logging by default, and applications that called `.without_logging()` install their own subscriber. On a successful start the last line is `kxed ready`, with the version and every address actually listened on.

| Symptom | Look at first | Fix |
|---|---|---|
| Startup fails with `cannot be bound` | The error names the configuration key and address, for example `server.http.bind 127.0.0.1:8080 cannot be bound: Address already in use` | Find the holder with `lsof -nP -iTCP:8080 -sTCP:LISTEN`, stop it or change the port as in section 7; in a cluster Fabric's default `7901` is UDP, so use `lsof -nP -iUDP:7901` |
| A configuration change has no effect | The `configuration loaded` line with `target` `kxed::config` in the startup log: `environment`, `config_dir`, `files` and `dotenv` are the sources actually read, and `dotenv_ignored` lists ignored key names | Confirm the file is under the listed `config_dir`, the file name is the namespace, and environment variables start with `KXED__` and nest with double underscores |
| Startup fails with `selected but` and `does not exist` | Neither the environment directory named by `KXED_ENV` nor `.env.<env>` exists | Correct the environment name, or create `config/environments/<env>/` |
| Startup fails with `have no schema owner` | The error lists namespaces that no section claims | Fix the misspelled key; register the application's own namespace with `kxed::config_section!` or read it once before `App::start`, see section 7 |
| Startup or the config check fails with `read by plugins this App does not register` | A plugin's section is configured but the plugin named in parentheses is not registered | Register it with `App::plugin`, or with `App::plugins_with` when it needs a database connection to be constructed; remove the section if the application does not use that plugin. Do not turn off `config.strict`, which would silently ignore the section |
| No logs appear | Whether `RUST_LOG` filters out the target you need | The default level is `info`; for temporary debugging use `RUST_LOG=debug cargo run`, and to look at one part of the framework write `RUST_LOG=info,kxed::config=debug` |
| `/readyz` returns 503 | The first body line is `not ready`, followed by one `reason:` per line | `starting` means not ready yet; `draining` means shutting down; `plugin <name>` means that plugin's dependency is unavailable; `placement degraded` means the multi-process placement view is below quorum, see section 8; `resident takeover pending` means the Resident takeover gate has not opened for the first time after a multi-process cold start or a new process joining, and it clears by itself after one takeover span (7.5 seconds by default) |
| Startup fails with `is reachable beyond loopback` or `server.management.bind is required` | HTTP or WebSocket binds a non-loopback address | Enable the `security` feature and register `SecurityPlugin` (or set `server.http.allow_without_security = true` explicitly) and configure `server.management.bind`, see [`SECURITY.md`](../../SECURITY.md) |
| Startup with `fabric.seeds` fails, naming Task storage, cache, session, rate limiting, search, authentication storage or object storage | In-process storage keeps one copy per process in a cluster | Switch that item to its shared option from the [scaling guide's process-local data rules](../SCALING.md#进程内数据的判定): for Session, Cache and rate limiting enable the `cluster-backends` feature (individually `session-redis`, `cache-redis` and `security-redis`), register `RedisPlugin` and set `redis.url` so that `backend = "auto"` selects Redis; for object storage use `ObjectStorePlugin::new()` with `object_store.s3.*`. When splitting per process is really intended, list the name from the error in `fabric.allow_process_local` |
| Startup fails with `security.trusted_proxy.policy` | SecurityPlugin is registered and the business port binds beyond loopback | Set `peer` when clients connect directly, or `forwarded_headers` when an ingress proxy overwrites `X-Forwarded-For`, see [`SECURITY.md`](../../SECURITY.md) |
| Compilation fails and `help` mentions `kxed_resident::HandlesRegistered` | The Resident type and message type named on the first line of the error | `HandlesRegistered` is an internal framework bound that you do not implement; add `#[kxed::handles]` to the `impl Handles<..>` for that message as the first line says, see section 6 |
| You want to confirm configuration before a release | The report of `KXED_CONFIG_CHECK=1 cargo run` | Exit code 0 is a pass and 78 means errors; the `error:` lines list every problem, see section 7 |
| A verification command's output differs from the expectation | The matching `kxed_*` metrics in `curl -s http://127.0.0.1:8080/metrics`, and warn and error lines in the process log at the same time | Restart the process after every code change; when an HTTP error response carries a JSON `error` field, look the code up in the tables of sections 2, 4, 6 and 9 |

## 14. What to read next

Only this guide, the [README](README.md) and the [runtime model](MODEL.md) have English versions; every other document linked below is written in Simplified Chinese, with API names, commands and terms kept in English.

| What you want to do next | Read this |
|---|---|
| Add business state, a database pool, a long-running background service or your own HTTP middleware | [`PLUGIN.md`](../PLUGIN.md); Plugin is the only extension point, and section 1 gets one running in five minutes |
| Pick official plugins such as Security, Session, Cache, Redis, Object Store and Templates | [Official plugin index](../../plugins/README.md), listing each plugin's facade feature and configuration entry point |
| Look up any configuration key's default, environment variable form and preflight coverage | [Configuration reference](../CONFIGURATION.md) |
| Public exposure, source address trust and cluster trust boundaries | [`SECURITY.md`](../../SECURITY.md) |
| Put entities such as rooms and accounts on real storage, and understand the takeover gate, fences and fault-tolerance boundaries | [`RESIDENT.md`](../RESIDENT.md) |
| Browser cookie login, JWT, revocable tokens and session boundaries, and shared authentication storage across processes | [`AUTH.md`](../AUTH.md) |
| Deploy gateways and workers separately and resend dispatch calls by error code | [result-dispatch example](../../examples/result-dispatch/README.md) |
| A standalone application and tests for SSE, uploads, static files, in-process TLS and HTTP/2 | [http-features example](../../examples/http-features/README.md) |
| Send transactional mail, retrying or dead-lettering by SMTP result | [mailer example](../../examples/mailer/README.md) |
| Serve gRPC services generated from `.proto` on the HTTP port | [grpc example](../../examples/grpc/README.md) |
| Switch to an external search engine, sync the index after deletes, and import everything | [search example](../../examples/search/README.md); engines and configuration in [Search](../../plugins/search/README.md) |
| Understand what the framework provides, where its boundaries are, and how Task and Event lifecycles differ | [`MODEL.md`](MODEL.md) is the mental model, and [`SPEC.md`](../SPEC.md) the product behaviour item by item |
| Write CRUD and relation pages | [Fly tutorial](../FLY-GUIDE.md) and [Fly contract](../FLY.md) |
| Use table, field, action and panel components | [SDUI contract](../SDUI.md); custom fields and themes are in the [extension guide](../LIVECELL-COMPONENT.md) |
| Add audit columns for creation, modification and soft deletion to business tables, with the operator taken from `current_actor()` | [Audit columns](../AUDIT.md) |
| Put Resident state in SQL and block late writes from a predecessor with fences | [`examples/resident-sql`](../../examples/resident-sql/README.md) |
| A complete multi-tenant admin panel with password plus TOTP login, tenant and row-level authorization, and cross-node remounts | [fly-tenant example](../../examples/fly-tenant/README.md) |
| Livecell page forwarding, cross-process push, shared uploads and remounts across processes | [livecell-cluster example](../../examples/livecell-cluster/README.md) |
| Replace business TCP framing with your own protocol | [custom-tcp-framer example](../../examples/custom-tcp-framer/README.md) |
| Dependencies, resources, managed tasks and shutdown of a custom Plugin | [plugin-lifecycle example](../../examples/plugin-lifecycle/README.md) |
| Deploy to containers, EC2 or Kubernetes | [`deploy/`](../../deploy/README.md); images for your own application in its [Packaging your own application](../../deploy/README.md#打包自有应用) section, and "Multiple processes and data" in the English [`README.md`](README.md#multiple-processes-and-data) |
| Plan capacity and check performance thresholds and current evidence | [`BENCH.md`](../BENCH.md) |
| Go from one process to several, replacing in-process data and checking configuration | [Scaling guide](../SCALING.md) |
| Cross-host networking, PSK rotation and wire compatibility across versions | [Fabric transport](../FABRIC-TRANSPORT.md) |
| Migrate breaking changes one by one after upgrading kxed | [Upgrading guide](../UPGRADING.md) |
| Look up unfixed defects and unverified behaviour that affect applications | The "影响应用的已知问题" (issues affecting applications) part of [Known issues](../KNOWN-ISSUES.md) |

A runnable reference implementation is [`examples/full-backend`](../../examples/full-backend/README.md): one binary covering every capability in this guide plus business TCP, business UDP, Map and MapReduce, placement-affine settlement Tasks, and the Security, Session, Cache, SeaORM and Auth official plugins; the WebSocket uid comes from the JWT subject, and push, broadcast and heavy Task entry points require an operator JWT.

## Appendix: process defaults

This appendix collects process-level defaults. The earlier sections run without them; look them up when deploying, troubleshooting or changing how the process starts.

| Item | Default | To change it |
|---|---|---|
| `kxed::Result<T>` | `Result<T, Box<dyn std::error::Error + Send + Sync>>`, meant only for `main` and the functions that assemble `App`; it is deliberately kept out of the prelude, so `Result` inside handlers is still the standard library one | Nothing to change |
| Application version | Given by `App::version`; this guide does not set it | `App::new().version(env!("CARGO_PKG_VERSION"))` writes the version into the readiness log `kxed ready` and the metric `kxed_build_info{app_version}`, so a rolling release can confirm which version each replica runs |
| Listener addresses | HTTP listens on `127.0.0.1:8080`; the internal Fabric listens on kernel-assigned ephemeral ports on the loopback address, so it holds no fixed port and several kxed applications can run on one host at the same time; only when `fabric.seeds` is configured for a cluster does Fabric default to `127.0.0.1:7900/tcp` and `127.0.0.1:7901/udp`. Business TCP and business UDP are named listeners that bind only after `App::tcp(name, TcpService)` or `App::udp(name, UdpService)` registers them | See section 7 |
| Panic strategy | kxed turns a panic in any handler into one 500 or one closed connection, which relies on unwinding | Do not set `panic = "abort"` in any `[profile.*]`: under abort a single handler panic ends the whole process, and the readiness and shutdown contracts no longer hold. A binary built with abort writes a warning at startup |

`run()`, `run_blocking()` and `supervise()` install process logging before startup: filtered by `RUST_LOG` (default `info`), formatted by `KXED_LOG_FORMAT` (`text` or `json`, default `text`), written to stdout without blocking through an 8192-line buffer that drops and counts new lines when it cannot keep up; the count is exported as `kxed_log_dropped_lines_total` on `/metrics`. Invalid values of either variable make `run()` return an error. If the process already installed a global `tracing` subscriber, that one is kept. To change the filter or format, write `.logging(kxed::logging::Logging::new().filter("info,kxed::config=debug"))`; to install your own subscriber, write `.without_logging()`. Application logs use `kxed::tracing::info!(..)`; the facade re-exports tracing, so no separate dependency is needed.

The two kinds of `spawn_blocking` behave differently at shutdown. `PluginTasks::spawn_blocking` runs on the framework's own bounded workers; once the shutdown budget expires the framework stops waiting for it and the process exits normally. `tokio::task::spawn_blocking` and `tokio::fs` run on Tokio's blocking pool: when stuck on a slow disk or a hung network volume, dropping the runtime of `#[kxed::tokio::main]` after `App::run()` returns keeps waiting for them, and another SIGTERM or SIGINT will not make it exit. The framework's static file mounts (`static-files`) and certificate reloads (`tls`) use the same pool. Applications whose handlers use them, and applications that enable `static-files` or `tls`, call `App::run_blocking()` from a synchronous `fn main()`: it runs `run()` on a multi-threaded runtime built by the facade, and after shutdown completes the runtime waits at most 10 more seconds before returning, so a stuck blocking task cannot hang the process. Applications that run business steps after startup and need `App::supervise()` build the runtime themselves with `kxed::tokio::runtime::Builder::new_multi_thread().enable_all().build()` and call `runtime.shutdown_timeout(..)` after `block_on` finishes; see [SPEC section 13](../SPEC.md#13-生命周期).
