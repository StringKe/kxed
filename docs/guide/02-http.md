# HTTP 路由

本篇写两个 HTTP handler：一个读 typed 配置，一个校验请求体后回显。

## 写代码

新建 `Cargo.toml`：

```toml
[package]
name = "guide-http"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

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

`src/main.rs`：

```rust
mod web;

use kxed::prelude::*;

#[kxed::tokio::main]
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

handler 与 extractor 都是 axum 的：handler 用 axum extractor，返回任何 `IntoResponse`。kxed 额外给两件东西：`AppCtx` 取 typed state 与 typed config，`AppErr` 表达带状态码的错误。`AppCtx` 是 `FromRequestParts` extractor，可以出现在参数表的任何位置，只有消费 body 的 `Json` 必须放最后。

`Deserialize` 与 `Serialize` 来自 prelude。应用没有直接依赖 serde，prelude 的 derive 生成的代码经 facade 找到 serde，其余 `#[serde(..)]` 属性照常生效。

## 验证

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

## 路由与错误写法

路由表是 `kxed::Router`，不是 `axum::Router`：`App::routes` 把它以 `&mut` 交给闭包，方法返回 `&mut Router`，可以连写，但不能写 `Router::new().route(..)` 再按值传递。

| 要做的事 | `kxed::Router` 上的写法 |
|---|---|
| 注册路由 | `route(path, get(h))`，或简写 `get(path, h)`、`post(path, h)`；`route` 接受 axum 的 `MethodRouter` |
| WebSocket | `ws(path, handler)`，与 `App::ws` 相同 |
| tower 或 axum 中间件 | `map_axum(\|routes\| routes.layer(..))`，闭包拿到的是 `kxed::AxumRouter`（即 `axum::Router`），axum 的 `layer`、`route_layer`、`fallback` 都在它上面调用 |
| 挂一组子路由 | `nest_axum(prefix, axum_router)` |
| 合并现成的 axum 路由 | `merge_axum(axum_router)`，或在 `App` 上调用 `axum_router(axum_router)` |
| 未匹配时的响应 | `fallback(handler)` |

axum 的 `layer` 只包住调用时已经注册的路由，所以 `map_axum` 写在路由之后。facade 再导出了 `kxed::tower_http`，默认带 `trace`、`timeout`、`limit` 三组 layer，压缩与静态文件在 `compression`、`static-files` feature 后面。SSE、文件上传与静态文件见 [HTTP 扩展](14-http-extras.md)，TLS 与 HTTP/2 见 [TLS 与 gRPC](15-tls-grpc.md)。

下面的写法给业务路由的响应加 `Cache-Control: no-store`，并把一组 axum 路由挂到 `/admin` 下：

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

所有 handler（HTTP、WebSocket、业务 TCP、业务 UDP、Task、Event、Resident）与 `metrics_renderer` 都跑在同一批 Tokio worker 上，Fabric 的收发也在其中。future 每次 poll 内不得做阻塞 I/O、同步查库、长时间持锁或重 CPU 计算；这类工作交给 `PluginTasks::spawn_blocking`、`tokio::task::spawn_blocking`（`tokio::fs` 也建在它上面）或异步驱动。

