# HTTP extras

This page adds four HTTP capabilities: SSE subscriptions to room announcements, multipart uploads, static files under `/assets`, and messages in the language of the request.

## Write the code

Create `Cargo.toml` with the `multipart`, `static-files` and `i18n` features:

```toml
[package]
name = "guide-http-extras"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["multipart", "static-files", "i18n"] }
```

Create `src/feed.rs`:

```rust
use kxed::http::sse::{Sse, TopicStream};
use kxed::prelude::*;

#[event]
pub(crate) struct Announcement {
    room: String,
    text: String,
}

#[derive(Deserialize)]
pub(crate) struct AnnounceRequest {
    text: String,
}

/// Subscribes to the room topic: broadcasts to it go out as `data` with the same JSON as WebSocket frames.
/// At shutdown it sends a `kxed.drain` frame before ending the response, and the browser's `EventSource` reconnects to another process after `retry`.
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
    )
    .await?;
    Ok(StatusCode::ACCEPTED)
}

fn topic(room: &str) -> String {
    format!("room:{room}")
}
```

Create `src/uploads.rs`:

```rust
use kxed::http::extract::Multipart;
use kxed::prelude::*;

/// The whole request is bounded by `server.http.max_body_bytes`; the handler counts the size of each field and the number of fields in its read loop.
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

/// Reads each field in chunks and returns 413 as soon as a limit is exceeded, never loading a whole field into memory.
/// Through `?`, a malformed body is 400 `invalid_multipart` and a body over `max_body_bytes` is 413 `invalid_body`.
pub(crate) async fn receive(mut form: Multipart) -> Result<Json<Received>, AppErr> {
    let mut fields = Vec::new();
    while let Some(mut field) = form.next_field().await? {
        if fields.len() == MAX_FIELDS {
            return Err(too_large(
                "upload_too_many_fields",
                format!("at most {MAX_FIELDS} fields"),
            ));
        }
        let name = field.name().unwrap_or_default().to_owned();
        let file_name = field.file_name().map(str::to_owned);
        let mut bytes = 0;
        while let Some(chunk) = field.chunk().await? {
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

fn too_large(code: &'static str, message: String) -> AppErr {
    AppErr::new(StatusCode::PAYLOAD_TOO_LARGE, message).with_code(code)
}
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

/// The message comes from the language negotiated for the request, and `name` is interpolated by Fluent.
pub(crate) async fn greet(locale: RequestLocale, Path(name): Path<String>) -> Json<Greeting> {
    let text = locale.t_with("greeting", &[("name", MessageArg::from(name))]);
    Json(Greeting {
        locale: locale.locale().to_string(),
        text,
    })
}
```

Static files need no routes; list the mount points in `static_files.mounts`.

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

`src/main.rs`:

```rust
mod feed;
mod greeting;
mod uploads;

use kxed::plugins::i18n::I18nPlugin;
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(I18nPlugin::new())
        .routes(|router| {
            router
                .route("/rooms/{room}/events", get(feed::events))
                .route("/rooms/{room}/announce", post(feed::announce))
                .route("/uploads", post(uploads::receive))
                .route("/greeting/{name}", get(greeting::greet));
        })
        .run()
        .await
}
```

`I18nPlugin` reads `locales/<language>/*.ftl` at startup; the two language directories are created by the first command of the verification.

## Verification

Create the English and Chinese language directories:

```bash exec
mkdir -p locales/en locales/zh-CN
printf 'greeting = Hello, { $name }\n' > locales/en/main.ftl
printf 'greeting = 你好，{ $name }\n' > locales/zh-CN/main.ftl
```

Start the process:

```bash run
cargo run
```

Read a static file, then upload one text field and one file:

```bash exec
curl --fail http://127.0.0.1:8080/assets/app.css
curl --fail -F title=report -F file=@public/app.css http://127.0.0.1:8080/uploads; echo
```

Expected output:

```text output
body { margin: 0; }
{"fields":[{"name":"title","file_name":null,"bytes":6},{"name":"file","file_name":"app.css","bytes":20}]}
```

Greet in the language of the request header, then pick English with the `kxed_locale` cookie, which wins over the header:

```bash exec
curl --fail --silent -H 'accept-language: en;q=0.5, zh-CN' http://127.0.0.1:8080/greeting/Ada; echo
curl --fail --silent -H 'accept-language: zh-CN' --cookie 'kxed_locale=en' http://127.0.0.1:8080/greeting/Ada; echo
```

Expected output:

```text output
{"locale":"zh-CN","text":"你好，Ada"}
{"locale":"en","text":"Hello, Ada"}
```

Subscribe to the `lobby` event stream in the background, send an announcement, let the subscriber disconnect after 3 seconds and pick out the event line:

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

## SSE

`Sse::from_topic(&ctx, topic)` turns the `broadcast`s on one topic into a `text/event-stream` response, with the same JSON in `data` as WebSocket clients receive. It shares topics with [WebSocket](03-websocket.md): a room that WebSocket connections `join` can also be subscribed through SSE.

To push a stream you generate yourself use `Sse::new(&ctx, stream)`, where `stream` yields `Result<kxed::http::sse::Event, E>`. Keep-alive, the buffer limit for slow clients, the shutdown ending and connection slots are in [SPEC's Server-Sent Events](../../SPEC.md#server-sent-events-与长响应); behind a proxy, put the proxy network into `server.connections.exempt_sources`, otherwise every client shares the proxy's single source slot. A stream opened while signed in ends with one `kxed.unauthorized` frame after the identity is revoked, signs out or passes its idle deadline, so the front end sends the user to sign in; pushed events are not user activity and do not extend the idle deadline; the rules are in [revocation and activity in the authentication contract](../../AUTH.md#撤销与活动).

## File uploads

Write the handler parameter as `kxed::http::extract::Multipart` and read fields one at a time. The whole request body is bounded by `server.http.max_body_bytes` (default 2 MiB); beyond it the framework returns 413 and closes the connection. When reading with `next_field` directly, the handler counts the size of each field and the number of fields itself.

To read files under rules write `form.next_file(&FileRule::new().max_bytes(5 << 20).max_fields(4).mime(&["image/png"]))`; the returned `UploadedFile` streams with `chunk()`, and `mime()` is the type judged from the content, so the `Content-Type` the client declares does not count. A file over `max_bytes` is 413 `file_too_large`, more parts than `max_fields` is 413 `too_many_fields`, and a type outside the allow list is 422 `validation_failed`; SVG is judged as `text/plain`, so `image/*` never admits it.

To keep a file, write each `chunk` to object storage or a local directory instead of reading the whole field into memory first. With several processes, write uploads to storage every process can read, for example the S3-compatible storage of the `object-store` feature.

`file_name()` and `content_type()` are filled in by the client, and the file name may contain `../` or an absolute path: store the file under a key the server generates and keep the original name only as display metadata. When you serve uploaded files to browsers from the application's own origin, send `Content-Disposition: attachment` and `X-Content-Type-Options: nosniff`, and set `Content-Type` to a type the server determined instead of replaying the uploaded `content_type`; otherwise an uploaded HTML or SVG file runs in the application's origin. The rules are in [`SECURITY.md`](../../../SECURITY.md).

## Static files

`route` is the URL prefix and `dir` is the directory; relative paths resolve against the process working directory. Mounts pass through the same Security and Auth layers as business routes, and a missing directory or a prefix that conflicts with a business route fails startup; cache headers, conditional requests and path traversal handling are in [SPEC section 5.1](../../SPEC.md#51-http). With several processes every process must have the same directory content, distributed from the same release artifact.

Files are read on the Tokio blocking thread pool. After shutdown `#[kxed::main]` gives those reads a bounded time to finish, so a directory on a stalled network volume does not keep the process from stopping; see [process defaults](../../CONFIGURATION.md#进程缺省行为).

## Localized messages

Localized messages for plain HTTP and JSON handlers use the facade feature `i18n` and need no Livecell. At startup `I18nPlugin` reads the Fluent directories `<language>/*.ftl` under `i18n.dir` (default `locales`), and a missing directory, an FTL error or a negotiable language without a directory fails startup.

The handler parameter `RequestLocale` negotiates the language from the `kxed_locale` cookie and then `Accept-Language`, trying `Accept-Language` from the highest q value down and falling back to `i18n.default_locale` (default `en`) when none is negotiable; when an account stores a language preference, `prefer(Some(tag))` renegotiates, with the preference after the cookie and before the header. With `i18n.supported` empty, every subdirectory of `locales/` is a negotiable language, and the default language `en` must have a directory too.

A missing key falls back to the default language and then to `en`; when none has it the key itself is returned and counted in `kxed_i18n_missing_total` on `/metrics`. The top-level `error` code of error responses does not change with the language and clients branch on it; only `message` is localized, see the i18n row of [SPEC section 1.1](../../SPEC.md#11-能力边界).

When the user switches languages in the interface, write the `kxed_locale` cookie with `RequestLocale::switch_cookie`; the complete example is `POST /locale` in [examples/http-features](../../../examples/http-features/README.md), and the configuration keys are in [`plugins/i18n/README.md`](../../../plugins/i18n/README.md).

With `validate` also enabled, the field errors of `Valid<..>` are rendered from `validation-<rule>` in the negotiated language (the underscores of the rule code become hyphens, for example `validation-length-min`), see [HTTP routes](02-http.md#routes-and-errors) and [validation messages](../../../plugins/i18n/README.md#校验文案). Livecell pages use the same negotiation and fallback rules, see [`LIVECELL.md`](../../LIVECELL.md#界面语言).

## Server-side templates

To render HTML pages or mail bodies on the server, enable the facade feature `templates` and register `TemplatesPlugin`, which loads MiniJinja templates from `templates.dir` (default `templates`, relative paths resolved against the process working directory) at startup; a missing directory fails both the config check and startup.

With the `templates` feature on, the prelude brings `render_template` into scope, so a handler calls it directly, and the returned `Rendered` is the response:

<!-- not compiled: TemplatesPlugin needs the templates directory to exist; the complete project is the http-features example -->
```rust,ignore
use kxed::plugins::templates::{Rendered, TemplatesPlugin};

async fn welcome(ctx: AppCtx, Query(query): Query<WelcomeQuery>) -> Result<Rendered, AppErr> {
    ctx.render_template("welcome.html", kxed::serde_json::json!({ "name": query.name }))
}

let app = App::new().plugin(TemplatesPlugin::new()).routes(|router| {
    router.route("/welcome", get(welcome));
});
```

`.html`, `.htm` and `.xml` templates are HTML-escaped automatically, and the response `Content-Type` follows the same template name; a rendering failure returns 500, with the template name and error details only in the log. The runnable version is `GET /welcome` in the [http-features example](../../../examples/http-features/README.md), and filters, development hot reload and the extension rules are in the [templates README](../../../plugins/templates/README.md).

## Per-account rate limits

`security.rate_limit` counts by source before authentication. When an expensive endpoint such as an export or an SMS send needs a per-account quota, use the `RateLimiter` that `SecurityPlugin` publishes inside the handler: define the quota as a process-wide constant, take the subject of the authenticated identity as the key, and `?` turns an exceeded quota into 429 with code `rate_limited` and `Retry-After`:

<!-- not compiled: needs the security and auth features; the complete project is the plugin-stack example -->
```rust,ignore
use kxed::plugins::security::RateQuota;

static EXPORT_QUOTA: RateQuota = RateQuota::per_minute("notes-export", 1, 2);

async fn export_notes(ctx: AppCtx) -> Result<StatusCode, AppErr> {
    let identity = ctx.require_identity().await?;
    ctx.rate_limiter()?.check(&EXPORT_QUOTA, identity.subject()).await?;
    Ok(StatusCode::ACCEPTED)
}
```

A quota is built for its period: `RateQuota::new(name, per_second, burst)`, `per_minute`, `per_hour`, or `per(name, count, period, burst)`; the example above refills once a minute and holds at most 2. These four constructors are `const fn`, so a `static` with invalid values fails to compile; when the name or the numbers are only known at run time, use `RateQuota::try_per`, which returns a `Result`.

Each tier of `security.rate_limit.routes` can likewise write `requests_per_minute` or `requests_per_hour`. The counting backend is the same as the HTTP layer's, and only Redis gives a global quota with several processes. The runnable, tested version is `POST /private/notes/export` in the [plugin-stack example](../../../examples/plugin-stack/README.md), and the rules are in [per-subject limits inside handlers](../../../plugins/security/README.md#handler-内按主体限流).

## Cache

Turn on the facade feature `cache` (`cache-redis` for the Redis backend) and register `CachePlugin::new()`. A handler takes the handle with `ctx.cache()?` (the prelude brings it in under the `cache` feature; likewise `ctx.db()?` returns the database connection, `ctx.search()?` the search handle and `ctx.rate_limiter()?` the rate limiter); for a read-through cache use `get_or_compute_json`, which runs the closure on a miss and stores the result:

<!-- not compiled: needs the cache feature; the complete project is the plugin-stack example -->
```rust,ignore
use kxed::plugins::cache::CachePlugin;

async fn plan(ctx: AppCtx, Path(account): Path<String>) -> Result<Json<Plan>, AppErr> {
    let cache = ctx.cache()?;
    let key = format!("plan:{account}");
    let plan = cache.get_or_compute_json(key, std::time::Duration::from_secs(300), || load_plan(&account)).await?;
    Ok(Json(plan))
}

let app = App::new().plugin(CachePlugin::new()).routes(|router| {
    router.route("/plans/{account}", get(plan));
});
```

`cache.backend` defaults to `memory`, an in-process cache; set it to `redis`, build in the `cache-redis` (or `cluster-backends`) feature and register `RedisPlugin` with `redis.url` to share the cache across the cluster; a missing piece fails the preflight check and startup. Counters, conditional writes and the error classes are in the [cache README](../../../plugins/cache/README.md#cache-句柄).

## Object storage

Turn on the facade feature `object-store` and register `ObjectStorePlugin::new()`. The prelude brings `object_stores` into scope, so a handler reads and writes through `ctx.object_stores()?`:

<!-- not compiled: needs the object-store feature and S3 settings; the complete usage is in the object-store README -->
```rust,ignore
use kxed::plugins::object_store::{object_store::path::Path as ObjectPath, ObjectStorePlugin};

async fn avatar(ctx: AppCtx, Path(user): Path<String>) -> Result<Vec<u8>, AppErr> {
    let bytes = ctx.object_stores()?.get(&ObjectPath::from(format!("avatars/{user}.png"))).await?;
    Ok(bytes.to_vec())
}

let app = App::new().plugin(ObjectStorePlugin::new()).routes(|router| {
    router.route("/avatars/{user}", get(avatar));
});
```

The connection is configured under `object_store.s3.*`, and `bucket` is required. `get` and `put` hold the whole object in memory; large objects use signed URLs or ranged reads and writes, and local development swaps in `ObjectStorePlugin::memory()`. These are in the [object-store README](../../../plugins/object-store/README.md).

## Authorization

Turn on the facade feature `authz` and register `AuthorizationPlugin::new()` after `AuthPlugin`. The `authorization` section denies by default and judges every request at the HTTP layer from `policies` and `grouping`, so handlers need no checks. To judge a business object, a handler takes `AuthorizationService` and calls `authorize`, whose `?` returns 403 `forbidden` on a denial:

<!-- not compiled: needs the auth and authz features and authentication settings; the complete usage is in the authz README -->
```rust,ignore
use kxed::plugins::{auth::AuthPlugin, authz::{AuthorizationPlugin, AuthorizationService}};

async fn report(ctx: AppCtx, Path(id): Path<String>) -> Result<String, AppErr> {
    let identity = ctx.require_identity().await?;
    ctx.require_state::<AuthorizationService>()?.authorize(&identity, &format!("/reports/{id}"), "GET").await?;
    Ok(format!("report {id}"))
}

let app = App::new().plugin(AuthPlugin::new()).plugin(AuthorizationPlugin::new()).routes(|router| {
    router.route("/reports/{id}", get(report));
});
```

Policy syntax, deny overriding allow and the rules for restricted tokens are in the [authz README](../../../plugins/authz/README.md); to check only roles or permissions use `ctx.require_role` and `require_permission`, see [Roles and permissions in the authentication guide](13-auth.md#roles-and-permissions).

## Reference

- [SPEC section 5.1](../../SPEC.md#51-http): the contract of SSE, uploads and static files
- [http-features example](../../../examples/http-features/README.md): a standalone runnable version with tests
- [TLS and gRPC](15-tls-grpc.md): HTTP/2, in-process TLS and gRPC
