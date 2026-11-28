# HTTP 扩展

本篇在一个应用里集成 SSE 公告推送、multipart 流式上传、静态文件服务、多语言文案与内部路由 Basic 认证。后半部分速查模板渲染、按账户限流、缓存、对象存储与表单提前校验。

## 搭建综合示例

工程基础见 [第一个应用](01-start.md) 与 [HTTP 路由](02-http.md)。

第 1 步，新建 `Cargo.toml`，开启文件上传、静态文件与多语言特性：

```toml
[package]
name = "guide-http-extras"
version = "0.0.2-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.2-alpha", features = ["multipart", "static-files", "i18n"] }
futures-util = "0.3"
base64 = "0.23"
subtle = "2.6"
```

第 2 步，新建 `src/feed.rs`，声明公开的房间公告订阅 `rooms.watch` 与发布接口 `rooms.announce`：

```rust
use kxed::prelude::*;

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub(crate) struct Announcement {
    pub room: String,
    pub text: String,
}

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub(crate) struct RoomInput {
    pub room: String,
}

/// 订阅指定房间的公告，`rooms.{room}` 自动从入参 `room` 字段填入。
#[subscription(name = "rooms.watch", topic = "rooms.{room}", public)]
pub(crate) async fn watch(
    _ctx: &AppCtx,
    _input: RoomInput,
) -> Result<Streamed<Announcement>, AppErr> {
    Ok(Streamed::new(futures_util::stream::pending()))
}

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub(crate) struct AnnounceInput {
    pub room: String,
    pub text: String,
}

/// 向房间发布一条公告，返回本次收到推送的连接数。
#[mutation(name = "rooms.announce", public)]
pub(crate) async fn announce(ctx: &AppCtx, input: AnnounceInput) -> Result<usize, AppErr> {
    let event = Announcement {
        room: input.room.clone(),
        text: input.text,
    };
    ctx.publish::<Announcement>(&input.room, event).await
}
```

第 3 步，新建 `src/uploads.rs`，用 `FileRule` 限制上传大小与类型，并按分块流式统计文件字节数：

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

/// 分块流式读取上传内容，避免整文件读入内存。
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

第 4 步，新建 `src/greeting.rs`，提取 `RequestLanguage` 协商请求语言并渲染带参数的问候文案：

```rust
use kxed::plugins::i18n::{MessageArg, RequestLanguage};
use kxed::prelude::*;

#[derive(Serialize)]
pub(crate) struct Greeting {
    locale: String,
    text: String,
}

pub(crate) async fn greet(language: RequestLanguage, Path(name): Path<String>) -> Json<Greeting> {
    let text = language.t_with("greeting", &[("name", MessageArg::from(name))]);
    Json(Greeting {
        locale: language.locale().to_string(),
        text,
    })
}
```

第 5 步，新建 `config/static_files.toml`，把本地 `public` 目录挂载到 `/assets` 路径前缀下：

```toml
[[mounts]]
route = "/assets"
dir = "public"
```

第 6 步，新建 `config/i18n.toml`，声明应用支持的语言列表：

```toml
supported = ["en", "zh-CN"]
```

第 7 步，新建 `src/basic.rs`，编写常量时间比对凭据的 HTTP Basic 认证中间件：

```rust
use base64::prelude::*;
use kxed::axum::extract::Request;
use kxed::axum::http::{HeaderValue, header};
use kxed::axum::middleware::Next;
use kxed::axum::response::{IntoResponse, Response};
use kxed::prelude::*;
use subtle::ConstantTimeEq;

#[derive(Deserialize, ConfigSection)]
pub(crate) struct BasicConfig {
    user: String,
    password: String,
}

pub(crate) async fn require_basic(ctx: AppCtx, request: Request, next: Next) -> Result<Response, AppErr> {
    let config = ctx.config::<BasicConfig>()?;
    let expected = format!("Basic {}", BASE64_STANDARD.encode(format!("{}:{}", config.user, config.password)));
    let given = request.headers().get(header::AUTHORIZATION).map_or(&[][..], HeaderValue::as_bytes);
    if bool::from(given.ct_eq(expected.as_bytes())) {
        return Ok(next.run(request).await);
    }
    let mut denied = AppErr::unauthorized().into_response();
    denied.headers_mut().insert(header::WWW_AUTHENTICATE, HeaderValue::from_static(r#"Basic realm="internal", charset="UTF-8""#));
    Ok(denied)
}
```

