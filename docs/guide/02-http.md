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

`src/main.rs`：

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

handler 是普通的 axum handler，返回任何 `IntoResponse`；prelude 的 `Json`、`Form`、`Query`、`Path` 是 kxed 的 extractor，用法与 axum 相同，解析失败时返回带 `error` 码的 JSON（见下文「返回错误」）。kxed 另给两样东西：`AppCtx` 取 typed state 与 typed config，`AppErr` 表达带状态码的错误。`AppCtx` 是 extractor，可以放在参数表任意位置，消费 body 的 `Json` 放最后。取发起请求的客户端地址写 `ClientIp` 参数，反向代理之后的配置见 [客户端 IP](15-tls-grpc.md#客户端-ip)。

`#[derive(ConfigSection)]` 把这个 struct 登记成配置的一段。namespace 取类型名去掉 `Config` 后缀的 snake_case，本例是 `chat`，要改时写 `#[config(namespace = "..")]`。

带 `#[config(default = ..)]` 的字段有缺省值，缺省值按字段类型在编译期检查；没写 default 的字段必填，缺了启动失败，报错写出键名和对应的环境变量。`check` 函数在 `config check` 预检与启动时各执行一次，返回的文本进入同一条配置错误。`main` 不需要先读配置：编入 binary 的 section 在启动前都会读取并校验。取值来源与优先级见[配置](08-config.md)。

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

`App::routes` 把路由表 `kxed::http::Router` 以 `&mut` 交给闭包，方法返回 `&mut Router`，可以连写。它不是 `axum::Router`，不能写成 `Router::new().route(..)` 再按值传递。

| 要做的事 | `kxed::http::Router` 上的写法 |
|---|---|
| 注册路由 | `route(path, get(h))`，一条路由多个方法写 `get(a).post(b)`；`route` 接受 prelude 的 `get`、`post` 等返回的 `MethodRoute`，它记下方法，`./app routes` 据此列出；交给原生 `kxed::axum::Router` 时写 `.into_axum()`。`get(path, h)`、`post(path, h)` 等是同一登记的简写，教程与示例统一写 `route` |
| 同时登记路由与 OpenAPI 文档（facade feature `openapi`） | `api(routes!(h))`，handler 上写 `#[utoipa::path]`；一次 `routes!` 只放同一路径上的 handler，见 [JSON API 的 OpenAPI 文档](19-api.md#openapi-文档) |
| 不限方法的路由，例如第三方回调 | `any(path, h)`；它也接收 GET，读 cookie 且有副作用的 handler 用 `post` 限定方法。几种方法共用一个 handler 写 `route(path, kxed::http::on(filter, h))` |
| 现成的 axum `MethodRouter` | `route(path, kxed::http::MethodRoute::from_axum(r))`；直接传给 `route` 编译不过，报错写出这个改法 |
| WebSocket | `ws(path, handler)`，与 `App::ws` 相同 |
| 一组路由共用前缀与中间件 | `group(prefix, \|group\| { .. })`，组内照常写 `route`，`group.layer(..)` 只包这一组，见 [路由分组与局部中间件](#路由分组与局部中间件) |
| 全部业务路由的 tower 或 axum 中间件 | `layer(..)`，包住全部业务 HTTP 路由，与写在哪一行无关；同一张表里有 WebSocket 路由（含 `App::ws` 登记的）或没有 HTTP 路由时启动失败，改法见 [路由分组与局部中间件](#路由分组与局部中间件) |
| 改写整张 axum graph | `map_axum(\|routes\| ..)`，闭包拿到的是 `kxed::axum::Router`，`nest`、`merge`、`with_state` 等在它上面调用 |
| 挂现成的 axum Router | `nest_axum(prefix, axum_router)`，`./app routes` 只列出一行挂载，不展开其下的路由 |
| 合并现成的 axum 路由 | `merge_axum(axum_router)`，或在 `App` 上调用 `axum_router(axum_router)`；后者丢弃这个 Router 自带的 fallback（例如 tonic `Routes::into_axum_router()` 回 UNIMPLEMENTED 的那个），前者把它带成应用兜底 |
| 未匹配时的响应 | `fallback(handler)` |

同一路径同一方法登记两次、同形路径的参数名不同（`/notes/{id}` 与 `/notes/{note}`）这类 axum 会 panic 的组合，不论用哪种写法都成为启动错误：`route`、`get`、`post` 等按路径登记的写法报 `conflicting HTTP route <path>: ..`，`map_axum`、`merge_axum`、`nest_axum`、`fallback` 与 `App::axum_router` 报 `conflicting axum router: ..`。`config check` 预检同样列出，检查项见 [配置手册](../CONFIGURATION.md#检查项)。

中间件在全局、分组与单条路由上都写 `layer`，规则见 [路由分组与局部中间件](#路由分组与局部中间件)。`kxed::tower_http` 默认带 `trace`、`timeout`、`limit` 三组 layer。SSE、上传与静态文件见 [HTTP 扩展](14-http-extras.md)，TLS 与 HTTP/2 见 [TLS 与 gRPC](15-tls-grpc.md)，给路由起名、按名字生成链接、资源路由与 API 弃用响应头见 [路由进阶](21-routing.md)。

下面的写法把一组路由放到 `/admin` 下，并给全部业务路由的响应加 `Cache-Control: no-store`：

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

全部 handler 与 Fabric 收发共用同一批 Tokio worker。一次 poll 里不做阻塞 I/O、同步查库、长时间持锁或重 CPU 计算，这类工作交给 `tokio::task::spawn_blocking`、`PluginTasks::spawn_blocking` 或异步驱动。超时只能在 `.await` 处取消 future，阻塞的 handler 会拖慢同一 worker 上的心跳与其他连接。

### 返回错误

handler 返回 `Result<_, AppErr>`，常用构造如下：

| 写法 | HTTP 状态 |
|---|---|
| `AppErr::bad_request(m)`、`conflict(m)`、`unprocessable(m)` | 400、409、422，`m` 原样发给客户端 |
| `AppErr::not_found()` | 404 `not_found`，message 固定为 `not found`，与 Policy 返回 `Decision::NotFound` 的响应逐字节相同；要别的 404 文案时写 `AppErr::new(StatusCode::NOT_FOUND, m)` |
| `AppErr::new(status, m)` | 由 `status` 指定，`m` 原样发给客户端 |
| `AppErr::unauthorized()`、`AppErr::forbidden()` | 401 `unauthorized`、403 `forbidden`，业务的「未登录」「无权限」也用它们 |
| `AppErr::internal(detail)`、`?` 一个 `String`、io 错误或配置错误 | 500，响应体固定为 `internal error`，原文只进日志；结果未知，幂等重试与持久订阅会重发 |
| `AppErr::wiring(detail)` | 500，响应同 `AppErr::internal`；用于接线与开发期用法错误（缺 plugin 或登记、模板名写错、路由声明与提取器不符），重试结果不变，所以结局已定，不重发 |
| `AppErr::invariant(detail)` | 500，响应同 `AppErr::internal`；用于服务端自己的数据违反不变量（库里读出的值不合规则），之前的写入可能已提交，同样结局已定，不重发 |
| `.with_code(code)`、`.with_detail(key, value)`、`.with_field_error(field, m)`、`.with_retry_after(d)` | 附加机器码、平铺字段、字段级错误与 `Retry-After`，响应改为 JSON |

请求解析失败时 handler 不会运行，框架直接返回 JSON 错误：JSON 语法错误或字段类型不符是 400 `invalid_json`，缺 `Content-Type: application/json` 是 415 `unsupported_media_type`；`Form` 的字段解不开是 400 `invalid_form`，带请求体时缺 `Content-Type: application/x-www-form-urlencoded` 同样是 415 `unsupported_media_type`；查询串与路径参数解不开分别是 400 `invalid_query` 与 `invalid_path`。

`StatusCode` 在 prelude 里，具名路径是 `kxed::http::StatusCode`。响应体的完整规则见 [SPEC 第 5.1 节](../SPEC.md#51-http)。

框架与官方 plugin 的错误都能直接 `?`：Task、Resident、Event 的调用错误，`CacheError`、`AuthError`、`ObjectStoreError` 等。打开 seaorm 系 feature 后 SeaORM 的 `DbErr` 也直接 `?`，session plugin 的 `Session` extractor 方法返回的 `SessionError` 同样如此。官方 plugin 错误的状态码与 code 见 [SPEC 第 3.2 节](../SPEC.md#32-官方插件和请求-pipeline)，框架错误见 [SPEC 第 12 节](../SPEC.md#12-有界接纳和错误语义)。

副作用之后的 `?` 是例外。框架的过载错误（例如 `ctx.emit` 满载时的 `Reject::Busy`）转成 503 并带 `Retry-After`，表示「确定未执行」，客户端和网关会自动重发。订单已经写入之后再这样返回，重发会再下一单。这种位置写 `.after_side_effect()?`，它把 503 改成 500，响应不再提示重发。能调整顺序时，把可能过载的调用放在写入之前更简单。规则见 [SPEC 第 5.1 节](../SPEC.md#51-http)。

下单的写法：

<!-- 不编译：只示意写法，orders::insert 与 OrderPlaced 由应用自己定义 -->
```rust,ignore
async fn place_order(ctx: AppCtx, Json(order): Json<NewOrder>) -> Result<Json<OrderId>, AppErr> {
    let id = orders::insert(&ctx, &order).await?;
    ctx.emit(OrderPlaced { id }).await.after_side_effect()?;
    Ok(Json(id))
}
```

请求体的结构校验用 facade feature `validate`：参数写 `kxed::http::extract::Valid<Json<T>>`，`T` 上用 garde 的 derive 声明规则，失败返回 422 `validation_failed`。

要查库才能判定的字段错误（邮箱已被占用、引用的记录不存在）在 handler 里构造 `FieldViolation`，交给 `ValidationRejection::new_localized`，handler 另收一个 `headers: HeaderMap` 参数供它协商语言，例如 `return Err(ValidationRejection::new_localized(&ctx, &headers, [FieldViolation::new("email", "unique", "email is already taken")]).into());`。

响应与 `Valid` 拒绝的形状相同，`violations[].rule` 是这里写的规则 code，装了 i18n plugin 时文案按本次请求的语言查 `validation-<rule>`，与声明式校验同一套 Fluent 文案。`with_field_error` 只写 `fields`，不带 `violations`，也不参与本地化。Fluent key 见 [i18n README 的校验文案](../../plugins/i18n/README.md#校验文案)。

服务端渲染的表单校验失败后要带字段错误与原输入重新显示时，写法见 [templates README 的表单校验失败后重渲染](../../plugins/templates/README.md#表单校验失败后重渲染)；先重定向再显示时用 session 闪存 `flash_input` 与 `take_input`，见 [Session README 的闪存与表单回显](../../plugins/session/README.md#闪存与表单回显)。

garde 的 derive 展开引用 `::garde`，打开这个 feature 的应用要另外直接依赖同版本的 `garde`，版本跟随 kxed 根 `Cargo.toml` 的 `[workspace.dependencies]`（当前 0.23，写 `garde = { version = "0.23", features = ["derive"] }`）；版本不一致时编译报 garde 的 trait 不匹配。完整写法见 [examples/http-features](../../examples/http-features/README.md) 的 `POST /signup`。

## 路由分组与局部中间件

一组路由共用前缀与中间件时写 `group`。闭包拿到 `kxed::http::RouteGroup`，登记路由的方法与 `Router` 相同，路径接在前缀之后，`layer` 只包这一组。按角色或权限放行写 `require_role(role)` 或 `require_permission(permission)`（prelude 已引入），判定与 handler 里的 `ctx.require_role(..).await?` 相同：没有登录 401，缺少角色或权限 403 `forbidden`，请求体解析之前就拒绝。其余中间件照 handler 的写法取 `AppCtx`：

<!-- 不编译：片段，index、stats、users、export 与 no_store 由应用自己定义 -->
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

中间件在三种范围上都写 `layer`，规则只有一条：`layer` 包住它所在的整个范围，与写在哪一行无关，同一范围的多个 `layer` 按书写顺序执行，外层范围的先执行。

| 范围 | 写法 |
|---|---|
| 全部业务路由 | 顶层 `router.layer(..)` |
| 一组路由 | `group(prefix, \|group\| { .. })` 里调用 `group.layer(..)`；只为共用中间件时前缀写 `""` |
| 单条路由 | 加在 `MethodRoute` 上：`get(h).layer(..)`，包住这条路由的全部方法，`get(a).layer(x).post(b)` 的 GET 与 POST 都经过 `x` |

`map_axum`、`merge_axum`、`fallback` 改写整张 axum graph，只在顶层，写进组里编译不过。组内的路由按完整路径登记，`./app routes` 逐条列出方法与路径，组里的路径以 `/` 开头，`"/"` 就是前缀本身。组可以嵌套，外层的中间件也包住内层，多个 `layer` 按书写顺序执行。中间件拿到的 `request.uri()` 是完整路径；它不在未匹配的请求上运行，鉴权类中间件不会把 404 改成 401。

中间件到不了 WebSocket 路由、`fallback` 与 plugin 注册的路由：写了 `layer` 的范围里再登记 `ws` 是启动错误，顶层与组都一样；要同时有 WebSocket 与全局中间件时，把 HTTP 路由和 `layer` 放进 `group("", ..)`，`ws` 留在顶层，WebSocket 的放行写在 handler 里。写了 `layer` 却没有 HTTP 路由的范围也是启动错误。

组内的路由同样经过 Security 与 Auth 层，handler 照常写 `AppCtx`。现成的 axum Router 用 `nest_axum(prefix, ..)` 挂上，它在 `./app routes` 里只有一行挂载。写错的分组与路径冲突都是启动错误，清单见 [配置手册](../CONFIGURATION.md#检查项)。

## 上下文的方法

任何上下文写法相同：`AppCtx`、`Ws`、`Tcp`、`Udp`、`TaskCtx`、`MapCtx`、`ReduceCtx`、`ResidentCtx` 都直接调用下表的方法，方法来自 prelude 匿名引入的 trait。例外是 Livecell 页面动作：它没有 `AppCtx`，先经 `LivecellPlugin::app_ctx()` 取得的 `LivecellAppCtx` 拿到它，见 [页面动作调用 kxed 能力](../LIVECELL.md#页面动作调用-kxed-能力)。

| 方法 | 返回 | 用途 |
|---|---|---|
| `state::<T>()` | `Option<Arc<T>>` | 取 `App::provide`、`App::provide_with` 或 Plugin 装进的 typed state；框架自带 `kxed::config::ConfigRepository` 与 `kxed::task::TaskService` |
| `require_state::<T>()` | `Result<Arc<T>, AppErr>` | 缺失时 500 `state_not_registered`，日志写出调用位置和改法 |
| `config::<T>()` | `Result<Arc<T>, ConfigError>` | 读一个 `ConfigSection`，结果按类型缓存 |
| `environment()` | `Result<String, ConfigError>` | 本进程的配置环境（`KXED_ENV`），例如 `local`、`production` |
| `app()` | `&AppCtx` | 业务辅助函数统一收 `&AppCtx`，调用处写 `ctx.app()` |
| `http_drain_signal()` | `Result<Arc<HttpDrainSignal>, AppErr>` | HTTP 进入 drain 的信号：SSE、long-poll 这类自定义长响应 select `draining()` 后主动结束，见 [SPEC 的 Server-Sent Events](../SPEC.md#server-sent-events-与长响应) |
| `client_ip()` | `Option<IpAddr>` | 发起请求的客户端地址，部署在反向代理之后时按 `security.trusted_proxy.*` 还原；HTTP handler 与 WebSocket 连接的 `AppCtx` 上有值（WebSocket 取握手请求的地址），业务 TCP 与 UDP、Task、Resident 的上下文里是 `None`；handler 参数写 `ClientIp`（prelude 已引入）直接得到地址，不要自己读 `X-Forwarded-For`，见 [TLS 与 gRPC 的客户端 IP](15-tls-grpc.md#客户端-ip) |
| `require_identity().await` / `require_identity_of(guard).await` | `Result<Arc<Identity>, AppErr>` | 必须已登录：没有身份 401，认证存储暂时不可用 503 |
| `grants().await` / `grants_of(guard).await` | `Result<Grants, AppErr>` | 当前身份的角色与权限，失败时与 `require_identity` 同一判定 |
| `require_role(role).await` / `require_permission(permission).await` | `Result<(), AppErr>` | 缺少角色或权限 403 `forbidden`，没有身份 401 |
| `authorize(action, &resource).await` / `can(action, &resource).await` | `Result<(), AppErr>` / `Result<bool, AppErr>` | 按 `App::policy` 登记的 Policy 判定这个对象，见 [对象级授权](13-auth.md#对象级授权) |
| `crypto()` / `signer()` | `Result<Crypto, AppErr>` / `Result<Signer, AppErr>` | 用 `app.key` 加解密、签发签名 URL 与 token，见 [加密与签名](18-signing-webhooks.md#加密与签名) |
| `push(uid, event).await` / `broadcast(topic, event).await` / `disconnect_user(uid, reason)` | 见 [WebSocket](03-websocket.md#推送与广播) | 推送给用户、广播给 topic、关闭用户在全集群的连接；`submit`、`emit`、`resident` 见第 4、6、7 篇 |
| plugin 提供的方法 | 各 plugin 的句柄 | 开对应 feature 并注册 plugin 后可用，没注册时 500 `state_not_registered`：`db()`、`db_of(name)`、`db_dialect()`、`db_connections()`、`transaction(attempts, work)` 与 `transaction_of(name, attempts, work)`（[关系数据库](16-database.md)）、`cache()` 与 `cache_scope()`、`object_store()` 与 `object_store_of(name)`、`rate_limiter()`、`render_template(..)`、`i18n()`（见 [HTTP 扩展](14-http-extras.md) 各节）、`session_scope()` 与 `session_reader()`（[Session README](../../plugins/session/README.md)）、`redis()`（[Redis README](../../plugins/redis/README.md)）、`http()`（[JSON API](19-api.md)）、`search()`（[Search](12-search.md)）、`notify(&to, n)` 与 `notifications(&to)`（[通知](17-notifications.md)）、`auth_sessions()`、`auth_sessions_of(guard)`、`default_guard()`（读 `auth.default_guard`，Task 与订阅这类没有请求身份的代码按账户 id 拼收件人时用，见 [通知](17-notifications.md#写代码)）、`password_verifier()`、`two_factor_login()`、`two_factor_login_of(guard)`、`totp_setup(accounts)`、`totp_setup_of(guard, accounts)`、`recent_auth()`、`accounts()` 与 `authorization()`（[认证](13-auth.md)、[JSON API 的用户账户](19-api.md#用户账户与登录)）、`livecell()`、`fly_accounts()`、`fly_two_factor()` 与 `livecell_uploads()`（[Livecell](../LIVECELL.md)、[Fly](../FLY.md)）、`residents()`（[Resident](06-residents.md)，放置观察见 [RESIDENT](../RESIDENT.md)） |

`identity()`、`identity_of(guard)` 与 `request_context()` 只在带请求的上下文上有意义，即 `AppCtx` 与 `Ws`。Task 与 Resident 不继承 HTTP 身份，上面的身份与权限方法在这些上下文上返回 401，全部上下文的对照见 [SPEC 第 5.1 节](../SPEC.md#51-http)。

身份与权限方法在任何上下文都是 async，写 `.await?`。HTTP 请求上 `require_identity` 直接返回准入时认证的身份，不访问认证存储，`grants` 与 `require_*` 对 token 身份每次读一次认证记录以取作用域，不再调用账户 validator；WebSocket 连接上的身份与权限方法会复查认证记录，登出或撤销后返回 401，见 [认证合同的撤销与活动](../AUTH.md#撤销与活动)。收 `&AppCtx` 的业务辅助函数在两种上下文里得到同样的判定：

```rust
async fn me(ctx: &AppCtx) -> Result<String, AppErr> {
    let identity = ctx.require_identity().await?;
    Ok(identity.subject().to_owned())
}
```

必须已登录的 handler 写 `let me = ctx.require_identity().await?;`，认证存储暂时不可用时的 503 带 `Retry-After`，客户端不会因此清掉登录态。按角色或权限放行写 `ctx.require_role("admin").await?`，见 [认证教程的角色与权限](13-auth.md#角色与权限)。

业务 state 在组装时注入：值现成时写 `App::new().provide(value)`，要从配置构造时写 `provide_with(|config| Ok(Mailer::new(config.config::<MailConfig>()?)))`，闭包参数是 `ConfigRepository`，读 section 与 handler 里一样写 `config::<T>()`。闭包同步执行，预检同样执行它。需要连库、健康检查或停机收尾的资源由 Plugin 提供，见 [`PLUGIN.md` 第 1 节](../PLUGIN.md#1-五分钟跑通一个-plugin)。

`App::routes` 的路由表不带 axum state，prelude 因此不导出 axum 的 `State`，handler 一律用 `ctx.require_state::<T>()?` 取依赖。

## 幂等键请求头

客户端会重发同一请求时，handler 参数写 `Option<kxed::http::extract::IdempotencyKeyHeader>`，交给 Task 或 Event 的 `.maybe_key(..)`：

<!-- 不编译：片段，PlaceOrder 与 NewOrder 由应用自己定义，完整工程见 full-backend 示例 -->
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

它读 `Idempotency-Key` 请求头：没有这个头时是 `None`，等于不设键；值为空或不是可见 ASCII 时返回 400，加上作用域后超过 `kxed::limits::MAX_IDEMPOTENCY_KEY_BYTES` 的在 `.await` 时返回 400，两处的 code 都是 `task_invalid_idempotency_key`。必须带键的接口把参数写成 `IdempotencyKeyHeader`，缺这个头时同样返回这个 400。

`IdempotencyKeyHeader` 给客户端键加上调用方作用域：已登录用户之间按用户隔离，全部匿名请求共享一个作用域，所以匿名接口的客户端键要用随机 UUID 这类猜不到的值，作用域格式与错误见 [SPEC 第 7.4 节](../SPEC.md#74-deadlineretry-和幂等)。自己在 handler 里拼键交给 `.key(..)` 时，用同一个作用域：`.key(IdempotencyKeyHeader::scope(ctx.request_context(), &key)?)`。可运行的版本是 [full-backend 示例](../../examples/full-backend/README.md) 的 `POST /tasks/sleep`。

## 自动化测试

上面的 curl 是手工验证。自动化测试用 `kxed::testing::TestApp` 在回环临时端口上启动整个 `App`，它在 kxed 的 `testing` feature 里，只给测试打开。

在 `Cargo.toml` 末尾追加：

```toml
[dev-dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["testing"] }
```

新建 `src/tests.rs`：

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

`src/main.rs` 挂上测试模块，到这一步 `src/main.rs` 的完整内容是：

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

然后运行 `cargo test`。测试写在 binary 自己的模块里，不放进 `tests/` 目录：那里的集成测试引用不到 binary crate 里 `pub(crate)` 的 `web::echo`。下表各方法的细节见 [`crates/kxed/src/testing/README.md`](../../crates/kxed/src/testing/README.md)。

| `TestApp` 方法 | 作用 |
|---|---|
| `start(app)`、`shutdown()`、`url(path)` | 没有调用 `App::config` 时使用 `kxed::testing::config()`：全部 listener 绑 `127.0.0.1:0`，不读工作目录的配置文件与环境变量，Task 存储在 `tasks.storage.url` 与业务库都没写时是内存 SQLite；调用过时按传入的 loader 原样启动。`shutdown()` 走完整停机路径，`url` 返回完整 URL |
| `get(path)`、`post`、`put`、`patch`、`delete`、`request(method, path)`、`get_json(path)`、`post_json(path, &body)`、`put_json`、`patch_json`、`delete_json` | 返回 `TestRequest`，`.await` 后得到 `TestResponse`。断言有 `assert_status`、`assert_json`（子集）、`assert_json_path`（JSON Pointer）、`assert_error_code`、`assert_header`、`assert_see`、`assert_dont_see`、`assert_redirect(location)`，失败消息带状态码与响应体；测试客户端不跟随重定向。`*_json` 带 `Accept: application/json`。`TestRequest` 上的 `header`、`with_token`、`with_basic_auth`、`query`、`json`、`form`、`body` 与出站 `HttpRequest` 同名同参；流式响应用 `send()` 拿 `reqwest::Response` |
| `client()`、`acting_as(principal).await`、`acting_as_on(guard, principal).await`、`session_client()` | 返回 `TestClient`，请求写法与 `TestApp` 相同。`client()` 是匿名客户端，`client().with_token(token)` 给它带上 bearer；`acting_as` 两个签发真实 token（`auth` feature），被拒时 panic；`session_client` 保存 cookie 并补同源 `Origin` |
| `tasks()?`、`drain_tasks()`、`perform(task)` | 本进程的 `TaskService`，`tasks()` 返回 `Result<Arc<TaskService>, AppErr>`；等积压里的 Task 执行完；提交一个 Task 并返回结局。见 [Task 的测试](04-tasks.md#测试) |
| `clock()` | `TestClock`：`freeze()`、`travel(duration)`、`travel_to(time)`、`travel_back()`。签名、认证记录与身份的过期以及进程内限流按它判断，handler 里用 `ctx.now()` 读同一时间；Task 存储的到期与 Cron 不受影响，见 [crates/kxed/src/testing/README.md](../../crates/kxed/src/testing/README.md) |
| `ws(path)`、`ws_with(path, headers)`、`tcp(name)`、`udp(name)` | WebSocket 握手返回 `TestWs`，被拒时返回 `TestWsError::Rejected`；`tcp`、`udp` 连到具名的业务 TCP、UDP 监听。`TestWs` 有 `send_json`、`recv_json::<T>()`、`assert_receive_json(value)` 与 `assert_no_frame()` |
| `submissions::<T>()` | `start` 之后本进程准入成功的 Task `T` 提交，按提交顺序，每条带解回的 `input` 与提交选项；`.within(&txn)` 的提交在事务提交、本进程领取时才出现，按领取顺序排，回滚或关掉 `tasks.execution.enabled` 时不出现，见 [Task 的测试](04-tasks.md#测试) |
| `emitted::<E>()`、`assert_emitted::<E>(\|event\| ..)`、`assert_emitted_times::<E>(n)`、`assert_nothing_emitted()` | `start` 之后本进程经 `emit` 发布成功的 Event `E`，按发布顺序，断言失败时按 JSON 列出记录；`.within(&txn)` 的发布在事务提交、本进程执行提交后派发时才出现，回滚或关掉 `tasks.execution.enabled` 时不出现，见 [Event 的测试](07-events.md#测试) |
| `broadcasts::<E>(topic)`、`pushes::<E>(uid)`、`assert_broadcast::<E>(topic, \|event\| ..)`、`assert_pushed::<E>(uid, \|event\| ..)`、`assert_broadcast_times::<E>(topic, n)`、`assert_pushed_times::<E>(uid, n)`、`assert_nothing_broadcast()`、`assert_nothing_pushed()` | `start` 之后本进程 `ctx.broadcast`、`ctx.push` 返回 `Ok` 的 `E`，按投递顺序，断言失败时按 JSON 列出同一目标上的记录；没有连接加入 topic、对方离线（`Ok(false)`）也算，返回错误的不在内 |

测试要给某个配置键赋值时，写 `kxed::testing::config().with_override("auth.jwt.secret", SECRET)?` 再交给 `App::config`，回环绑定照样保留；只覆盖 `database.url` 就能测 `.within(&txn)` 的条件见 [Task 的测试](04-tasks.md#测试)，它的记录异步出现，断言前用 `wait_until(what, |app| ..)` 以 `EVENT_LIMIT` 为上限等待。要读应用自己的配置目录时，把读目录的 loader 交给 `kxed::testing::ephemeral(loader)`：目录里的键保留，监听同样改绑回环临时端口。

`TestApp` 解引用到 `Running`，`running.require_state::<T>()` 照常可用；`app.app()` 是 `Running` 的固有方法，返回 `&AppCtx`，不引入 prelude 也能直接写，与 `RunningPluginHarness::app()` 同名同形。注册了 SecurityPlugin 时，带 Cookie 的写请求要带同源 `Origin`，`session_client()` 会自动补上。`cargo test` 把同一 binary 的测试跑在一个进程里，各测试的 `TestApp` 按启动顺序排队；`cargo nextest run` 每个测试一个进程，互不排队，测试多时用它。

Task 与 Event 在测试里真实执行，断言它们不需要替身：handler 返回 `handle.id()` 时，测试从响应体读出 id 字符串 `id`，用 `running.app().lookup_task::<T>(&id).await?.output().await?` 等到结果（手里是 `TaskId` 时按值传，字符串传引用）；Event 订阅者执行完后断言它写下的业务状态，轮询等待的上限用 `kxed::testing::EVENT_LIMIT`。

多进程行为用 `kxed::testing::TestCluster`（只支持 Unix）：`TestCluster::builder(binary).nodes(3).start()` 用同一个 binary 起 3 个进程，另有 `kill`、`stop`、`resume`、`restart` 与 `wait_live_nodes` 制造故障并等待成员收敛。

## 参考

- [SPEC 第 5.1 节](../SPEC.md#51-http)：HTTP 合同、`AppErr` 响应规则与上下文表
- [SPEC 第 3.2 节](../SPEC.md#32-官方插件和请求-pipeline)：官方 plugin 错误与数据库错误的状态码
- [SPEC 第 12 节](../SPEC.md#12-有界接纳和错误语义)：框架错误的状态码
- [`PLUGIN.md`](../PLUGIN.md)：Plugin 提供的 state 与资源
- [examples/http-features](../../examples/http-features/README.md)：请求体校验与多语言文案
- [JSON API](19-api.md)：列表分页 `PageQuery` 与 `Collection`、OpenAPI 文档
