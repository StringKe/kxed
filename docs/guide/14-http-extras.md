# HTTP 扩展

本篇给 HTTP 加四样能力：SSE 订阅房间公告、multipart 上传、`/assets` 静态文件，以及按请求语言返回文案。

## 写代码

新建 `Cargo.toml`，`features` 打开 `multipart`、`static-files` 与 `i18n`：

```toml
[package]
name = "guide-http-extras"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["multipart", "static-files", "i18n"] }
```

新建 `src/feed.rs`：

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

/// 订阅房间 topic：发到这个 topic 的 broadcast 以与 WebSocket 帧相同的 JSON 作为 `data` 发出，
/// 停机时先发 `kxed.drain` 帧再结束响应，浏览器的 `EventSource` 按 `retry` 重连到其他进程。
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

新建 `src/uploads.rs`：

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

/// 文件按块读取，不整段读进内存。超过上限是 413，类型不在白名单是 422，格式错误经 `?` 是 400 `invalid_multipart`。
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

新建 `src/greeting.rs`：

```rust
use kxed::plugins::i18n::{MessageArg, RequestLanguage};
use kxed::prelude::*;

#[derive(Serialize)]
pub(crate) struct Greeting {
    locale: String,
    text: String,
}

/// 文案按请求协商出的语言取，`name` 经 Fluent 插值。
pub(crate) async fn greet(language: RequestLanguage, Path(name): Path<String>) -> Json<Greeting> {
    let text = language.t_with("greeting", &[("name", MessageArg::from(name))]);
    Json(Greeting {
        locale: language.locale().to_string(),
        text,
    })
}
```

静态文件不写路由，在 `static_files.mounts` 里列出挂载点。

新建 `config/static_files.toml`：

```toml
[[mounts]]
route = "/assets"
dir = "public"
```

可协商的语言写在 `i18n.supported`，Livecell 页面也读这一份。

新建 `config/i18n.toml`：

```toml
supported = ["en", "zh-CN"]
```

新建 `public/app.css`：

```css
body { margin: 0; }
```

`src/main.rs`：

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

`I18nPlugin` 在启动时读取 `locales/<语言>/*.ftl`，两个语言目录在验证的第一条命令里建出。

## 验证

建出英文与中文两个语言目录：

```bash exec
mkdir -p locales/en locales/zh-CN
printf 'greeting = Hello, { $name }\n' > locales/en/main.ftl
printf 'greeting = 你好，{ $name }\n' > locales/zh-CN/main.ftl
```

启动进程：

```bash run
cargo run
```

读静态文件，再上传一个文本字段和一个文件：

```bash exec
curl --fail http://127.0.0.1:8080/assets/app.css
curl --fail -F title=report -F file=@public/app.css http://127.0.0.1:8080/uploads; echo
```

预期输出：

```text output
body { margin: 0; }
{"fields":[{"name":"title","file_name":null,"mime":null,"bytes":6},{"name":"file","file_name":"app.css","mime":"text/plain","bytes":20}]}
```

按请求头的语言问候，再用 `kxed_locale` cookie 指定英文，cookie 优先于请求头：

```bash exec
curl --fail --silent -H 'accept-language: en;q=0.5, zh-CN' http://127.0.0.1:8080/greeting/Ada; echo
curl --fail --silent -H 'accept-language: zh-CN' --cookie 'kxed_locale=en' http://127.0.0.1:8080/greeting/Ada; echo
```

预期输出：

```text output
{"locale":"zh-CN","text":"你好，Ada"}
{"locale":"en","text":"Hello, Ada"}
```

在后台订阅 `lobby` 的事件流，发一条公告，3 秒后订阅端断开，取出事件行：

```bash exec
curl --silent --no-buffer --max-time 3 http://127.0.0.1:8080/rooms/lobby/events > events.txt &
sleep 1
curl --fail --silent -H 'content-type: application/json' -d '{"text":"maintenance at noon"}' http://127.0.0.1:8080/rooms/lobby/announce
wait
grep '^data:' events.txt
```

预期输出：