第 8 步，注册 `I18nPlugin` 并挂载上传、问候与 `/internal` 路由组，写 `src/main.rs`：

```rust
mod basic;
mod feed;
mod greeting;
mod uploads;

use kxed::axum::middleware::from_fn;
use kxed::plugins::i18n::I18nPlugin;
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(I18nPlugin::new())
        .routes(|router| {
            router
                .route("/uploads", post(uploads::receive))
                .route("/greeting/{name}", get(greeting::greet))
                .group("/internal", |internal| {
                    internal.layer(from_fn(basic::require_basic)).route("/status", get(|| async { "ok" }));
                });
        })
        .run()
        .await
}
```

## 验证

先创建静态资源、Basic 账号配置与中英文翻译文件：

```bash exec
mkdir -p public locales/en locales/zh-CN
printf 'body { margin: 0; }\n' > public/app.css
printf 'user = "ops"\npassword = "s3cret"\n' > config/basic.toml
printf 'greeting = Hello, { $name }\n' > locales/en/main.ftl
printf 'greeting = 你好，{ $name }\n' > locales/zh-CN/main.ftl
```

启动服务：

```bash run
cargo run
```

测试静态文件读取与表单混合上传：

```bash exec
curl --fail http://127.0.0.1:8080/assets/app.css
curl --fail -F title=report -F file=@public/app.css http://127.0.0.1:8080/uploads; echo
```

预期输出：

```text output
body { margin: 0; }
{"fields":[{"name":"title","file_name":null,"mime":null,"bytes":6},{"name":"file","file_name":"app.css","mime":"text/plain","bytes":20}]}
```

测试按 `Accept-Language` 权重选择语言，以及用 `kxed_locale` cookie 覆盖语言：

```bash exec
curl --fail --silent -H 'accept-language: en;q=0.5, zh-CN' http://127.0.0.1:8080/greeting/Ada; echo
curl --fail --silent -H 'accept-language: zh-CN' --cookie 'kxed_locale=en' http://127.0.0.1:8080/greeting/Ada; echo
```

预期输出：

```text output
{"locale":"zh-CN","text":"你好，Ada"}
{"locale":"en","text":"Hello, Ada"}
```

后台订阅 `lobby` 房间公告，发布一条消息后查看收到的 SSE 事件行：

```bash exec
curl --silent --no-buffer --max-time 3 -H 'content-type: application/json' -d '{"room":"lobby"}' http://127.0.0.1:8080/_rpc/rooms.watch > events.txt &
sleep 1
curl --fail --silent --output /dev/null -H 'content-type: application/json' -d '{"room":"lobby","text":"maintenance at noon"}' http://127.0.0.1:8080/_rpc/rooms.announce
wait
grep '^data:' events.txt
```

预期输出：

```text output
data: {"kind":"item","payload":{"room":"lobby","text":"maintenance at noon"}}
```

测试内部路由在未带凭据、密码错误与密码正确时的响应：

```bash exec
curl --silent --include http://127.0.0.1:8080/internal/status | grep -iE '^(HTTP|www-authenticate)'
curl --silent --output /dev/null --write-out '%{http_code}\n' --user ops:wrong http://127.0.0.1:8080/internal/status
curl --fail --silent --user ops:s3cret http://127.0.0.1:8080/internal/status; echo
```

预期输出：

```text output
HTTP/1.1 401 Unauthorized
www-authenticate: Basic realm="internal", charset="UTF-8"
401
ok
```

## SSE

