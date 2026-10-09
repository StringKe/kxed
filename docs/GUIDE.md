# kxed 上手教程

本文从空目录做出一个聊天后端 `chat-backend`：一个 binary 同时提供 HTTP 路由、WebSocket、后台任务、Cron 周期任务和有状态房间实体。每一节在同一个工程上加一种能力，抄到最后手里是一个跑得起来的进程。

代码全部走便利 facade `kxed`。应用只声明 `kxed` 一个依赖（唯一例外是打开 `validate` feature 用 garde 的 derive 时：derive 展开固定引用 `::garde`，没有改路径的属性，要另外直接依赖同版本的 `garde`，见第 2 节），Tokio、axum、serde 和 metrics 都从 facade 取用：类型和宏用 `use kxed::prelude::*;`，prelude 之外的名字用 `kxed::` 前缀，例如 `kxed::serde_json::json!`、`kxed::axum::http::HeaderMap`；`StatusCode` 在 prelude 里。直接依赖 `kxed-core` 与 capability crate 的写法属于 plugin 作者，见 [`PLUGIN.md`](PLUGIN.md)。Task、Event、Resident 的类型在 `kxed::task`、`kxed::event`、`kxed::resident` 三个模块里按能力分组，facade 根把这三个模块整体再导出，所以 `kxed::TaskService` 与 `kxed::task::TaskService` 是同一个类型。本文与示例统一写根路径，例如 `kxed::TaskService`；模块路径只在 rustdoc 里按能力浏览时用，查某个方法返回哪种错误时先看对应模块的文档。这三个名字同时是属性宏 `#[kxed::task]`、`#[kxed::event]`、`#[kxed::resident]`：宏与模块在不同命名空间，`use kxed::task;` 会把两者一起引入，写 `#[task]` 与 `task::TaskService` 互不冲突。Task 存储的模块写 `kxed::task::storage`。

本文回答「怎么做」。能力边界、状态机与容量合同在 [`MODEL.md`](MODEL.md)、[`SPEC.md`](SPEC.md) 与 [`RESIDENT.md`](RESIDENT.md)，本文只引用，不重复。遇到不认识的术语查 [术语表](GLOSSARY.md)，开始前先读它开头列出的 10 条必读术语。

第 1 到第 12 节末尾都有可执行的验证命令。它们假设进程在另一个终端里用 `cargo run` 运行，`127.0.0.1:8080/tcp` 没有被别的程序占用。改完代码要重启进程再验证。预期输出里的 `<n>` 代表一个正整数，例如随运行时长增长的计数或进程 pid。验证结果与预期不一致时看第 13 节。

门禁的 `cargo xtask guide-check` 按本文重建工程，构建后照这些验证命令逐条运行，输出与本文写的预期输出逐行比对。代码块 info string 上的 `run`、`exec`、`input`、`output` 是给它读的标记，规则见 [CONTRIBUTING](../CONTRIBUTING.md)。

## 1. 起点

kxed 固定使用 Rust `1.98.1`。

```bash
cargo new chat-backend
cd chat-backend
```

`Cargo.toml` 只有一个依赖，完整内容是：

```toml
[package]
name = "chat-backend"
version = "0.1.0"
edition = "2021"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

`cargo new` 生成的是 `edition = "2024"`，这里改成 `2021`：kxed 仓库、全部示例以及 `guide-check` 重建的本教程工程都是 edition 2021，kxed 的属性宏在 edition 2024 应用里展开后能否编译没有验证记录，见 [已知问题](KNOWN-ISSUES.md#缺少验证证据)。

kxed 还没有发布到 crates.io，依赖写成 [README 快速开始](../README.md#快速开始) 里的 git 依赖。官方插件通过 feature 选入，写在 git 依赖上，例如 `kxed = { git = "https://github.com/StringKe/kxed.git", features = ["security", "session"] }`；全部官方插件的 feature 名与配置入口见 [官方插件总表](../plugins/README.md)。本教程只用 SQLite，不需要补丁表；换成 PostgreSQL 或 MySQL 的 feature 时要照抄 [依赖补丁](../README.md#依赖补丁)的 `[patch.crates-io]`，漏掉时编译报 `REQUIRES_KXED_PATCH_CRATES_IO_IN_ROOT_CARGO_TOML`。本教程到第 10 节才需要 `seaorm-sqlite`、`seaorm-migration` 与 `search` 三个 feature，第 11 节再加 `auth`，第 12 节再加 `multipart`、`static-files`、`i18n` 与 `http2`，都到对应那一节再加。

`src/main.rs`：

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

`App::new()` 是组合根。它自动装配 Task、Event、Resident 等内置能力和 HTTP、WebSocket 监听，应用不注册这些。`run()` 启动进程，等待 SIGINT 或 SIGTERM，然后走完整的逆序退出路径。零配置下 HTTP 监听 `127.0.0.1:8080`，改端口见第 7 节。`/healthz`、`/readyz` 和 `/metrics` 由框架保留，注册这三个路径会让启动失败。日志变量、`kxed::Result`、监听与 panic 策略这类进程级缺省行为集中在 [附录](#附录进程的缺省行为)，跑通前几节不需要读。

### 验证

```bash run
cargo run
```

另开一个终端：

```bash exec
curl --fail http://127.0.0.1:8080/
curl --fail --silent http://127.0.0.1:8080/healthz; echo
curl --fail --silent http://127.0.0.1:8080/readyz; echo
```

预期输出：

```text output
chat backend
ok
ready
```

## 2. HTTP 路由

handler 与 extractor 都是 axum 的：handler 用 axum extractor，返回任何 `IntoResponse`。kxed 额外给两件东西：`AppCtx` 取 typed state 与 typed config，`AppErr` 表达带状态码的错误。`AppCtx` 是 `FromRequestParts` extractor，可以出现在参数表的任何位置，只有消费 body 的 `Json` 必须放最后。本节先写两个 handler 跑通，路由表、中间件、`AppCtx` 与 `AppErr` 的完整写法放在验证之后的 [路由与错误参考](#路由与错误参考)。

新建 `src/web.rs`：

```rust
use kxed::prelude::*;

/// 应用自己的 typed 配置：`NAMESPACE` 认领 `chat` 这一段，`defaults` 给出全部
/// 默认值，`validate` 在读取该 section 时判定取值区间。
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

`Deserialize` 与 `Serialize` 来自 prelude。应用没有直接依赖 serde，prelude 的 derive 生成的代码经 facade 找到 serde，其余 `#[serde(..)]` 属性照常生效。

`src/main.rs` 顶部加模块声明，并把两条路由挂上去：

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

### 验证

```bash exec
curl --fail http://127.0.0.1:8080/config; echo
curl --fail -H 'content-type: application/json' -d '{"text":"one two"}' http://127.0.0.1:8080/echo; echo
TEXT=$(head -c 300 /dev/zero | tr '\0' x)
curl --silent --output /dev/null --write-out '%{http_code}\n' \
  -H 'content-type: application/json' -d "{\"text\":\"$TEXT\"}" http://127.0.0.1:8080/echo
```

预期输出：

```text output
{"environment":"local","max_text_bytes":256}
{"text":"one two","bytes":7}
400
```

### 路由与错误参考

路由表是 `kxed::Router`，不是 `axum::Router`：`App::routes` 把它以 `&mut` 交给闭包，方法返回 `&mut Router`，可以连写，但不能写 `Router::new().route(..)` 再按值传递。

| 要做的事 | `kxed::Router` 上的写法 |
|---|---|
| 注册路由 | `route(path, get(h))`，或简写 `get(path, h)`、`post(path, h)`；`route` 接受 axum 的 `MethodRouter` |
| WebSocket | `ws(path, handler)`，与 `App::ws` 相同 |
| tower 或 axum 中间件 | `map_axum(\|routes\| routes.layer(..))`，闭包拿到的是 `kxed::AxumRouter`（即 `axum::Router`），axum 的 `layer`、`route_layer`、`fallback` 都在它上面调用 |
| 挂一组子路由 | `nest_axum(prefix, axum_router)` |
| 合并现成的 axum 路由 | `merge_axum(axum_router)`，或在 `App` 上调用 `axum_router(axum_router)` |
| 未匹配时的响应 | `fallback(handler)` |

axum 的 `layer` 只包住调用时已经注册的路由，所以 `map_axum` 写在路由之后。facade 再导出了 `kxed::tower_http`，默认带 `trace`、`timeout`、`limit` 三组 layer，压缩与静态文件在 `compression`、`static-files` feature 后面。SSE、文件上传、静态文件、TLS 与 HTTP/2 的写法见第 12 节。下面的写法给业务路由的响应加 `Cache-Control: no-store`，并把一组 axum 路由挂到 `/admin` 下：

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

