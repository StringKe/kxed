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
    Sse::from_topic(&ctx, &topic(&room)).await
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
    format!("rooms.{room}")
}
```

Create `src/uploads.rs`:

```rust
use kxed::http::extract::{FileRule, FormPart, Multipart};
use kxed::prelude::*;

#[derive(Serialize)]
pub(crate) struct ReceivedField {
    name: String,
    file_name: Option<String>,
    mime: Option<&'static str>,
    bytes: usize,
}

#[derive(Serialize)]
pub(crate) struct Received {
    fields: Vec<ReceivedField>,
}

/// Files are read in chunks, never whole. A limit exceeded is 413, a type outside the allow list is 422, a malformed body is 400 `invalid_multipart` through `?`.
pub(crate) async fn receive(mut form: Multipart) -> Result<Json<Received>, AppErr> {
    let rule = FileRule::new()
        .max_bytes(64 * 1024)
        .max_fields(8)
        .mime(&["image/png", "image/jpeg", "application/pdf", "text/plain"]);
    let mut fields = Vec::new();
    while let Some(part) = form.next_part(&rule).await? {
        fields.push(match part {
            FormPart::Text { name, value } => ReceivedField {
                name,
                file_name: None,
                mime: None,
                bytes: value.len(),
            },
            FormPart::File(mut file) => {
                let mut bytes = 0;
                while let Some(chunk) = file.chunk().await? {
                    bytes += chunk.len();
                }
                ReceivedField {
                    name: file.name().to_owned(),
                    file_name: Some(file.file_name().to_owned()),
                    mime: Some(file.mime()),
                    bytes,
                }
            }
        });
    }
    Ok(Json(Received { fields }))
}
```

Create `src/greeting.rs`:

```rust
use kxed::plugins::i18n::{MessageArg, RequestLanguage};
use kxed::prelude::*;

#[derive(Serialize)]
pub(crate) struct Greeting {
    locale: String,
    text: String,
}

