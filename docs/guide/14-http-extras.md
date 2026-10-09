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

/// 订阅房间 topic：发到这个 topic 的 broadcast 以与 WebSocket 帧相同的 JSON 作为 `data` 发出，
/// 停机时先发 `kxed.drain` 帧再结束响应，浏览器的 `EventSource` 按 `retry` 重连到其他进程。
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

新建 `src/uploads.rs`：

```rust
use kxed::axum::http::StatusCode;
use kxed::extract::{Multipart, MultipartError};
use kxed::prelude::*;

/// 请求总量由 `server.http.max_body_bytes` 约束，单个字段的大小与字段数由 handler 在读取循环里自己累计。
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

/// 按块读取每个字段，超过上限时立即返回 413，不把整个字段读进内存。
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

/// 解析失败与请求体超出 `max_body_bytes` 都在这里，状态码取 axum 给出的 400 或 413。
fn malformed(error: MultipartError) -> AppErr {
    AppErr::new(error.status(), error.body_text())
}

fn too_large(code: &'static str, message: String) -> AppErr {
    AppErr::new(StatusCode::PAYLOAD_TOO_LARGE, message).with_code(code)
}
```

新建 `src/greeting.rs`：

```rust
use kxed::plugins::i18n::{MessageArg, RequestLocale};
use kxed::prelude::*;

#[derive(Serialize)]
pub(crate) struct Greeting {
    locale: String,
    text: String,
}

/// 文案按请求协商出的语言取，`name` 经 Fluent 插值。
pub(crate) async fn greet(locale: RequestLocale, Path(name): Path<String>) -> Json<Greeting> {
    let text = locale.t_with("greeting", &[("name", MessageArg::from(name))]);
    Json(Greeting {
        locale: locale.locale().to_string(),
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

fn main() -> kxed::Result<()> {
    App::new()
        .plugin(I18nPlugin::new())
        .routes(|router| {
            router
                .route("/rooms/{room}/events", get(feed::events))
                .route("/rooms/{room}/announce", post(feed::announce))
                .route("/uploads", post(uploads::receive))
                .route("/greeting/{name}", get(greeting::greet));
        })
        .run_blocking()
}
```

