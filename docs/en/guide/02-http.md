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

Handlers are plain axum handlers and return anything that implements `IntoResponse`; the prelude's `Json`, `Form`, `Query` and `Path` are kxed extractors used the same way as axum's, and a parse failure returns JSON with an `error` code (see "Returning errors" below). kxed adds two things: `AppCtx` for typed state and typed config, and `AppErr` for errors that carry a status code. `AppCtx` is an extractor and can appear anywhere in the parameter list; `Json`, which consumes the body, goes last. For the address of the client that sent the request take a `ClientIp` parameter; the configuration behind a reverse proxy is in [Client IP](15-tls-grpc.md#client-ip).

`#[derive(ConfigSection)]` registers this struct as one section of the configuration. The namespace is the snake_case type name without the `Config` suffix, `chat` here; to change it write `#[config(namespace = "..")]`.

A field with `#[config(default = ..)]` has a default value, checked at compile time against the field type; a field without a default is required, and a missing one fails startup with an error that names the key and its environment variable. The `check` function runs once in the `config check` command and once at startup, and the text it returns goes into the same configuration error. `main` does not need to read configuration first: every section compiled into the binary is read and validated before startup. Value sources and precedence are in [Configuration](08-config.md).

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
| Register a route | `route(path, get(h))`, with `get(a).post(b)` for several methods on one route; `route` takes the `MethodRoute` returned by the prelude's `get`, `post` and so on, which records the methods so `./app routes` can list them; call `.into_axum()` to hand one to a native `kxed::axum::Router`. `get(path, h)`, `post(path, h)` and the like are shorthands for the same registration; the guides and examples always write `route` |
| Register a route and its OpenAPI document together (facade feature `openapi`) | `api(routes!(h))`, with `#[utoipa::path]` on the handler; one `routes!` holds only handlers on the same path, see [OpenAPI documents in JSON API](19-api.md#openapi-documents) |
| A route for any method, such as a third-party callback | `any(path, h)`; it also accepts GET, so a handler that reads a cookie and has side effects restricts the method with `post`. For one handler shared by several methods write `route(path, kxed::http::on(filter, h))` |
| An existing axum `MethodRouter` | `route(path, kxed::http::MethodRoute::from_axum(r))`; passing it to `route` directly does not compile, and the error names this fix |
| WebSocket | `ws(path, handler)`, the same as `App::ws` |
| A group of routes sharing a prefix and middleware | `group(prefix, \|group\| { .. })`; inside the group write `route` as usual, and `group.layer(..)` wraps only that group, see [Route groups and scoped middleware](#route-groups-and-scoped-middleware) |
| tower or axum middleware for every business route | `layer(..)`; it wraps every business HTTP route, whichever line it is written on; startup fails when the same table has a WebSocket route (including one registered with `App::ws`) or no HTTP route, see [Route groups and scoped middleware](#route-groups-and-scoped-middleware) for the fix |
| Rewrite the whole axum graph | `map_axum(\|routes\| ..)`; the closure receives a `kxed::axum::Router`, on which `nest`, `merge`, `with_state` and the like are called |
| Mount an existing axum Router | `nest_axum(prefix, axum_router)`; `./app routes` lists one mount row and does not expand the routes under it |
| Merge an existing axum router | `merge_axum(axum_router)`, or `axum_router(axum_router)` on `App`; the latter drops the fallback the Router carries (such as the one tonic `Routes::into_axum_router()` adds, which answers UNIMPLEMENTED), the former makes it the application fallback |
| Response for unmatched paths | `fallback(handler)` |

Combinations that make axum panic, such as registering the same method on the same path twice or the same path shape with different parameter names (`/notes/{id}` and `/notes/{note}`), become a startup error whichever form you use: the per-path forms such as `route`, `get` and `post` report `conflicting HTTP route <path>: ..`, and `map_axum`, `merge_axum`, `nest_axum`, `fallback` and `App::axum_router` report `conflicting axum router: ..`. The `config check` command lists them too; see the checks in the [configuration reference](../../CONFIGURATION.md#检查项).

Middleware is written with `layer` at the top level, on a group and on a single route; the rule is in [Route groups and scoped middleware](#route-groups-and-scoped-middleware). `kxed::tower_http` comes with the `trace`, `timeout` and `limit` layers by default. SSE, file uploads and static files are in [HTTP extras](14-http-extras.md), TLS and HTTP/2 in [TLS and gRPC](15-tls-grpc.md), and naming routes, building links from a name, resource routes and API deprecation headers in [Advanced routing](21-routing.md).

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
        .layer(from_fn(no_store))
        .route("/", get(index))
        .group("/admin", |admin| {
            admin.route("/stats", get(stats));
        });
});
```

Every handler and Fabric I/O share the same Tokio workers. Do no blocking I/O, synchronous database queries, long lock holds or heavy CPU work within one poll; hand such work to `tokio::task::spawn_blocking`, `PluginTasks::spawn_blocking` or an async driver. A timeout can only cancel a future at an `.await`, and a blocking handler slows down heartbeats and other connections on the same worker.

### Returning errors

A handler returns `Result<_, AppErr>`. The common constructors:

| Constructor | HTTP status |
|---|---|
| `AppErr::bad_request(m)`, `conflict(m)`, `unprocessable(m)` | 400, 409, 422; `m` is sent to the client verbatim |
| `AppErr::not_found()` | 404 `not_found` with the fixed message `not found`, byte-identical to the response for a Policy returning `Decision::NotFound`; for other 404 text write `AppErr::new(StatusCode::NOT_FOUND, m)` |
| `AppErr::new(status, m)` | Given by `status`; `m` is sent to the client verbatim |
| `AppErr::unauthorized()`, `AppErr::forbidden()` | 401 `unauthorized`, 403 `forbidden`; business "not signed in" and "no permission" use them too |
| `AppErr::internal(detail)`, `?` on a `String`, an io error or a configuration error | 500 with the fixed body `internal error`; the original text only goes to the log; the result is unknown, so idempotent retries and durable subscriptions resend it |
| `AppErr::wiring(detail)` | 500 with the same response as `AppErr::internal`; for wiring and development-time usage errors (a missing plugin or registration, a misspelled template name, a route declaration that does not match its extractor); a retry gives the same result, so the outcome is settled and nothing resends it |
| `AppErr::invariant(detail)` | 500 with the same response as `AppErr::internal`; for data the server itself holds that breaks an invariant (a value read from the database that breaks its rules); earlier writes may have committed, and the outcome is settled too |
| `.with_code(code)`, `.with_detail(key, value)`, `.with_field_error(field, m)`, `.with_retry_after(d)` | Add a machine code, flat fields, field-level errors and `Retry-After`; the response becomes JSON |

When a request fails to parse, the handler does not run and the framework returns a JSON error: a JSON syntax error or a field of the wrong type is 400 `invalid_json`, a missing `Content-Type: application/json` is 415 `unsupported_media_type`; `Form` fields that do not deserialize are 400 `invalid_form`, and a request body without `Content-Type: application/x-www-form-urlencoded` is likewise 415 `unsupported_media_type`; a query string or path parameter that does not deserialize is 400 `invalid_query` or `invalid_path`.

`StatusCode` is in the prelude, and its named path is `kxed::http::StatusCode`. The full response body rules are in [SPEC section 5.1](../../SPEC.md#51-http).

Errors of the framework and the official plugins all work with `?` directly: Task, Resident and Event call errors, `CacheError`, `AuthError`, `ObjectStoreError` and so on. With a seaorm feature enabled, SeaORM's `DbErr` also works with `?` directly, and so does the `SessionError` returned by the methods of the session plugin's `Session` extractor. The status codes and codes of official plugin errors are in [SPEC section 3.2](../../SPEC.md#32-官方插件和请求-pipeline), and framework errors in [SPEC section 12](../../SPEC.md#12-有界接纳和错误语义).

A `?` after a side effect is the exception. A framework overload error (for example `Reject::Busy` from `ctx.emit` when every side is full) becomes 503 with `Retry-After`, which means "certainly not executed", and clients and gateways resend it automatically. Returned after the order is already written, the resend places a second order. At such a point write `.after_side_effect()?`: it turns the 503 into a 500, and the response no longer invites a resend. When the order can be changed, putting the call that may be overloaded before the write is simpler. The rule is in [SPEC section 5.1](../../SPEC.md#51-http).

Placing an order:

<!-- not compiled: shows the shape only; orders::insert and OrderPlaced are defined by the application -->
```rust,ignore
async fn place_order(ctx: AppCtx, Json(order): Json<NewOrder>) -> Result<Json<OrderId>, AppErr> {
    let id = orders::insert(&ctx, &order).await?;
    ctx.emit(OrderPlaced { id }).await.after_side_effect()?;
    Ok(Json(id))
}
```

Structural validation of request bodies uses the facade feature `validate`: write the parameter as `kxed::http::extract::Valid<Json<T>>` and declare the rules on `T` with garde's derive; failure returns 422 `validation_failed`.

Field errors that need a database lookup (an email already taken, a referenced record that does not exist) are built in the handler as a `FieldViolation` and handed to `ValidationRejection::new_localized`; the handler takes one more parameter, `headers: HeaderMap`, for it to negotiate the language, for example `return Err(ValidationRejection::new_localized(&ctx, &headers, [FieldViolation::new("email", "unique", "email is already taken")]).into());`.

The response has the same shape as a `Valid` rejection, `violations[].rule` is the rule code written here, and with the i18n plugin installed the message is looked up as `validation-<rule>` in the request's language, the same Fluent messages as declarative validation. `with_field_error` only writes `fields`, carries no `violations` and is not localized. The Fluent key is in [validation messages in the i18n README](../../../plugins/i18n/README.md#校验文案).

For a server-rendered form that shows field errors and the submitted input again after a failed validation, see [re-rendering after a failed form validation in the templates README](../../../plugins/templates/README.md#表单校验失败后重渲染); to redirect first and show them on the next page, use the session flash `flash_input` and `take_input`, see [flash and form input in the Session README](../../../plugins/session/README.md#闪存与表单回显).

garde's derive expands to `::garde`, so an application that enables this feature also depends directly on the same version of `garde`, following `[workspace.dependencies]` in kxed's root `Cargo.toml` (currently 0.23, written as `garde = { version = "0.23", features = ["derive"] }`); a different version fails to compile with a garde trait mismatch. The complete form is `POST /signup` in [examples/http-features](../../../examples/http-features/README.md).

## Route groups and scoped middleware

Write `group` for routes that share a prefix and middleware. The closure receives a `kxed::http::RouteGroup`, which registers routes with the same methods as `Router`; paths follow the prefix, and `layer` wraps only that group. To admit by role or permission write `require_role(role)` or `require_permission(permission)` (both in the prelude); the decision is the same as `ctx.require_role(..).await?` in a handler: 401 without a sign-in, 403 `forbidden` without the role or permission, refused before the request body is parsed. Other middleware takes `AppCtx` the way a handler does:

<!-- not compiled: a fragment; index, stats, users, export and no_store are defined by the application -->
```rust,ignore
use kxed::axum::middleware::from_fn;

App::new().routes(|router| {
    router
        .route("/", get(index))
        .route("/export", get(export).layer(from_fn(no_store)))
        .group("/admin", |admin| {
            admin
                .layer(require_role("admin"))
                .route("/stats", get(stats))
                .route("/users", get(users));
        });
});
```

Middleware is written with `layer` in all three scopes, and one rule covers them: a `layer` wraps the whole scope it is in, whichever line it is written on; several `layer` calls in one scope run in the order written, and the outer scope runs first.

| Scope | How |
|---|---|
| Every business route | `router.layer(..)` at the top level |
| A group of routes | Call `group.layer(..)` inside `group(prefix, \|group\| { .. })`; write `""` as the prefix when the group only shares middleware |
| One route | Put it on the `MethodRoute`: `get(h).layer(..)` wraps every method of that route, so both GET and POST of `get(a).layer(x).post(b)` pass through `x` |

`map_axum`, `merge_axum` and `fallback` rewrite the whole axum graph and exist only at the top level; inside a group they do not compile. Routes in a group are registered under their full path, so `./app routes` lists each one with its methods and path, paths inside a group start with `/`, and `"/"` is the prefix itself. Groups nest, the middleware of an outer group also wraps the inner ones, and several `layer` calls run in the order they are written. The middleware sees the full path in `request.uri()`; it does not run on unmatched requests, so authorization middleware does not turn a 404 into a 401.

Middleware never reaches a WebSocket route, the `fallback` or a route registered by a plugin: registering `ws` in a scope that has a `layer` is a startup error, on the top level and in a group alike; to have both WebSocket routes and middleware for every route, put the HTTP routes and the `layer` in `group("", ..)` and keep `ws` on the top level, and admit the WebSocket connection in its handler. A scope with a `layer` but no HTTP route is a startup error as well.

Routes in a group pass through the same Security and Auth layers, and handlers take `AppCtx` as usual. Mount an existing axum Router with `nest_axum(prefix, ..)`, which is a single mount row in `./app routes`. A malformed group and a path conflict are both startup errors, listed in the [configuration reference](../../CONFIGURATION.md#检查项).

## Context methods

Every context is written the same way: `AppCtx`, `Ws`, `Tcp`, `Udp`, `TaskCtx`, `MapCtx`, `ReduceCtx` and `ResidentCtx` all call the methods below directly; the methods come from traits the prelude imports anonymously. A Livecell page action is the exception: it has no `AppCtx` and gets one through the `LivecellAppCtx` from `LivecellPlugin::app_ctx()`, see [page actions calling kxed capabilities](../../LIVECELL.md#页面动作调用-kxed-能力).

| Method | Returns | Use |
|---|---|---|
| `state::<T>()` | `Option<Arc<T>>` | Typed state put in by `App::provide`, `App::provide_with` or a Plugin; the framework provides `kxed::config::ConfigRepository` and `kxed::task::TaskService` |
| `require_state::<T>()` | `Result<Arc<T>, AppErr>` | 500 `state_not_registered` when missing; the log names the call site and the fix |
| `config::<T>()` | `Result<Arc<T>, ConfigError>` | Reads one `ConfigSection`; the result is cached by type |
| `environment()` | `Result<String, ConfigError>` | The configuration environment this process selected (`KXED_ENV`), such as `local` or `production` |
| `app()` | `&AppCtx` | Business helper functions take `&AppCtx`, and the call site writes `ctx.app()` |
| `http_drain_signal()` | `Result<Arc<HttpDrainSignal>, AppErr>` | The signal that HTTP has entered drain: custom long responses such as SSE and long-poll select on `draining()` and end on their own, see [SPEC's Server-Sent Events](../../SPEC.md#server-sent-events-与长响应) |
| `client_ip()` | `Option<IpAddr>` | The address of the client that sent the request, restored by `security.trusted_proxy.*` behind a reverse proxy; it has a value on the `AppCtx` of an HTTP handler and of a WebSocket connection (the WebSocket takes the handshake request's address) and is `None` in business TCP and UDP, Task and Resident contexts; a handler parameter `ClientIp` (in the prelude) gives the address directly, so do not read `X-Forwarded-For` yourself, see [TLS and gRPC's client IP](15-tls-grpc.md#client-ip) |
| `require_identity().await` / `require_identity_of(guard).await` | `Result<Arc<Identity>, AppErr>` | Requires a signed-in user: 401 without an identity, 503 when the authentication store is temporarily unavailable |
| `grants().await` / `grants_of(guard).await` | `Result<Grants, AppErr>` | Roles and permissions of the current identity; failures are decided like `require_identity` |
| `require_role(role).await` / `require_permission(permission).await` | `Result<(), AppErr>` | 403 `forbidden` when the role or permission is missing, 401 without an identity |
| `authorize(action, &resource).await` / `can(action, &resource).await` | `Result<(), AppErr>` / `Result<bool, AppErr>` | Decides on this object with the Policy registered by `App::policy`, see [Object-level authorization](13-auth.md#object-level-authorization) |
| `crypto()` / `signer()` | `Result<Crypto, AppErr>` / `Result<Signer, AppErr>` | Encrypts and decrypts, and issues signed URLs and tokens with `app.key`, see [Encryption and signing](18-signing-webhooks.md#encryption-and-signing) |
| `push(uid, event).await` / `broadcast(topic, event).await` / `disconnect_user(uid, reason)` | See [WebSocket](03-websocket.md#push-and-broadcast) | Pushes to a user, broadcasts to a topic, closes a user's connections across the cluster; `submit`, `emit` and `resident` are on pages 4, 6 and 7 |
| Plugin-provided methods | The plugin's handle | Available once the matching feature is enabled and the plugin registered, 500 `state_not_registered` otherwise: `db()`, `db_of(name)`, `db_dialect()`, `db_connections()`, `transaction(attempts, work)` and `transaction_of(name, attempts, work)` ([Relational database](16-database.md)), `cache()` and `cache_scope()`, `object_store()` and `object_store_of(name)`, `rate_limiter()`, `render_template(..)`, `i18n()` (sections of [HTTP extras](14-http-extras.md)), `session_scope()` and `session_reader()` ([Session README](../../../plugins/session/README.md)), `redis()` ([Redis README](../../../plugins/redis/README.md)), `http()` ([JSON API](19-api.md)), `search()` ([Search](12-search.md)), `notify(&to, n)` and `notifications(&to)` ([Notifications](17-notifications.md)), `auth_sessions()`, `auth_sessions_of(guard)`, `default_guard()` (reads `auth.default_guard`; code without a request identity, such as Tasks and subscriptions, uses it to build a recipient from an account id, see [Notifications](17-notifications.md#write-the-code)), `password_verifier()`, `two_factor_login()`, `two_factor_login_of(guard)`, `totp_setup(accounts)`, `totp_setup_of(guard, accounts)`, `recent_auth()`, `accounts()` and `authorization()` ([Authentication](13-auth.md), [user accounts in the JSON API](19-api.md#user-accounts-and-sign-in)), `livecell()`, `fly_accounts()`, `fly_two_factor()` and `livecell_uploads()` ([Livecell](../../LIVECELL.md), [Fly](../../FLY.md)), `residents()` ([Residents](06-residents.md), placement watching in [RESIDENT](../../RESIDENT.md)) |

`identity()`, `identity_of(guard)` and `request_context()` are meaningful only on contexts that carry a request, that is `AppCtx` and `Ws`. Task and Resident do not inherit the HTTP identity, and the identity and permission methods above return 401 on them; the comparison of every context is in [SPEC section 5.1](../../SPEC.md#51-http).

The identity and permission methods are async on every context, so write `.await?`. On an HTTP request `require_identity` returns the identity authenticated at admission without touching the authentication store, while `grants` and `require_*` read the authentication record once per call for a token identity to get its scope, without calling the account validator again; on a WebSocket connection the identity and permission methods check the authentication record again and return 401 after a sign-out or revocation, see [revocation and activity in the authentication contract](../../AUTH.md#撤销与活动). A business helper that takes `&AppCtx` gets the same decision in both contexts:

```rust
async fn me(ctx: &AppCtx) -> Result<String, AppErr> {
    let identity = ctx.require_identity().await?;
    Ok(identity.subject().to_owned())
}
```

A handler that requires a signed-in user writes `let me = ctx.require_identity().await?;`; the 503 for an unavailable authentication store carries `Retry-After`, so a client does not drop its sign-in because of it. To admit by role or permission write `ctx.require_role("admin").await?`, see [Roles and permissions](13-auth.md#roles-and-permissions).

Business state is injected at assembly time: write `App::new().provide(value)` when the value is ready, or `provide_with(|config| Ok(Mailer::new(config.config::<MailConfig>()?)))` when it is built from configuration; the closure argument is the `ConfigRepository`, and a section is read with `config::<T>()` just as in a handler. The closure runs synchronously, and the config check runs it too. Resources that need a database connection, health checks or shutdown work are provided by a Plugin, see [`PLUGIN.md` section 1](../../PLUGIN.md#1-五分钟跑通一个-plugin).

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

`IdempotencyKeyHeader` puts the client key into a caller scope: signed-in users are isolated per user and every anonymous request shares one scope, so clients of an anonymous endpoint should send a value nobody can guess, such as a random UUID; the scope format and errors are in [SPEC section 7.4](../../SPEC.md#74-deadlineretry-和幂等). When a handler builds its own key for `.key(..)`, use the same scope: `.key(IdempotencyKeyHeader::scope(ctx.request_context(), &key)?)`. The runnable version is `POST /tasks/sleep` in the [full-backend example](../../../examples/full-backend/README.md).

## Automated tests

The curl commands above are manual checks. Automated tests start the whole `App` on a temporary loopback port with `kxed::testing::TestApp`, which lives in the kxed `testing` feature and is enabled for tests only.

Append to the end of `Cargo.toml`:

```toml
[dev-dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["testing"] }
```

Create `src/tests.rs`:

```rust
use crate::web;
use kxed::prelude::*;

#[kxed::tokio::test]
async fn echo_counts_bytes() {
    let app = App::new().routes(|router| {
        router.route("/echo", post(web::echo));
    });
    let running = kxed::testing::TestApp::start(app).await.unwrap();
    running
        .post_json("/echo", &kxed::serde_json::json!({ "text": "one two" }))
        .await
        .assert_status(200)
        .assert_json_path("/bytes", 7);
    running.shutdown().await.unwrap();
}
```

`src/main.rs` declares the test module; at this point the complete content of `src/main.rs` is:

```rust
#[cfg(test)]
mod tests;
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

Then run `cargo test`. The test lives in the binary's own modules, not under `tests/`: integration tests there cannot reach the `pub(crate)` `web::echo` of a binary crate. Details of the methods below are in [`crates/kxed/src/testing/README.md`](../../../crates/kxed/src/testing/README.md).

| `TestApp` method | Effect |
|---|---|
| `start(app)`, `shutdown()`, `url(path)` | When `App::config` was not called it uses `kxed::testing::config()`: every listener binds `127.0.0.1:0`, configuration files and environment variables of the working directory are not read, and Task storage is an in-memory SQLite when neither `tasks.storage.url` nor a business database is set; when it was called, the given loader is used as is. `shutdown()` walks the full shutdown path, and `url` returns the full URL |
| `get(path)`, `post`, `put`, `patch`, `delete`, `request(method, path)`, `get_json(path)`, `post_json(path, &body)`, `put_json`, `patch_json`, `delete_json` | Return a `TestRequest` that resolves to a `TestResponse`; the assertions `assert_status`, `assert_json` (subset), `assert_json_path` (JSON Pointer), `assert_error_code`, `assert_header`, `assert_see`, `assert_dont_see` and `assert_redirect(location)` report the status and body on failure; the test client does not follow redirects. `*_json` sends `Accept: application/json`. `header`, `with_token`, `with_basic_auth`, `query`, `json`, `form` and `body` on `TestRequest` share their names and parameters with the outbound `HttpRequest`; `send()` returns the raw `reqwest::Response` for streaming responses |
| `client()`, `acting_as(principal).await`, `acting_as_on(guard, principal).await`, `session_client()` | Return a `TestClient` with the same request methods as `TestApp`: `client()` is anonymous and `client().with_token(token)` adds a bearer, the two `acting_as` methods issue a real token (`auth` feature) and panic when it is refused, `session_client` keeps cookies and sends a same-origin `Origin` |
| `tasks()?`, `drain_tasks()`, `perform(task)` | This process's `TaskService`, with `tasks()` returning `Result<Arc<TaskService>, AppErr>`; wait until the submitted Tasks have run; submit one Task and return its outcome. See [Task testing](04-tasks.md#testing) |
| `clock()` | A `TestClock` with `freeze()`, `travel(duration)`, `travel_to(time)` and `travel_back()`; signature, auth record and identity expiry and process-local rate limits follow it, and handlers read the same time with `ctx.now()`; Task storage due times and Cron do not, see [crates/kxed/src/testing/README.md](../../../crates/kxed/src/testing/README.md) |
| `ws(path)`, `ws_with(path, headers)`, `tcp(name)`, `udp(name)` | WebSocket handshake returning `TestWs`, or `TestWsError::Rejected` when rejected; `tcp` and `udp` connect to the named business TCP or UDP listener; `TestWs` has `send_json`, `recv_json::<T>()`, `assert_receive_json(value)` and `assert_no_frame()` |
| `submissions::<T>()` | The `T` Task submissions this process admitted after `start`, in submission order, each with the decoded `input` and the submit options; a submission with `.within(&txn)` appears once the transaction commits and this process claims it, in claim order, and never after a rollback or with `tasks.execution.enabled` turned off, see [Task testing](04-tasks.md#testing) |
| `emitted::<E>()`, `assert_emitted::<E>(\|event\| ..)`, `assert_emitted_times::<E>(n)`, `assert_nothing_emitted()` | The `E` Events this process published with `emit` after `start`, in publication order, and the assertion lists the records as JSON when it fails; a publication with `.within(&txn)` appears once the transaction commits and this process runs the after-commit dispatch, and never after a rollback or with `tasks.execution.enabled` turned off, see [Event testing](07-events.md#testing) |
| `broadcasts::<E>(topic)`, `pushes::<E>(uid)`, `assert_broadcast::<E>(topic, \|event\| ..)`, `assert_pushed::<E>(uid, \|event\| ..)`, `assert_broadcast_times::<E>(topic, n)`, `assert_pushed_times::<E>(uid, n)`, `assert_nothing_broadcast()`, `assert_nothing_pushed()` | The `E` values for which `ctx.broadcast` or `ctx.push` in this process returned `Ok` after `start`, in delivery order, and the assertions list the records for the same target as JSON when they fail; this includes no connection on the topic and an offline user (`Ok(false)`), while calls that returned an error are not recorded |

When a test needs to set a configuration key, write `kxed::testing::config().with_override("auth.jwt.secret", SECRET)?` and pass it to `App::config`; the loopback binds stay in place; when overriding only `database.url` is enough to test `.within(&txn)` is described in [Task testing](04-tasks.md#testing), and since its records appear asynchronously, wait with `wait_until(what, |app| ..)`, bounded by `EVENT_LIMIT`, before asserting. When a test reads the application's own configuration directory, pass that loader to `kxed::testing::ephemeral(loader)`: the keys from the directory stay, and the listeners still bind loopback ephemeral ports.

`TestApp` dereferences to `Running`, so `running.require_state::<T>()` works as usual; `app.app()` is an inherent method of `Running` that returns `&AppCtx`, works without importing the prelude, and has the same name and shape as `RunningPluginHarness::app()`. With SecurityPlugin registered, cookie-carrying writes need a same-origin `Origin`; `session_client()` adds it. `cargo test` runs the tests of one binary in one process, so their `TestApp`s queue in start order; `cargo nextest run` runs each test in its own process and they do not queue, so use it when there are many tests.

Tasks and Events really run in tests, so asserting on them needs no fakes: when the handler returns `handle.id()`, the test reads the id string `id` from the response body and waits for the result with `running.app().lookup_task::<T>(&id).await?.output().await?` (a `TaskId` is passed by value, a string by reference); for an Event, assert the business state its subscriber wrote, polling with `kxed::testing::EVENT_LIMIT` as the upper bound.

Multi-process behaviour uses `kxed::testing::TestCluster` (Unix only): `TestCluster::builder(binary).nodes(3).start()` starts 3 processes from the same binary, and `kill`, `stop`, `resume`, `restart` and `wait_live_nodes` inject faults and wait for membership to converge.

## Reference

- [SPEC section 5.1](../../SPEC.md#51-http): the HTTP contract, `AppErr` response rules and the context table
- [SPEC section 3.2](../../SPEC.md#32-官方插件和请求-pipeline): status codes of official plugin errors and database errors
- [SPEC section 12](../../SPEC.md#12-有界接纳和错误语义): status codes of framework errors
- [`PLUGIN.md`](../../PLUGIN.md): state and resources provided by Plugins
- [examples/http-features](../../../examples/http-features/README.md): request body validation and localized messages
- [JSON API](19-api.md): list pagination with `PageQuery` and `Collection`, and OpenAPI documents
