# HTTP routes

This page writes two HTTP handlers: one reads typed configuration, the other validates the request body and echoes it back.

## Write the code

Create `Cargo.toml`:

```toml
[package]
name = "guide-http"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

Create `src/web.rs`:

```rust
use kxed::prelude::*;

#[derive(Deserialize, ConfigSection)]
#[config(check = check_chat)]
pub(crate) struct ChatConfig {
    #[config(default = 256)]
    pub(crate) max_text_bytes: usize,
}

fn check_chat(config: &ChatConfig) -> Result<(), String> {
    if (1..=4096).contains(&config.max_text_bytes) {
        Ok(())
    } else {
        Err("max_text_bytes must be in 1..=4096".into())
    }
}

#[derive(Serialize)]
pub(crate) struct ConfigView {
    environment: String,
    max_text_bytes: usize,
}

pub(crate) async fn show_config(ctx: AppCtx) -> Result<Json<ConfigView>, AppErr> {
    let chat = ctx.config::<ChatConfig>()?;
    Ok(Json(ConfigView {
        environment: ctx.environment()?,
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

`src/main.rs`:

```rust
mod web;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router
                .route("/config", get(web::show_config))
                .route("/echo", post(web::echo));
        })
        .run()
        .await
}
```

Handlers are plain axum handlers and return anything that implements `IntoResponse`; the prelude's `Json`, `Form`, `Query` and `Path` are kxed extractors used the same way as axum's, and a parse failure returns JSON with an `error` code (see "Returning errors" below). kxed adds two things: `AppCtx` for typed state and typed config, and `AppErr` for errors that carry a status code. `AppCtx` is an extractor and can appear anywhere in the parameter list; `Json`, which consumes the body, goes last.

`#[derive(ConfigSection)]` registers this struct as one section of the configuration. The namespace is the snake_case type name without the `Config` suffix, `chat` here; to change it write `#[config(namespace = "..")]`.

A field with `#[config(default = ..)]` has a default value, checked at compile time against the field type; a field without a default is required, and a missing one fails startup with an error that names the key and its environment variable. The `check` function runs once in the `config check` command and once at startup, and the text it returns goes into the same configuration error.

`main` does not need to read configuration first: every section compiled into the binary is read and validated before startup. Value sources and precedence are in [Configuration](08-config.md).

## Verification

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

## Routes and errors

`App::routes` hands the route table `kxed::http::Router` to the closure as `&mut`, and its methods return `&mut Router`, so calls chain. It is not `axum::Router`: you cannot write `Router::new().route(..)` and pass it by value.

| Task | How to write it on `kxed::http::Router` |
|---|---|
| Register a route | `route(path, get(h))`, or the shorthands `get`, `post`, `put`, `patch` and `delete(path, h)`; `route` takes the `MethodRoute` returned by the prelude's `get`, `post` and so on, which records the methods so `./app routes` can list them; call `.into_axum()` to hand one to a native `kxed::axum::Router` |
| A route for any method, such as a third-party callback | `any(path, h)`; it also accepts GET, so a handler that reads a cookie and has side effects restricts the method with `post`. For one handler shared by several methods write `route(path, kxed::http::on(filter, h))` |
| An existing axum `MethodRouter` | `route(path, kxed::http::MethodRoute::from_axum(r))`; passing it to `route` directly is a type mismatch at compile time, see [troubleshooting](troubleshooting.md) |
| WebSocket | `ws(path, handler)`, the same as `App::ws` |
| A group of routes sharing a prefix and middleware | `group(prefix, \|group\| { .. })`; inside the group write `route`, `get` and `post` as usual, and `group.layer(..)` wraps only that group, see [Route groups and scoped middleware](#route-groups-and-scoped-middleware) |
| tower or axum middleware for every business route | `map_axum(\|routes\| routes.layer(..))`; the closure receives a `kxed::axum::Router`, on which `layer`, `route_layer` and `fallback` are called |
| Mount an existing axum Router | `nest_axum(prefix, axum_router)`; `./app routes` lists one mount row and does not expand the routes under it |
| Merge an existing axum router | `merge_axum(axum_router)`, or `axum_router(axum_router)` on `App` |
| Response for unmatched paths | `fallback(handler)` |

Combinations that make axum panic, such as registering the same method on the same path twice or the same path shape with different parameter names (`/notes/{id}` and `/notes/{note}`), become a startup error whichever form you use: the per-path forms such as `route`, `get` and `post` report `conflicting HTTP route <path>: ..`, and `map_axum`, `merge_axum`, `nest_axum`, `fallback` and `App::axum_router` report `conflicting axum router: ..`. The `config check` command lists them too; see the checks in the [configuration reference](../../CONFIGURATION.md#检查项).

axum's `layer` wraps only the routes registered when it is called, so `map_axum` goes after the routes; for middleware that only one route or one group of routes uses, see [Route groups and scoped middleware](#route-groups-and-scoped-middleware). `kxed::tower_http` comes with the `trace`, `timeout` and `limit` layers by default. SSE, file uploads and static files are in [HTTP extras](14-http-extras.md), TLS and HTTP/2 in [TLS and gRPC](15-tls-grpc.md).

The following puts a group of routes under `/admin` and adds `Cache-Control: no-store` to every business route response:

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
        .group("/admin", |admin| {
            admin.get("/stats", stats);
        })
        .map_axum(|routes| routes.layer(from_fn(no_store)));
});
```

Every handler and Fabric I/O share the same Tokio workers. Do no blocking I/O, synchronous database queries, long lock holds or heavy CPU work within one poll; hand such work to `tokio::task::spawn_blocking`, `PluginTasks::spawn_blocking` or an async driver. A timeout can only cancel a future at an `.await`, and a blocking handler slows down heartbeats and other connections on the same worker.

### Returning errors

A handler returns `Result<_, AppErr>`. The common constructors:

| Constructor | HTTP status |
|---|---|
| `AppErr::bad_request(m)`, `not_found(m)`, `conflict(m)`, `unprocessable(m)` | 400, 404, 409, 422; `m` is sent to the client verbatim |
| `AppErr::new(status, m)` | Given by `status`; `m` is sent to the client verbatim |
| `AppErr::unauthorized()`, `AppErr::forbidden()` | 401 `unauthorized`, 403 `forbidden`; business "not signed in" and "no permission" use them too |
| `AppErr::internal(detail)`, `?` on a `String`, an io error or a configuration error | 500 with the fixed body `internal error`; the original text only goes to the log |
| `.with_code(code)`, `.with_detail(key, value)`, `.with_field_error(field, m)`, `.with_retry_after(d)` | Add a machine code, flat fields, field-level errors and `Retry-After`; the response becomes JSON |

When a request fails to parse, the handler does not run and the framework returns a JSON error: a JSON syntax error or a field of the wrong type is 400 `invalid_json`, a missing `Content-Type: application/json` is 415 `unsupported_media_type`; `Form` fields that do not deserialize are 400 `invalid_form`, and a request body without `Content-Type: application/x-www-form-urlencoded` is likewise 415 `unsupported_media_type`; a query string or path parameter that does not deserialize is 400 `invalid_query` or `invalid_path`.

`StatusCode` is in the prelude, and its named path is `kxed::http::StatusCode`. The full response body rules are in [SPEC section 5.1](../../SPEC.md#51-http).

Errors of the framework and the official plugins all work with `?` directly: Task, Resident and Event call errors, `CacheError`, `AuthError`, `ObjectStoreError` and so on. With a seaorm feature enabled, SeaORM's `DbErr` also works with `?` directly, and so does the `SessionError` returned by the methods of the session plugin's `Session` extractor. The status codes and codes of official plugin errors are in [SPEC section 3.2](../../SPEC.md#32-官方插件和请求-pipeline), and framework errors in [SPEC section 12](../../SPEC.md#12-有界接纳和错误语义).

A `?` after a side effect is the exception. A framework overload error (for example `Reject::Busy` from `ctx.emit` when every side is full) becomes 503 with `Retry-After`, which means "certainly not executed", and clients and gateways resend it automatically. Returned after the order is already written, the resend places a second order. At such a point write `.after_side_effect()?`: it turns the 503 into a 500, and the response no longer invites a resend:

<!-- not compiled: shows the shape only; orders::insert and OrderPlaced are defined by the application -->
```rust,ignore
async fn place_order(ctx: AppCtx, Json(order): Json<NewOrder>) -> Result<Json<OrderId>, AppErr> {
    let id = orders::insert(&ctx, &order).await?;
    ctx.emit(OrderPlaced { id }).await.after_side_effect()?;
    Ok(Json(id))
}
```

When the order can be changed, putting the call that may be overloaded before the write is simpler. The rule is in [SPEC section 5.1](../../SPEC.md#51-http).

Structural validation of request bodies uses the facade feature `validate`: write the parameter as `kxed::http::extract::Valid<Json<T>>` and declare the rules on `T` with garde's derive; failure returns 422 `validation_failed`.

garde's derive expands to `::garde`, so an application that enables this feature also depends directly on the same version of `garde`, following `[workspace.dependencies]` in kxed's root `Cargo.toml` (currently 0.23, written as `garde = { version = "0.23", features = ["derive"] }`); a different version fails to compile with a garde trait mismatch. The complete form is `POST /signup` in [examples/http-features](../../../examples/http-features/README.md).

## Route groups and scoped middleware

Write `group` for routes that share a prefix and middleware. The closure receives a `kxed::http::RouteGroup`, which registers routes with the same methods as `Router`; paths follow the prefix, and `layer` wraps only that group. Middleware takes `AppCtx` the way a handler does:

<!-- not compiled: a fragment; index, stats, users, export and no_store are defined by the application -->
```rust,ignore
use kxed::axum::extract::Request;
use kxed::axum::middleware::{from_fn, Next};
use kxed::axum::response::Response;

async fn admins_only(ctx: AppCtx, request: Request, next: Next) -> Result<Response, AppErr> {
    ctx.require_role("admin").await?;
    Ok(next.run(request).await)
}

App::new().routes(|router| {
    router
        .route("/", get(index))
        .route("/export", get(export).layer(from_fn(no_store)))
        .group("/admin", |admin| {
            admin
                .layer(from_fn(admins_only))
                .get("/stats", stats)
                .get("/users", users);
        });
});
```

`layer` exists only on `RouteGroup`, and the top-level `Router` has no such method; `map_axum`, `merge_axum` and `fallback` exist only at the top level. A call in the wrong place does not compile, and the rustc error carries no fix; its first line and the fix are in the [troubleshooting table](troubleshooting.md). Pick the form by scope; each scope has its own ordering rule:

| Scope | How | Ordering rule |
|---|---|---|
| One route | Put the middleware on the `MethodRoute`: `get(h).layer(..)` wraps every method of that route, so both GET and POST of `get(a).layer(x).post(b)` pass through `x` | Several `layer` calls run in the order written |
| A group of routes | Call `group.layer(..)` inside `group(prefix, \|group\| { .. })`; write `""` as the prefix when the group only shares middleware | The position inside the group does not matter, the whole group passes through it; several `layer` calls run in the order written |
| Every business route | `map_axum(\|routes\| routes.layer(..))`, see [Routes and errors](#routes-and-errors) | It wraps only the routes registered when it is called, so it goes after every `route`; a route written after it does not pass through the layer, and nothing reports that at startup |

Routes in a group are registered under their full path, so `./app routes` lists each one with its methods and path, paths inside a group start with `/`, and `"/"` is the prefix itself. Groups nest, the middleware of an outer group also wraps the inner ones, and several `layer` calls run in the order they are written. The middleware sees the full path in `request.uri()`; it does not run on unmatched requests, so authorization middleware does not turn a 404 into a 401.

Routes in a group pass through the same Security and Auth layers, and handlers take `AppCtx` as usual. Middleware never reaches a WebSocket route, so a group with a `layer` cannot contain `ws`; admit the connection in the WebSocket handler instead. Mount an existing axum Router with `nest_axum(prefix, ..)`, which is a single mount row in `./app routes`. A malformed group and a path conflict are both startup errors, listed in the [configuration reference](../../CONFIGURATION.md#检查项).

## Context methods

Every context is written the same way: `AppCtx`, `Ws`, `Tcp`, `Udp`, `TaskCtx`, `MapCtx`, `ReduceCtx` and `ResidentCtx` all call the methods below directly; the methods come from traits the prelude imports anonymously. A Livecell page action is the exception: it has no `AppCtx` and gets one through the `LivecellAppCtx` from `LivecellPlugin::app_ctx()`, see [page actions calling kxed capabilities](../../LIVECELL.md#页面动作调用-kxed-能力).

| Method | Returns | Use |
|---|---|---|
| `state::<T>()` | `Option<Arc<T>>` | Typed state put in by `App::provide`, `App::provide_with` or a Plugin; the framework provides `kxed::config::ConfigRepository`, `kxed::task::TaskService` and `kxed::http::HttpDrainSignal` |
| `require_state::<T>()` | `Result<Arc<T>, AppErr>` | 500 `state_missing` when missing; the log names the call site and the fix |
| `config::<T>()` | `Result<Arc<T>, ConfigError>` | Reads one `ConfigSection`; the result is cached by type |
| `environment()` | `Result<String, ConfigError>` | The configuration environment this process selected (`KXED_ENV`), such as `local` or `production` |
| `app()` | `&AppCtx` | Business helper functions take `&AppCtx`, and the call site writes `ctx.app()` |
| `require_identity().await` / `require_identity_for(guard).await` | `Result<Arc<Identity>, AppErr>` | Requires a signed-in user: 401 without an identity, 503 when the authentication store is temporarily unavailable |
| `grants().await` / `grants_for(guard).await` | `Result<Grants, AppErr>` | Roles and permissions of the current identity; failures are decided like `require_identity` |
| `require_role(role).await` / `require_permission(permission).await` | `Result<(), AppErr>` | 403 `forbidden` when the role or permission is missing, 401 without an identity |

`identity()`, `identity_for(guard)` and `request_context()` are meaningful only on contexts that carry a request, that is `AppCtx` and `Ws`. Task and Resident do not inherit the HTTP identity, and the identity and permission methods above return 401 on them; the comparison of every context is in [SPEC section 5.1](../../SPEC.md#51-http).

The identity and permission methods are async on every context, so write `.await?`. On an HTTP request `require_identity` returns the identity authenticated at admission without touching the authentication store, while `grants` and `require_*` read the authentication record once per call for a token identity to get its scope, without calling the account validator again; on a WebSocket connection every call checks the identity again and returns 401 after a sign-out or revocation, see [revocation and activity in the authentication contract](../../AUTH.md#撤销与活动). A business helper that takes `&AppCtx` gets the same decision in both contexts:

```rust
async fn me(ctx: &AppCtx) -> Result<String, AppErr> {
    let identity = ctx.require_identity().await?;
    Ok(identity.subject().to_owned())
}
```

A handler that requires a signed-in user writes `let me = ctx.require_identity().await?;`; the 503 for an unavailable authentication store carries `Retry-After`, so a client does not drop its sign-in because of it. To admit by role or permission write `ctx.require_role("admin").await?`, see [Roles and permissions](13-auth.md#roles-and-permissions).

Business state is injected at assembly time: write `App::new().provide(value)` when the value is ready, or `provide_with(|config| Ok(Mailer::new(config.config::<MailConfig>()?)))` when it is built from configuration; the closure argument is the `ConfigRepository`, and a section is read with `config::<T>()` just as in a handler. The closure runs synchronously, and the config check runs it too. Resources that need a database connection, health checks or shutdown work are provided by a Plugin, see [`PLUGIN.md`](../../PLUGIN.md) section 1.

The `App::routes` route table carries no axum state, so the prelude does not export axum's `State`; a handler always takes its dependencies with `ctx.require_state::<T>()?`.

## Idempotency-Key header

When clients resend the same request, write the handler parameter `Option<kxed::http::extract::IdempotencyKeyHeader>` and pass it to `.maybe_key(..)` on a Task or an Event:

<!-- not compiled: a fragment; PlaceOrder and NewOrder are defined by the application, the complete project is the full-backend example -->
```rust,ignore
use kxed::http::extract::IdempotencyKeyHeader;
use kxed::task::TaskId;

async fn place_order(
    ctx: AppCtx,
    key: Option<IdempotencyKeyHeader>,
    Json(order): Json<NewOrder>,
) -> Result<Json<TaskId>, AppErr> {
    let handle = ctx.submit(PlaceOrder::from(order)).maybe_key(key).await?;
    Ok(Json(handle.id()))
}
```

It reads the `Idempotency-Key` request header: without the header it is `None`, which sets no key; an empty value or one that is not visible ASCII returns 400, a key longer than `kxed::limits::MAX_IDEMPOTENCY_KEY_BYTES` after scoping returns 400 at `.await`, and both carry the code `task_invalid_idempotency_key`. An endpoint that requires a key declares the parameter as `IdempotencyKeyHeader`, and a missing header returns the same 400.

Task and Event keys are scoped by `(declared name, key)` and shared by every caller: a resend with the same key reuses the first submitter's Task or event, and different content returns `IdempotencyConflict`. So `IdempotencyKeyHeader` puts the client key into a caller scope, and two signed-in users sending the same key get two records; keys are scoped per user, not per tenant.

Every anonymous request shares one scope, so two anonymous clients sending the same key hit the same record; clients of an anonymous endpoint should send a value nobody can guess, such as a random UUID, and an endpoint that needs isolation signs the caller in first. The key format, the length bound and the 503 when the authentication store fails are in [SPEC section 7.4](../../SPEC.md#74-deadlineretry-和幂等).

When a handler builds its own key for `.key(..)`, use the same scope: `.key(IdempotencyKeyHeader::scope(ctx.request_context(), &key)?)`.

The runnable version is `POST /tasks/sleep` in the [full-backend example](../../../examples/full-backend/README.md).

## Relational database

For a relational database use the official `SeaOrmPlugin`: turn on the facade feature `seaorm-sqlite` (`seaorm-postgres` or `seaorm-mysql` for PostgreSQL or MySQL), add `seaorm-migration` when tables are created by migrations, and write `url` in `config/database.toml`. A handler takes the connection with `ctx.db()?`, and SeaORM's `DbErr` works with `?` directly.

Creating a row and reading it by id:

<!-- not compiled: a fragment; the note entity, NewNote and Migrator are defined by the application, the complete project is in the Search guide and the plugin-stack example -->
```rust,ignore
use kxed::plugins::seaorm::sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait};
use kxed::plugins::seaorm::{MigrationLock, SeaOrmPlugin};

async fn create_note(ctx: AppCtx, Json(input): Json<NewNote>) -> Result<(StatusCode, Json<note::Model>), AppErr> {
    let model = note::ActiveModel { title: Set(input.title), ..Default::default() };
    Ok((StatusCode::CREATED, Json(model.insert(&*ctx.db()?).await?)))
}

async fn show_note(ctx: AppCtx, Path(id): Path<i64>) -> Result<Json<note::Model>, AppErr> {
    let note = note::Entity::find_by_id(id).one(&*ctx.db()?).await?;
    Ok(Json(note.ok_or_else(|| AppErr::not_found("note not found"))?))
}

App::new()
    .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("notes.migrations")))
    .routes(|router| {
        router.post("/notes", create_note).get("/notes/{id}", show_note);
    });
```

`SeaOrmPlugin::migrate` runs the migrations before the connection is published, and when several processes start together only the one holding the migration lock runs them. The complete entity and migration code is `src/archive.rs` in the [Search](12-search.md) guide; the connection pool, health probe and business table migrations are in the [SeaORM plugin](../../../plugins/seaorm/README.md#state-与-lifecycle), and CRUD with audit columns and tests is in the [plugin-stack example](../../../examples/plugin-stack/README.md).

## Automated tests

The curl commands above are manual checks. For automated tests write `kxed = { git = "https://github.com/StringKe/kxed.git", features = ["testing"] }` under `[dev-dependencies]` and start the whole `App` on a temporary loopback port with `kxed::testing::TestApp`:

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

This test lives in the binary's own modules: put it in `src/tests.rs`, start the file with `use crate::web;` and `use kxed::prelude::*;`, add the line `#[cfg(test)] mod tests;` to `src/main.rs`, and run `cargo test`. Do not put it under `tests/`: integration tests there cannot reach the `pub(crate)` `web::echo` of a binary crate.

| `TestApp` method | Effect |
|---|---|
| `start(app)` | When `App::config` was not called it uses `kxed::testing::config()`: every listener binds `127.0.0.1:0`, Task storage is an in-memory SQLite, and configuration files and environment variables of the working directory are not read; when it was called, the given loader is used as is |
| `url(path)` | The full URL |
| `get(path)`, `post(path)`, `request(method, path)` | Return a `reqwest::RequestBuilder`; `kxed::testing::reqwest` is the same crate |
| `ws(path)`, `ws_with(path, headers)` | WebSocket handshake returning `TestWs`; a rejected handshake returns `TestWsError::Rejected` |
| `tcp(name)`, `udp(name)` | Connect to the named business TCP or UDP listener |
| `shutdown()` | Walks the full shutdown path |

When a test needs to set a configuration key, override it on `kxed::testing::config()`; the loopback binds and the in-memory storage stay in place:

<!-- not compiled: a fragment; app and SECRET are defined by the test -->
```rust,ignore
let loader = kxed::testing::config().with_override("auth.jwt.secret", SECRET)?;
let running = kxed::testing::TestApp::start(app.config(loader)).await?;
```

When a test reads the application's own configuration directory, pass that loader to `kxed::testing::ephemeral(loader)`: the keys from the directory stay, the listeners still bind loopback ephemeral ports, and Task storage becomes an in-memory SQLite.

`TestApp` dereferences to `Running`, so `running.require_state::<T>()` and `running.app()` work as usual. One test process runs only one `App` at a time, and parallel tests queue up. With SecurityPlugin registered, write requests carrying a cookie must add an `Origin` header explicitly, or the CSRF check returns 403.

Tasks and Events really run in tests, so asserting on them needs no fakes: when the handler returns `handle.id()`, the test waits for the result with `running.app().lookup_task::<T>(&id).await?.output().await?`; for an Event, assert the business state its subscriber wrote, polling with `kxed::testing::EVENT_LIMIT` as the upper bound.

Multi-process behaviour uses `kxed::testing::TestCluster` (Unix only): `TestCluster::builder(binary).nodes(3).start()` starts 3 processes from the same binary, and `kill`, `stop`, `resume`, `restart` and `wait_live_nodes` inject faults and wait for membership to converge.

## Reference

- [SPEC section 5.1](../../SPEC.md#51-http): the HTTP contract, `AppErr` response rules and the context table
- [SPEC section 3.2](../../SPEC.md#32-官方插件和请求-pipeline): status codes of official plugin errors and database errors
- [SPEC section 12](../../SPEC.md#12-有界接纳和错误语义): status codes of framework errors
- [`PLUGIN.md`](../../PLUGIN.md): state and resources provided by Plugins
- [examples/http-features](../../../examples/http-features/README.md): request body validation and localized messages