静态文件挂载在 Tokio 阻塞线程池上读文件。目录在挂起的网络卷上时，`#[kxed::tokio::main]` 的 runtime 在 `run()` 返回后会一直等这些读操作，进程停不下来，所以打开 `static-files` 的应用把 `main` 写成同步函数，调用 `App::run_blocking()`：停机完成后它最多再等 10 秒就返回。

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
{"fields":[{"name":"title","file_name":null,"bytes":6},{"name":"file","file_name":"app.css","bytes":20}]}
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
data: {"kind":"Announcement","body":{"room":"lobby","text":"maintenance at noon"}}
```

## SSE

`kxed::sse::Sse::from_topic(&ctx, topic)` 把一个 topic 上的 `broadcast` 转成 `text/event-stream` 响应，每条 Event 发成一帧，`data` 与 WebSocket 客户端收到的 JSON 相同。它和 [WebSocket](03-websocket.md) 用同一套 topic：WebSocket 连接 `join` 的房间，SSE 也能订阅。

没有新事件时每 15 秒发一行注释帧，避免代理把空闲连接断开。客户端读得慢时进程内最多缓冲 64 条，满了丢新帧并计入 `kxed_http_sse_dropped_total`。要推送自己生成的流时用 `Sse::new(&ctx, stream)`，`stream` 产出 `Result<kxed::sse::Event, E>`。

SSE 响应不受 `server.http.handler_timeout` 约束；停机时它先发 `event: kxed.drain` 与 `retry: 1000`，再正常结束，不记为退出错误。

每条 SSE 流与 WebSocket 一样占一个 `server.connections.max_per_source` 来源名额和一个 `server.connections.max` 全局名额，同一来源超额时返回 429（code `source_busy`，带 `Retry-After: 1`），全局满时返回 503；经代理接入时把代理网段写进 `server.connections.exempt_sources`。

## 文件上传

handler 参数写 `kxed::extract::Multipart`，逐个字段读取。整个请求体受 `server.http.max_body_bytes`（默认 2 MiB）约束，超限时框架返回 413 并关闭连接。单个字段的大小与字段数由 handler 在读取循环里自己累计。

要保存文件时把 `chunk` 写进对象存储或本地目录，不要整段读进内存再写。多进程时上传的文件写到全部进程都能读到的存储，例如 `object-store` feature 的 S3 兼容存储。

## 静态文件

`route` 是 URL 前缀，`dir` 是目录，相对路径按进程的工作目录解析。响应带强 ETag 与 `Cache-Control: public, max-age=3600`，支持条件请求；路径穿越和指向目录外的符号链接返回 404。挂载与业务路由经过同一组 Security 与 Auth 层，目录不存在或前缀与业务路由冲突时启动失败。多进程时每个进程的目录内容要一致，用同一份 release 产物分发。

## 多语言文案

普通 HTTP 与 JSON handler 的多语言文案用 facade feature `i18n`，不需要 Livecell。`I18nPlugin` 在启动时读取 `i18n.dir`（默认 `locales`）下的 `<语言>/*.ftl` Fluent 目录，目录不存在、FTL 有错或可协商的语言缺目录时启动失败。

handler 参数 `RequestLocale` 按 `kxed_locale` cookie、`Accept-Language` 的顺序协商语言，`Accept-Language` 按 q 值从高到低尝试，都不在可协商集合里时回到 `i18n.default_locale`（默认 `en`）；账户里存了语言偏好时用 `prefer(Some(tag))` 重新协商，偏好排在 cookie 之后、请求头之前。`i18n.supported` 留空时，`locales/` 下的每个子目录都是可协商的语言，默认语言 `en` 也必须有目录。

查不到的 key 依次查默认语言与 `en` 的目录，都没有时原样返回 key，并计入 `/metrics` 的 `kxed_i18n_missing_total`。错误响应的顶层 `error` code 不随语言变化，客户端按它判断，只有 `message` 换成本地化文案，规则见 [SPEC 第 1.1 节](../SPEC.md#11-能力边界) 的 i18n 一行。

用户在界面上切换语言时用 `RequestLocale::switch_cookie` 写 `kxed_locale` cookie，完整示例见 [examples/http-features](../../examples/http-features/README.md) 的 `POST /locale`，配置键见 [`plugins/i18n/README.md`](../../plugins/i18n/README.md)。

同时打开 `validate` 时，`Valid<..>` 的字段错误也按协商出的语言查 `validation-<rule>` 渲染（规则 code 的下划线换成连字符，例如 `validation-length-min`），见 [HTTP 路由](02-http.md#路由与错误写法)与 [校验文案](../../plugins/i18n/README.md#校验文案)。Livecell 页面用同一套协商与回退规则，见 [`LIVECELL.md`](../LIVECELL.md#界面语言)。

## 服务端模板

要在服务端渲染 HTML 页面或邮件正文时开 facade feature `templates`，注册 `TemplatesPlugin`，它在启动时从 `templates.dir`（默认 `templates`，相对路径按进程工作目录解析）加载 MiniJinja 模板，目录不存在时预检与启动都失败。

handler 引入 `AppCtxTemplates` 后调用 `render_template`，返回的 `Rendered` 直接作响应：

<!-- 不编译：TemplatesPlugin 要求 templates 目录存在，完整工程见 http-features 示例 -->
```rust,ignore
use kxed::plugins::templates::{AppCtxTemplates, Rendered, TemplatesPlugin};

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

计数后端与 HTTP 层相同，多进程时选 Redis 才是全局额度。可运行、带测试的版本是 [plugin-stack 示例](../../examples/plugin-stack/README.md) 的 `POST /private/notes/export`，规则见 [handler 内按主体限流](../../plugins/security/README.md#handler-内按主体限流)。

## 参考

- [SPEC 第 5.1 节](../SPEC.md#51-http)：SSE、上传与静态文件的合同
- [http-features 示例](../../examples/http-features/README.md)：独立可运行的版本与测试
- [TLS 与 gRPC](15-tls-grpc.md)：HTTP/2、进程内 TLS 与 gRPC