所有 handler（HTTP、WebSocket、业务 TCP、业务 UDP、Task、Event、Resident）与 `metrics_renderer` 都跑在同一批 Tokio worker 上，Fabric 的收发也在其中。future 每次 poll 内不得做阻塞 I/O、同步查库、长时间持锁或重 CPU 计算；这类工作交给 `PluginTasks::spawn_blocking`、`tokio::task::spawn_blocking`（`tokio::fs` 也建在它上面）或异步驱动。超时只能在 `.await` 处取消 future，抢占不了一次没有让出的 poll，阻塞的 handler 会让同一 worker 上的心跳、探针与其他连接一起变慢。两种 `spawn_blocking` 停机时的差别见 [附录](#附录进程的缺省行为)。

| `AppCtx` 方法 | 返回 | 用途 |
|---|---|---|
| `state::<T>()` | `Option<Arc<T>>` | 取 `App::provide` 或 Plugin 在 `start` 里经 `PluginRun::provide` 装进 `AppState` 的 typed state。框架自带的有 `kxed::ConfigRepository`、`kxed::TaskService` 与 `kxed::HttpDrainSignal` |
| `require_state::<T>()` | `Result<Arc<T>, AppErr>` | 缺失时 500、code `state_missing`，handler 直接 `?` |
| `config::<T>()` | `Result<Arc<T>, ConfigError>` | 解析一个 `ConfigSection`，缺省值来自 `T::defaults()`，解析结果按类型缓存 |
| `identity()` | `Option<Arc<Identity>>` | 当前路由 primary guard 的身份，没有认证 plugin 时恒为 `None` |
| `identity_for(guard)` | `Option<Arc<Identity>>` | 指定 guard 的身份，一次请求可同时带多个 guard 的身份 |
| `request_context()` | `Option<&RequestContext>` | request id、cancellation 与 request 级 state |

业务自己的 state 可以在组装时用 `App::new().provide(value)` 注入，handler 用 `ctx.require_state::<T>()?` 取回。需要启动、健康检查或停机收尾的资源（连接池、后台 service）由 Plugin 提供，写法见 [`PLUGIN.md`](PLUGIN.md) 第 1 节；本教程到第 10 节才写一个建表用的 Plugin。

| `AppErr` 构造 | HTTP 状态 |
|---|---|
| `AppErr::internal(detail)` | 500，响应体固定为 `internal error`；`detail` 只写 `error` 级日志 `handler internal error`（字段 `error`、`at` 为调用位置、`suppressed`），同一调用位置每 10 秒至多一条 |
| `AppErr::from(String)`、`AppErr::from(&str)` | 与 `internal` 相同，`?` 所在位置就是限频的调用位置 |
| `AppErr::new(status, m)` | 由 `status` 指定；要把 500 的文案发给客户端时写 `AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, m)` |
| `AppErr::bad_request(m)`、`not_found(m)`、`conflict(m)`、`unprocessable(m)` | 400、404、409、422，与 `AppErr::new(对应状态码, m)` 完全相同，不带 code，要 code 时再接 `with_code` |
| `AppErr::unauthorized()`、`AppErr::forbidden()` | 401 `unauthorized`、403 `forbidden`；`Authenticated<G>`、`ctx.grants()` 与 `require_*`、认证与授权 plugin 中间件的拒绝都用这两个，业务自己的「未登录」「无权限」也用它们。例外是 handler 直接调用认证 service 得到的 `AuthError::Unauthorized`，code 为 `auth_unauthorized`；Security 层的 CSRF 与 WebSocket Origin 403 只有状态码，不带 code |
| `AppErr::authentication_unavailable()`、`AppErr::authorization_unavailable()` | 503 `authentication_unavailable`、`authorization_unavailable`：认证存储或取角色权限的依赖故障，与未登录、无权限区分 |
| `AppErr::from(reject)` | `Reject::Busy`/`Closed`/`PeerDead` 为 503，`NoRoute` 为 404，`TooLarge` 为 413，`Encode` 为 500；code 依次为 `busy`、`closed`、`peer_dead`、`no_route`、`too_large`、`encode` |
| `AppErr::from(io_error)` | 500，响应体固定为 `internal error`，原文只写 `error` 级日志；同一 `ErrorKind` 全进程每 10 秒至多一条，字段 `suppressed` 是窗口内省略的条数 |
| `AppErr::from(config_error)` | 500，同上，按 `ConfigError` 变体限频；配置诊断含来源文件路径，handler 里 `ctx.config::<T>()?` 走这条 |
| `AppErr::from(task_error)` | Task 提交、状态、结果与 Cron 的错误，见第 4 节 |
| `AppErr::from(resident_error)` | Resident 调用错误，见第 6 节 |

| `AppErr` 方法 | 作用 |
|---|---|
| `with_code(code)` | 机器可读的错误码，只用 `[a-z0-9_]`，写进 JSON 响应的 `error` 字段 |
| `with_retry_after(duration)` | 写 `Retry-After` 响应头，按秒向上取整，至少 1 秒，任何状态码都输出 |
| `with_detail(key, value)` | JSON 响应里与 `error`、`message` 平铺的附加字段，同 key 再设置时覆盖；`error`、`message` 与 `fields` 是保留键，debug 构建传入保留键会 panic |
| `with_field_error(field, message)` | 字段级错误，JSON 响应里按字段聚合为 `"fields": {"<field>": ["<message>", ..]}`，同一字段可以调用多次 |
| `status()`、`code()`、`retry_after()`、`detail(key)`、`field_errors()` | 读回上面的值，`field_errors()` 按添加顺序返回 `(field, message)` |

响应体按是否带 code、detail 或字段错误分两种：

| 条件 | 响应 |
|---|---|
| 没有 code、detail 与字段错误 | `text/plain`，正文是 message 原文 |
| 有 code、detail 或字段错误 | `application/json` 平铺对象，例如 `{"error":"busy","message":"delivery capacity is exhausted"}`；没有 code 时不写 `error`，没有字段错误时不写 `fields` |
| 状态码 503 且没有调用 `with_retry_after` | 额外带 `Retry-After: 1` |
| 状态码 401 | 额外带 `WWW-Authenticate: Bearer realm="kxed"` |

`AppErr::new` 的 `m` 原样作为响应体发给客户端，调用方负责不放入路径、地址和内部错误文本；`AppErr::internal` 与 `String` 转换的文本不进响应体。`String` 作为 Resident 或 dispatch 的业务错误经 `?` 转成 `AppErr` 时，客户端同样只看到 `internal error`，要给客户端看的业务错误用带状态码的 `AppErr` 或自定义错误枚举。

框架自己产生的错误一律带 code，业务的 `AppErr` 可以不带 code，也可以自带，客户端据此区分两者。例外是固定响应体 `internal error` 的 500（`AppErr::internal`、`String`、io 与配置错误的转换）：它们不带 code，`CallFailure::code()` 返回 `app_error`。`AppErr` 实现 `From<Reject>`，所以 handler 里对返回 `Result<_, Reject>` 的框架调用可以直接写 `?`。prelude 与根路径 `kxed::StatusCode` 都导出 `StatusCode`，它与 `kxed::axum::http::StatusCode`、`kxed_core::StatusCode` 是同一个类型。

官方 plugin 的错误同样实现 `CallFailure` 与到 `AppErr` 的转换，handler 直接 `?`：`CacheError`、`SearchError`、`AuthError`、`PasswordVerifyError`、`AuthorizationError`、`CsrfError`、`ObjectStoreError`（存储不可用或超时 503 `object_store_unavailable`，对象不存在 404 `object_store_not_found`，其余 500 `object_store_error`，响应文本固定）。SeaORM 的 `DbErr` 与 tower-sessions 的 `session::Error` 是第三方类型，孤儿规则不允许直接实现到 `AppErr` 的转换。SeaORM 的结果在 `?` 前加 `.db()`，例如 `txn.commit().await.db()?`：`DbResultExt::db` 把 `DbErr` 转成 `DbError`，`?` 再转成 `AppErr` 或带 `From<DbError>` 的业务错误枚举；session 错误写 `.map_err(SessionError::from)?`（`kxed::plugins::seaorm::{DbError, DbResultExt}`、`kxed::plugins::session::SessionError`）。两者的响应文本固定，`DbErr` 与 session 错误原文可能带连接串、SQL 或会话内容，不进响应：

| 错误 | HTTP 状态与 code |
|---|---|
| 取不到连接、建连失败，或服务端以连接类错误拒绝（关停、空闲断开、只读节点） | 503 `database_unavailable` |
| 锁等待超时、死锁、序列化冲突、语句超时、资源耗尽、SQLite `BUSY`/`LOCKED` | 503 `database_busy` |
| 执行中断连（`io`、`tls`、`protocol`、`worker_crashed`），语句可能已生效 | 504 `database_connection_lost` |
| 唯一约束冲突、外键约束冲突 | 409 `database_duplicate`、`database_foreign_key` |
| `DbErr::RecordNotFound`、`DbErr::RecordNotUpdated` | 404 `database_not_found` |
| 其余 `DbErr` | 500 `database_error`，响应体 `internal error`，日志只写 `ErrorCause` 的 `kind` 与数据库错误码 |
| session 存储故障或超时 | 503 `session_unavailable` |
| session 记录编解码失败、值与读取类型不符 | 500 `session_invalid`，响应体 `internal error` |

503 的语句确定没有生效：事务里的 handler 返回错误时事务随之回滚。一个 handler 先提交了写入、再在后续语句上得到 503 时，原样重发会重复前一次写入，这种 handler 要自己改成非 503。`DbError::cause()` 返回同一份 `ErrorCause`，handler 需要按数据库错误码细分时用它。

请求体的结构校验交给 facade feature `validate`：handler 参数写 `kxed::extract::Valid<Json<T>>`（`Form`、`Query` 同理），`T` 上用 `kxed::garde` 的 derive 声明规则。校验失败返回 422，code 是 `validation_failed`，逐字段的文案在响应的 `fields` 里，同一批错误另在 `violations` 数组里带稳定的规则 code 与参数，例如 `{"field":"username","rule":"length_min","params":{"min":"3"},"message":".."}`，客户端按 `rule` 判断而不是比对文案。注册了第 12 节的 `I18nPlugin` 时，文案按请求协商的语言从 `validation-length-min` 这类 Fluent key 渲染，key 与参数约定见 [plugins/i18n 的校验文案](../plugins/i18n/README.md#校验文案)。garde 的 derive 展开引用 `::garde`，用它的应用要在 `Cargo.toml` 里直接依赖同版本的 `garde`（当前 0.23）。本教程手写校验，不打开这个 feature；完整写法见 [examples/http-features](../examples/http-features/README.md) 的 `POST /signup`。

### 自动化测试

上面的 curl 是手工验证。自动化测试用 facade 的 `testing` feature：在 `[dev-dependencies]` 里写 `kxed = { git = "https://github.com/StringKe/kxed.git", features = ["testing"] }`，然后用 `kxed::testing::TestApp` 在回环临时端口上启动整个 `App`。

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

| `TestApp` 方法 | 作用 |
|---|---|
| `start(app)` | 没有调用 `runtime_config` 时用 `RuntimeConfig::ephemeral()`：全部 listener 绑 `127.0.0.1:0`，Task 存储为内存 SQLite |
| `url(path)` | 完整 URL |
| `get(path)`、`post(path)`、`request(method, path)` | 返回 `reqwest::RequestBuilder`，`kxed::testing::reqwest` 是同一个 crate 的再导出 |
| `ws(path)`、`ws_with(path, headers)` | WebSocket 握手，返回 `TestWs`：`send_text`、`send_binary`、`recv_text`、`recv_binary`、`close`，接收等 5 秒；握手被拒时返回 `TestWsError::Rejected`，`.status()` 读状态码 |
| `tcp(name)`、`udp(name)` | 连到名为 `name` 的业务 TCP、UDP 监听，返回按默认分帧收发的 `TestTcp` 与 `TestUdp` |
| `shutdown()` | 走完整停机路径 |

HTTP 客户端不发 `Origin`，也不读代理环境变量；WebSocket 默认发同源 `Origin`，`ws_with` 的 `headers` 里给出的 `Origin` 覆盖它。注册了 SecurityPlugin 的应用里，带 Cookie 的写请求要显式加 `.header(ORIGIN, running.url(""))`，否则 CSRF 检查返回 403。同一测试进程同一时刻只运行一个 `App`，并行测试按顺序排队。

要测多进程行为时用 `kxed::testing::TestCluster`（只支持 Unix）：`TestCluster::builder(binary).nodes(3).start()` 用同一个 binary 起 3 个进程，全部监听绑 `127.0.0.1:0`，Task 存储共用一个 SQLite 文件，`expected_nodes` 取进程数。`node(i)` 返回该进程写出的地址文件，另有 `kill`、`stop`、`resume`、`restart` 与 `wait_live_nodes` 制造故障并等待成员收敛。`stop` 在 Linux 上避开节点持有共享 SQLite 写锁的瞬间再冻结，其他系统直接冻结，冻结落在写锁窗口时其余节点的 Task 写入会挂到 `resume`。

## 3. WebSocket

`App::ws(path, handler)` 在 HTTP listener 上注册一个 WebSocket 路由。handler 的签名是：

```text
Fn(Ws) -> Future<Output = Result<(), AppErr>> + Send + 'static
```

`Ws` 是这条连接的读写句柄。要在别的 task 里往这条连接写，clone `sink()` 带过去。连接固定在接入进程，不会为了多进程被转发。

同一路径上的非 upgrade GET 请求返回 `426 Upgrade Required`。没有配置 `server.websocket.bind` 时 WebSocket 走 HTTP 端口的 upgrade；配置之后已注册的 WebSocket 路由整体搬到那个专用 listener 上，HTTP 端口不再接受 upgrade。

| `Ws` 方法 | 说明 |
|---|---|
| `recv().await -> Result<Option<WsFrame>, AppErr>` | 读下一帧；`None` 表示对端已离开，坏帧返回 400 的 `Err`，细节见表后 |
| `WsFrame::json::<T>() -> Result<T, AppErr>` | 文本帧与二进制帧都按 JSON 解，失败是 400 |
| `send_text(impl Into<Utf8Bytes>) -> Result<(), Reject>` | 非阻塞试探，队列满返回 `Reject::Busy`；`String`、`&str` 与 Axum 的 `Utf8Bytes` 都可直接传入，不再重复 UTF-8 校验 |
| `send_bytes(Bytes) -> Result<(), Reject>` | 同上，二进制帧 |
| `send_text_wait(..).await -> Result<(), Reject>` | 唯一的等待型发送，等待窗口 1 秒并受连接终止收口 |
| `bind(Uid)` / `unbind()` | 把连接登记进 Presence，`push(uid, event)` 才找得到它 |
| `join(&str)` / `leave(&str)` | 进程内 topic 成员，`broadcast(topic, event)` 的投递面 |
| `close()` | 请求关闭连接 |
| `WsExt::send::<E: Event>(event)` | 把一个 typed Event 只发给这条连接 |
| `sink() -> &Arc<dyn ConnectionSink>` | 底层写入面，可 clone 后跨 task 持有 |
| `app() -> &AppCtx` | 进程的 `AppCtx`，取 plugin 提供的 state；`Ws` 也实现 `AsRef<AppCtx>`，可以直接调用 `submit`、`emit`、`resident`、`push` 与 `broadcast`，全部入口见第 9 节的[跨能力调用一览](#跨能力调用一览) |
| `identity()` | HTTP upgrade 请求上认证出的身份，没有认证 plugin 时为 `None` |

`recv` 的结束与错误：

- `None` 表示对端已离开：发 close 帧、不发 close 帧直接断开、RST、探活超时（`TimedOut`）或路由不可达。之后 handler 在下一个挂起点被取消，只能做同步收尾。
- 进程关停时 handler 直接被停止，不保证先看到 `None`。
- 断电或断网而没有发 FIN 的客户端按下文的连接存活上限断开，之后 `recv` 结束。
- Ping 与 Pong 由框架在后台应答并吞掉，handler 不在 `recv` 时也照常应答。前提是没有未取走的预读数据帧：收到数据帧后不再 `recv` 的 handler 不会应答其后的 Ping。
- 超限、协议违规与非法 UTF-8 返回 400 的 `Err`。handler 用 `?` 传出时框架只记 DEBUG 日志，5xx 才记 ERROR，分级表见 `docs/SPEC.md` 第 14 节。

框架已经提供首帧与读空闲期限，handler 不需要自己给 `recv` 套超时，期限与断开时机见本节末的 [连接存活](#连接存活)。

`ConnectionSink` 由 `kxed-core` 拥有，`Ws::sink()` 是它唯一的来源。只依赖 `kxed-core` 的 plugin 通过 `WsRoutes::ws(path, handler)` 注册 WebSocket，handler 签名同样是 `Fn(Ws)`，差别见 [`PLUGIN.md`](PLUGIN.md) 第 6 节。

`push(uid, event)` 与 `broadcast(topic, event)` 会跨进程定位目标连接，`send*` 只写当前这条连接。`broadcast` 不等远端，立即返回 `Result<(), BroadcastError>`：`Rejected(reject)` 表示没有任何连接或进程接纳这一帧，分类同内层 `Reject`；`PartiallyDelivered(reject)` 表示本机或其他进程的一部分成员已经收到、其余被拒（例如某条连接的发送队列满），已收到的不回滚，归 `Indeterminate`，转成 504、code `broadcast_partially_delivered`。broadcast 是尽力投递，handler 一般记日志后继续，不要用 `CallRetry` 或让客户端重发整个请求，否则已收到的连接会再收一次。`push` 要 `.await`，返回 `Result<(), PushError>`。多进程时已知 uid 所在进程就只把帧交给发往它的有界发送队列，不等确认，`Ok` 不代表远端连接或客户端已经收到；只有本进程还没有该 uid 路由的收敛期才向候选进程扇出，并最多等 1 秒确认。要确认送达的通知由客户端回执或改用持久的 Task、`emit_durable`。`PushError::Unconfirmed` 是收敛期等确认超时或断连，帧可能已经送达，调用方不能原样重发，否则用户可能收到两次；`Rejected` 表示确定没有送达：

```rust
ctx.push(Uid(Bytes::from("alice")), ChatPosted { .. }).await?;
```

业务 TCP 与业务 UDP 用具名监听注册：`App::tcp("game", TcpService::new(handler))` 的 handler 收到一条连接的 `Tcp`，`App::udp("game", UdpService::new(handler))` 的 handler 收到一个数据报的 `Udp`。两者都提供 `app()` 并实现 `AsRef<AppCtx>`；业务 TCP 没有认证层，身份由业务协议自己建立。`Udp` 的 `reply` 与 `reply_bytes` 只回复本数据报的来源，`bind(uid)` 只绑定本来源。UDP 来源地址可以伪造，所以来源尚未 `bind` 时，对它的回复累计不超过入站数据报字节数的 3 倍，超出返回 `Reject::TooLarge` 并计入 `kxed_udp_reply_reject_total{reason="amplification"}`；业务协议先认证再 `bind`，之后不受这个预算约束。分帧、监听配置与 UDP 合同见 [`SPEC.md`](SPEC.md) 第 6 节。

新建 `src/ws.rs`：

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

/// `#[event]` 生成 `Event` 实现与 codec 注册；改动字段形状要显式写
/// `#[event(version = N)]` 抬升版本，否则滚动升级期新旧进程互相拒收这类 Event。
#[event]
pub(crate) struct ChatPosted {
    room: String,
    user: String,
    text: String,
}

/// 第一帧是 join，之后每一帧是一条消息。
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

`src/main.rs` 加模块声明：

```rust
mod ws;
```

`App` 的构建链在 `.routes(...)` 之后、`.run()` 之前插入一段。`App` 的每个 builder 方法都返回 `Self`，插在链上任何位置都等价：

```rust
        .ws("/ws", ws::chat)
```

`ChatPosted` 不需要在 `App` 上注册。`#[event]` 与 `#[on]` 经 inventory 登记，`EventPlugin` 启动时统一校验二进制里的全部声明，codec 冲突、重复声明和版本不一致在启动前失败。

Event 发到 WebSocket 客户端时是一层固定信封：`{"kind":"<名字>","body":{<字段>}}`。`kind` 取 `#[event(name = "chat.posted")]` 写的名字，没写时取类型名，本例是 `ChatPosted`。整个 binary 里两个 Event 的 `kind` 相同会让启动失败，错误给出两条声明，给其中一条写 `name` 即可。广播会投递给该 topic 上的每一条连接，包括发消息的那一条自己。

`kind` 只是 WebSocket 上的名字。Event 跨进程投递时，信封按另一个名字声明 identity 匹配，缺省是 `<crate 名>::类型名`：改 Event 的类型名或 crate 名会改变 identity，滚动升级期间新旧进程互相丢弃这类 Event。给已上线的 Event 改名时，同时写 `name` 与 `identity` 固定旧值。四类声明的缺省名字见第 4 节的对照表。

本节只把 Event 直接广播给连接。用 `emit` 发布 Event、用 `#[on]` 订阅它的写法要用到第 6 节的房间，见第 6 节的 [Event 订阅](#event-订阅)。

### 验证

不需要额外工具的部分：

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/ws
```

预期输出：

```text output
426
```

完整往返需要一个 WebSocket 客户端，例如 `websocat`：

```bash exec
websocat ws://127.0.0.1:8080/ws
```

连上后逐行输入下面两行，每行回车发送一帧：

```text input
{"room":"lobby","user":"alice"}
{"text":"hello"}
```

预期收到两行：

```text output
joined lobby
{"kind":"ChatPosted","body":{"room":"lobby","user":"alice","text":"hello"}}
```

### 连接存活

框架提供的首帧与读空闲期限：

| 协议 | 条件 | 行为 | 配置与指标 |
|---|---|---|---|
| WebSocket | 连续 `server.websocket.read_idle_timeout`（默认 60 秒）没有任何入站帧，Pong 也算入站帧 | 关闭连接，`recv` 结束 | 服务端每 `min(15s, read_idle_timeout / 4)` 发一次 Ping，有出站流量时也照发；计入 `kxed_connection_read_timeout_total{protocol="websocket",reason="read_idle"}` |
| 业务 TCP | handler 在 `Tcp::recv` 等第一帧超过 `server.tcp.first_frame_timeout`（默认 10 秒） | 关闭连接，`recv` 返回 `None` | `kxed_connection_read_timeout_total{protocol="tcp",reason="first_frame"}` |
| 业务 TCP | handler 在 `Tcp::recv` 等后续数据超过 `server.tcp.read_idle_timeout`（默认 5 分钟） | 关闭连接，`recv` 返回 `None` | `reason="read_idle"`；只在 handler 等待 `recv` 时计时 |

除读空闲期限外，连接存活上限如下，handler 是否在 `recv` 都成立：

- 业务 TCP 对端静默消失且没有待确认出站数据：所有平台由 TCP keepalive 在约 60 秒内断开。
- WebSocket 对端静默消失：收不到 Pong，读空闲期限到期即断开，默认 60 秒，与平台无关。读泵只在 socket 上等待时计时，handler 收到数据帧后不再 `recv` 时读泵停在那一帧上，这时由下面的出站检查发现对端离开。
- handler 只推送、不再 `recv` 时，对端离开由出站 writer 发现：WebSocket 的定时 Ping 在对端已关闭或 close 握手已完成时写失败，约 30 秒内断开；业务 TCP 的 writer 空闲满 15 秒就读取 socket 上待取的错误（RST 或 keepalive 超时），在错误出现后 15 秒内断开。
- `Tcp::recv` 读到 FIN 即结束连接，此后产生的回复被丢弃。协议需要「客户端发完请求再等回复」时，客户端不能先 `shutdown(Write)`。
- 半关闭只对从不 `recv` 的只推送 handler 存在：客户端正常关闭（FIN）后，连接仍占着连接槽。handler 继续推送时，客户端的 RST 让下一次写或空闲检查结束连接；一直不推送时，Linux 客户端约 75 到 90 秒后断开（`tcp_fin_timeout` 默认 60 秒，加 keepalive 探测与最多 15 秒空闲检查）。
- 客户端只 `shutdown(Write)` 而仍在读取时属于正常半关闭，连接一直保留。
- 框架写 socket 时 60 秒内写不进去（对端消失或不再读取）：所有平台都关闭连接，仍在线但长期不读的客户端同样会被断开。
- 数据已写进内核发送缓冲区但对端不再确认：Linux 与 Android 由 `TCP_USER_TIMEOUT` 在 60 秒内断开；其他平台（包括 macOS）要等下一次写触发上一条，或等内核重传超时放弃，通常是数分钟级。

## 4. 后台任务

Task 是 kxed 唯一的后台工作模型：立即执行、定时执行、延时执行、周期执行和分布式计算都走它。声明用 `#[task]`，落在一个非泛型 struct 上。

**声明即注册**。`#[task]` 生成 `TaskSpec` 实现，并把一条 `TaskDeclaration` 提交进 inventory；`TaskPlugin` 启动时把 inventory 里的全部声明注册进 `TaskService`。`App` 上没有、也不需要 Task 注册调用。

加入第一个 Task 声明之后，`cargo run` 会在工作目录生成默认的 Task 存储文件 `kxed-tasks.sqlite` 及其 `-wal`、`-shm` 文件，把 `kxed-tasks.sqlite*` 加进 `.gitignore`。没有任何 Task 声明的应用不打开 Task 存储。

全部参数都可以省略，最简写法是 `#[task] struct SendEmail { .. }`，它是一个输出 `()`、错误为 `AppErr` 的 normal Task。

下面的 `/digest` 提交一个 Task 后等结果，把结果直接写进响应。新建 `src/jobs.rs`：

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

`src/main.rs` 加模块声明：

```rust
mod jobs;
```

路由闭包补上一条：

```rust
        .routes(|router| {
            router
                .route("/", get(index))
                .route("/config", get(web::show_config))
                .route("/echo", post(web::echo))
                .route("/digest", post(jobs::digest));
        })
```

本例使用默认持久 assembly，提交成功表示数据库已确认接纳，不表示 handler 已完成。通过 `tasks.storage.url` 和 `tasks.storage.namespace` 指定数据源，共享工作队列的实例使用相同配置；默认使用进程工作目录中的 SQLite 文件，不按进程数量切换后端。Normal、Map、MapReduce、延时和 Cron 使用同一套 API，重启可恢复未完成任务、图状态与计划游标，见 [Task 存储协议](../capabilities/task/STORAGE.md)。业务副作用仍需稳定业务键保证幂等。

### 验证

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"one two three"}' http://127.0.0.1:8080/digest; echo
```

预期输出：

```text output
{"words":3}
```

本节其余部分是 Task 的参考：声明参数与跨进程名字、提交方式与结果、重试、错误码、死信与队列、发信和一次性管理命令，用到时再查。

### 声明参数与跨进程名字

| 参数 | 取值 | 省略时 |
|---|---|---|
| `mode` | `"normal"`、`"map"`、`"map_reduce"` | 没有 `child` 为 `normal`；只有 `child` 为 `map`；`child` 与 `output` 都有为 `map_reduce` |
| `error` | 错误类型，需 `Serialize + DeserializeOwned + Send + Sync`；写了 `retry = "at_least_once"` 时还需实现 `CallFailure`（`AppErr` 或 `#[derive(kxed::CallFailure)]`），否则编译失败 | `AppErr` |
| `output` | 输出类型，`map` 模式禁止，固定为 `MapReport` | `normal` 为 `()`；`map_reduce` 必填 |
| `child` | child Task 类型，`map` 与 `map_reduce` 用 | 无 |
| `max_input`、`max_result` | usize，输入与结果编码后的字节上限 | `kxed::limits::DEFAULT_TASK_INPUT_BYTES` 与 `kxed::limits::DEFAULT_TASK_RESULT_BYTES`，都是 16 KiB |
| `identity` | 1..=256 字节的 ASCII 可见字符，不含空白 | `<crate 名>::类型名` |
| `aliases` | 旧 identity 列表，例如 `aliases = ["chat_backend::Digest"]` | 无 |
| `version` | u32 | `1`，改动 payload 形状要显式抬升 |
| `dead_letter` | 无值标志，只接受 normal 模式，需要持久存储 | 不进死信 |
| `priority` | `"high"`、`"normal"`、`"low"` | `"normal"` |
| `queue` | 1..=64 字节的 ASCII 字母、数字、`-`、`_` 或 `.`，只接受 normal 模式，必须在 `tasks.queues` 里配置 | `default` |
| `retry` | `"at_least_once"` 或 `"none"`，没有调用 `with_retry` 的提交与 Cron occurrence 用它，见下文[重试与错误分类](#重试与错误分类) | `"none"`，不重试 |

省略参数与显式写出缺省值得到同一个形状指纹。`dead_letter`、`priority`、`queue` 与 `retry` 不进入形状指纹。`#[task]` 自动补 serde derive，不需要手写 `#[derive(Serialize, Deserialize)]`。

`identity` 是持久记录认领 Task 的依据。缺省值取 crate 名（`CARGO_CRATE_NAME`）加类型名，把类型移到同一 crate 的别的 module 不改变它；改 crate 名或类型名会改变它，已经落库的旧记录就找不到 handler 了。同一 package 的 lib、bin 与集成测试是不同的 crate 名，所以已上线的持久 Task 仍建议写显式 `identity`。同一 crate 不同 module 里同名的两个声明启动失败，错误写出两处声明位置，给其中一条写显式 `identity` 即可。宏还会按字段形状算出一个指纹，多进程间形状不同的 Task 不会被派给对方执行。

改类型名或 crate 名时把旧 identity 写进 `aliases`：旧 identity 的未结束记录由新声明领取执行，别名必须与新声明同 `version`。两条声明认领同一个别名，或别名等于自己的 identity，都在启动前报错。`TaskPlugin` 启动时普查一次存储，没有声明或别名认领的未结束记录逐组写 warn，条数写进 gauge `kxed_task_unregistered_identity_records`，不拒绝启动。

wire 上按 identity 派生的 64 位键区分 Task、dispatch 与 Resident 消息，宏不再接受 `kind`。两条声明的键相同时启动失败，错误给出两处声明位置，给其中一条写显式 `identity` 即可。

各类声明的跨进程名字与缺省值：

| 声明 | 跨进程名字 | 缺省值 | 改类型名的后果 |
|---|---|---|---|
| `#[task]` | `identity` | `<crate 名>::类型名` | 旧的未结束持久记录不再被认领，用 `aliases` 接回 |
| `#[dispatch]` | `identity` | `<crate 名>::函数名` | 滚动升级期间新旧进程互相拒绝 |
| `#[event]` | `identity`，另有 WebSocket 信封名 `name` | identity 同上；`name` 取类型名 | 新旧进程互相丢弃这类 Event；`name` 变化时客户端看到新的 `kind` |
| `#[resident]` | `namespace` | 类型名 | 换 namespace 等于换一类实体，用 `namespace = "旧名"` 固定 |
| `#[handles]` | 消息名 | 消息类型名的最后一段 | 等于换一种消息，旧 owner 按 `NotRegistered` 拒绝 |
| `#[on(E, durable)]` | 持久身份 `identity` | `<crate 名>::函数名` | 旧投递记录找不到订阅者，退避重试用尽后进死信；用 `aliases` 接回，再 `requeue_dead` |

上线前用新旧两个 binary 各跑一次 `KXED_CONFIG_CHECK=1`，对比报告的 `identity:` 段，上表六种声明都在里面，Resident 是 `resident <namespace>` 行，消息是 `message <namespace>/<消息名>` 行，durable 订阅者是 `durable <持久身份>` 行。消失或改名的 Task 行与 durable 行是旧持久记录会找不到 handler 的声明，用 `aliases` 接回；Resident 与消息行变了就按上表最后一列处理。

durable 订阅者的缺省持久身份与 `#[task]` 同口径，搬到同一 crate 的别的 module 不改变它；同一 crate 不同 module 里同名的两个 durable 订阅者启动失败，错误写出两处声明路径，给其中一个写 `identity` 即可。改函数名或 crate 名按三步走：先给它写 `identity = ".."` 固定持久身份，再把预检里旧的 `durable` 行名字写进 `aliases`，上线后用 `requeue_dead` 重放改名期间进了死信的投递。下例把 `on_paid` 改名为 `send_receipt`，旧缺省身份 `chat_backend::on_paid` 写进 `aliases`：

<!-- 不编译：只示意属性写法，OrderPaid 与 durable 订阅者的完整写法见 examples/mailer 的 src/paid.rs -->
```rust,ignore
#[on(OrderPaid, durable, identity = "billing.on_paid", aliases = ["chat_backend::on_paid"])]
async fn send_receipt(ctx: &AppCtx, event: OrderPaid) -> Result<(), AppErr> { .. }
```

只加 `identity`、函数名与 crate 名都不变时不必写 `aliases`：按原缺省身份 `<crate 名>::函数名` 写下的在途记录与更早按声明处路径 `module_path::函数名` 写下的记录都能找回。例外是同一 crate 里另有一个同名函数也写了 `identity`，这时缺省身份归属不明，两边都不接回，要把它写进其中一个的 `aliases`。

`ctx.identity()` 返回的 `Identity` 是认证身份，与这里的声明 identity 无关。

### 提交方式与结果

提交从任何上下文发起，入口是 prelude 匿名引入的扩展 trait `AppCtxTasks`（方法直接可用，具名路径 `kxed::AppCtxTasks`）：

| 方法 | 触发 | 返回 |
|---|---|---|
| `ctx.submit(task, options)` | 立即 | `Result<TaskHandle<T>, TaskSubmitError>` |
| `ctx.submit_at(task, when, options)` | 绝对时间 `SystemTime` | 同上 |
| `ctx.submit_after(task, delay, options)` | 相对延时 `Duration`，`Duration::ZERO` 是错误 | 同上 |
| `ctx.schedule_cron(task, schedule, options)` | 周期 | `Result<CronHandle<T>, CronScheduleError>` |
| `ctx.submit_in(&conn, task, trigger, options)` | 在调用方的 sea-orm 连接或事务里接纳；经 facade `kxed` 使用时总可用，直接依赖 `kxed-task` 时要开任一 SQL 存储 feature（`storage-sqlite`、`storage-postgres` 或 `storage-mysql`） | 同 `submit` |

`use kxed::prelude::*` 之后，`AppCtx`、`Ws`、`Tcp`、`Udp`、`ResidentCtx` 与 Task 的三种上下文 `TaskCtx`、`MapCtx`、`ReduceCtx` 都能直接调用 `submit`、`submit_at`、`submit_after`、`schedule_cron`、`emit`、`resident`、`push` 与 `broadcast`。例外是缺省的每进程订阅 `#[on(E)]`：在它里面调用 `submit`、`submit_at`、`submit_after` 与 `schedule_cron` 返回 `ForbiddenOrigin`（500 `task_forbidden_origin`）；`#[on(E, once)]` 与 `#[on(E, durable)]` 不受限，见第 6 节的 [Event 订阅](#event-订阅)。Task 上下文按引用传给 handler，例如 Task 里发布一个 Event：

```rust
impl NormalTask for Heartbeat {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        ctx.emit(HeartbeatBeat { origin: format!("{:?}", ctx.origin()) })?;
        Ok(())
    }
}
```

测试里用 `Running::app()` 取 `&AppCtx`，要所有权时再 `.clone()`。`MapCtx` 产出 child 用 `emit_child(key, child)` 与 `emit_children`，`emit` 始终是发布 Event。prelude 以匿名方式引入这几个扩展 trait，具名路径 `kxed::AppCtxTasks` 等仍可用。进程没有安装 `TaskPlugin`、启动屏障之前或 drain 之后，提交返回 `TaskSubmitError::Closed`。

Task handler 通过 `ctx.require_state::<YourService>()?` 读取业务 plugin 提供的服务，与 HTTP handler 同一写法，`ResidentCtx` 也一样，通过 `ctx.app().config::<YourConfig>()` 读取 typed config，Map 与 Reduce 同样。这些依赖来自实际执行进程：增加实例后，每个实例使用自己的连接池和 service，业务 handler 无需改写。Task 不继承 HTTP request 或授权 identity；租户、账户等业务标识放入任务输入，并由 handler 校验和使用。审计操作者会随任务传递：在 HTTP handler 里提交的 Task 以提交者身份执行，handler 内的 `current_actor()` 与 `ctx.actor()` 都是提交者，审计列据此记录；Cron occurrence 以 `cron` 执行，没有操作者作用域的提交以 `system` 执行。`otel` 构建下 Task 记录还带着提交时的 trace 上下文，执行端的 `task.run` span 与提交请求同属一个 trace。

`submit` 系列方法都把 options 作为必填参数，读调用点就能看出这次提交带不带幂等键、重试与时限，提交没有简写版本。没有要改的选项时写 `TaskOptions::default()`，结果上限跟随该 Task 声明的 `max_result`，不必在调用点重复这个数字。只有这次提交要把结果上限收得比声明更紧时才追加 `with_max_result(bytes)`，参数不得小于 `64`，也不得大于声明的 `max_result`，越界在提交时返回 `TaskOptionsError`。其余可选项同样用链式方法追加：`with_timeout`、`with_deadline`（两者互斥）、`with_retry`、`with_idempotency_key`、`with_cancellation`、`with_affinity`、`with_priority`。

`TaskHandle<T>` 有四个方法：`id()` 返回 opaque `TaskId`，`status().await` 返回 `TaskStatus`，`result().await` 等到终态并返回 `Arc<TaskOutcome<T::Output, T::Error>>`，`cancel().await` 请求取消。Drop 一个 handle 不取消 Task。

| `TaskStatus` | 含义 |
|---|---|
| `Scheduled`、`Queued`、`Running`、`Mapping`、`WaitingChildren`、`Reducing` | 非终态 |
| `Succeeded`、`Failed`、`Cancelled`、`DeadlineExceeded`、`Lost`、`Dead` | 终态，`is_terminal()` 为真 |

`TaskOutcome` 的变体与终态对应：`Succeeded(O)`、`Failed(TaskFailure<E>)`、`Cancelled`、`DeadlineExceeded`、`Lost`。`Dead` 是 `dead_letter` 声明的失败终态，`TaskHandle::status()` 读到 `Dead`，结果仍是 `TaskOutcome::Failed`。`TaskFailure::Business(E)` 是 handler 自己返回的 `Err`，其余变体是超时、panic、编解码、结果超限、重试耗尽、确定未执行（`NotExecuted`）、结果未知（`Indeterminate`）、记录无法读取（`Unreadable`）和无可用 executor。`TaskFailure::business_error()` 从 `Business`、`Map`、`Reduce` 与 `RetryExhausted` 里取出业务错误。

### 重试与错误分类

先按要什么选写法：

| 想要 | 写法 |
|---|---|
| 失败就结束，不重试 | 什么都不写，缺省就是这样 |
| 业务错误与 500 也重试，用尽后留给人工处理（发信、调外部接口） | 声明 `#[task(dead_letter, retry = "at_least_once")]`，每次提交带 `with_idempotency_key`；错误类型用缺省的 `AppErr` 或 `#[derive(kxed::CallFailure)]` 的枚举（其他类型编译失败），4xx 与 `Settled` 的错误不重试，直接进死信 |
| 只重试确定没执行过的 attempt，或自定次数与间隔 | 提交时 `with_retry(RetryPolicy::fixed(..))` 或 `exponential(..)`，再按需 `with_retryable_failures(&[..])` |

下面是这几样东西的细节，各个分类名字的完整对照在 [术语表的失败分类](GLOSSARY.md#失败分类)。

默认不重试。`#[task(retry = "at_least_once")]` 把 `RetryPolicy::at_least_once()` 设为这个 Task 的缺省策略：10 次 attempt、500ms 起的指数退避，选入 `RetryableFailure::AT_LEAST_ONCE`，与 durable 订阅同一预设。没有调用 `with_retry` 的提交与 Cron occurrence 用声明的策略，`with_retry` 覆盖它，传 `RetryPolicy::none()` 即关闭。Map 与 MapReduce 的 child 沿用 root 生效的重试策略，不读 child 类型声明的 `retry`。`RetryPolicy::fixed(max_attempts, backoff)` 与 `RetryPolicy::exponential(max_attempts, initial)` 默认只重试确定没有运行过 handler 的 attempt，可能已经产生副作用的类别要用 `with_retryable_failures(&[..])` 显式选入，传入的集合整体替换默认集合。`exponential` 第 n 次重试前等 `initial × 2^(n-1)`，封顶 1 小时；两种策略都再叠加最多 25% 的抖动。`RetryPolicy` 的构造方法与 `TaskOptions` 的 `with_*` 一样直接返回值，越界的次数、退避与单次时限都在 `validate` 与提交时以 `TaskOptionsError` 报出。

| `RetryableFailure` | 含义 | `fixed` 与 `exponential` 默认 |
|---|---|---|
| `NotExecuted` | 亲和目标拒绝、停机或请求未送达，handler 确定没运行 | 重试 |
| `Indeterminate` | 请求已交给远端但结果未知，handler 可能已运行 | 不重试 |
| `AttemptTimeout` | 本机 attempt 期限到期，handler 可能已产生副作用 | 不重试 |
| `Business` | handler 返回 `Err(E)` | 不重试 |
| `Panic` | handler panic | 不重试 |
| `Codec` | 输入或结果编解码失败 | 不重试 |

选入 `NotExecuted` 以外任一类别且 `max_attempts > 1` 时，必须同时给 `with_idempotency_key`，否则 `TaskOptions` 校验失败；策略写在声明上时同样如此，提交返回 `RetryRequiresIdempotency`。选入 `Business` 后，哪些业务错误重试由 `NormalTask::should_retry(&error)` 决定，返回 `false` 表示永久失败，结局是 `TaskFailure::Business` 而不是 `RetryExhausted`。默认实现与 [durable 订阅](#event-订阅)调用同一个判定 `CallFailure::retry_class()`：缺省的 `AppErr` 与 `#[derive(CallFailure)]` 的错误枚举里，`Settled`（4xx、业务拒绝）不重试，503、502、504、带重试分类的框架错误和没有记录分类的 500（`AppErr::internal`，包括 `transparent` 变体里包着的）重试；声明 `retry = "at_least_once"` 的 Task 与 durable 订阅一样要求错误类型实现 `CallFailure`，否则编译失败；只在提交点用 `with_retry` 选入 `Business` 时宏看不到策略，没有实现 `CallFailure` 的错误类型一律重试，所以 Task 要区分拒绝与瞬时故障时给错误加 `#[derive(kxed::CallFailure)]`。要换判定就覆写 `should_retry`，其余情况交回 `error.retry_class() != FailureClass::Settled`；`class()`、`retry_class()` 与 `may_have_executed()` 各自回答什么，两道闸门与同名变体的对照见 [术语表的失败分类](GLOSSARY.md#失败分类)。

### 提交与读取结果的错误

提交（`submit` 等）、`status()`、`result()`、`cancel()` 与 `TaskService::lookup` 的错误都实现了到 `AppErr` 的转换，handler 里直接写 `?`。状态码按「重试会不会重复执行」划分，规则与其他能力共用，汇总见第 9 节末的「跨能力调用一览」：

| 状态码 | code | 含义 |
|---|---|---|
| 503，带 `Retry-After: 1` | `task_closed`、`task_no_executor`、`task_admission_timeout`、`task_results_full`、`task_storage_unavailable`、`task_storage_overloaded`、`task_owner_unavailable` | 确定没有写入或没有执行，客户端可以退避重试 |
| 504 | `commit_unknown`，响应多一个 `task_id`（Cron 为 `schedule_id`） | 存储提交结局未知，Task 可能已经接纳。客户端按 `task_id` 查询，不要直接重提交 |
| 504 | `task_timeout` | 控制操作超时，操作可能已生效 |
| 413 | `task_too_large` | 输入或声明的结果超过配置上限 |
| 400 | `task_invalid_trigger`、`task_invalid_page`、`task_invalid_key`、`task_invalid_idempotency_key`、`task_invalid_affinity_key`、`task_invalid_deadline`、`task_invalid_id` | 请求给出的触发时间、分页参数、key、幂等键、亲和 key、截止时刻或 id 文本非法；`IdempotencyKey::new`、`CronSchedule::parse`、`TaskId::from_str` 等在 handler 里直接 `?` |
| 409 | `task_idempotency_conflict`、`task_cancelled` | 幂等键已被内容不同的提交占用，或提交前已被取消 |
| 404 | `task_not_found` | id 从未存在、记录已回收，或类型、版本与声明不符 |
| 410 | `task_result_expired` | 终态结果已超过 `tasks.results.ttl`，记录仍在宽限期内 |
| 500 | `task_internal` | 存储损坏、编解码与代码里写死的配置违规等内部错误，响应体固定为 `internal error`，原文只写日志 |
| 500 | `task_forbidden_origin` | 在每进程订阅 `#[on(E)]` 里提交 Task 或建 Cron 计划，改到 `#[on(E, once)]`、`#[on(E, durable)]` 或发出 Event 的一侧 |

要让客户端安全重试提交，从请求里取一个稳定的幂等键（例如 `Idempotency-Key` 请求头）放进 `with_idempotency_key`；同一键的重复提交拿回同一个 `TaskId`。

`status()` 不阻塞，返回当前状态的快照；`result()` 一直等到终态才返回。提交之后立刻调 `status()` 通常拿到 `Queued` 或 `Running`，用 `TaskStatus::is_terminal()` 判断是否已经结束。要让 HTTP 请求立即返回、调用方稍后再来查，就把 `handle.id()` 交给调用方，之后在 `TaskService` 上调 `lookup::<T>(id)` 重新拿回一个 typed handle。

### 死信、优先级与队列

失败后要人工处理的 Task 声明 `dead_letter`。重试用尽、不可重试的业务错误、panic、attempt 超时、编解码失败与接管用尽丢失都让它进入 `Dead`，按 `tasks.dead_letter_retention`（默认 `7d`）保留；`Cancelled` 与 `DeadlineExceeded` 不进入死信。运维入口在 `TaskService` 上：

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

`dead_letters` 按死信时刻分页，`identity` 可过滤某一类声明，`limit` 取 1..=256（默认 64），`next` 是下一页的游标。`requeue_dead(id)` 原子地删除死信，用同一声明、输入、幂等键与优先级接纳一个新 `TaskId`，attempt 从 0 开始，不带原来的截止时刻；旧 id 之后读作不存在。`purge_dead(ids)` 让至多 256 条死信立即过期，由终态回收删除。内存模式没有死信，`dead_letter` 声明在内存模式下注册失败。把这三个方法包成受 token 保护的运维 HTTP 路由的完整写法，见 [task-queues 示例](../examples/task-queues/README.md)。

积压用 `TaskService::backlog()` 统计：按声明（identity 与 version）与状态给出共享存储里未结束的记录数，各进程读到同一结论；整次统计受 `tasks.storage.startup_timeout` 约束，超时返回 `TaskControlError::Timeout`，内存模式返回空列表。`kxed_task_*` 指标只反映本进程，看集群积压用它。task-queues 示例的运维路由也包含这个接口。

优先级用 `#[task(priority = "high")]` 声明，单次提交用 `TaskOptions::default().with_priority(kxed::TaskPriority::Low)` 覆盖，覆盖值不进入幂等指纹。同一队列内先领取、先执行高优先级，同级按到期时刻；持续的高优先级流量会让低优先级一直等待，需要隔离时用队列。Cron occurrence 用声明的优先级，`schedule_cron` 的 options 给出不同优先级时返回 `TaskOptionsError::CronPriority`。

队列把一类 Task 的并发与其他 Task 隔开，例如报表导出不应占满全部执行槽：

```toml
[queues.reports]
concurrency = 2
```

这段写在 `config/tasks.toml`，声明处写 `#[task(queue = "reports")]`。同队列的 Task 在每个进程（含入站的远端执行）同时运行不超过 `concurrency` 个，名额用尽时其他队列照常执行。`consume = false` 的进程不从存储领取这个队列，本机提交仍受它的并发约束。环境变量写法是 `KXED__TASKS__QUEUES__REPORTS__CONCURRENCY=2`，队列名在环境变量里写小写。声明了未配置的队列时 `TaskPlugin` 在注册阶段拒绝启动。

### 发送事务邮件

框架不带邮件客户端，回执与通知类邮件由应用用成熟的 SMTP 库（例如 lettre）或邮件服务 SDK 发送，范围见 [SPEC 第 1.1 节](SPEC.md#11-能力边界)。发信首选写在 `#[on(E, durable)]` 订阅里：durable 订阅本身是一条持久 Task，自带指数退避重试（10 次、起始 500ms）并选入 `Business`，失败按 `retry_class()` 分流，用尽或不可重试时进死信。SMTP 的 4xx 回复表示服务器没有收下，返回 503（`NotExecuted`），按退避重试；连接或读写中断时邮件可能已被收下，返回 502 `mail_interrupted`（`Indeterminate`），同样按退避重试，由固定的 `Message-ID` 让收件端识别重复；地址非法或服务器永久拒收（5xx 回复）返回 4xx，判为 `Settled` 直接进死信，不再重发。发信客户端在 main 里建好，用 `App::provide(mailer)` 放进 AppState。可编译的完整写法在 [mailer 示例](../examples/mailer/README.md)：`src/mail.rs` 的 `send_receipt` 用 lettre 0.11 发出回执并按上面的规则把 SMTP 结果转成 `AppErr`，`src/tests.rs` 用一个最小 SMTP 服务端验证接受、永久拒收、4xx 临时拒收与 DATA 之后断开四种结局。本教程工程不引入 lettre。

用 durable 订阅发信时，`#[on(OrderPaid, durable)]` 的 handler 从 `ctx` 取出 mailer 后直接调用 `send_receipt`，发布方用 `emit_durable` 发出 `OrderPaid`；订阅与 `emit_durable` 的规则见第 6 节的 [Event 订阅](#event-订阅)，完整代码在 mailer 示例的 `src/paid.rs`。发布方要在 `CommitUnknown` 之后安全重发时改用 `emit_durable_with_key(IdempotencyKey::new(format!("order:{customer}:{order_id}"))?, OrderPaid { .. })`，同一用户对同一订单重发不会多投递。至少一次意味着 SMTP 已经收下、确认却在途中丢失时会再发一次；SMTP 本身没有幂等键，用 `ctx.durable_delivery_key()` 拼出固定的 `Message-ID`，收件端能识别重复。不能接受重复时，在业务库里按订单号记下已发送，发信前先查；邮件服务 API 支持幂等键时传订单号。mailer 示例的 `src/paid.rs` 就是这种写法，`POST /orders/{order}/paid` 发布事件，测试验证回执经订阅发出且 `Message-ID` 来自投递键。

发信也可以写成 Normal Task，但 Normal Task 默认不重试、不进死信：SMTP 一次 503 就结算为 `Failed(Business)`，邮件不再发出。要得到与 durable 订阅相同的结局，在声明上写 `#[task(dead_letter, retry = "at_least_once")]`：`at_least_once` 与 durable 投递是同一个预设（10 次、500ms 起的指数退避，选入 `NotExecuted`、`Indeterminate`、`AttemptTimeout`、`Business` 与 `Panic`，只有 `Codec` 不重试），框架新增类别时两边一起更新。它选入了可能已运行的类别，每个提交点都要带 `with_idempotency_key`，否则提交返回 `RetryRequiresIdempotency`。改在提交点用 `with_retryable_failures` 只选一部分时，少了 `Indeterminate`，N>1 下交给其他进程执行、结果未知的 attempt 直接结算为 `Failed(Indeterminate)`；少了 `Panic`，handler panic 一次就结束，两种情况 durable 订阅都会退避重发。`run` 调用同一个 `send_receipt`，返回 503 与 502 的错误按 `retry_class()` 重试，4xx 首次即进死信。mailer 示例的 `POST /orders/{order}/receipt` 是这种对照写法：`SendReceipt` 声明 `dead_letter` 与 `retry = "at_least_once"`，`queue_receipt` 只给幂等键，以 JWT subject 加订单号作键。两条路径的收件人都取自 JWT 的 `email` claim，不来自请求体，否则任何客户端都能让服务向任意地址发信。

### 一次性管理命令

迁移、seed、死信重放和手动提交 Task 这类命令与服务进程共用同一份配置和同一个 Task 存储，但不能像服务进程那样领取 Task、扫描 Cron、承载 Resident 或加入集群。在 main 里按命令行参数分支，命令分支调用 `App::run_command(loader, command)`：

<!-- 不编译：main 的分支写法，命令体由应用定义 -->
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

可编译、带测试的完整写法在 [plugin-stack 示例的管理命令](../examples/plugin-stack/README.md#管理命令)：`compose()` 给出服务进程与命令共用的路由与 plugin 组合，`touch-note <id>` 经 `run_command` 提交一次 Task 后退出；上面 `replay-dead-letters` 的命令体是 [task-queues 示例](../examples/task-queues/README.md#运行) `src/command.rs` 里的 `async fn replay_dead_letters(ctx: AppCtx) -> kxed::Result<Vec<TaskId>>`，先分页列完死信再逐条 `requeue_dead`。

`run_command` 在 `loader` 之上改写这些键再启动：`tasks.execution.enabled`、`tasks.scheduling.enabled`、`residents.hosting.enabled`、`server.public.enabled` 为 `false`；`fabric.seeds` 置空，`fabric.placement.expected_nodes` 与 `quorum` 为 1；Fabric 与 HTTP 绑定 `127.0.0.1:0`；不开运维端口，不写 `server.addr_file`。`App::cron` 的声明在命令进程里不排程，`App::http_bind`、`ws_bind`、`management_bind` 被忽略。`command` 收到 `AppCtx`，从中取 `TaskService` 等运行期 state；它返回后入口停机，命令失败时先停机再返回命令的错误。命令进程提交的 Task 与排下的 Cron 写进共享存储，由服务进程执行。

`run_command` 自己加载配置，所以命令分支的 `App` 不调用 `runtime_config`。服务进程在 main 里读过的应用 section，命令分支没有读，要用 `kxed::config_section!(AppConfig)` 登记，否则 `config.strict` 下启动报未认领的 namespace。`KXED_CONFIG_CHECK=1` 时它只按改写后的配置打印预检报告并退出，不执行命令：通过以 0 退出，配置加载失败或检查不通过以 78 退出。应用注册的 plugin 照常启动，带后台工作的 plugin（例如 Search 的同步 relay）由应用决定是否在命令分支里注册。

## 5. Cron

Cron 是 Task 的第四种 trigger，不是另一套机制：每个到期的 occurrence 创建一个新的 Task instance，走与 `submit` 完全相同的执行、重试和结果路径。

`CronSchedule::parse` 接受 5、6 或 7 个字段。5 字段是 `分 时 日 月 周`，6 字段在最前面多一个秒，7 字段在最后多一个年。`"0/5 * * * * *"` 是每 5 秒一次。

5 字段的星期沿用 crontab 编号：0 与 7 是周日，1 是周一，所以 `"0 9 * * 1-5"` 是工作日 UTC 9 点。按本地时间排程时在前面加时区：`"CRON_TZ=Asia/Shanghai 0 9 * * 1-5"` 是上海时间工作日 9 点，`"CRON_TZ=America/New_York 0 9 * * *"` 全年都是纽约当地 9 点，夏令时切换后不偏一小时。夏令时拨快跳过的本地时刻当天不触发，拨回重复的本地时刻只触发一次；必须每天跑的计划避开当地 01:00-03:00。日与周不能同时受限，`"0 0 1,15 * 1"` 会被拒绝，因为 crontab 对这种组合取「或」，而引擎取「且」；需要「或」时排两个计划。6 与 7 字段的星期只收 `SUN`-`SAT` 名称，例如 `"0 0 9 * * MON-FRI"`；写数字时 `parse` 返回 `TriggerError::CronSyntax`，因为同一个 `1` 在 crontab 里是周一、在 6 与 7 字段的 cron 写法里是周日，给 5 字段表达式补秒字段时不会静默换成另一天。6 与 7 字段的日与周同时受限时取「且」。`normalized()` 返回的 7 字段字符串里星期是引擎编号（1 是周日），读回时用 `CronSchedule::parse_normalized`。

`App::cron(task, schedule, options)` 在组装时登记计划，以 Task 的 `identity` 为计划名。同一个 Task 类型要排多个计划时用 `App::cron_named(name, task, schedule, options)` 给每个计划起名，名字 1..=256 字节，与 identity 的上限相同，同一 Task 类型下重名时启动失败。登记时就判定名字长度与 Cron 选项：options 的优先级必须等于 Task 声明的优先级，不能带绝对 deadline 或取消令牌。这些错误由 `KXED_CONFIG_CHECK=1` 预检与 `start` 报出同一条，不必等到启动。一个 Task 类型登记两份命名计划的可运行写法见 [task-queues 示例](../examples/task-queues/README.md#声明)。

计划在全部 plugin ready 之后、启动完成之前按名字声明，失败时启动回滚，`run()` 返回指名 Task identity 的错误。payload 超出上限、存储不可用这类要连上存储才知道的错误在这一步出现。

两个开关决定这个进程排不排、跑不跑：

| Config key | 环境变量 | 默认 | 关掉之后 |
|---|---|---|---|
| `tasks.scheduling.enabled` | `KXED__TASKS__SCHEDULING__ENABLED` | `true` | 本进程停止扫描持久 Cron 与领取 Map/MapReduce root。Now、At、After 和 Cron 仍可提交，已接纳记录等待具有相应资格的进程处理 |
| `tasks.execution.enabled` | `KXED__TASKS__EXECUTION__ENABLED` | `true` | 本进程停止领取 Normal 任务和 Map child。其他 execution 实例从同一存储领取；暂时没有执行者时记录保留在数据库中 |

两个开关相互独立。持久 Normal 的 At/After 由 execution 实例按数据库到期时间领取，不依赖 scheduling。N=1 运行本教程的 Cron 时，两项都需要开启，分别负责生成 occurrence 和执行 Task。未安装存储的独立 TaskPlugin 使用内存调度，其资格与失败语义见 [Task 合同](SPEC.md)。

在 `src/jobs.rs` 末尾追加心跳 Task 和指标渲染：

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

/// 自定义指标追加在框架 `/metrics` 输出之后，格式仍是 Prometheus text。
pub(crate) fn render_metrics() -> String {
    format!(
        "# TYPE chat_heartbeats_total counter\nchat_heartbeats_total {}\n",
        HEARTBEATS.load(Ordering::Relaxed)
    )
}
```

`metrics_renderer` 的闭包在每次抓取时于 async worker 上同步调用，没有超时可以抢占它：只读内存里的计数，不做阻塞 I/O、查库或长时间持锁，否则抓取会占住一条 worker，Fabric 与其他业务 handler 共用同一批 worker，一起变慢。

框架不为失败的 occurrence 自动补偿，需要补偿的业务用 occurrence 作为幂等键自己决定。

### 停机积压与重叠

持久模式的计划游标存在数据库里。整个集群停机或全部 scheduling 进程停摆后恢复时，缺省按 `CronMisfire::CatchUp` 补跑：停机期间到期的每个 occurrence 都会触发，每条计划每轮至多推进 32 个，直到追上当前时刻。上面每 5 秒一次的心跳停机一天后恢复会补跑约 17280 次。不需要补跑的计划在 `CronSchedule` 上声明 misfire 策略：

| 写法 | 恢复后 |
|---|---|
| 缺省，`CronMisfire::CatchUp` | 逐个补跑全部积压 |
| `.with_misfire(CronMisfire::Latest)` | 积压合并成一次，只触发最后一个到期时刻 |
| `.with_misfire(CronMisfire::Skip)` | 积压全部跳过；最后一个到期时刻落后不超过 `tasks.cron.misfire_grace`（默认 1 分钟）时照常触发 |

同一计划的上一次 occurrence 还没结束、下一次又到期时，缺省 `CronOverlap::Allow` 照常触发，多个进程可能同时执行同一计划的不同 occurrence。`.with_overlap(CronOverlap::Skip)` 在上一次结束前跳过到期的 occurrence；`.with_overlap(CronOverlap::Queue)` 让游标停住，上一次结束后再按 misfire 策略处理积压。判定读这一代次最近一次 occurrence 的任务状态，排队、执行中与等待重试都算未结束。给已有计划加上 `with_overlap` 后，新代次沿用旧游标，第一次判定看不到旧代次仍在执行的 occurrence，可能与它重叠一次。例如 `CronSchedule::parse("0 0 * * * *")?.with_misfire(CronMisfire::Latest).with_overlap(CronOverlap::Skip)` 是每小时一次、停机后只补最近一次、上一次没跑完就跳过的报表。

两种策略记在数据库的计划模板里，共用存储的全部进程按同一份执行。策略是计划内容的一部分：命名计划只改策略时沿用原游标，积压按新策略处理；内容计划换策略得到另一个 id。`CronSchedule` 的 serde 形式只有表达式，不带策略。未安装存储的显式内存模式只接受缺省策略，其他值返回 `TriggerError::CronPolicyNeedsStorage`；内存模式落后超过 32 个 occurrence 时直接跳到当前时刻，见 [SPEC 第 7.5 节](SPEC.md#75-trigger-和-cron-occurrence)。

### 更换或取消计划

计划有两种 id。`App::cron` 与 `TaskService::declare_cron(name, task, schedule, options)` 建的是命名计划，id 由 Task 的 `identity`、`version` 与计划名派生，与内容无关：改了表达式、payload 或 options 后重新部署，启动时在同一个 id 上原子地把旧计划换成新计划，旧计划不再触发，也没有已取消的中间状态；内容没变时什么都不写，每次启动都声明一次是安全的。新计划从替换时刻之后的首个触发点起算，旧计划按旧表达式积压的 occurrence 不再补跑。新旧版本滚动部署期间，以最后一次启动的进程声明的内容为准。改了 `version` 是另一个计划名空间：旧版本的计划不再被任何进程扫描，也就不会触发。未安装存储的显式内存模式同样按名字替换，只是 id 由名字与内容共同派生：改了内容得到新 id，新计划发布之后同名的旧计划被取消；多进程时每个进程按声明时刻只保留同名计划里最新的一条。

删掉一行 `App::cron` 或 `App::cron_named` 后重新部署，启动时具备 scheduling 资格的进程取消这一行建过的计划。启动对账只处理 `App::cron` 建的命名计划，运行期 `ctx.declare_cron` 与 `ctx.schedule_cron` 建的计划不受影响；管理命令和关掉 `tasks.scheduling.enabled` 的进程不对账。对账时存储不可用只写一条 warn，不阻止启动，下次启动再对账。已取消的命名计划在下次启动时由仍然存在的 `App::cron` 重新建立。滚动发布期间一个旧版本进程重启，会按旧声明对账；为了不让它取消新版本刚加的 `App::cron`，部署配置 `tasks.cron.generation`（环境变量 `KXED__TASKS__CRON__GENERATION`）每次发布递增，例如取发布序号：旧代次的进程不改写、不取消更高代次的计划。回退到上一版产物不必重新构建：沿用旧代次回退时，新版本声明的计划保持原样继续触发，旧进程不会用旧计划覆盖它们；要让旧声明重新生效、撤掉新版本加的计划，给回退的进程配一个比当前更高的代次。不设时代次为 0，同代次之间以最后启动的进程为准，这时发布新增 `App::cron` 后要在服务进程里用 `ctx.cron_schedules` 核对新计划还在，不在时把新版本进程再滚动重启一次，见 [SPEC 第 7.5 节](SPEC.md#75-trigger-和-cron-occurrence)。对账取消计划时写一条带当前代次的 warn；参考部署里的代次只是占位值 `1`，各部署方式的发布与回退步骤见 [EC2](../deploy/ec2/README.md)、[Kubernetes](../deploy/k8s/README.md) 与 [Compose](../deploy/compose/README.md)。对账以本进程登记的 `App::cron` 为全集：两个不同的 binary 共用一个 Task 存储且都编入了同一 Task 类型时，会互相取消对方的计划，给它们配不同的 `tasks.storage.namespace`。未安装存储的显式内存模式不对账：多进程滚动发布时，仍在运行的旧进程会把删掉的计划宣告给新进程，计划继续触发；删掉 `App::cron` 后要在全部进程停掉之后再启动，或在服务进程里用 `ctx.cron_schedules` 列出后经 `ctx.lookup_schedule` 逐个 `cancel`。管理命令不加入集群，看不到这些计划。

`ctx.schedule_cron(task, schedule, options)` 建的是内容计划，id 由 `identity`、`version`、规范化后的表达式、payload 与 options 共同派生。同样内容再调一次得到同一个计划；改了内容就是另一个计划，旧计划仍在数据库里，和新计划一起触发，要停掉旧计划就取消它。`CronHandle` 有 `id()` 与 `cancel()`；进程重启后手里没有旧 handle，就用保存下来的 id 调 `ctx.lookup_schedule::<T>(id)` 取回 handle 再 `cancel()`。命名计划被替换后，替换前拿到的 handle `cancel()` 返回 `Superseded`，要取消当前计划需重新 `ctx.declare_cron` 或 `ctx.lookup_schedule`。

`ctx.cron_schedules::<T>(after, limit)` 列出 `T` 当前声明下仍会触发的计划，按 id 升序分页，`limit` 取 1..=256，每行是 `CronScheduleInfo`：`id`、`name`（命名计划才有）、`expression` 与 `next_due`。`App::cron` 改为命名计划之前建的内容计划不会被自动取消，用它找出来再 `lookup_schedule` 加 `cancel()`。下面的例子按 `after` 游标逐页取到空页，取消 `Heartbeat` 的全部内容计划：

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

到这一步 `src/main.rs` 的完整内容是：

```rust
mod jobs;
mod web;
mod ws;

use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    // 启动前先解析自己的 config section：非法取值在绑定 listener 之前就失败。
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

### 验证

```bash exec
sleep 7
curl --silent http://127.0.0.1:8080/metrics | grep '^chat_heartbeats_total'
```

预期输出（`<n>` 是计数，随运行时长增长，至少为 `1`）：

```text output
chat_heartbeats_total <n>
```

## 6. Resident：有状态房间

聊天室需要一个「这个房间当前的消息数」这样的对象：调用要串行，状态要能从存储重建，全集群同一时刻只能有一个实例在改它。这就是 Resident。

`#[resident(...)]` 落在业务手写的 `impl Resident for Type { .. }` 块上，块里只写 `activate`、`tick` 与 `deactivate`，宏补齐关联类型、常量与消息分派。每种消息是一个独立类型，写一个标了 `#[handles]` 的 `impl Handles<Message> for Type`，在里面声明这种消息的 `Reply` 并实现 `handle`。`#[handles]` 把消息登记到这个 Resident 上，没有它的 impl 编译失败。

| 参数 | 必填 | 说明 |
|---|---|---|
| `max_call`、`max_reply` | 否 | 编码后字节上限，省略时各为 16 KiB（与 `#[task]` 的缺省一致），上限是 `65024`（64 KiB 减去 512 字节帧头预留） |
| `error` | 否 | 全部消息共用的业务错误类型，需 `Serialize + DeserializeOwned + Clone`；省略时是 `AppErr` |
| `namespace` | 否 | 默认取类型名。它是实体类别的唯一身份，也是 wire 键的派生来源，改它等于换一类实体 |
| `tick` | 否 | humantime 字符串，例如 `tick = "5s"`；省略即不安排周期回调 |
| `idle` | 否 | humantime 字符串，`"0s"` 表示常驻直到迁移或退出；省略时改用进程级 `residents.idle_timeout`（默认 `5m`） |
| `version` | 否 | 默认 `1`；owner 侧版本对不上时调用方收到 `NotRegistered`。改 `error` 类型要抬升 |

每种消息在 wire 上按消息类型名的最后一段识别，`#[handles(message = "Say")]` 可以显式固定。改消息类型名等于换一种消息，滚动升级期旧 owner 对新名字返回 `NotRegistered`。消息与 reply 的形状各自计入指纹，改字段同样要换消息名或抬升 `version`。

`activate` 是唯一的重建入口。框架不跨进程搬运内存：归属迁到别的进程时，旧 owner 以 `Relocated` 停用，新 owner 重跑一次 `activate`，业务在那里从自己的存储读回状态。`deactivate` 决定是否落盘，`ctx.fence()` 是一个单调递增的 64 位 token，供存储层做 `UPDATE ... SET fence = $fence ... WHERE fence <= $fence` 的乐观锁防脑裂；同一次激活内 fence 不变，相等必须放行，存储里的 fence 更大才说明已被接管。真实存储上 `activate` 要先做一次只写 fence 的条件更新再读回状态（例如带 `RETURNING` 的单条 `UPDATE`），否则前任的迟到写入仍会成功，或落在读与抬 fence 之间，都会在新 owner 下一次保存时被覆盖。完整的 SQL 写法见 [`examples/resident-sql`](../examples/resident-sql/README.md)。

`tick` 与各个 `handle` 走同一条 actor loop，天然独占 `&mut self`，不会与调用并发，也只在当前 owner 上触发。第一次 tick 要等满一个间隔，进程被卡住后不补跑积压的 tick，tick 也不重置空闲计时。

新建 `src/rooms.rs`：

```rust
use kxed::prelude::*;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// 本教程用进程内的表替代真实存储：它不跨进程共享，真实业务这里是数据库或
/// 其他全集群可读的存储，`activate` 才能在新 owner 上真正重建状态。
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

/// 写入一条消息，reply 是写入后的消息数。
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

/// HTTP 与 WebSocket 共用的写入口，返回写入后的消息数。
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

`src/main.rs` 加上 `mod rooms;`，路由闭包补上两条房间路由。到这一步 `src/main.rs` 的完整内容是：

```rust
mod jobs;
mod rooms;
mod web;
mod ws;

use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    // 启动前先解析自己的 config section：非法取值在绑定 listener 之前就失败。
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

`ctx.resident::<R>(id)` 来自 prelude 匿名引入的扩展 trait `AppCtxResidents`（具名路径 `kxed::AppCtxResidents`），进程没有 Resident service、或 service 已 drain 或关闭时返回 `ResidentError::Closed`。`ResidentRef` 不带生命周期，可以 clone、可以跨 await 持有。`call(message)` 按消息类型返回该消息声明的 reply，`call(Say(..))` 直接得到 `u64`，没有需要匹配的其他 reply 分支；`call` 用 `residents.call_timeout`（默认 `5s`）作为截止时间，`call_until(message, deadline)` 显式指定，`notify(message)` 只投递不等 reply。

调用方不写重试循环。成员变化窗口里的 `Unavailable` 与 `Busy` 由 `residents.call_retry`（默认 3 次）在同一个调用 deadline 内吸收：重试次数没用完也不会为了重试而超时。

`N=1` 时候选集恒为本机：房间在第一次调用时本地激活，tick 在本进程触发。`N>1` 时同一份代码不变，每个 `(namespace, id)` 由放置视图上的 HRW 决定归属，只有 owner 进程激活它、只有 owner 触发它的 tick。放置只在参与进程看到同一份成员视图时有效：同意本机视图指纹的成员数低于 quorum（由 `fabric.placement.expected_nodes` 推出，见第 8 节）时，激活与调用一律返回 `ResidentCallError::Unavailable`，框架不会为了可用性制造第二个 owner。

`ResidentCallError` 与 `ResidentError` 都实现了到 `AppErr` 的转换，handler 里直接写 `?`。业务错误按它自己到 `AppErr` 的转换透传：本例的错误类型是缺省的 `AppErr`，`handle` 里返回的状态码与 code 原样到达 HTTP 客户端，`AppErr::internal` 仍只给客户端 `internal error`。框架错误按下表转换，响应带 code：

| `ResidentCallError` | 状态码 | code | 含义 |
|---|---|---|---|
| `Unavailable`、`Busy`、`Superseded`、`Closed`、`NotRegistered` | 503，带 `Retry-After: 1` | `resident_unavailable`、`resident_busy`、`resident_superseded`、`resident_closed`、`resident_not_registered` | handler 确定没执行，可以退避重试；`NotRegistered` 出现在滚动升级期，owner 还不认识这个类型、版本或消息名 |
| `Timeout` | 504 | `resident_timeout` | owner 可能已经执行，结果未知 |
| `Interrupted`、`ReplyUndeliverable` | 502 | `resident_interrupted`、`resident_reply_undeliverable` | owner 可能已经执行，结果未知 |
| `TooLarge` | 413 | `resident_too_large` | 调用或应答超过声明的字节上限 |
| `Codec`、`Panic` | 500 | `resident_codec`、`resident_panic` | 编解码失败、handler panic |

`ctx.resident` 返回的 `ResidentError` 按同样的 code 转换：`Closed`、`Unavailable`、`Busy` 为 503，`NotRegistered`（本机未声明该类型，装配错误）为 500。

框架不重发可能已执行的调用，是否重试由业务按幂等性决定。不经 HTTP 时用 `class()` 判断：`Unavailable`、`Busy`、`Superseded`、`Closed`、`NotRegistered` 是 `FailureClass::NotExecuted`，与 503 一致；`Timeout`、`Interrupted`、`ReplyUndeliverable`、`Panic` 是 `Indeterminate`；`Business` 是已执行的 `Settled`，`may_have_executed` 仍为真；`Activate` 时 `handle` 没有运行，`class()` 取业务错误自己的 `CallFailure`，业务 503 时 `CallRetry` 会重发。`is_retryable()` 与 `may_have_executed()` 只有 `CallFailure` 一份实现，对 `Activate` 同样取业务错误的结论，与 `?` 转成的 `AppErr` 一致。框架自己的自动重试只覆盖 `Unavailable` 与 `Busy`。完整的放置、接管门控与容错边界见 [`RESIDENT.md`](RESIDENT.md)。

到这一步工程的完整文件树：

```text
chat-backend/Cargo.toml
chat-backend/src/main.rs     App 组装、退出信号、GET /
chat-backend/src/web.rs      ChatConfig、GET /config、POST /echo
chat-backend/src/ws.rs       ChatPosted event、WS /ws
chat-backend/src/jobs.rs     WordCount 与 Heartbeat Task、POST /digest、Cron 排程、自定义指标
chat-backend/src/rooms.rs    ChatRoom Resident、GET /rooms/{room}、POST /rooms/{room}/say
```

### 验证

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"hello"}' http://127.0.0.1:8080/rooms/lobby/say; echo
sleep 6
curl --fail http://127.0.0.1:8080/rooms/lobby; echo
curl --silent http://127.0.0.1:8080/metrics | grep -E '^kxed_resident_tick_total|^kxed_placement_primed'
```

预期输出（`<n>` 是 `tick` 计数，随运行时长增长，至少为 `1`）：

```text output
{"posts":1}
{"posts":1,"last":"hello","unsaved":0}
kxed_resident_tick_total <n>
kxed_placement_primed 1
```

`unsaved` 在 `tick` 落盘前大于 `0`，落盘后归零，所以上面先 `sleep 6` 越过一个 tick 间隔再读快照。

### Event 订阅

第 3 节的 WebSocket 直接广播消息，房间不知道有新消息。现在把两者接起来：每条 WebSocket 消息先写进房间 Resident，拿到写入后的消息数作为序号 `seq`，再把 `ChatPosted` 作为 Event 发布。广播与计数交给两个订阅者：

| 订阅 | 执行位置 | 本例用途 |
|---|---|---|
| `#[on(ChatPosted)]` | 每个进程各执行一次 | 进程内计数，相当于各进程自己的缓存 |
| `#[on(ChatPosted, once)]` | 只在 emit 所在进程执行一次 | 广播到 topic；广播自己会扇出到其他进程上的连接，所以只做一次 |
| `#[on(ChatPosted, durable)]` | 经持久 Task 至少执行一次，只由 `emit_durable` 触发 | 本例不用，见 [SPEC 第 7.9 节](SPEC.md#79-event) |

订阅函数是 `async fn`，参数是事件本身，或者 `(ctx: &AppCtx, event)`；首参类型的末段必须是 `AppCtx`，`&kxed::AppCtx` 可以，类型别名不被接受。返回 `()` 或 `Result<(), E>`，`Err` 记为一次失败的投递。`emit` 本身不等订阅者执行完，返回 `Result<(), Reject>`。有订阅者却没有任何一方接纳时（本机订阅者队列全满，也没有对端接纳）返回 `Reject::Busy`，经 `?` 成为 503 `busy`，丢弃计入 `kxed_event_drop_total`；单进程与多进程得到同一结局，压测时就能看到过载分支。本机或任一对端接纳即返回 `Ok`，没有任何订阅者时同样是 `Ok`。必须送达的事件用 `emit_durable`。

缺省订阅 `#[on(E)]` 里不能接纳 Task：`ctx.submit`、`submit_at`、`submit_after` 与 `schedule_cron` 编译能通过，运行时返回 `TaskSubmitError::ForbiddenOrigin` 或 `CronScheduleError::ForbiddenOrigin`，经 `?` 成为 500 `task_forbidden_origin`，错误文案写明 `#[on(E)]` 与由它 emit 触发的订阅都不能提交，改到 `#[on(E, durable)]` 或发出 Event 的一侧。缺省订阅在每个进程各执行一次，在这里提交会让一次 emit 变成 N 个 Task。`#[on(E, once)]` 只在 emit 所在进程执行一次，`#[on(E, durable)]` 本身是一条持久 Task，两者里可以提交 Task、`schedule_cron` 与 `emit_durable`，例如 durable 订阅者收到订单事件后提交发送回执的 Task。`once` 订阅沿用发出 Event 一方的来源，在缺省订阅里 emit 触发的 `once` 订阅同样返回 `ForbiddenOrigin`。durable 订阅的错误类型必须实现 `CallFailure`，按 `retry_class()` 判定：4xx、`#[derive(CallFailure)]` 的 `Settled` 变体与框架错误转来的 `Settled` 直接进死信；503、502、504、`AppErr::internal` 这类没有记录分类的 500（SMTP 超时经 `.map_err(AppErr::internal)?` 传出时就是它，包进 `transparent` 变体或再经 `app_err_of` 转换后仍是）与其他非 `Settled` 的错误按退避重试。`emit`、`resident`、`push`、`broadcast` 不受这道限制，但在缺省订阅里同样每个进程各执行一次，需要只执行一次的写在 `once` 或 `durable` 订阅里，或放到发出 Event 的一侧。完整规则见 [SPEC 第 7.9 节](SPEC.md#79-event)。

durable 订阅至少执行一次，副作用要能去重。订阅者带上 `ctx: &AppCtx` 参数后，`ctx.durable_delivery_key()` 返回这次投递的稳定键：同一事件、同一订阅者的每次重试都相同，可以作为去重表的主键或下游服务的幂等键。发布方也可能需要重发：`emit_durable` 每次调用都是一个新事件，遇到 `CommitUnknown` 或 `PartiallyAdmitted` 时原样重发会让已接纳的订阅者再执行一次。事件有业务上的稳定标识（如订单号）时改用 `emit_durable_with_key(IdempotencyKey::new(format!("order:{order_id}"))?, event)`，同一 key、同一内容的重发不会重复投递，事务里对应 `emit_durable_in_with_key`。

投递记录按订阅者的持久身份找回它，缺省是 `<crate 名>::函数名`，与 `#[task]` 同口径：搬到同一 crate 的别的 module 不变，改函数名或 crate 名会让在途记录找不到订阅者。已上线的 durable 订阅者写 `#[on(E, durable, identity = "billing.on_paid")]` 固定身份，函数名不变时按原缺省身份写下的在途记录照常接回，改名流程见第 4 节的改名后果表。

`ChatPosted` 多了 `seq` 字段，形状变了，所以显式写 `version = 2`：滚动升级期新旧进程会拒收对方版本的这类 Event，而不是按旧字段错位解码。

`src/ws.rs` 的完整内容是：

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

/// 第一帧是 join，之后每一帧是一条消息。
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

`metrics_renderer` 只能注册一次，把两组计数拼在一起。`src/main.rs` 的完整内容是：

```rust
mod jobs;
mod rooms;
mod web;
mod ws;

use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    // 启动前先解析自己的 config section：非法取值在绑定 listener 之前就失败。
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

接着上面的验证，用同一个房间发一条 WebSocket 消息：

```bash exec
websocat ws://127.0.0.1:8080/ws
```

```text input
{"room":"lobby","user":"alice"}
{"text":"hello again"}
```

预期收到两行，HTTP 已经写过一条，所以序号是 2：

```text output
joined lobby
{"kind":"ChatPosted","body":{"room":"lobby","user":"alice","text":"hello again","seq":2}}
```

```bash exec
sleep 1
curl --silent http://127.0.0.1:8080/metrics | grep '^chat_posts'
```

预期输出，单进程时两个订阅者各执行一次：

```text output
chat_posts_fanned_out_total 1
chat_posts_seen_total 1
```

## 7. 配置

配置由 `ConfigLoader` 组装成不可变的 `ConfigRepository`。`ConfigSection` 给框架、官方插件和业务提供 typed namespace、默认值和启动期校验。

从低到高的覆盖优先级是固定的：

```text
ConfigLoader::with_default
-> config/**/*.toml
-> config/environments/<KXED_ENV>/**/*.toml
-> .env
-> .env.<KXED_ENV>
-> 进程环境里的 KXED__* 变量
-> ConfigLoader::with_override
```

默认环境是 `local`，`KXED_ENV` 选择环境目录名，`KXED_CONFIG_DIR` 选择配置目录（默认是工作目录下的 `config`）。这两个变量可以写在进程环境里，也可以写在工作目录的 `.env` 里，进程环境优先。`config/` 存在而 `KXED_ENV` 指向的 `config/environments/<env>` 目录与 `.env.<env>` 文件都不存在时启动失败，拼错的环境名因此不会悄悄落回默认配置。

文件路径就是 namespace：`config/server.toml` 是 `server`，`config/plugins/mail.toml` 是 `plugins.mail`。环境变量用双下划线表示层级，`KXED__SERVER__HTTP__BIND` 对应 `server.http.bind`。列表在环境变量里写逗号分隔文本，例如 `KXED__FABRIC__SEEDS=10.0.0.2:7901,10.0.0.3:7901`；对象列表用从 0 开始的下标，例如 `KXED__AUTH__GUARD_PATHS__0__PREFIX=/admin`。

非法取值、非 UTF-8 和未知 typed field 在解析该 section 时 fail closed。没有任何 section 认领的 namespace 也让启动失败：拼错第一段的 `KXED__SERVR__HTTP__BIND` 不会被静默忽略。检查发生在任何 plugin 启动之前，认领来源只有三种：

- 框架加载期读取的 section。
- 应用在 `run()` 之前自己读过的 section。只在 handler 里用 `ctx.config::<T>()` 延迟读取的不算，要在 `main` 里先读一次；Plugin 在 `build` 或 `start` 里顺带读到的也不算。
- 用 `config_section!` 登记、且没有 owner 或 owner plugin 已注册或声明的 section。

本教程在 `main` 里先 `RuntimeConfig::load()` 再 `section::<ChatConfig>()`，既认领了 `chat`，也让它的错误发生在绑定任何 listener 之前。确实要保留无人读取的配置时设 `KXED__CONFIG__STRICT=false`，这时只写一条 warn。完整规则见 [配置参考](CONFIGURATION.md)。

发布前可以只检查配置、不启动进程：`KXED_CONFIG_CHECK=1 cargo run` 让 `run()` 加载全部配置并校验，打印 `config check: PASS` 或 `FAIL` 及逐条错误后退出，通过时退出码 0，否则 78。它不绑定端口，也不连接数据库或 Redis。

预检用启动时的同一判定检查这些项：

- 框架与已注册 plugin 的 section、具名监听名与 `fabric.allow_process_local`。
- App 登记错误与 setter 覆盖值的范围。
- 经 `App::routes`、`App::ws` 与 `App::axum_router` 直接登记的路由占用保留路径或 WebSocket 路由重复，具名监听重名，`TcpService::max_frame_len` 越界。
- `static_files.mounts` 的目录与前缀冲突，公开连接进程的 TLS 证书与私钥（可读、是 PEM、配对）。
- 公网暴露：业务端口离开回环时缺 `SecurityPlugin`（`App::plugins_with` 闭包返回的同样计入）、`server.management.bind` 或 `security.trusted_proxy.policy`。
- 带 `fabric.seeds` 时未经承认的进程内数据面。
- `config.strict` 下未认领的 namespace。预检与启动用同一组已注册 plugin 认领 section：编入了却没有注册的 plugin，它带配置值的 section 在 `main` 也没读过时，两边都以未认领失败。
- plugin 依赖图：同一 plugin 注册两次（含与框架的 Presence、Event、Resident、Task plugin 重名）、`require` 的 plugin 未注册、`require_capability` 没有提供者、同一 capability 有两个提供者、依赖成环，与 `start` 用同一个图解析判定。

预检不覆盖的部分：

- 应用在 `run()` 之前自己连库、跑迁移的代码照常执行，所以这类步骤不写在 `run()` 之前。要连库才能构造的 plugin 交给 `App::plugins_with(|config| async { .. })`：预检不执行闭包，只按闭包返回的元组类型认领 section；`start` 在配置校验通过后执行它。`main` 因此只有一条路径，写法见 [Fly 教程的接线](FLY-GUIDE.md#接线)。
- `plugins_with` 里的 plugin 在预检时没有实例，预检执行它的类型级判定 `Plugin::check_type_config`（例如 `FlyAccountPlugin` 要求 HTTP-only、`path=/` 的 session cookie），依赖构造参数的 `Plugin::check_config` 与进程内实现面由 `start` 判定。存在这类只按类型声明的 plugin 时，依赖图只查重复注册、同一 capability 的两个提供者与依赖环，缺依赖与缺 capability 留给 `start`。
- 预检不启动 plugin。plugin 在 `start` 里经 `http_transform` 合入的路由与经 `WsRoutes` 登记的 WebSocket 路由，以及它们与应用路由的同路径冲突，都由 `start` 判定。

应用自己的 section 用 `kxed::config_section!` 登记后，只要它有配置值，预检与启动即使在 `main` 没读它时也会解析校验，预检还在报告里给出它声明的 `cluster_consistent` 键。本教程在 `main` 里读 `ChatConfig`，预检与正式启动都已认领 `chat`，不需要登记；读取结果交给 `App::exit_on_config_error`，预检模式下出错时打印 FAIL 报告并以 78 退出，直接用 `?` 时预检以 1 退出且没有报告。

报告里的 `cluster_consistent` 行是集群内必须一致的键的取值指纹，几台机器各跑一次对比指纹，就能发现配置漂移而不暴露取值。键清单见 [集群一致键](CONFIGURATION.md#集群一致键)，跨机器对比命令见 [扩容步骤](SCALING.md#扩容步骤)。报告格式、检查项与不在预检范围的项见 [配置参考的配置预检](CONFIGURATION.md#配置预检)。

这个工程用到的配置：

| Config key | 环境变量 | 默认 | 谁读它 |
|---|---|---|---|
| `server.http.bind` | `KXED__SERVER__HTTP__BIND` | `127.0.0.1:8080` | HTTP、WebSocket upgrade；没有配置 management 时也承载 `/healthz`、`/readyz`、`/metrics` |
| `server.management.bind` | `KXED__SERVER__MANAGEMENT__BIND` | 空 | 运维端点的独立 listener；HTTP 或 WebSocket 绑定非回环地址时必填 |
| `server.tcp.listeners.<name>.bind` | `KXED__SERVER__TCP__LISTENERS__<NAME>__BIND` | `server.tcp.bind`，即 `127.0.0.1:9443` | `App::tcp(name, ..)` 注册的业务 TCP 监听；配置了却没有注册的名字启动失败 |
| `server.udp.listeners.<name>.bind` | `KXED__SERVER__UDP__LISTENERS__<NAME>__BIND` | `server.udp.bind`，即 `127.0.0.1:9444` | `App::udp(name, ..)` 注册的业务 UDP 监听 |
| `server.public.enabled` | `KXED__SERVER__PUBLIC__ENABLED` | `true` | 关掉后只保留三个运维 endpoint |
| `tasks.execution.enabled` | `KXED__TASKS__EXECUTION__ENABLED` | `true` | 第 4 节的 Task handler |
| `tasks.scheduling.enabled` | `KXED__TASKS__SCHEDULING__ENABLED` | `true` | 第 5 节的 Cron timer |
| `residents.hosting.enabled` | `KXED__RESIDENTS__HOSTING__ENABLED` | `true` | 第 6 节的房间实体是否落在本进程 |
| `residents.call_timeout` | `KXED__RESIDENTS__CALL_TIMEOUT` | `5s` | `ResidentRef::call` 的默认截止时间 |
| `residents.idle_timeout` | `KXED__RESIDENTS__IDLE_TIMEOUT` | `5m` | 声明省略 `idle` 时的空闲回收时间 |
| `fabric.cluster.bind` | `KXED__FABRIC__CLUSTER__BIND` | 空：没有 `fabric.seeds` 时取 `127.0.0.1:0`，有 seeds 时取 `127.0.0.1:7900` | 进程间 TCP |
| `fabric.gossip.bind` | `KXED__FABRIC__GOSSIP__BIND` | cluster bind 的同一 IP、端口加 1；cluster 端口为 0 时也取 0 | 进程间 gossip UDP |
| `fabric.seeds` | `KXED__FABRIC__SEEDS` | 空 | 逗号分隔的其他进程 gossip 地址 |
| `fabric.placement.expected_nodes` | `KXED__FABRIC__PLACEMENT__EXPECTED_NODES` | 空 | 集群规模；`seeds` 非空时必填，Resident 放置的 quorum 取 `expected_nodes / 2 + 1` |
| `chat.max_text_bytes` | `KXED__CHAT__MAX_TEXT_BYTES` | `256` | 本教程第 2 节的 `ChatConfig` |
| `database.url` | `KXED__DATABASE__URL` | 空 | 第 10 节的 `SeaOrmPlugin` |
| `search.sync.enabled` | `KXED__SEARCH__SYNC__ENABLED` | `false` | 第 10 节的 Search outbox 与 relay |

声明了 `#[resident]` 的进程要求 `residents.hosting.enabled` 与 `tasks.execution.enabled` 同时为 `true`，两者矛盾时启动失败。要让某个进程只做房间的调用方，把 `residents.hosting.enabled` 显式设为 `false`。

改端口有两条等价路径。写 `config/server.toml`：

```toml
[http]
bind = "127.0.0.1:9000"
```

或者设环境变量，它的优先级高于文件：

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:9000 cargo run
```

下面的验证与第 8 节都用默认端口，所以不要留下这个 `config/server.toml`。

### 验证

```bash exec
mkdir -p config
printf 'max_text_bytes = 64\n' > config/chat.toml
```

重启进程：

```bash run
cargo run
```

```bash exec
curl --fail http://127.0.0.1:8080/config; echo
```

预期输出：

```text output
{"environment":"local","max_text_bytes":64}
```

再用环境变量覆盖同一个 key 并重启进程：

```bash run
KXED__CHAT__MAX_TEXT_BYTES=32 cargo run
```

```bash exec
curl --fail http://127.0.0.1:8080/config; echo
```

预期输出：

```text output
{"environment":"local","max_text_bytes":32}
```

## 8. 跑多进程

同一个 binary 起两个进程只需要配置，不改代码。多进程涉及的概念分三层，本机跑通本节只需要第一层的四项配置，其余都有缺省值；术语的定义见 [术语表的部署与运维](GLOSSARY.md#部署与运维)（seeds、expected_nodes、quorum、接管门控）。排查放置问题时才需要的内部机制（HRW、接管跨度、视图指纹）见 [框架内部机制](GLOSSARY.md#框架内部机制)，本节的验证不依赖它们。

第一层，本机两进程必须配的四项：

| 配置 | 本节怎么设 | 不设或设错的结果 |
|---|---|---|
| `fabric.seeds` | 每个进程写对方的 gossip 地址。gossip 地址缺省取 cluster bind 的同一 IP、端口加 1，所以本机只需要给 cluster bind | 不设时两个进程各自按单进程运行；地址写错时进程按集群启动却连不上对方，放置视图 degraded，房间调用返回 `Unavailable` |
| `fabric.placement.expected_nodes` | 写集群里的进程数，Resident 放置的 quorum 由它推出 | `seeds` 非空却没给它时启动失败 |
| 共享 Task 存储 | 两个进程的 `tasks.storage.url` 指向同一个数据源，`tasks.storage.namespace` 相同 | 相对路径或内存 SQLite 让 `TaskPlugin` 拒绝启动 |
| 各进程的监听地址 | 每个进程一个 HTTP bind 与一个 Fabric cluster bind；注册了业务 TCP 或 UDP 监听的应用，再给每个进程各配 `server.tcp.listeners.<name>.bind`、`server.udp.listeners.<name>.bind` | 两个进程争同一端口，后启动的绑定失败 |

第二层，启动后会看到、不需要配置的行为：

| 行为 | 表现 |
|---|---|
| 接管门控 | 承载 Resident 的进程启动后 `/readyz` 先返回 503，原因行 `reason: resident takeover pending`，启动后约 7.5 秒（接管等待）放行，变成 200 并锁存 |
| quorum 与 `Unavailable` | quorum 取 `expected_nodes / 2 + 1`；同意本机视图的成员不足 quorum 时放置视图 degraded，房间调用 fail closed，返回 503 `Unavailable` |
| HRW 放置 | 每个房间只在一个 owner 进程上激活，打到其他进程的房间请求透明转发给 owner |
| 进程内数据不共享 | 进程内 `HashMap`，以及落到进程内实现的 Task 存储、Session、Cache、限流、认证存储、Search 与对象存储各存一份；带 seeds 启动时，这些进程内实现没有在 `fabric.allow_process_local` 承认的让启动失败 |

第三层，上线、跨机部署或排查时才需要的：

| 概念 | 何时需要 | 见 |
|---|---|---|
| `fabric.allow_process_local` | 确实要让某类数据按进程各存一份 | 本节下文、[扩容指南](SCALING.md#进程内数据的判定) |
| `fabric.psk` 与 advertise | Fabric 端点离开回环、bind 是 `0.0.0.0` 或经过 NAT | 本节下文、[配置参考](CONFIGURATION.md#最少配置) |
| `ctx.fence()` | Resident 状态落在外部存储，要挡住前任 owner 的迟到写入 | [`examples/resident-sql`](../examples/resident-sql/README.md) |
| Redis 后端与 `cluster-backends` | Session、Cache、限流要跨进程共享 | 本节下文 |
| `fabric.detector.*` | 调整进程失联到放置视图收敛的窗口 | [配置参考的配置键](CONFIGURATION.md#配置键) |
| degraded 原因与活进程上限 | 排查 `Unavailable`，或集群超过 32 个活进程 | [RESIDENT 第 5.3 节](RESIDENT.md#53-租约与-degraded)、[扩容指南](SCALING.md#扩容步骤) |

先 `cargo build` 一次，再开两个终端，避免两条 `cargo run` 争同一把 target 锁。两个终端都停在项目目录里，配置文件按工作目录解析。

两个进程必须显式使用同一 Task 数据源与 namespace。本机教程让两个进程打开同一个 SQLite 文件：下面的命令用 `KXED__TASKS__STORAGE__URL="sqlite://$PWD/tasks.sqlite?mode=rwc"` 给出绝对路径，用 `KXED__TASKS__STORAGE__NAMESPACE=chat` 给出 namespace。

框架只看配置判断存储是否共享：配置了 `fabric.seeds` 的进程，`tasks.storage.url` 是相对路径或内存 SQLite 时，`TaskPlugin` 在 build 阶段拒绝启动。确实要每个进程一份时在 `fabric.allow_process_local` 里列出 `task_storage`，环境变量写 `KXED__FABRIC__ALLOW_PROCESS_LOCAL=task_storage`；这个键可承认的全部名字见 [扩容指南的进程内数据的判定](SCALING.md#进程内数据的判定)。

跨主机使用双方均可访问的 PostgreSQL、MySQL、TiDB、Redis 或 Valkey 数据源，并启用 `task-postgres`、`task-mysql`（TiDB 同样使用它）或 `task-redis` feature。Redis/Valkey 的持久化和运行要求见 [Task Redis 存储](../capabilities/task/REDIS.md)。进程数量不会替应用选择数据源，SQLite WAL 文件不能放在网络文件系统上。

两个进程的 Fabric 端口用 7920/7921 与 7910/7911，避开 7900/7901：同机其他 kxed 进程组网时缺省占用这两个端口，[full-backend 示例](../examples/full-backend/README.md)的配置也固定绑定它们。

进程 A：

```bash run
KXED__SERVER__HTTP__BIND=127.0.0.1:8080 \
KXED__FABRIC__CLUSTER__BIND=127.0.0.1:7920 \
KXED__FABRIC__SEEDS=127.0.0.1:7911 \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
KXED__TASKS__STORAGE__URL="sqlite://$PWD/tasks.sqlite?mode=rwc" \
KXED__TASKS__STORAGE__NAMESPACE=chat \
  cargo run
```

进程 B：

```bash run
KXED__SERVER__HTTP__BIND=127.0.0.1:8081 \
KXED__FABRIC__CLUSTER__BIND=127.0.0.1:7910 \
KXED__FABRIC__SEEDS=127.0.0.1:7921 \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
KXED__TASKS__STORAGE__URL="sqlite://$PWD/tasks.sqlite?mode=rwc" \
KXED__TASKS__STORAGE__NAMESPACE=chat \
  cargo run
```

Resident 放置的 quorum 由 `expected_nodes` 推出：`expected_nodes / 2 + 1`，2 个进程是 2，3 个是 2，4 个是 3，5 个是 3。`seeds` 非空却没给 `expected_nodes` 时启动失败，报 `fabric.placement.expected_nodes is required when fabric.seeds is configured and fabric.placement.quorum is not`。两进程部署的 quorum 是 2，没有放置容错：只起一个进程或任一进程失联，放置视图就是 degraded，房间调用返回 `Unavailable`。扩缩容时只改进程数与 `expected_nodes` 两处。持久 Cron 使用共享数据库协调，不依赖该 quorum。

本机教程的 Fabric 端点都在回环上，不需要配 PSK，框架用回环默认 key 加密。跨机部署时每个进程加同一个至少 32 字节的 `KXED__FABRIC__PSK`，任一 bind 或 advertise 离开回环时缺 PSK 会启动失败；bind 是 `0.0.0.0` 或经过 NAT 时再设 `KXED__FABRIC__CLUSTER__ADVERTISE` 与 `KXED__FABRIC__GOSSIP__ADVERTISE`。集群端口建议限制在私网里，边界见 [`SECURITY.md`](../SECURITY.md)。

什么不变：

- handler、业务类型和应用结构完全相同，代码里没有节点身份，也没有选主。
- HTTP、WebSocket、业务 TCP 和业务 UDP 仍然是「谁收到谁执行」，不会为了多进程互相转发。`/echo` 打 8080 就在 A 上执行，打 8081 就在 B 上执行。
- WebSocket 连接固定在接入进程，`ChatPosted` 的广播由框架扇出到其他进程上加入了同一 topic 的连接。
- `#[on(ChatPosted)]` 在每个进程各执行一次，`#[on(ChatPosted, once)]` 只在 emit 所在的进程执行，所以 topic 广播只发一次。

什么变了：

- Task 提交到共享数据库后，由有 execution 资格的进程按可用容量自动领取；指定亲和键的任务再经框架路由到匹配执行面。
- Cron occurrence 的接纳和游标推进在同一数据库事务内提交。并发调度不会重复创建 occurrence，其 handler 可由不同进程执行；故障接管仍要求业务副作用幂等。
- 每个房间 `(chat.room, id)` 的归属由 HRW 决定，只有 owner 进程激活它、只有 owner 触发它的 tick。往 8081 打的房间请求会被透明地路由到 owner，业务看不到 `NodeId`。
- 放置视图 degraded 或 quorum 不成立时，房间调用返回 `Unavailable`。普通持久 Task 与 Cron 在共享数据库仍可访问时继续处理。
- 进程内的东西不共享。本教程 `src/rooms.rs` 里的 `STORE` 是进程内的 `HashMap`：房间归属迁移后，新 owner 的 `activate` 读的是它自己进程的空表。真实业务必须把它换成数据库，并用 `ctx.fence()` 做条件写，写法见 [`examples/resident-sql`](../examples/resident-sql/README.md)。
- 同样，`CachePlugin` 与 `SessionPlugin` 没有 Redis 时落到进程内实现，N>1 下每个进程各存一份：配置了 `fabric.seeds` 的进程这样启动会失败。要共享时 `Cargo.toml` 的 features 加上 `cache-redis`、`session-redis`（或一次加 `cluster-backends`：它给已启用的 Session、Cache 与限流编入 Redis 后端，并编入 Task 的 Redis 存储），注册 `RedisPlugin` 并设 `redis.url`，`cache.backend` 与 `session.backend` 的缺省值 `auto` 就自动选 Redis。确实要按进程分裂时在 `fabric.allow_process_local` 里列出 `cache`、`session`。单进程启动后才被加入集群的进程只写一次 warn，并把 `kxed_cache_degraded`、`kxed_session_store_degraded` 置 1。
- 认证存储、Search 与对象存储的进程内实现同样按这条规则判定，各项的共享做法见 [扩容指南的进程内数据的判定](SCALING.md#进程内数据的判定)。

Livecell 这类有状态 page 是例外，但例外形式是 Pinned 归址加透明代理，不是 sticky session，见 [`LIVECELL.md`](LIVECELL.md) 第 8 节。

### 验证

承载 Resident 的进程在接管门控第一次放行之前，`/readyz` 返回 503，原因行是 `reason: resident takeover pending`。门控在启动后约 7.5 秒（接管等待）才放行新的冷激活，防止启动前已离开的旧 owner 仍持有房间；放行一次后锁存，之后租约恢复不会让 `/readyz` 回到 503。所以两个进程的 `/readyz` 都返回 200 之后，直接调用房间即可：

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"hello"}' http://127.0.0.1:8080/rooms/lobby/say; echo
sleep 6
curl --fail http://127.0.0.1:8080/rooms/lobby; echo
curl --fail http://127.0.0.1:8081/rooms/lobby; echo
```

预期输出，两个端口读到同一个 owner 的同一份状态：

```text output
{"posts":1}
{"posts":1,"last":"hello","unsaved":0}
{"posts":1,"last":"hello","unsaved":0}
```

再从进程 A 的 WebSocket 发一条消息，比较两个订阅者在两个进程上的执行次数：

```bash exec
websocat ws://127.0.0.1:8080/ws
```

```text input
{"room":"lobby","user":"alice"}
{"text":"hello again"}
```

预期收到两行：

```text output
joined lobby
{"kind":"ChatPosted","body":{"room":"lobby","user":"alice","text":"hello again","seq":2}}
```

```bash exec
sleep 1
curl --silent http://127.0.0.1:8080/metrics | grep '^chat_posts'
curl --silent http://127.0.0.1:8081/metrics | grep '^chat_posts'
```

预期输出，前两行是进程 A，后两行是进程 B。缺省订阅在两个进程各执行一次，`once` 订阅只在 emit 所在的 A 上执行：

```text output
chat_posts_fanned_out_total 1
chat_posts_seen_total 1
chat_posts_fanned_out_total 0
chat_posts_seen_total 1
```

在进程 B 的终端按 Ctrl-C 停掉它，等放置视图收敛（窗口由 `fabric.detector.*` 决定），再打进程 A：

<!-- guide-check: stop 127.0.0.1:8081 -->

```bash exec
sleep 10
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/rooms/lobby
```

预期输出，在线进程降到 1，低于 `quorum = 2`，房间调用 fail closed：

```text output
503
```

## 9. Result dispatch：等一次函数结果

有些计算要当场拿到结果，又不该占用接入进程，例如消息审核、报价和风控评分。这类调用用 Result dispatch：

| 需求 | 选择 |
|---|---|
| 等一次函数结果，失败要知道原因 | Result dispatch |
| 后台执行，要能查询、取消、重试和持久化 | Task（第 4 节） |
| 只通知，不等结果 | Event（第 3 节发布，第 6 节 [Event 订阅](#event-订阅)） |
| 同一实体的状态只在一个进程里修改 | Resident（第 6 节） |

`#[dispatch]` 标在一个 `async fn` 上，调用它就是一次 dispatch。函数首参必须是上下文 `ctx: &AppCtx`（参数名任意，类型路径可带前缀如 `&kxed::AppCtx`，末段必须是 `AppCtx`，类型别名不被接受）。`async fn f(ctx: &AppCtx, x: T)` 调用写成 `f(&ctx, x).await`；生成的公开函数首参是 `&impl AsRef<AppCtx>`，`Ws`、`Tcp`、`Udp`、`TaskCtx`、`ResidentCtx` 可以直接传，其余参数与声明一致，因此不能把它取成 fn 指针。缺首参时编译失败，报 `#[dispatch] requires the first parameter to be the context; write ctx: &AppCtx`；首参按值传递、是 `&mut`、类型别名或末段不是 `AppCtx` 时报 ``#[dispatch] first parameter must be `&AppCtx`, found `<实际类型>` ``。调用时传入的是调用方的上下文，选路取自它所在的 runtime，runtime 不在运行态时返回 503 `dispatch_unavailable`，调用期限取所选 route 的 `dispatch.timeout`。函数体内的首参是执行进程的上下文，本机与远端执行都不带调用方的请求身份。`N=1` 时函数在本进程执行。`N>1` 时框架选一个有执行资格的进程执行，`tasks.execution.enabled = false` 的进程只发起调用、不执行。业务代码里没有节点身份。

其余参数与返回值经 postcard 编码，所以类型要实现 `Serialize` 与 `Deserialize`。返回值必须是 `Result<T, E>`，`E` 还要实现 `From<kxed::DispatchError>`；要用下文的 `CallRetry` 重发，`E` 还要实现 `kxed::CallFailure`（连同它要求的 `Debug`、`Display` 与 `std::error::Error`）。错误有两个来源：

- 业务错误是函数自己返回的 `Err(E)`。执行进程把它原样送回，调用方拿到同一个枚举值。
- 框架错误是选路、传输和超时这类失败，类型是 `DispatchError`，经 `From<DispatchError>` 转成 `E`。

错误枚举用 `#[derive(kxed::CallFailure)]` 按变体声明分类，不手写 `code`、`class` 与 `may_have_executed`：`#[call_failure(code = "..")]` 的业务变体缺省是 `Settled` 且 `may_have_executed()` 为真，因为函数跑过才会返回它；执行前就拒绝的变体加 `executed = false`，可重发的写 `class = not_executed`。`#[call_failure(transparent, from)]` 的变体沿用内层 `DispatchError` 的分类，并生成 `From<DispatchError>`。`status = 422` 声明转成 `AppErr` 时的状态码，任一变体写了它，derive 就生成保留分类的 `From<ReviewError> for AppErr`，handler 直接 `?`；`message = ".."` 生成 `Display` 与 `std::error::Error`，`{word}` 取命名字段，`{0}` 取元组字段。

`E = AppErr` 也可以：框架错误转成的 `AppErr` 保留状态码、code 与分类，`dispatch_panic` 的 500 仍是 `Indeterminate`，`may_have_executed()` 为真。函数自己用 `AppErr::new` 返回的业务错误没有这份记录，按状态码分类：4xx 是 `may_have_executed()` 为假的 `Settled`；500 的 `class()` 也是 `Settled`，但 `retry_class()` 是 `Indeterminate`、`may_have_executed()` 为真，因为 500 分不出确定性错误与提交副作用后的故障。调用方要按「已执行」处理业务错误时用上面的错误枚举，加 `status` 后它到 `AppErr` 的转换也保留这个分类。

本节给聊天消息加一道审核：含屏蔽词的消息返回业务错误 `text_blocked`。

新建 `src/review.rs`：

```rust
use kxed::prelude::*;

const BLOCKED: [&str; 2] = ["spam", "scam"];

#[derive(Serialize, Deserialize)]
pub(crate) struct Review {
    words: usize,
    reviewed_by: u32,
}

/// 业务错误是函数执行后的确定结局，重发得到同一结果；框架错误按 `DispatchError` 自己的分类。
#[derive(Debug, Serialize, Deserialize, kxed::CallFailure)]
pub(crate) enum ReviewError {
    #[call_failure(code = "text_blocked", status = 422, message = "text contains {word}")]
    Blocked { word: String },
    #[call_failure(transparent, from)]
    Dispatch(DispatchError),
}

/// 只读检查，重复执行没有副作用，调用方遇到超时也可以重发。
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

`Review::reviewed_by` 记录执行进程的 pid，用来观察调用在哪个进程执行。

`DispatchError` 转成 `AppErr` 时带 code，code 是 `dispatch_` 加变体名的 snake_case，例如 `NoExecutor` 是 `dispatch_no_executor`。`class()` 给出能否重发：

| `DispatchError` | 状态码 | 分类 |
|---|---|---|
| `Unavailable`、`NoExecutor` | 503、503 | `NotExecuted`，可以退避后重发；`NoExecutor` 表示此刻没有接纳新工作的执行进程，执行进程加入后重发可成功 |
| `TooLarge`、`Encode`、`Decode`、`NotRegistered` | 413、500、500、500 | `Settled`，重发得到同样结果 |
| `Timeout`、`Interrupted`、`ReplyUndeliverable`、`ReplyUndecodable`、`ReplyEncode`、`Panic`、`Failed` | 504、502、502、502、500、500、500 | `Indeterminate`，函数可能已执行，只有幂等调用可以重发 |

重发不用手写循环。`CallRetry` 按分类决定：`NotExecuted` 总是重发，`Indeterminate` 只在声明幂等时重发，`Settled` 不重发，第 n 次失败后等 `backoff × n`。构造函数是 `const fn`，可以写成常量：

```rust
const REVIEW_RETRY: kxed::CallRetry = kxed::CallRetry::new(3)
    .backoff(std::time::Duration::from_millis(100))
    .idempotent(true);

let reviewed = REVIEW_RETRY.run(|| review(&ctx, text.clone())).await;
```

`run` 返回 `Result<Retried<T>, Retried<E>>`，`Retried` 带 `value` 与实际调用次数 `attempts`。完整写法见 [result-dispatch 示例](../examples/result-dispatch/README.md) 的 `QUOTE_RETRY`。

`src/main.rs` 加模块声明：

```rust
mod review;
```

路由闭包补上一条：

```rust
                .route("/review", post(review::check))
```

`src/main.rs` 的完整内容在第 10 节末尾给出。

### 验证

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"see you at noon"}' http://127.0.0.1:8080/review; echo
curl --silent -H 'content-type: application/json' -d '{"text":"cheap spam here"}' http://127.0.0.1:8080/review; echo
```

预期输出（`<n>` 是执行进程的 pid，单进程时就是本进程）：

```text output
{"words":4,"reviewed_by":<n>}
{"error":"text_blocked","message":"text contains spam"}
```

按第 8 节起两个进程后，请求 8080 的审核可能在进程 B 上执行，`reviewed_by` 是 B 的 pid；第二条请求的业务错误跨进程后仍是同一个 `text_blocked`。网关只发起调用、worker 专门执行的部署，以及按 code 重发的完整写法，见 [result-dispatch 示例](../examples/result-dispatch/README.md)。

### 跨能力调用一览

全部出站调用都从上下文发起，`AppCtx` 与 [SPEC 第 5.1 节](SPEC.md#51-http) 上下文表里的 `Ws`、`Tcp`、`Udp` 等上下文都可以直接调用。下表的结局里，只在多进程出现或变常见的那些集中列在 [扩容指南](SCALING.md#跨进程才出现的结局)。prelude 匿名引入下表的扩展 trait 与失败分类 trait `CallFailure`，分类枚举与重发工具在根路径 `kxed::FailureClass`、`kxed::CallRetry`：

| 入口 | 方法 | 错误类型 |
|---|---|---|
| `AppCtxTasks` | `submit`、`submit_at`、`submit_after`、`schedule_cron`、`declare_cron`、`cron_schedules`、`lookup_schedule`、`submit_in` | `TaskSubmitError`、`CronScheduleError`、`CronReadError`、`CronLookupError` |
| `AppCtxEvents` | `emit(event)` | `Reject` |
| `AppCtxDurableEvents` | `emit_durable(event).await`、`emit_durable_with_key(key, event).await`、`emit_durable_in(&txn, event).await`、`emit_durable_in_with_key(&txn, key, event).await`；durable 订阅者里 `durable_delivery_key()` | `EmitDurableError` |
| `AppCtxResidents` | `resident::<R>(id)`，之后 `ResidentRef::call`、`call_until`、`notify` | `ResidentError`、`ResidentCallError<E>` |
| `AppCtxPush` | `push(uid, event).await`、`broadcast(topic, event)` | `PushError`、`BroadcastError` |
| `AppCtxPresence` | `is_online(&uid)`、`is_online_local(&uid)`、`online_count()`、`local_topic_member_count(topic)`，读本进程的 Presence 表副本，集群视图最终一致；`local_topic_member_count` 只数本进程加入该 topic 的连接，同一 uid 的两条连接计 2；`topic_members(topic, limit).await` 向每个 live 进程查一次，返回去重后的集群级成员 uid，`truncated` 与 `unreachable` 标明是否完整 | 无，runtime 停止后按无人在线返回；`topic_members` 的 topic 为空或超过 1024 字节、`limit` 不在 1..=1024 时返回 `TopicMembersError`（`Settled`），`?` 转为 400、code `presence_invalid_topic` 或 `presence_invalid_limit`；本进程全部在途查询发往对端的 ask 合计至多 64 个，剩余名额少于 min(对端数, 8) 时返回 `Busy`（`NotExecuted`），`?` 转为 503、code `presence_topic_members_busy`，可退避重试；没有对端的单进程查询只读本机，不会 `Busy` |
| `#[dispatch]` 函数 | `f(&ctx, ..)` | 业务错误 `E`，框架错误 `DispatchError` 经 `From<DispatchError>` 转入 |
| `TaskHandle`、`CronHandle`、`TaskService::lookup` | `status`、`result`、`cancel`、`lookup`、`lookup_schedule`、`occurrences` | `TaskStatusError`、`ResultReadError`、`TaskControlError`、`TaskLookupError`、`CronLookupError`、`CronControlError`、`CronReadError` |
| `MapCtx` | `emit_child`、`emit_children`、`seal`；`ChildKey::new` | `MapEmitError`、`TaskKeyError` |

`CallFailure` 要求实现 `code()` 与 `class()`。`code()` 是写进响应 `error` 字段的稳定机器码；`class()` 返回 `FailureClass`，序列化为 snake_case：`not_executed` 表示确定没有执行，原样重发可能成功；`indeterminate` 表示可能已执行，结果未知；`settled` 表示结局已确定，重发得到同样结果。`is_retryable()` 默认等于 `NotExecuted`，`may_have_executed()` 默认等于 `Indeterminate`，已执行的业务错误归 `Settled` 并把 `may_have_executed()` 覆盖为真；`#[derive(kxed::CallFailure)]` 按变体生成这些方法和下面的 `retry_class()`，写法见本节开头。框架错误转成的 `AppErr` 保留来源的 `class()` 与 `may_have_executed()`，跨进程传输也不丢；`AppErr::new` 构造的错误按状态码分类，503 是 `NotExecuted`，502 与 504 是 `Indeterminate`，其余是 `Settled`。持久重试（Task 业务错误、durable 订阅、Fly `resource_error_of`）用默认等于 `class()` 的 `retry_class()`，两者在两类错误上不同：没有记录分类的 `AppErr` 5xx（`AppErr::internal` 与 io 错误）和 seaorm `DbError` 未归类的库错误（500 `database_error`），`class()` 是 `Settled`，`retry_class()` 是 `Indeterminate`，`may_have_executed()` 随 `retry_class()` 为真，`DbError` 经 `?` 成 `AppErr` 前后结论相同；包装其他 `CallFailure` 的手写实现要委托内层的 `retry_class()`。到 `AppErr` 的转换按分类推导状态码：

| 分类 | HTTP 状态 | 例子 |
|---|---|---|
| `NotExecuted` | 503，响应层补 `Retry-After: 1` | `Reject::Busy`、`Closed`、`PeerDead`（`broadcast` 只有 `BroadcastError::Rejected` 属于这里）；`task_closed`、`task_no_executor`、`task_owner_unavailable`、`task_storage_unavailable`、`task_storage_overloaded`；`resident_unavailable`、`resident_busy`、`resident_superseded`、`resident_closed`；`dispatch_unavailable`、`dispatch_no_executor` |
| `Indeterminate` | 504、502 或 500，绝不是 503 | `commit_unknown`（504）、`task_timeout`（504）、`resident_timeout`（504）、`resident_interrupted`（502）、`resident_panic`（500）、`dispatch_timeout`（504）、`dispatch_interrupted`（502）、`push_unconfirmed`（504）、`broadcast_partially_delivered`（504） |
| `Settled` | 各错误的固定状态码 | `no_route`（404）、`too_large` 与 `task_too_large`（413）、`task_not_found`（404）、`task_result_expired`（410）、`task_idempotency_conflict`（409）、`task_invalid_trigger`、`task_invalid_idempotency_key`、`task_invalid_affinity_key`、`task_invalid_deadline`、`task_invalid_id`（400）、`encode`、`task_internal` 与 `task_forbidden_origin`（500） |

`ResidentCallError::Business` 与 `Activate` 的 code 是 `resident_business`、`resident_activate`。`Business` 归 `Settled`；`Activate` 时 `handle` 没有运行，分类取业务错误自己的 `CallFailure`（业务 503 为 `NotExecuted`，`CallRetry` 会重发）。HTTP 响应仍按业务错误自己到 `AppErr` 的转换透传。停机时各入口返回关闭错误：Task 在启动屏障前与 drain 后返回 `TaskSubmitError::Closed`；Event 在启动屏障前与 `EventPlugin` drain 后返回 `Reject::Closed`，`begin_shutdown` 到 drain 之间仍可 `emit`；Resident service drain 或关闭后 `ctx.resident` 返回 `ResidentError::Closed`。

## 10. Search：全文检索

在业务表上写 `LIKE '%rust%'` 没有相关度排序，数据量大时也慢。Search plugin 把检索交给引擎，权威数据仍在业务表：

- 查询时引擎给出有序的主键，再回业务表取行。引擎里过期或已删除的副本不会返回给用户。
- 业务代码只依赖 `Search` 句柄，换引擎只改配置。
- 写入时业务行和一条变更记录（outbox）在同一事务提交。后台 relay 把变更写进引擎，引擎暂时不可达也不会丢变更。

本节把聊天消息存进 SQLite 归档表，再按关键词和房间检索。引擎用默认的 `database`：它直接查业务表，写入后立即能搜到，SQLite 上是不区分大小写的子串匹配。

`Cargo.toml` 加上 SeaORM 的 SQLite 驱动、SeaORM 迁移框架与 Search 三个 feature，完整内容是：

```toml
[package]
name = "chat-backend"
version = "0.1.0"
edition = "2021"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["seaorm-sqlite", "seaorm-migration", "search"] }
```

`SeaOrmPlugin` 按 `database.url` 连接业务数据库。

新建 `config/database.toml`：

```toml
url = "sqlite://chat.sqlite?mode=rwc"
```

`search.sync.enabled` 默认关闭。打开后 plugin 建 outbox 表并在后台运行 relay。数据库引擎下 relay 不写任何东西，但换成外部引擎时，同一份代码已经在记录变更。

新建 `config/search.toml`：

```toml
[sync]
enabled = true
```

`chat.sqlite` 及其 `-wal`、`-shm` 文件同样加进 `.gitignore`。

归档模块包含五部分：

- `entity` 是 SeaORM 实体 `messages`。
- `Searchable` 声明 `text` 可全文检索、`room` 可过滤。字段名同时是文档 JSON 的键和业务表的列名。`document()` 返回写进引擎的文档，返回 `None` 时这一行从索引删除。
- `Migrator` 是 SeaORM 迁移框架的迁移清单。每个迁移有唯一名字，已执行的记在 `seaql_migrations` 表里，重复启动不重做；以后改表结构时追加新迁移，不改已发布的迁移。
- `ArchivePlugin` 依赖 `SearchPlugin`，启动时用 `migrate_serialized` 执行迁移，再调用 `prepare` 建索引。第 8 节的多个进程同时启动时，只有取得迁移锁的进程执行迁移，其余进程拿到锁时看到迁移已记录；SQLite 上的锁是 IMMEDIATE 事务的写锁，换成 PostgreSQL、MySQL 或 TiDB 时同一行代码改用数据库锁，见 [SeaORM plugin 的业务表迁移](../plugins/seaorm/README.md#业务表迁移)。迁移失败即启动失败。
- `archive` 在一个事务里插入消息并调用 `record` 写 outbox；`find` 组装 `SearchRequest` 并回表取行。

新建 `src/archive.rs`：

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

/// 业务行与 outbox 行在同一事务提交，事务回滚时变更记录一起回滚。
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

/// 消息不分租户，所以用 `Scope::global()`；分租户的数据用 `Scope::tenant`，回表时叠加租户条件。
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

`App` 依次注册三个 Plugin。`SearchPlugin` 按 `search.engine` 建引擎并发布 `Search` state，`with_sync` 告诉 relay 索引名 `messages` 对应哪个实体。

到这一步 `src/main.rs` 的完整内容是：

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
    // 启动前先解析自己的 config section：非法取值在绑定 listener 之前就失败。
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

### 验证

从一个新的 `chat.sqlite` 开始，写入三条消息：

```bash exec
curl --fail -H 'content-type: application/json' -d '{"room":"lobby","author":"alice","text":"Rust async runtime"}' http://127.0.0.1:8080/archive; echo
curl --fail -H 'content-type: application/json' -d '{"room":"dev","author":"bob","text":"rust error handling"}' http://127.0.0.1:8080/archive; echo
curl --fail -H 'content-type: application/json' -d '{"room":"lobby","author":"carol","text":"lunch at noon"}' http://127.0.0.1:8080/archive; echo
```

预期输出：

```text output
{"id":1}
{"id":2}
{"id":3}
```

按关键词检索，再加上房间过滤：

```bash exec
curl --fail 'http://127.0.0.1:8080/archive/search?q=rust'; echo
curl --fail 'http://127.0.0.1:8080/archive/search?q=rust&room=lobby'; echo
```

预期输出，SQLite 上的数据库引擎按主键排序：

```text output
{"total":2,"items":[{"id":1,"room":"lobby","author":"alice","text":"Rust async runtime"},{"id":2,"room":"dev","author":"bob","text":"rust error handling"}]}
{"total":1,"items":[{"id":1,"room":"lobby","author":"alice","text":"Rust async runtime"}]}
```

多进程时数据库引擎只要求各进程连同一个数据库：第 8 节的两个进程在同一目录下打开同一个 `chat.sqlite`，跨主机换成 PostgreSQL 或 MySQL，PostgreSQL 用 `to_tsvector` 排相关度。内存引擎每个进程一份，`N>1` 时 `SearchPlugin` 拒绝启动。换 Elasticsearch、OpenSearch 这类外部引擎时启用对应 feature、改 `search.engine`，已有数据先用 `Search::import` 导入一次，步骤见 [search 示例](../examples/search/README.md)，各引擎的配置键见 [Search README](../plugins/search/README.md)。

## 11. 认证：登录与受保护路由

到目前为止所有路由都是公开的。本节加一个登录入口：用户名和密码校验通过后签发一个可撤销的 token，`/me` 只接受带这个 token 的请求，`/me/logout` 撤销它。

`AuthPlugin` 负责三件事：从 `Authorization: Bearer` 头里认出 token 并把身份放进请求，按路径策略拒绝没有身份的请求，以及发布签发与撤销 token 的 `AuthSessions`。账户表与密码哈希属于应用：插件只提供 `PasswordVerifier` 校验 Argon2id 哈希，并在每次认证时调用应用实现的 `AuthSessionValidator` 确认账户仍然有效，删掉账户后它的 token 立即失效。

`Cargo.toml` 的 `features` 加上 `auth`，完整内容是：

```toml
[package]
name = "chat-backend"
version = "0.1.0"
edition = "2021"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["seaorm-sqlite", "seaorm-migration", "search", "auth"] }
```

`auth.default_policy` 默认是 `required`：没有列进 `auth.anonymous_paths` 的路径都要求身份。本教程前面的路由要保持公开，所以改成默认匿名，只把 `/me` 开头的路径列为必须登录。

新建 `config/auth.toml`：

```toml
default_policy = "anonymous"
required_paths = ["/me"]
```

下面代码里的密码哈希是事先生成的。生成自己的哈希用 facade 再导出的 `kxed::plugins::auth::argon2`：引入 `Argon2` 与 `PasswordHasher`，调用 `Argon2::default().hash_password(password.as_bytes())?.to_string()`，默认参数就是哈希里的 `m=19456,t=2,p=1`，盐每次随机生成。

新建 `src/auth.rs`：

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

/// 演示用的账户表，密码是 `correct horse battery`。真实应用把账户与 Argon2id 哈希存在数据库里。
const ACCOUNTS: [Account; 1] = [Account {
    id: "1",
    name: "alice",
    password_hash: "$argon2id$v=19$m=19456,t=2,p=1$mJfhhg2fcfZQEdxdBPkEWg$KVeOODDsOGTKIEa8avz/Q0fvdUhm+Yc5+gHIYc1ZpRw",
}];

/// 每次用 token 认证都会问一次：账户被删除后，它签发过的 token 随即失效。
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

/// 用户名不存在与密码错误给同一个答复，不暴露哪些用户名存在。
fn rejected() -> AppErr {
    AppErr::new(StatusCode::UNAUTHORIZED, "invalid credentials")
}
```

账户 id 是 `"1"` 这样的数字文本：token 的 subject 同时是审计列里的操作者 id，`audit.actor_id_type` 默认 `bigint`。`MemoryAuthStore` 把 token 记录存在进程内存里，适合单进程；N>1 时每个进程各存一份，在 A 上签发的 token 到 B 上认不出来，要换成 `SqlAuthStore`（feature `auth-sqlite`、`auth-postgres` 或 `auth-mysql`）指向共享数据库。带 `fabric.seeds` 启动且 `fabric.allow_process_local` 没有列出 `auth` 时，`AuthPlugin` 拒绝启动。浏览器用 cookie 登录、JWT 与有状态 token 的边界、撤销合同见 [`AUTH.md`](AUTH.md)。

到这一步 `src/main.rs` 的完整内容是：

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
    // 启动前先解析自己的 config section：非法取值在绑定 listener 之前就失败。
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

### 验证

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/me
curl --silent --output /dev/null --write-out '%{http_code}\n' -H 'content-type: application/json' -d '{"name":"alice","password":"wrong"}' http://127.0.0.1:8080/login
TOKEN=$(curl --fail --silent -H 'content-type: application/json' -d '{"name":"alice","password":"correct horse battery"}' http://127.0.0.1:8080/login)
curl --fail -H "authorization: Bearer $TOKEN" http://127.0.0.1:8080/me
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST -H "authorization: Bearer $TOKEN" http://127.0.0.1:8080/me/logout
curl --silent --output /dev/null --write-out '%{http_code}\n' -H "authorization: Bearer $TOKEN" http://127.0.0.1:8080/me
```

预期输出，依次是未登录、密码错误、登录后读到 subject、撤销成功、撤销后的同一个 token：

```text output
401
401
1
204
401
```

## 12. HTTP 扩展：SSE、上传、静态文件、TLS 与 HTTP/2

前面的路由都是一问一答。本节给聊天后端加五样 HTTP 能力：浏览器用 Server-Sent Events（SSE）订阅房间公告，用 multipart 上传文件，从 `/assets` 读静态文件，按请求语言返回文案，以及 HTTP/2。进程内 TLS 只改配置，放在本节末尾说明。

SSE 不需要 feature，上传、静态文件、多语言文案、HTTP/2 与 TLS 分别在 facade feature `multipart`、`static-files`、`i18n`、`http2` 与 `tls` 后面。feature 没编入却在配置里打开对应能力时启动失败。各项合同见 [SPEC 第 5.1 节](SPEC.md#51-http)，独立可运行的版本见 [http-features 示例](../examples/http-features/README.md)。

`Cargo.toml` 的 `features` 加上 `multipart`、`static-files`、`i18n` 与 `http2`，完整内容是：

```toml
[package]
name = "chat-backend"
version = "0.1.0"
edition = "2021"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["seaorm-sqlite", "seaorm-migration", "search", "auth", "multipart", "static-files", "i18n", "http2"] }
```

### SSE：订阅房间公告

`kxed::sse::Sse::from_topic(&ctx, topic)` 把一个 topic 上的 `broadcast` 转成 `text/event-stream` 响应，每条 Event 发成一帧，`data` 与 WebSocket 客户端收到的 JSON 相同。它和第 3 节的 WebSocket 用同一套 topic：WebSocket 连接 `join` 的房间，SSE 也能订阅。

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

没有新事件时每 15 秒发一行注释帧，避免代理把空闲连接断开。客户端读得慢时进程内最多缓冲 64 条，满了丢新帧并计入 `kxed_http_sse_dropped_total`。要推送自己生成的流时用 `Sse::new(&ctx, stream)`，`stream` 产出 `Result<kxed::sse::Event, E>`。SSE 响应不受 `server.http.handler_timeout` 约束；停机时它先发 `event: kxed.drain` 与 `retry: 1000`，再正常结束，不记为退出错误。每条 SSE 流与 WebSocket 一样占一个 `server.connections.max_per_source` 来源名额和一个 `server.connections.max` 全局名额，同一来源超额时返回 429（code `source_busy`，带 `Retry-After: 1`），全局满时返回 503；经代理接入时把代理网段写进 `server.connections.exempt_sources`。

### 文件上传

handler 参数写 `kxed::extract::Multipart`，逐个字段读取。整个请求体受 `server.http.max_body_bytes`（默认 2 MiB）约束，超限时框架返回 413 并关闭连接。单个字段的大小与字段数由 handler 在读取循环里自己累计。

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

要保存文件时把 `chunk` 写进对象存储或本地目录，不要整段读进内存再写。多进程时上传的文件写到全部进程都能读到的存储，例如 `object-store` feature 的 S3 兼容存储。

### 静态文件

静态文件不写路由，在 `static_files.mounts` 里列出挂载点：`route` 是 URL 前缀，`dir` 是目录，相对路径按进程的工作目录解析。响应带强 ETag 与 `Cache-Control: public, max-age=3600`，支持条件请求；路径穿越和指向目录外的符号链接返回 404。挂载与业务路由经过同一组 Security 与 Auth 层，目录不存在或前缀与业务路由冲突时启动失败。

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

多进程时每个进程的目录内容要一致，用同一份 release 产物分发。

### 普通 HTTP 接口的多语言文案

普通 HTTP 与 JSON handler 的多语言文案用 facade feature `i18n`，不需要 Livecell。`I18nPlugin` 在启动时读取 `i18n.dir`（默认 `locales`）下的 `<语言>/*.ftl` Fluent 目录，目录不存在、FTL 有错或可协商的语言缺目录时启动失败。handler 参数 `RequestLocale` 按 `kxed_locale` cookie、`Accept-Language` 的顺序协商语言，`Accept-Language` 按 q 值从高到低尝试，都不在可协商集合里时回到 `i18n.default_locale`（默认 `en`）；账户里存了语言偏好时用 `prefer(Some(tag))` 重新协商，偏好排在 cookie 之后、请求头之前。

`i18n.supported` 留空时，`locales/` 下的每个子目录都是可协商的语言，默认语言 `en` 也必须有目录，所以英文与中文两个目录都要建。在工程根目录执行：

```bash exec
mkdir -p locales/en locales/zh-CN
printf 'greeting = Hello, { $name }\n' > locales/en/main.ftl
printf 'greeting = 你好，{ $name }\n' > locales/zh-CN/main.ftl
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

查不到的 key 依次查默认语言与 `en` 的目录，都没有时原样返回 key，并计入 `/metrics` 的 `kxed_i18n_missing_total`。错误响应的顶层 `error` code 不随语言变化，客户端按它判断，只有 `message` 换成本地化文案，规则见 [SPEC 第 1.1 节](SPEC.md#11-能力边界) 的 i18n 一行。用户在界面上切换语言时用 `RequestLocale::switch_cookie` 写 `kxed_locale` cookie，完整示例见 [examples/http-features](../examples/http-features/README.md) 的 `POST /locale`，配置键见 [`plugins/i18n/README.md`](../plugins/i18n/README.md)。同时打开 `validate` 时，`Valid<..>` 的字段错误也按协商出的语言查 `validation-<rule>` 渲染（规则 code 的下划线换成连字符，例如 `validation-length-min`），见第 2 节的请求体校验与 [校验文案](../plugins/i18n/README.md#校验文案)。Livecell 页面用同一套协商与回退规则，见 [`LIVECELL.md`](LIVECELL.md#界面语言)。

### HTTP/2 与 TLS

HTTP/2 只作用于公网 HTTP 端口，由 `server.http.h2.enabled` 打开。TLS 下按 ALPN 协商；明文下还要 `server.http.h2.h2c = true`，只支持客户端直接发 HTTP/2 前言（prior knowledge），不支持 `Upgrade: h2c`。HTTP/1 客户端照常可用，WebSocket 仍走 HTTP/1 升级。

进程内 TLS 打开 facade feature `tls`（aws-lc-rs）或 `tls-ring`（ring），再设 `server.tls.enabled`、`server.tls.cert_path` 与 `server.tls.key_path`。证书按 `server.tls.reload_interval`（默认 30 秒）轮询文件内容热加载，只有新连接使用新证书。management 端口始终明文。本机用自签证书试一次：

```bash
openssl req -x509 -newkey rsa:2048 -nodes -days 7 -subj '/CN=localhost' \
  -addext 'subjectAltName=DNS:localhost' -keyout /tmp/chat-tls.key -out /tmp/chat-tls.crt
KXED__SERVER__TLS__ENABLED=true \
KXED__SERVER__TLS__CERT_PATH=/tmp/chat-tls.crt \
KXED__SERVER__TLS__KEY_PATH=/tmp/chat-tls.key \
KXED__SERVER__HTTP__H2__ENABLED=true \
  cargo run
```

进程在前台运行，另开一个终端访问：

```bash
curl --cacert /tmp/chat-tls.crt --write-out '%{http_version}\n' https://localhost:8080/
```

这需要先把 `tls` 加进 `features`，本教程的验证不编入它。在反向代理或负载均衡上终止 TLS 同样可行，见 [`deploy/`](../deploy/README.md)。

静态文件挂载与证书热加载在 Tokio 阻塞线程池上读文件。目录或证书在挂起的网络卷上时，`#[kxed::tokio::main]` 的 runtime 在 `run()` 返回后会一直等这些读操作，进程停不下来。所以打开 `static-files` 或 `tls` 的应用把 `main` 写成同步函数，调用 `App::run_blocking()`：停机完成后它最多再等 10 秒就返回。下面的 `main` 从这里起改用这种写法。

到这一步 `src/main.rs` 的完整内容是：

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
    // 启动前先解析自己的 config section：非法取值在绑定 listener 之前就失败。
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

### 验证

这一节打开明文 h2c 启动：

```bash run
KXED__SERVER__HTTP__H2__ENABLED=true KXED__SERVER__HTTP__H2__H2C=true cargo run
```

读静态文件，上传一个文本字段和一个文件，再用 HTTP/2 前言直接请求首页：

```bash exec
curl --fail http://127.0.0.1:8080/assets/app.css
curl --fail -F title=report -F file=@public/app.css http://127.0.0.1:8080/uploads; echo
curl --silent --http2-prior-knowledge --output /dev/null --write-out '%{http_version}\n' http://127.0.0.1:8080/
```

预期输出：

```text output
body { margin: 0; }
{"fields":[{"name":"title","file_name":null,"bytes":6},{"name":"file","file_name":"app.css","bytes":20}]}
2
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

### gRPC

gRPC 服务挂在同一个公网 HTTP 端口上，与业务路由共用准入、连接名额与停机收尾，前提是打开 HTTP/2：明文部署设 `server.http.h2.enabled` 与 `server.http.h2.h2c`，TLS 部署按「HTTP/2 与 TLS」小节开 `tls`。本教程的聊天后端不接 gRPC，可编译、带测试的完整工程在 [grpc 示例](../examples/grpc/README.md)，下面说明接入的四步。

第一步，依赖与代码生成。kxed 依赖开 facade feature `grpc`，它隐含 `http2` 并提供 `kxed::grpc::status`。示例的 build script 用纯 Rust 的 protox 编译 `.proto`，再交给 `tonic_prost_build::compile_fds` 生成消息与 server、client，构建不需要本机装 protoc；依赖是 `tonic` 0.14（开 `codegen` 与 `router`）、`tonic-prost`、`prost` 0.14，build 依赖是 `protox` 与 `tonic-prost-build`。

第二步，把生成的 server 转成 axum router，经 `App::axum_router` 挂进应用：

<!-- 不编译：GreeterServer 与 GreeterService 由 grpc 示例的 .proto 生成和定义 -->
```rust,ignore
let grpc = tonic::service::Routes::new(GreeterServer::new(GreeterService)).into_axum_router();
let app = App::new().runtime_config(runtime).axum_router(grpc);
```

第三步，在 service 方法里取 `AppCtx`。生成的 trait 方法只收到 `tonic::Request<T>`，没有 axum extractor；框架在准入时把 `RequestContext` 放进请求扩展，tonic 把扩展原样带进 `tonic::Request`，所以用 `AppCtx::from_extensions(request.extensions())` 一行取得，没经过框架 pipeline 时它返回 503、code `request_context_unavailable`：

<!-- 不编译：方法签名由 tonic 生成的 trait 决定 -->
```rust,ignore
use kxed::grpc::status;

async fn archive(&self, request: Request<ArchiveRequest>) -> Result<Response<ArchiveReply>, Status> {
    let ctx = AppCtx::from_extensions(request.extensions()).map_err(status)?;
    let name = request.into_inner().name;
    let handle = ctx.submit(ArchiveGreeting { name }, TaskOptions::default()).await.map_err(status)?;
    Ok(Response::new(ArchiveReply { task_id: handle.id().to_string() }))
}
```

拿到的 `AppCtx` 与 HTTP handler 收到的相同：带本次请求的 request id 与 identity，能读 `App::provide` 与 plugin 注入的 state，也能提交 Task、发布 Event、调用 Resident 与推送。service 结构体不持有 `AppCtx`：state 在启动后才就绪，identity 每次请求都不同。

第四步，把错误转成 gRPC 状态。`?` 不能把 `AppErr` 或 `TaskSubmitError` 直接转成 `tonic::Status`，写 `.map_err(kxed::grpc::status)?`：`status` 收任何能转成 `AppErr` 的错误，message 与 HTTP 响应相同，code 写进元数据 `kxed-error`，`Retry-After` 写进 `retry-after`（503 没有显式退避时为 1），`with_detail` 字段写进 `kxed-<key>`（下划线换成连字符，例如 `kxed-task-id`），字段错误按 JSON 写进 `kxed-fields`；值不是可见 ASCII 时改写成同名加 `-bin` 的二进制元数据。gRPC code 先按 `CallFailure` 分类定，再按 HTTP 状态定：

| `AppErr` | gRPC code | 客户端怎么做 |
|---|---|---|
| 分类 `NotExecuted`（503，例如 `task_storage_unavailable`、`authentication_unavailable`） | `UNAVAILABLE` | 确定没有执行，按 `retry-after` 退避后原样重发 |
| 分类 `Indeterminate`（502、504，例如提交结果未知的 `commit_unknown`；也包括记录了该分类的 500） | `UNKNOWN` | 可能已经执行，先按 `kxed-task-id` 或 `kxed-schedule-id` 查询，不要直接重提；不用 `DEADLINE_EXCEEDED`，因为客户端常把它当超时直接重发 |
| 400、422 | `INVALID_ARGUMENT` | 改请求 |
| 401、403 | `UNAUTHENTICATED`、`PERMISSION_DENIED` | 重新登录或换身份 |
| 404 | `NOT_FOUND` | |
| 409 | `ABORTED` | 按 `kxed-error` 区分重复提交与状态冲突 |
| 412 | `FAILED_PRECONDITION` | |
| 413、429 | `RESOURCE_EXHAUSTED` | 429 按 `retry-after` 退避 |
| 408、结局已定的 504 | `DEADLINE_EXCEEDED` | |
| 501 | `UNIMPLEMENTED` | |
| 其余 4xx | `FAILED_PRECONDITION` | |
| 其余 5xx（含 `AppErr::internal` 与 io 错误） | `INTERNAL` | message 固定为 `internal error`，原文只在服务端日志 |

默认 `server.http.grpc.streaming = false`：整个请求体不超过 `server.http.grpc.max_message_bytes`，`handler_timeout` 照常计时，适合一元调用与短的服务端流。这种模式下超限的请求在 handler 之前被拒绝，回 HTTP 413、不带 `grpc-status`，不经上表：tonic 客户端看到 `INTERNAL` 或 `UNKNOWN`，消息里带 `413`。它确定没有执行，缩小请求后可以重发，不要按上表的 `UNKNOWN` 行去查询。客户端流、双向流或长时间的服务端流要设 `server.http.grpc.streaming = true`，此时不计 `handler_timeout`，按帧检查单条消息上限，超限回 `RESOURCE_EXHAUSTED`，完整规则见 [SPEC 第 1.1 节](SPEC.md#11-能力边界) 的 gRPC 一行。

### 服务端模板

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

`.html`、`.htm` 与 `.xml` 模板自动 HTML 转义，响应的 `Content-Type` 按同一模板名决定；渲染失败回 500，模板名与错误细节只写日志。可运行的版本是 [http-features 示例](../examples/http-features/README.md) 的 `GET /welcome`，过滤器、开发期热加载与扩展名规则见 [templates README](../plugins/templates/README.md)。

### 按账户限流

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

计数后端与 HTTP 层相同，多进程时选 Redis 才是全局额度。可运行、带测试的版本是 [plugin-stack 示例](../examples/plugin-stack/README.md) 的 `POST /private/notes/export`，规则见 [handler 内按主体限流](../plugins/security/README.md#handler-内按主体限流)。

## 13. 排查

先看进程自己的输出：`main` 返回的错误打印在 stderr，warn、error 与配置来源日志写在 stdout，`run()` 默认安装这份日志，调用了 `.without_logging()` 的应用要自己装 subscriber。启动成功时最后一行是 `kxed ready`，带版本与实际监听的全部地址。

| 现象 | 先看什么 | 处理 |
|---|---|---|
| 启动失败，错误含 `cannot be bound` | 错误里写出了配置键与地址，例如 `server.http.bind 127.0.0.1:8080 cannot be bound: Address already in use` | 用 `lsof -nP -iTCP:8080 -sTCP:LISTEN` 找占用者，停掉它或按第 7 节改端口；组网时 Fabric 缺省的 `7901` 是 UDP，用 `lsof -nP -iUDP:7901` |
| 改了配置没生效 | 启动日志里 `target` 为 `kxed::config` 的 `configuration loaded` 一行：`environment`、`config_dir`、`files`、`dotenv` 是实际读到的来源，`dotenv_ignored` 是被忽略的键名 | 确认文件在列出的 `config_dir` 下、文件名就是 namespace、环境变量以 `KXED__` 开头并用双下划线分层 |
| 启动失败，错误含 `selected but` 与 `does not exist` | `KXED_ENV` 指向的环境目录与 `.env.<env>` 都不存在 | 改正环境名，或建出 `config/environments/<env>/` |
| 启动失败，错误含 `have no schema owner` | 错误列出了没有任何 section 认领的 namespace | 改正拼错的键；应用自己的 namespace 用 `kxed::config_section!` 登记，或在 `App::start` 之前读一次，见第 7 节 |
| 启动或预检失败，错误含 `read by plugins this App does not register` | 配了某个 plugin 的 section，括号里的 plugin 却没注册 | 用 `App::plugin` 注册它，要连库才能构造时用 `App::plugins_with`；不用这个 plugin 就删掉这段配置。不要关 `config.strict`，那样这段配置会被静默忽略 |
| 看不到日志 | `RUST_LOG` 是否把需要的 target 过滤掉了 | 默认级别是 `info`；临时排查用 `RUST_LOG=debug cargo run`，只看框架某一部分时写 `RUST_LOG=info,kxed::config=debug` |
| `/readyz` 返回 503 | 正文第一行 `not ready`，之后每行一个 `reason:` | `starting` 是还没就绪；`draining` 是正在停机；`plugin <name>` 是该 plugin 的依赖不可用；`placement degraded` 是多进程放置视图不足 quorum，见第 8 节；`resident takeover pending` 是多进程冷启动或新进程加入时 Resident 接管门控还没第一次放行，等一个接管跨度（默认 7.5 秒）后自动消失 |
| 启动失败，错误含 `is reachable beyond loopback` 或 `server.management.bind is required` | HTTP 或 WebSocket 绑定了非回环地址 | 启用 `security` feature 并注册 `SecurityPlugin`（或显式设 `server.http.allow_without_security = true`），并配置 `server.management.bind`，见 [`SECURITY.md`](../SECURITY.md) |
| 带 `fabric.seeds` 启动失败，错误指名 Task 存储、cache、session、限流、search、认证存储或对象存储 | 进程内的存储在集群里每个进程一份 | 按 [扩容指南的进程内数据的判定](SCALING.md#进程内数据的判定) 换成该项的共享做法：Session、Cache 与限流启用 `cluster-backends` feature（逐项是 `session-redis`、`cache-redis`、`security-redis`），注册 `RedisPlugin` 并设 `redis.url`，让 `backend = "auto"` 选 Redis；对象存储换 `ObjectStorePlugin::new()` 加 `object_store.s3.*`。确实要按进程分裂时在 `fabric.allow_process_local` 里列出报错里的名字 |
| 启动失败，错误含 `security.trusted_proxy.policy` | 注册了 SecurityPlugin 且业务端口绑在回环之外 | 客户端直连时设 `peer`，入口代理覆盖写入 `X-Forwarded-For` 时设 `forwarded_headers`，见 [`SECURITY.md`](../SECURITY.md) |
| 编译失败，`help` 里出现 `kxed_resident::HandlesRegistered` | 报错首行指出的 Resident 类型与消息类型 | `HandlesRegistered` 是框架内部约束，不需要自己实现；按首行在该消息的 `impl Handles<..>` 上补 `#[kxed::handles]`，见第 6 节 |
| 发布前想确认配置 | `KXED_CONFIG_CHECK=1 cargo run` 的报告 | 退出码 0 是通过，78 是有错误，`error:` 行列出全部问题，见第 7 节 |
| 验证命令的输出与预期不一致 | `curl -s http://127.0.0.1:8080/metrics` 里对应的 `kxed_*` 指标，以及进程日志里同一时刻的 warn 与 error | 每次改完代码要重启进程；HTTP 错误响应带 JSON 的 `error` 字段时按第 2、4、6、9 节的 code 表判断原因 |

## 14. 下一步读哪一份

| 接下来要做的事 | 读这一份 |
|---|---|
| 给应用加业务 state、数据库连接池、后台常驻 service 或自己的 HTTP 中间件 | [`PLUGIN.md`](PLUGIN.md)，Plugin 是唯一扩展点，第 1 节五分钟能跑通一个 |
| 选用 Security、Session、Cache、Redis、Object Store、Templates 等官方插件 | [官方插件总表](../plugins/README.md)，列出每个插件的 facade feature 与配置入口 |
| 查任一配置键的默认值、环境变量写法与预检范围 | [配置参考](CONFIGURATION.md) |
| 公网暴露、来源地址采信与集群信任边界 | [`SECURITY.md`](../SECURITY.md) |
| 把房间、账号这类实体放到真实存储上，理解接管门控、fence 与容错边界 | [`RESIDENT.md`](RESIDENT.md) |
| 浏览器 cookie 登录、JWT、可撤销 token 与 session 的边界，多进程共享认证存储 | [`AUTH.md`](AUTH.md) |
| 网关与 worker 分开部署，按错误 code 重发 dispatch 调用 | [result-dispatch 示例](../examples/result-dispatch/README.md) |
| SSE、上传、静态文件、进程内 TLS 与 HTTP/2 的独立应用与测试 | [http-features 示例](../examples/http-features/README.md) |
| 发事务邮件，按 SMTP 结果重试或进死信 | [mailer 示例](../examples/mailer/README.md) |
| 用 `.proto` 生成的 gRPC 服务与 HTTP 共用端口 | [grpc 示例](../examples/grpc/README.md) |
| 换外部检索引擎、删除后同步索引、全量导入 | [search 示例](../examples/search/README.md)，引擎与配置见 [Search](../plugins/search/README.md) |
| 搞清楚框架给了什么、边界在哪、Task 与 Event 的生命周期差别 | [`MODEL.md`](MODEL.md) 是心智模型，[`SPEC.md`](SPEC.md) 是逐条产品行为 |
| 编写 CRUD 与关联页面 | [Fly 教程](FLY-GUIDE.md) 与 [Fly 合同](FLY.md) |
| 使用表格、字段、动作与面板组件 | [SDUI 合同](SDUI.md)，自定义字段与主题见 [扩展指南](LIVECELL-COMPONENT.md) |
| 给业务表加创建、修改与软删除的审计列，操作者取自 `current_actor()` | [审计字段](AUDIT.md) |
| 把 Resident 状态放进 SQL，用 fence 挡住前任的迟到写入 | [`examples/resident-sql`](../examples/resident-sql/README.md) |
| 密码加 TOTP 登录、租户与行级授权、跨节点重挂的完整多租户后台 | [fly-tenant 示例](../examples/fly-tenant/README.md) |
| Livecell 在多进程下的页面转发、跨进程推送、共享上传与重挂 | [livecell-cluster 示例](../examples/livecell-cluster/README.md) |
| 给业务 TCP 换成自己的分帧协议 | [custom-tcp-framer 示例](../examples/custom-tcp-framer/README.md) |
| 自定义 Plugin 的依赖、资源、托管任务与退出 | [plugin-lifecycle 示例](../examples/plugin-lifecycle/README.md) |
| 部署到容器、EC2 或 Kubernetes | [`deploy/`](../deploy/README.md)，自有应用的镜像见 [打包自有应用](../deploy/README.md#打包自有应用)，以及 [`README.md`](../README.md#多进程与数据) 的「多进程与数据」 |
| 定容量、看性能门槛和当前证据 | [`BENCH.md`](BENCH.md) |
| 从一个进程扩到多个进程，换掉进程内的数据并核对配置 | [扩容指南](SCALING.md) |
| 升级 kxed 后按破坏性变化逐项迁移 | [升级指南](UPGRADING.md) |
| 查会影响应用的未修复缺陷与缺少验证证据的行为 | [已知问题](KNOWN-ISSUES.md) 的「影响应用的已知问题」 |

可运行的参考实现在 [`examples/full-backend`](../examples/full-backend/README.md)：它在一个 binary 里覆盖本教程的全部能力，另加业务 TCP、业务 UDP、Map 与 MapReduce、放置亲和的结算 Task，以及 Security、Session、Cache、SeaORM、Auth 官方插件；WebSocket uid 取自 JWT subject，推送、广播与重型 Task 入口要求 operator JWT。

## 附录：进程的缺省行为

本附录集中写进程级的缺省行为。跑通前面各节不需要它们，部署、排查或改启动方式时再查。

| 项目 | 缺省行为 | 要改时 |
|---|---|---|
| `kxed::Result<T>` | 即 `Result<T, Box<dyn std::error::Error + Send + Sync>>`，只给 `main` 与组装 `App` 的函数用；它有意不进 prelude，handler 里的 `Result` 仍是标准库那个 | 不需要改 |
| 应用版本 | 由 `App::version` 给出，本教程不设 | `App::new().version(env!("CARGO_PKG_VERSION"))` 把版本写进就绪日志 `kxed ready` 与指标 `kxed_build_info{app_version}`，滚动发布时据此确认每个副本跑的版本 |
| 监听地址 | HTTP 监听 `127.0.0.1:8080`；内部 Fabric 在回环地址上监听内核分配的临时端口，不占固定端口，同机可以同时运行多个 kxed 应用；配置了 `fabric.seeds` 组网时，Fabric 缺省才是 `127.0.0.1:7900/tcp` 与 `127.0.0.1:7901/udp`。业务 TCP 与业务 UDP 是具名监听，用 `App::tcp(name, TcpService)`、`App::udp(name, UdpService)` 注册后才绑定 | 见第 7 节 |
| panic 策略 | kxed 把每个 handler 的 panic 收成一次 500 或一次连接关闭，这依赖 unwind | 不要在 `[profile.*]` 里设 `panic = "abort"`：abort 下任何一个 handler panic 都会结束整个进程，readiness 与停机合同不再成立。用 abort 构建的 binary 启动时写一条 warn |

`run()`、`run_blocking()` 与 `supervise()` 在启动前安装进程日志：按 `RUST_LOG`（默认 `info`）过滤，按 `KXED_LOG_FORMAT`（`text` 或 `json`，默认 `text`）选择格式，非阻塞写 stdout，缓冲 8192 行，写不过来时丢弃新行并计数，计数由 `/metrics` 的 `kxed_log_dropped_lines_total` 导出。两个变量取值非法时 `run()` 返回错误。进程已经装了全局 `tracing` subscriber 时沿用它。要换过滤条件或格式时写 `.logging(kxed::logging::Logging::new().filter("info,kxed::config=debug"))`；自己安装 subscriber 时写 `.without_logging()`。应用自己的日志写 `kxed::tracing::info!(..)`，facade 再导出了 tracing，不必另外依赖它。

两种 `spawn_blocking` 停机时表现不同。`PluginTasks::spawn_blocking` 跑在框架自有的有界 worker 上，停机到期后框架不再等它，进程照常退出。`tokio::task::spawn_blocking` 与 `tokio::fs` 跑在 Tokio 阻塞线程池：卡在慢盘或挂起的网络卷上时，`App::run()` 返回后 `#[kxed::tokio::main]` 的 runtime 析构会一直等它们，这时再发 SIGTERM 或 SIGINT 也不会退出。框架的静态文件挂载（`static-files`）与证书热加载（`tls`）同样走这个线程池。handler 用到它们的应用，以及打开 `static-files` 或 `tls` 的应用，都用同步的 `fn main()` 调用 `App::run_blocking()`：它在 facade 自建的多线程 runtime 上运行 `run()`，停机完成后 runtime 最多再等 10 秒就返回，卡住的阻塞任务不会让进程挂住。启动后还要执行业务步骤、需要 `App::supervise()` 的应用自己用 `kxed::tokio::runtime::Builder::new_multi_thread().enable_all().build()` 建 runtime，`block_on` 跑完之后调用 `runtime.shutdown_timeout(..)`，写法见 [SPEC 第 13 节](SPEC.md#13-生命周期)。