/// The message comes from the language negotiated for the request, and `name` is interpolated by Fluent.
pub(crate) async fn greet(language: RequestLanguage, Path(name): Path<String>) -> Json<Greeting> {
    let text = language.t_with("greeting", &[("name", MessageArg::from(name))]);
    Json(Greeting {
        locale: language.locale().to_string(),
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

The negotiable languages go in `i18n.supported`, which Livecell pages read as well.

Create `config/i18n.toml`:

```toml
supported = ["en", "zh-CN"]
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
        .channel("rooms.{room}", |_, _| async { Ok(true) })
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
{"fields":[{"name":"title","file_name":null,"mime":null,"bytes":6},{"name":"file","file_name":"app.css","mime":"text/plain","bytes":20}]}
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
data: {"kind":"Announcement","body":{"room":"lobby","text":"maintenance at noon"},"topic":"rooms.lobby"}
```

## SSE

`Sse::from_topic(&ctx, topic).await` turns the `broadcast`s on one topic into a `text/event-stream` response, with the same JSON in `data` as WebSocket clients receive. It shares topics and the channel rule table with [WebSocket](03-websocket.md): the subscription is checked against the `App::channel` rules first and a topic that matches no rule gets 403 `channel_denied`, which is why this example registers `rooms.{room}`; see [Channels and the browser client](03-websocket.md#channels-and-the-browser-client) for how to write rules.

To push a stream you generate yourself use `Sse::new(&ctx, stream)`, where `stream` yields `Result<kxed::http::sse::Event, E>`. Keep-alive, the buffer limit for slow clients, the shutdown ending and connection slots are in [SPEC's Server-Sent Events](../../SPEC.md#server-sent-events-与长响应); the source is the same as `ClientIp`, so behind a proxy use the `forwarded_headers` policy, otherwise every client shares the proxy's source slots. A stream opened while signed in ends with one `kxed.unauthorized` frame after the identity is revoked, signs out or passes its idle deadline, so the front end sends the user to sign in; pushed events are not user activity and do not extend the idle deadline; the rules are in [revocation and activity in the authentication contract](../../AUTH.md#撤销与活动).

## File uploads

Write the handler parameter as `kxed::http::extract::Multipart` and read parts one at a time with `form.next_part(&rule)`. The whole request body is bounded by `server.http.max_body_bytes` (default 2 MiB); beyond it the framework returns 413 and closes the connection. When fields of one form need different types and sizes, override them by field name with `.field(name, rule)` on the outer rule (such as `FileRule::new().max_bytes(..).field("avatar", avatar_rule)`); unlisted fields use the outer rule, see the [multipart README](../../../crates/core/src/handler/multipart/README.md).

A part whose header carries `filename` is `FormPart::File`; every other part is `FormPart::Text { name, value }`, read whole as UTF-8. A client that strips `filename` from an upload only produces text, so a handler that stores `FormPart::File` never stores it as a file. `FilePart` streams with `chunk()`, and `mime()` is the type judged from the content, so the `Content-Type` the client declares does not count; SVG is never judged as `image/*`. The status codes and error codes for limits and type rejections are in the [multipart rule table](../../../crates/core/src/handler/multipart/README.md); a type rejection is a 422 in the same shape as `Valid`, with the rule code `file_type` in `violations`.

To keep a file, do not read it into memory first. With both the `object-store` and `multipart` features on, `file.store(&ctx.object_store()?, &ObjectPath::from(format!("avatars/{user}"))).await?` streams the file into object storage and returns a `StoredFile`; on an error or a client disconnect no object appears, see the [object-store README](../../../plugins/object-store/README.md#保存上传的文件). For local development, set `object_store.local.root` and the same line stores into that directory. With several processes, write uploads to storage every process can read.

`file_name()` and `declared_content_type()` are filled in by the client, and the file name may contain `../` or an absolute path: store the file under a key the server generates and keep the original name only as display metadata. When you serve uploaded files to browsers from the application's own origin, send `Content-Disposition: attachment` and `X-Content-Type-Options: nosniff`, and set `Content-Type` to a type the server determined instead of replaying the uploaded `content_type`; otherwise an uploaded HTML or SVG file runs in the application's origin. The rules are in [`SECURITY.md`](../../../SECURITY.md).

For files kept in object storage, `ctx.object_store()?.download(&key, &file_name, &headers).await?` sends them with these headers already set; `headers` are the request headers, used to answer a single `Range`.

## Static files

`route` is the URL prefix and `dir` is the directory; relative paths resolve against the process working directory. Mounts pass through the same Security and Auth layers as business routes, and a missing directory or a prefix that conflicts with a business route fails startup; cache headers, conditional requests and path traversal handling are in [SPEC section 5.1](../../SPEC.md#51-http). With several processes every process must have the same directory content, distributed from the same release artifact.

Files are read on the Tokio blocking thread pool. After shutdown `#[kxed::main]` gives those reads a bounded time to finish, so a directory on a stalled network volume does not keep the process from stopping; see [process defaults](../../CONFIGURATION.md#进程缺省行为).

## Localized messages

Localized messages for plain HTTP and JSON handlers use the facade feature `i18n` and need no Livecell. At startup `I18nPlugin` reads the Fluent directories `<language>/*.ftl` under `i18n.dir` (default `locales`), and a missing directory, an FTL error or a negotiable language without a directory fails startup. When `config/i18n.toml` is written but `I18nPlugin` is not registered (and Livecell is not used either), the check and startup both fail and the error lists `i18n (I18nPlugin or LivecellPlugin)`; only `I18nPlugin` reads `i18n.dir`, so writing it while registering only `LivecellPlugin` fails startup as well.

The handler parameter `RequestLanguage` negotiates the language within `i18n.supported` (default `["en"]`) from the `kxed_locale` cookie and then `Accept-Language`, trying `Accept-Language` from the highest q value down and falling back to `i18n.default_locale` (default `en`) when none is negotiable; when an account stores a language preference, `prefer(Some(tag))` renegotiates, with the preference after the cookie and before the header. `i18n.supported` must include the default language and every language in it needs a directory; Livecell pages read the same list, so one request gets the same language on pages and in the API.

A missing key falls back to the default language and then to `en`; when none has it the key itself is returned and counted in `kxed_i18n_miss_total` on `/metrics`. The top-level `error` code of error responses does not change with the language and clients branch on it; only `message` is localized, see the i18n row of [SPEC section 1.1](../../SPEC.md#11-能力边界).

When the user switches languages in the interface, write the `kxed_locale` cookie with `RequestLanguage::switch_cookie`; the complete example is `POST /locale` in [examples/http-features](../../../examples/http-features/README.md), and the configuration keys are in [`plugins/i18n/README.md`](../../../plugins/i18n/README.md).

Numbers, amounts and dates follow the negotiated language as well: number arguments in FTL are grouped by language, `NUMBER($total, style: "currency", currency: "USD")` prints `$1,234.50` in en and `US$1,234.50` in zh-CN, and `DATETIME($at)` takes RFC 3339 text; when a handler needs the string itself it calls `I18n::format_number`, `format_currency` and `format_date` with `RequestLanguage::locale()`. The framework does no time zone conversion, see [numbers, amounts and dates in kxed-i18n](../../../plugins/i18n/catalog/README.md#数字金额与日期).

With `validate` also enabled, the field errors of `Valid<..>` are rendered in the negotiated language: the field-specific `validation-<rule>--<field>` is tried first, then `validation-<rule>` (the underscores of the rule code become hyphens, for example `validation-length-min`); `$field` first looks up the display name `field-<field>`, for example `field-email = Email`. See [HTTP routes](02-http.md#routes-and-errors) and [validation messages](../../../plugins/i18n/README.md#校验文案). Livecell pages use the same negotiation and fallback rules, see [`LIVECELL.md`](../../LIVECELL.md#界面语言).

## Server-side templates

To render HTML pages or mail bodies on the server, enable the facade feature `templates` and register `TemplatesPlugin`, which loads MiniJinja templates from `templates.dir` (default `templates`, relative paths resolved against the process working directory) at startup; a missing directory fails both the config check and startup.

With the `templates` feature on, the prelude imports `AppCtxTemplates` anonymously, so a handler calls `ctx.render_template(..)` directly, and the returned `Rendered` is the response:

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
    let plan = ctx.cache()?.get_or_compute_json(format!("plan:{account}"), std::time::Duration::from_secs(300), || load_plan(&account)).await?;
    Ok(Json(plan))
}

let app = App::new().plugin(CachePlugin::new()).routes(|router| {
    router.route("/plans/{account}", get(plan));
});
```

`cache.backend` defaults to `memory`, an in-process cache; set it to `redis`, build in the `cache-redis` (or `cluster-backends`) feature and register `RedisPlugin` with `redis.url` to share the cache across the cluster; a missing piece fails the preflight check and startup. Counters, conditional writes and the error classes are in the [cache README](../../../plugins/cache/README.md#cache-句柄).

When a group of keys must go together, tag them: write with `cache.tags(&["user:7"]).insert(..)`, and after `.invalidate()` every value under that tag is gone, at once for every process on the Redis backend. Serve the old value after expiry while refreshing in the background with `get_or_compute_stale(key, fresh, stale, compute)`; extend an existing value with `touch(key, ttl)`.

## Object storage

Turn on the facade feature `object-store` and register `ObjectStorePlugin::new()`. The prelude imports `AppCtxObjectStore` anonymously, so a handler reads and writes through `ctx.object_store()?`:

<!-- not compiled: needs the object-store feature and S3 settings; the complete usage is in the object-store README -->
```rust,ignore
use kxed::axum::http::HeaderMap;
use kxed::axum::response::Response;
use kxed::plugins::object_store::{ObjectPath, ObjectStorePlugin};

async fn avatar(ctx: AppCtx, Path(user): Path<String>, headers: HeaderMap) -> Result<Response, AppErr> {
    let path = ObjectPath::from(format!("avatars/{user}.png"));
    Ok(ctx.object_store()?.inline(&path, "image/png", &headers).await?)
}

let app = App::new().plugin(ObjectStorePlugin::new()).routes(|router| {
    router.route("/avatars/{user}", get(avatar));
});
```

The connection is configured under `object_store.s3.*`, and `bucket` is required; for local development set only `object_store.local.root = "storage/app"` and objects go to that directory with the handlers unchanged, while tests swap in `ObjectStorePlugin::memory()`. `inline` displays only allow-listed types such as images, PDF, audio and video in the page and turns every other type into an attachment; `download(&path, filename, &headers)` is always an attachment. Both honour a single `Range` (206, 416 when out of bounds), so seeking in a video or resuming a download does not refetch the whole object.

`get` and `put` hold the whole object in memory; large objects use signed URLs or ranged reads and writes. `list(prefix, after, limit)` returns one page `ObjectPage { objects, next }` in key order, and `next` becomes the `after` of the next page; `copy` and `rename` overwrite an existing target. Public and private objects are told apart by key prefix: authorize before serving a private object, or hand out a `signed_url`. The complete usage is in the [object-store README](../../../plugins/object-store/README.md).

Another bucket or directory becomes a named disk under `object_store.disks.<name>.*`; a handler reaches it with `ctx.object_store_of("archive")?`, a disk with `read_only = true` refuses writes, and `mirror_to` also writes every change to another disk, see [named disks](../../../plugins/object-store/README.md#具名存储) and [mirroring](../../../plugins/object-store/README.md#镜像). A thumbnail of an uploaded image comes from `variant(&path, &VariantSpec::webp(200, 200))`, which returns the variant's key, see [image variants](../../../plugins/object-store/README.md#图片变体).

## Content negotiation

When one endpoint returns different formats depending on the `Accept` header, take `kxed::http::extract::Accepts` as a handler parameter and branch on `match accepts.negotiate(&["application/json", "text/csv"])? { "text/csv" => .., _ => .. }`, which picks one of the types the server can provide.

The argument is ordered by server preference: each type takes the q value of the most specific `Accept` range that matches it (an exact type beats `text/*`, which beats `*/*`), the highest q wins, equal q values keep the earlier type, and `q=0` means not acceptable; without an `Accept` header the first type is chosen, and when no type is acceptable the response is 406 with the code `not_acceptable`. An endpoint with a fixed format is simpler to split by path (`/reports.csv`).

## Early validation

To validate a form before it is submitted, the front end sends the request to the same route with the header `Precognition: true`. A handler whose parameter is `Valid<..>` needs no change: a validation failure still returns 422 with `violations`; a pass returns 204 with `Precognition-Success: true` and the handler does not run, so there are no side effects; a body or query string that fails to parse is still the usual 400 or 415. `Precognition-Validate-Only` field filtering is not supported; the front end picks the errors to show from the `fields` of the 422 by field name.

Both the 204 and the 422 carry `Precognition: true` and `Vary: Precognition`, so a shared cache does not treat the 204 as an ordinary GET result. When a `Valid<Query>` and a body `Valid` are combined, a request with a body is answered 204 by the body one, so the body parameter must be a `Valid` too and both are checked before the 204. A parameter written as `Result<Valid<..>, ValidationRejection>` lets the handler run, so that form does not support early validation unless the rejection is returned as is.

## Reference

- [SPEC section 5.1](../../SPEC.md#51-http): the contract of SSE, uploads and static files
- [JSON API](19-api.md): paginated lists, OpenAPI documents and calling third-party HTTP APIs
- [http-features example](../../../examples/http-features/README.md): a standalone runnable version with tests
- [TLS and gRPC](15-tls-grpc.md): HTTP/2, in-process TLS, the client IP behind reverse proxies and gRPC