- **Procedure 订阅**：`#[subscription]` 通过 `/_rpc` 暴露 SSE 流，事件帧格式统一为 `{"kind":"item"|"error"|"done","payload":..}`；标记 `public` 允许匿名监听，按用户隔离可在 topic 命名上区分。
- **自定义流与登录失效**：需要完全自控帧格式时返回 `Sse::new(&ctx, stream)`（见 [SPEC 的 Server-Sent Events](../SPEC.md#server-sent-events-与长响应)）；用户登出或凭据过期后，打开的流会以 `authentication_expired` 自动结束（见 [撤销与活动](../../crates/plugins/docs/AUTH.md#撤销与活动)）。

## 文件上传

- **大小限制与内容嗅探**：整包受 `server.http.max_body_bytes`（默认 2 MiB）限制，`FileRule` 可按字段覆盖限额（见 [multipart README](../../crates/core/src/handler/multipart/README.md)）。`mime()` 按文件头字节判定（SVG 不算 `image/*`），超限回 413，类型不符回 422 `file_type`，坏包回 400 `invalid_multipart`。
- **流式落盘与安全下载**：同开 `object-store` 后调 `file.store(&ctx.object_store()?, &ObjectPath::from(..)).await?` 边读边写且中断不留残缺文件（见 [保存上传的文件](../../crates/plugins/docs/OBJECT-STORE.md#保存上传的文件)）；服务端自生存储 key，用 `download(..)` 自动附加 `attachment`、`nosniff` 与 `Range`（见 [`SECURITY.md`](../../SECURITY.md)）。

## 静态文件

- **目录挂载与中间件**：`static_files.mounts` 将 `route` 前缀映射到相对工作目录的 `dir`，目录不存在或路由冲突会在启动时报错；静态文件同样经过全局 Security 与 Auth 层保护（见 [SPEC 第 5.1 节](../SPEC.md#51-http)）。
- **多实例部署**：文件读取在阻塞线程池中完成并受停机排空管理（见 [进程缺省行为](../CONFIGURATION.md#进程缺省行为)），多实例部署时需保证各节点静态目录一致。

## 多语言文案

- **语言协商顺序**：`I18nPlugin` 启动时加载 `i18n.dir`（默认 `locales`）下的 `<语言>/*.ftl`（写了 `config/i18n.toml` 必须注册 `I18nPlugin` 或 `LivecellPlugin`）。`RequestLanguage` 依次按 `kxed_locale` cookie、显式偏好、`Accept-Language` 与 `i18n.default_locale` 决定当前语言，切换语言用 `switch_cookie`（见 [i18n README](../../crates/plugins/docs/I18N.md)）。
- **格式化与校验文案**：支持数字、金额和日期格式化（见 [数字、金额与日期](../../crates/i18n/README.md#数字金额与日期)）；开启 `I18nPlugin` 后，`Valid<..>` 与 Procedure 的 422 校验错误会自动查找本地化字段文案（见 [校验文案](../../crates/plugins/docs/I18N.md#校验文案)）。

## HTTP Basic

- **局部运维保护**：框架 `AuthPlugin` 不消费 `Authorization: Basic` 头，适合像本篇一样用局部 `from_fn` 中间件保护 `/internal` 等运维接口（见 [路由分组与局部中间件](../HTTP.md#路由分组与局部中间件)）。
- **常量时间与 HTTPS**：比对凭据务必使用 `subtle::ConstantTimeEq` 防止计时侧信道泄露密码前缀，且线上只在 TLS 之后启用（见 [TLS 与 gRPC](15-tls-grpc.md)）。

## 服务端模板

- **渲染 HTML 或邮件**：开启 `templates` 特性并注册 `TemplatesPlugin::new()`，启动时从 `templates.dir`（默认 `templates`）加载 MiniJinja 模板，handler 内调 `ctx.render_template("welcome.html", kxed::serde_json::json!({ "name": name }))` 直接返回页面。
- **自动转义**：`.html`、`.htm`、`.xml` 模板默认开启 HTML 转义并设置对应 `Content-Type`；渲染出错时对外返回 500，详细原因只记入服务端日志（见 [templates README](../../crates/plugins/docs/TEMPLATES.md)）。

## 按账户限流

- **认证后按用户计数**：全局 `security.rate_limit` 在认证前按来源 IP 限速；针对高成本接口按账户限流时，先取 `identity = ctx.require_identity().await?`，再调 `ctx.rate_limiter()?.check(&EXPORT_QUOTA, identity.subject()).await?`。
- **超限响应与集群共享**：超出 `RateQuota` 时返回 429 `rate_limited` 与 `Retry-After` 头；多实例共享限流额度需将限流后端配置为 Redis（见 [handler 内按主体限流](../../crates/plugins/docs/SECURITY.md#handler-内按主体限流)）。

## 缓存

- **读穿回填**：开启 `cache`（集群用 `cache-redis`）并注册 `CachePlugin::new()` 后，调用 `ctx.cache()?.get_or_compute_json(key, ttl, || ..).await?` 在未命中时自动计算并写回缓存（见 [cache README](../../crates/plugins/docs/CACHE.md#cache-句柄)）。
- **按标签批量失效**：支持 `cache.tags(&["user:7"]).insert(..)` 与 `.invalidate()` 成组清理关联缓存，另提供 `get_or_compute_stale` 后台刷新与 `touch(key, ttl)` 续期。

## 对象存储

- **统一接口跨环境切换**：开启 `object-store` 并注册 `ObjectStorePlugin::new()` 后，线上配 `object_store.s3.*`、本地配 `object_store.local.root = "storage/app"`、单测用 `ObjectStorePlugin::memory()`，业务代码均通过 `ctx.object_store()?` 读写（见 [object-store README](../../crates/plugins/docs/OBJECT-STORE.md)）。
- **大文件与多存储桶**：`get` / `put` 适合小对象整读整写，大文件改用流式接口或 `signed_url` 直传；配置 `object_store.disks.<name>.*` 后可用 `ctx.object_store_of("archive")?` 访问多个存储桶（见 [具名存储](../../crates/plugins/docs/OBJECT-STORE.md#具名存储)）。

## 内容协商

- **按 `Accept` 头分支**：同一路径需根据客户端请求头返回 JSON 或 CSV 时，提取 `kxed::http::extract::Accepts` 并调用 `accepts.negotiate(&["application/json", "text/csv"])?`；无匹配项时自动返回 406 `not_acceptable`。常规固定格式接口直接拆成独立路径（如 `/reports.csv`）更清晰。

## 提前校验

- **实时表单预检**：前端在用户输入阶段向原接口发送带 `Precognition: true` 头的请求时，参数使用 `Valid<..>` 的 handler 无需改任何代码：校验未过返回 422 与 `violations`，校验通过直接返回 204 与 `Precognition-Success: true` 且不执行业务函数体（不支持 `Precognition-Validate-Only`）。
- **提取器写法注意**：同时校验查询参数与请求体时两者都需包在 `Valid<..>` 内；不要将参数写成 `Result<Valid<..>, ValidationRejection>`，否则框架无法提前拦截返回 204。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 上传几兆的文件直接返回 `413` | 超过了全局 `server.http.max_body_bytes`（默认 2 MiB）或 `FileRule::max_bytes` | 同步调大 `server.http.max_body_bytes`（开 `SecurityPlugin` 时含 `security.max_body_bytes`）与 `FileRule` |
| 启动提示 `static_files.mounts` 目录不存在 | 配置的静态目录相对当前工作目录找不到 | 启动前创建好对应目录（如 `public/`），或在与 `config/` 同级的根目录下运行进程 |
| 写了 `config/i18n.toml` 后启动被拒 | 配置了多语言段但未注册消费该配置的插件 | 在 `App::new()` 上挂载 `.plugin(I18nPlugin::new())`（或 `LivecellPlugin`） |
| 带 `Precognition: true` 请求仍执行了写库逻辑 | handler 入参未用 `Valid<..>` 包装，或外层包了 `Result<Valid<..>, _>` | 直接将参数声明为 `Valid(Json(input)): Valid<Json<Input>>`（或直接使用 Procedure） |

## 参考

- [JSON API](19-api.md)：列表分页、OpenAPI 文档生成与第三方 HTTP 调用
- [http-features 示例](../../examples/http-features/README.md)：各项 HTTP 扩展能力的完整工程与测试
- [TLS 与 gRPC](15-tls-grpc.md)：HTTP/2、进程内 TLS、可信代理客户端 IP 与 gRPC