超时只能在 `.await` 处取消 future，抢占不了一次没有让出的 poll，阻塞的 handler 会让同一 worker 上的心跳、探针与其他连接一起变慢。两种 `spawn_blocking` 停机时的差别见[进程缺省行为](../CONFIGURATION.md#进程缺省行为)。

| `AppCtx` 方法 | 返回 | 用途 |
|---|---|---|
| `state::<T>()` | `Option<Arc<T>>` | 取 `App::provide` 或 Plugin 在 `start` 里经 `PluginRun::provide` 装进 `AppState` 的 typed state。框架自带的有 `kxed::ConfigRepository`、`kxed::TaskService` 与 `kxed::HttpDrainSignal` |
| `require_state::<T>()` | `Result<Arc<T>, AppErr>` | 缺失时 500、code `state_missing`，handler 直接 `?` |
| `config::<T>()` | `Result<Arc<T>, ConfigError>` | 解析一个 `ConfigSection`，缺省值来自 `T::defaults()`，解析结果按类型缓存 |
| `identity()` | `Option<Arc<Identity>>` | 当前路由 primary guard 的身份，没有认证 plugin 时恒为 `None` |
| `identity_for(guard)` | `Option<Arc<Identity>>` | 指定 guard 的身份，一次请求可同时带多个 guard 的身份 |
| `request_context()` | `Option<&RequestContext>` | request id、cancellation 与 request 级 state |

其他上下文按同一规则取：`TaskCtx`、`MapCtx`、`ReduceCtx` 与 `ResidentCtx` 直接提供 `state` 与 `require_state`，`Ws`、`Tcp`、`Udp` 不直接提供；表里其余方法（包括 `config`）在任何上下文上都经 `ctx.app()` 取得的 `AppCtx` 调用，例如 `ctx.app().config::<T>()`、`ws.app().require_state::<T>()`。

业务自己的 state 可以在组装时用 `App::new().provide(value)` 注入，handler 用 `ctx.require_state::<T>()?` 取回。需要启动、健康检查或停机收尾的资源（连接池、后台 service）由 Plugin 提供，写法见 [`PLUGIN.md`](../PLUGIN.md) 第 1 节；[Search](12-search.md) 篇写了一个建表用的 Plugin。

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
| `AppErr::from(task_error)` | Task 提交、状态、结果与 Cron 的错误，见[后台任务](04-tasks.md#提交与读取结果的错误) |
| `AppErr::from(resident_error)` | Resident 调用错误，见 [Resident](06-resident.md) |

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

框架自己产生的错误一律带 code，业务的 `AppErr` 可以不带 code，也可以自带，客户端据此区分两者。例外是固定响应体 `internal error` 的 500（`AppErr::internal`、`String`、io 与配置错误的转换）：它们不带 code，`CallFailure::code()` 返回 `app_error`。

`AppErr` 实现 `From<Reject>`，所以 handler 里对返回 `Result<_, Reject>` 的框架调用可以直接写 `?`。prelude 与根路径 `kxed::StatusCode` 都导出 `StatusCode`，它与 `kxed::axum::http::StatusCode`、`kxed_core::StatusCode` 是同一个类型。

官方 plugin 的错误同样实现 `CallFailure` 与到 `AppErr` 的转换，handler 直接 `?`：`CacheError`、`SearchError`、`AuthError`、`PasswordVerifyError`、`AuthorizationError`、`CsrfError`、`ObjectStoreError`（存储不可用或超时 503 `object_store_unavailable`，对象不存在 404 `object_store_not_found`，其余 500 `object_store_error`，响应文本固定）。

SeaORM 的 `DbErr` 与 tower-sessions 的 `session::Error` 是第三方类型，孤儿规则不允许直接实现到 `AppErr` 的转换。SeaORM 的结果在 `?` 前加 `.db()`，例如 `txn.commit().await.db()?`：`DbResultExt::db` 把 `DbErr` 转成 `DbError`，`?` 再转成 `AppErr` 或带 `From<DbError>` 的业务错误枚举。

session 错误写 `.map_err(SessionError::from)?`（`kxed::plugins::seaorm::{DbError, DbResultExt}`、`kxed::plugins::session::SessionError`）。两者的响应文本固定，`DbErr` 与 session 错误原文可能带连接串、SQL 或会话内容，不进响应：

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

请求体的结构校验交给 facade feature `validate`：handler 参数写 `kxed::extract::Valid<Json<T>>`（`Form`、`Query` 同理），`T` 上用 `kxed::garde` 的 derive 声明规则。校验失败返回 422，code 是 `validation_failed`，逐字段的文案在响应的 `fields` 里。

同一批错误另在 `violations` 数组里带稳定的规则 code 与参数，例如 `{"field":"username","rule":"length_min","params":{"min":"3"},"message":".."}`，客户端按 `rule` 判断而不是比对文案。

注册了 [HTTP 扩展](14-http-extras.md)的 `I18nPlugin` 时，文案按请求协商的语言从 `validation-length-min` 这类 Fluent key 渲染，key 与参数约定见 [plugins/i18n 的校验文案](../../plugins/i18n/README.md#校验文案)。

garde 的 derive 展开固定引用 `::garde`，没有改路径的属性，所以打开 `validate` 的应用要在 `Cargo.toml` 里另外直接依赖同版本的 `garde`（当前 0.23），这是应用只依赖 `kxed` 的唯一例外。本篇手写校验，不打开这个 feature；完整写法见 [examples/http-features](../../examples/http-features/README.md) 的 `POST /signup`。

## 自动化测试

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

要测多进程行为时用 `kxed::testing::TestCluster`（只支持 Unix）：`TestCluster::builder(binary).nodes(3).start()` 用同一个 binary 起 3 个进程，全部监听绑 `127.0.0.1:0`，Task 存储共用一个 SQLite 文件，`expected_nodes` 取进程数。

`node(i)` 返回该进程写出的地址文件，另有 `kill`、`stop`、`resume`、`restart` 与 `wait_live_nodes` 制造故障并等待成员收敛。`stop` 在 Linux 上避开节点持有共享 SQLite 写锁的瞬间再冻结，其他系统直接冻结，冻结落在写锁窗口时其余节点的 Task 写入会挂到 `resume`。

## 参考

- [`PLUGIN.md`](../PLUGIN.md)：Plugin 提供的 state 与资源
- [SPEC 第 5.1 节](../SPEC.md#51-http)：HTTP 合同与上下文表
- [examples/http-features](../../examples/http-features/README.md)：请求体校验与多语言文案