```text output
data: {"kind":"Announcement","body":{"room":"lobby","text":"maintenance at noon"},"topic":"rooms.lobby"}
```

## SSE

`Sse::from_topic(&ctx, topic).await` 把一个 topic 上的 `broadcast` 转成 `text/event-stream` 响应，`data` 与 WebSocket 客户端收到的 JSON 相同。它和 [WebSocket](03-websocket.md) 用同一套 topic 与同一张频道规则表：订阅前按 `App::channel` 的规则判定，没有规则匹配的 topic 返回 403 `channel_denied`，所以本例登记了 `rooms.{room}`；规则写法见 [频道与浏览器客户端](03-websocket.md#频道与浏览器客户端)。

要推送自己生成的流时用 `Sse::new(&ctx, stream)`，`stream` 产出 `Result<kxed::http::sse::Event, E>`。keep-alive、慢客户端的缓冲上限、停机收尾和连接名额见 [SPEC 的 Server-Sent Events](../SPEC.md#server-sent-events-与长响应)；来源同 `ClientIp`，经代理接入时设 `forwarded_headers` 策略，否则全部客户端共用代理的来源名额。登录后订阅的流在身份被撤销、登出或闲置到期后以一帧 `kxed.unauthorized` 结束，前端收到它时转去登录；推送本身不算用户活动，不延长闲置期限，规则见 [认证合同的撤销与活动](../AUTH.md#撤销与活动)。

## 文件上传

handler 参数写 `kxed::http::extract::Multipart`，用 `form.next_part(&rule)` 逐个读取 part。整个请求体受 `server.http.max_body_bytes`（默认 2 MiB）约束，超限时框架返回 413 并关闭连接。同一表单各字段要不同的类型和大小时，在外层规则上写 `.field(name, rule)` 按字段名覆盖（如 `FileRule::new().max_bytes(..).field("avatar", avatar_rule)`），没有列出的字段用外层规则，写法见 [multipart README](../../crates/core/src/handler/multipart/README.md)。

part 头带 `filename` 的是 `FormPart::File`，其余是 `FormPart::Text { name, value }`，按 UTF-8 整读。客户端去掉 `filename` 的上传只会以文本出现，handler 只把 `FormPart::File` 存成文件就不会被绕过。`FilePart` 用 `chunk()` 流式读取，`mime()` 是按内容判定的类型，客户端自报的 `Content-Type` 不作数，SVG 判不出 `image/*`。超限与类型拒绝的状态码与 code 见 [multipart 规则表](../../crates/core/src/handler/multipart/README.md)，类型拒绝的 422 与 `Valid` 同一形状，`violations` 的规则 code 是 `file_type`。

要保存文件时不要整段读进内存再写。同时开 `object-store` 与 `multipart` feature 后，`file.store(&ctx.object_store()?, &ObjectPath::from(format!("avatars/{user}"))).await?` 边读边写进对象存储，返回 `StoredFile`；出错或客户端断开时对象不会出现，见 [object-store README](../../plugins/object-store/README.md#保存上传的文件)。本机开发写 `object_store.local.root`，同一行代码存到本机目录。多进程时上传的文件写到全部进程都能读到的存储。

`file_name()` 与 `declared_content_type()` 由客户端填写，文件名可能含 `../` 或绝对路径：保存时用服务端生成的 key，原文件名只作展示用的元数据。在应用自己的源下把上传文件下发给浏览器时，带 `Content-Disposition: attachment` 与 `X-Content-Type-Options: nosniff`，`Content-Type` 用服务端判定的类型，不原样回放上传时的 `content_type`，否则上传的 HTML 或 SVG 会在应用的源下执行，规则见 [`SECURITY.md`](../../SECURITY.md)。

存在对象存储里的文件用 `ctx.object_store()?.download(&key, &file_name, &headers).await?` 下发，这几个响应头已经带上，`headers` 是请求头，用来应答单段 `Range`。

## 静态文件

`route` 是 URL 前缀，`dir` 是目录，相对路径按进程的工作目录解析。挂载与业务路由经过同一组 Security 与 Auth 层，目录不存在或前缀与业务路由冲突时启动失败；缓存头、条件请求与路径穿越的处理见 [SPEC 第 5.1 节](../SPEC.md#51-http)。多进程时每个进程的目录内容要一致，用同一份 release 产物分发。

文件在 Tokio 的阻塞线程池上读。`#[kxed::main]` 在停机后给这些读操作有界的收尾时间，目录在挂起的网络卷上也不会让进程停不下来，见 [进程缺省行为](../CONFIGURATION.md#进程缺省行为)。

## 多语言文案

普通 HTTP 与 JSON handler 的多语言文案用 facade feature `i18n`，不需要 Livecell。`I18nPlugin` 在启动时读取 `i18n.dir`（默认 `locales`）下的 `<语言>/*.ftl` Fluent 目录，目录不存在、FTL 有错或可协商的语言缺目录时启动失败。写了 `config/i18n.toml` 却没注册 `I18nPlugin`（也没用 Livecell）时，预检与启动都失败，报错列出 `i18n (I18nPlugin or LivecellPlugin)`；`i18n.dir` 只有 `I18nPlugin` 读，只注册 `LivecellPlugin` 时写了它同样启动失败。

handler 参数 `RequestLanguage` 按 `kxed_locale` cookie、`Accept-Language` 的顺序在 `i18n.supported`（默认 `["en"]`）里协商语言，`Accept-Language` 按 q 值从高到低尝试，都不在可协商集合里时回到 `i18n.default_locale`（默认 `en`）；账户里存了语言偏好时用 `prefer(Some(tag))` 重新协商，偏好排在 cookie 之后、请求头之前。`i18n.supported` 必须包含默认语言，其中每种语言都要有目录；Livecell 页面读同一份清单，同一个请求在页面与 API 上得到同一种语言。

查不到的 key 依次查默认语言与 `en` 的目录，都没有时原样返回 key，并计入 `/metrics` 的 `kxed_i18n_miss_total`。错误响应的顶层 `error` code 不随语言变化，客户端按它判断，只有 `message` 换成本地化文案，规则见 [SPEC 第 1.1 节](../SPEC.md#11-能力边界) 的 i18n 一行。

用户在界面上切换语言时用 `RequestLanguage::switch_cookie` 写 `kxed_locale` cookie，完整示例见 [examples/http-features](../../examples/http-features/README.md) 的 `POST /locale`，配置键见 [`plugins/i18n/README.md`](../../plugins/i18n/README.md)。

数字、金额与日期同样按协商出的语言输出：FTL 里的数字参数按语言分组，`NUMBER($total, style: "currency", currency: "USD")` 写成 en 的 `$1,234.50` 或 zh-CN 的 `US$1,234.50`，`DATETIME($at)` 收 RFC 3339 文本；handler 里直接要字符串时调 `I18n::format_number`、`format_currency` 与 `format_date`，传 `RequestLanguage::locale()`。框架不做时区换算，见 [kxed-i18n 的数字、金额与日期](../../plugins/i18n/catalog/README.md#数字金额与日期)。

同时打开 `validate` 时，`Valid<..>` 的字段错误也按协商出的语言渲染：先查字段级 `validation-<rule>--<field>`，再查 `validation-<rule>`（规则 code 的下划线换成连字符，例如 `validation-length-min`）；`$field` 先查 `field-<field>` 显示名，例如 `field-email = 邮箱`。见 [HTTP 路由](02-http.md#路由与错误写法)与 [校验文案](../../plugins/i18n/README.md#校验文案)。Livecell 页面用同一套协商与回退规则，见 [`LIVECELL.md`](../LIVECELL.md#界面语言)。

## 服务端模板

要在服务端渲染 HTML 页面或邮件正文时开 facade feature `templates`，注册 `TemplatesPlugin`，它在启动时从 `templates.dir`（默认 `templates`，相对路径按进程工作目录解析）加载 MiniJinja 模板，目录不存在时预检与启动都失败。

开了 `templates` feature 后 prelude 匿名引入 `AppCtxTemplates`，handler 直接调用 `ctx.render_template(..)`，返回的 `Rendered` 直接作响应：

<!-- 不编译：TemplatesPlugin 要求 templates 目录存在，完整工程见 http-features 示例 -->
```rust,ignore
use kxed::plugins::templates::{Rendered, TemplatesPlugin};

async fn welcome(ctx: AppCtx, Query(query): Query<WelcomeQuery>) -> Result<Rendered, AppErr> {
    ctx.render_template("welcome.html", kxed::serde_json::json!({ "name": query.name }))
}

let app = App::new().plugin(TemplatesPlugin::new()).routes(|router| {
    router.route("/welcome", get(welcome));
});
```

`.html`、`.htm` 与 `.xml` 模板自动 HTML 转义，响应的 `Content-Type` 按同一模板名决定；渲染失败回 500，模板名与错误细节只写日志。可运行的版本是 [http-features 示例](../../examples/http-features/README.md) 的 `GET /welcome`，过滤器、开发期热加载与扩展名规则见 [templates README](../../plugins/templates/README.md)。

## 按账户限流

`security.rate_limit` 在认证之前按来源计数。导出、发短信这类昂贵接口要按登录账户限额时，在 handler 里用 `SecurityPlugin` 发布的 `RateLimiter`：配额定义成进程级常量，key 取已认证身份的 subject，超限时 `?` 转成 429、code `rate_limited` 并带 `Retry-After`：

<!-- 不编译：需要 security 与 auth feature，完整工程见 plugin-stack 示例 -->
```rust,ignore
use kxed::plugins::security::RateQuota;

static EXPORT_QUOTA: RateQuota = RateQuota::per_minute("notes-export", 1, 2);

async fn export_notes(ctx: AppCtx) -> Result<StatusCode, AppErr> {
    let identity = ctx.require_identity().await?;
    ctx.rate_limiter()?.check(&EXPORT_QUOTA, identity.subject()).await?;
    Ok(StatusCode::ACCEPTED)
}
```

配额按周期构造：`RateQuota::new(name, 每秒次数, burst)`、`per_minute`、`per_hour`，或 `per(name, 次数, 周期, burst)`；上例是每分钟补 1 次、最多攒 2 次。这四个构造函数是 `const fn`，写成 `static` 时数值非法直接编译失败；名字或数值在运行期才知道时用 `RateQuota::try_per`，它返回 `Result`。

按路径限流的 `security.rate_limit.routes` 每档同样可写 `requests_per_minute` 或 `requests_per_hour`。计数后端与 HTTP 层相同，多进程时选 Redis 才是全局额度。可运行、带测试的版本是 [plugin-stack 示例](../../examples/plugin-stack/README.md) 的 `POST /private/notes/export`，规则见 [handler 内按主体限流](../../plugins/security/README.md#handler-内按主体限流)。

## 缓存

开 facade feature `cache`（要 Redis 后端时用 `cache-redis`），注册 `CachePlugin::new()`。handler 用 `ctx.cache()?` 取句柄（prelude 在 `cache` feature 下引入；同样 `ctx.db()?` 取数据库连接、`ctx.search()?` 取检索句柄、`ctx.rate_limiter()?` 取限流器），读穿缓存用 `get_or_compute_json`，未命中时执行闭包并写入：

<!-- 不编译：需要 cache feature，完整工程见 plugin-stack 示例 -->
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

`cache.backend` 缺省为 `memory`，是进程内 cache；写成 `redis` 并编入 `cache-redis`（或 `cluster-backends`）feature、注册配了 `redis.url` 的 `RedisPlugin` 后全集群共享，缺任何一项时预检与启动失败。计数、条件写与错误分类见 [cache README](../../plugins/cache/README.md#cache-句柄)。

一组 key 要一起失效时挂标签：`cache.tags(&["user:7"]).insert(..)` 写入，`.invalidate()` 后这个标签下的值全部读不到，Redis 后端对所有进程立即生效。过期后先返回旧值并后台刷新用 `get_or_compute_stale(key, fresh, stale, compute)`，延长已有值的期限用 `touch(key, ttl)`。

## 对象存储

开 facade feature `object-store`，注册 `ObjectStorePlugin::new()`。prelude 匿名引入 `AppCtxObjectStore`，handler 直接用 `ctx.object_store()?` 读写：

<!-- 不编译：需要 object-store feature 与 S3 配置，完整写法见 object-store README -->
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

连接按 `object_store.s3.*` 配置，`bucket` 必填；本机开发只写 `object_store.local.root = "storage/app"`，对象存到这个目录，handler 不变，测试换成 `ObjectStorePlugin::memory()`。`inline` 只对图片、PDF、音视频这类白名单类型内联显示，其余类型改成附件；`download(&path, filename, &headers)` 总是附件。两者都认单段 `Range`（206，越界 416），视频拖动与断点续传不必重新拉整个对象。

`get` 与 `put` 把整个对象放进内存，大对象用签名 URL 或分段读写。`list(prefix, after, limit)` 按 key 字典序返回一页 `ObjectPage { objects, next }`，`next` 作为下一页的 `after`；`copy`、`rename` 覆盖已有目标。公开与私有对象用 key 前缀区分，私有对象先授权再下发或用 `signed_url`。完整写法见 [object-store README](../../plugins/object-store/README.md)。

另一个 bucket 或目录写成具名 disk `object_store.disks.<name>.*`，handler 用 `ctx.object_store_of("archive")?` 取，`read_only = true` 的 disk 拒绝写入，`mirror_to` 让写入同时落到另一个 disk，见 [具名存储](../../plugins/object-store/README.md#具名存储) 与 [镜像](../../plugins/object-store/README.md#镜像)。上传图片的缩略图用 `variant(&path, &VariantSpec::webp(200, 200))` 生成并返回变体的 key，见 [图片变体](../../plugins/object-store/README.md#图片变体)。

## 内容协商

同一个接口按 `Accept` 头返回不同格式时，handler 参数写 `kxed::http::extract::Accepts`，`match accepts.negotiate(&["application/json", "text/csv"])? { "text/csv" => .., _ => .. }` 在服务端能提供的类型里选一个并分支返回。

参数按服务端偏好排列：每个类型取匹配它的最具体的 `Accept` 范围的 q 值（精确类型优先于 `text/*`，再优先于 `*/*`），q 最大者胜出，q 相同取靠前的，`q=0` 表示不接受；没有 `Accept` 头取第一项，没有类型被接受时返回 406，code `not_acceptable`。格式固定的接口按路径区分（`/reports.csv`）更直接。

## 提前校验

前端想在提交之前先校验表单时，请求带 `Precognition: true` 头发到同一条路由。参数写 `Valid<..>` 的 handler 不用改：校验失败照常返回 422 与 `violations`；校验通过返回 204 与 `Precognition-Success: true`，handler 不执行，没有副作用；请求体或查询串解析失败仍是原来的 400 或 415。不支持 `Precognition-Validate-Only` 按字段过滤，前端从 422 的 `fields` 里按字段名取要显示的错误。

204 与 422 都带 `Precognition: true` 和 `Vary: Precognition`，共享缓存不会把 204 当成普通 GET 的结果。Query 与请求体的 `Valid` 并用时，带请求体的请求由请求体那个 `Valid` 回 204，所以请求体参数也要写 `Valid`，两个都校验过才回 204。参数写成 `Result<Valid<..>, ValidationRejection>` 时 handler 照常执行，这种写法不支持提前校验，要原样返回拒绝才是 204。

## 参考

- [SPEC 第 5.1 节](../SPEC.md#51-http)：SSE、上传与静态文件的合同
- [JSON API](19-api.md)：分页列表、OpenAPI 文档与调用第三方 HTTP API
- [http-features 示例](../../examples/http-features/README.md)：独立可运行的版本与测试
- [TLS 与 gRPC](15-tls-grpc.md)：HTTP/2、进程内 TLS、反向代理之后的客户端 IP 与 gRPC
