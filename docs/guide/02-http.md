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

handler 是普通的 axum handler，返回任何 `IntoResponse`；prelude 的 `Json`、`Form`、`Query`、`Path` 是 kxed 的 extractor，用法与 axum 相同，解析失败时返回带 `error` 码的 JSON（见下文「返回错误」）。kxed 另给两样东西：`AppCtx` 取 typed state 与 typed config，`AppErr` 表达带状态码的错误。`AppCtx` 是 extractor，可以放在参数表任意位置，消费 body 的 `Json` 放最后。

`#[derive(ConfigSection)]` 把这个 struct 登记成配置的一段。namespace 取类型名去掉 `Config` 后缀的 snake_case，本例是 `chat`，要改时写 `#[config(namespace = "..")]`。

带 `#[config(default = ..)]` 的字段有缺省值，缺省值按字段类型在编译期检查；没写 default 的字段必填，缺了启动失败，报错写出键名和对应的环境变量。`check` 函数在 `config check` 预检与启动时各执行一次，返回的文本进入同一条配置错误。

`main` 不需要先读配置：编入 binary 的 section 在启动前都会读取并校验。取值来源与优先级见[配置](08-config.md)。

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
| 注册路由 | `route(path, get(h))`，或简写 `get`、`post`、`put`、`patch`、`delete(path, h)`；`route` 接受 prelude 的 `get`、`post` 等返回的 `MethodRoute`，它记下方法，`./app routes` 据此列出；交给原生 `kxed::axum::Router` 时写 `.into_axum()` |
| 不限方法的路由，例如第三方回调 | `any(path, h)`；它也接收 GET，读 cookie 且有副作用的 handler 用 `post` 限定方法。几种方法共用一个 handler 写 `route(path, kxed::http::on(filter, h))` |
| 现成的 axum `MethodRouter` | `route(path, kxed::http::MethodRoute::from_axum(r))`；直接传给 `route` 是类型不符的编译错误，见 [排查表](troubleshooting.md) |
| WebSocket | `ws(path, handler)`，与 `App::ws` 相同 |
| 一组路由共用前缀与中间件 | `group(prefix, \|group\| { .. })`，组内照常写 `route`、`get`、`post`，`group.layer(..)` 只包这一组，见 [路由分组与局部中间件](#路由分组与局部中间件) |
| 全部业务路由的 tower 或 axum 中间件 | `map_axum(\|routes\| routes.layer(..))`，闭包拿到的是 `kxed::axum::Router`，`layer`、`route_layer`、`fallback` 都在它上面调用 |
| 挂现成的 axum Router | `nest_axum(prefix, axum_router)`，`./app routes` 只列出一行挂载，不展开其下的路由 |
| 合并现成的 axum 路由 | `merge_axum(axum_router)`，或在 `App` 上调用 `axum_router(axum_router)` |
| 未匹配时的响应 | `fallback(handler)` |

同一路径同一方法登记两次、同形路径的参数名不同（`/notes/{id}` 与 `/notes/{note}`）这类 axum 会 panic 的组合，不论用哪种写法都成为启动错误：`route`、`get`、`post` 等按路径登记的写法报 `conflicting HTTP route <path>: ..`，`map_axum`、`merge_axum`、`nest_axum`、`fallback` 与 `App::axum_router` 报 `conflicting axum router: ..`。`config check` 预检同样列出，检查项见 [配置手册](../CONFIGURATION.md#检查项)。

axum 的 `layer` 只包住调用时已经注册的路由，所以 `map_axum` 写在路由之后；中间件只给一条或一组路由用时，写法见 [路由分组与局部中间件](#路由分组与局部中间件)。`kxed::tower_http` 默认带 `trace`、`timeout`、`limit` 三组 layer。SSE、上传与静态文件见 [HTTP 扩展](14-http-extras.md)，TLS 与 HTTP/2 见 [TLS 与 gRPC](15-tls-grpc.md)。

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
        .route("/", get(index))
        .group("/admin", |admin| {
            admin.get("/stats", stats);
        })
        .map_axum(|routes| routes.layer(from_fn(no_store)));
});
```

全部 handler 与 Fabric 收发共用同一批 Tokio worker。一次 poll 里不做阻塞 I/O、同步查库、长时间持锁或重 CPU 计算，这类工作交给 `tokio::task::spawn_blocking`、`PluginTasks::spawn_blocking` 或异步驱动。超时只能在 `.await` 处取消 future，阻塞的 handler 会拖慢同一 worker 上的心跳与其他连接。

### 返回错误

handler 返回 `Result<_, AppErr>`，常用构造如下：

| 写法 | HTTP 状态 |
|---|---|
| `AppErr::bad_request(m)`、`not_found(m)`、`conflict(m)`、`unprocessable(m)` | 400、404、409、422，`m` 原样发给客户端 |
| `AppErr::new(status, m)` | 由 `status` 指定，`m` 原样发给客户端 |
| `AppErr::unauthorized()`、`AppErr::forbidden()` | 401 `unauthorized`、403 `forbidden`，业务的「未登录」「无权限」也用它们 |
| `AppErr::internal(detail)`、`?` 一个 `String`、io 错误或配置错误 | 500，响应体固定为 `internal error`，原文只进日志 |
| `.with_code(code)`、`.with_detail(key, value)`、`.with_field_error(field, m)`、`.with_retry_after(d)` | 附加机器码、平铺字段、字段级错误与 `Retry-After`，响应改为 JSON |

请求解析失败时 handler 不会运行，框架直接返回 JSON 错误：JSON 语法错误或字段类型不符是 400 `invalid_json`，缺 `Content-Type: application/json` 是 415 `unsupported_media_type`；`Form` 的字段解不开是 400 `invalid_form`，带请求体时缺 `Content-Type: application/x-www-form-urlencoded` 同样是 415 `unsupported_media_type`；查询串与路径参数解不开分别是 400 `invalid_query` 与 `invalid_path`。

`StatusCode` 在 prelude 里，具名路径是 `kxed::http::StatusCode`。响应体的完整规则见 [SPEC 第 5.1 节](../SPEC.md#51-http)。

框架与官方 plugin 的错误都能直接 `?`：Task、Resident、Event 的调用错误，`CacheError`、`AuthError`、`ObjectStoreError` 等。打开 seaorm 系 feature 后 SeaORM 的 `DbErr` 也直接 `?`，session plugin 的 `Session` extractor 方法返回的 `SessionError` 同样如此。官方 plugin 错误的状态码与 code 见 [SPEC 第 3.2 节](../SPEC.md#32-官方插件和请求-pipeline)，框架错误见 [SPEC 第 12 节](../SPEC.md#12-有界接纳和错误语义)。

副作用之后的 `?` 是例外。框架的过载错误（例如 `ctx.emit` 满载时的 `Reject::Busy`）转成 503 并带 `Retry-After`，表示「确定未执行」，客户端和网关会自动重发。订单已经写入之后再这样返回，重发会再下一单。这种位置写 `.after_side_effect()?`，它把 503 改成 500，响应不再提示重发。

下单的写法：

<!-- 不编译：只示意写法，orders::insert 与 OrderPlaced 由应用自己定义 -->
```rust,ignore
async fn place_order(ctx: AppCtx, Json(order): Json<NewOrder>) -> Result<Json<OrderId>, AppErr> {
    let id = orders::insert(&ctx, &order).await?;
    ctx.emit(OrderPlaced { id }).await.after_side_effect()?;
    Ok(Json(id))
}
```

能调整顺序时，把可能过载的调用放在写入之前更简单。规则见 [SPEC 第 5.1 节](../SPEC.md#51-http)。

请求体的结构校验用 facade feature `validate`：参数写 `kxed::http::extract::Valid<Json<T>>`，`T` 上用 garde 的 derive 声明规则，失败返回 422 `validation_failed`。

garde 的 derive 展开引用 `::garde`，打开这个 feature 的应用要另外直接依赖同版本的 `garde`，版本跟随 kxed 根 `Cargo.toml` 的 `[workspace.dependencies]`（当前 0.23，写 `garde = { version = "0.23", features = ["derive"] }`）；版本不一致时编译报 garde 的 trait 不匹配。完整写法见 [examples/http-features](../../examples/http-features/README.md) 的 `POST /signup`。

## 路由分组与局部中间件

一组路由共用前缀与中间件时写 `group`。闭包拿到 `kxed::http::RouteGroup`，登记路由的方法与 `Router` 相同，路径接在前缀之后，`layer` 只包这一组。中间件照 handler 的写法取 `AppCtx`：

<!-- 不编译：片段，index、stats、users、export 与 no_store 由应用自己定义 -->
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

`layer` 只在 `RouteGroup` 上，顶层的 `Router` 没有这个方法；`map_axum`、`merge_axum`、`fallback` 只在顶层。写错位置编译不过，rustc 的报错不带改法，首行与改法见[排查表](troubleshooting.md)。中间件按范围选写法，三种范围的顺序规则各不相同：

| 范围 | 写法 | 顺序规则 |
|---|---|---|
| 单条路由 | 中间件加在 `MethodRoute` 上：`get(h).layer(..)`，包住这条路由的全部方法，`get(a).layer(x).post(b)` 的 GET 与 POST 都经过 `x` | 多个 `layer` 按书写顺序执行 |
| 一组路由 | `group(prefix, \|group\| { .. })` 里调用 `group.layer(..)`；只为共用中间件时前缀写 `""` | 与写在组内的位置无关，整组都经过；多个 `layer` 按书写顺序执行 |
| 全部业务路由 | `map_axum(\|routes\| routes.layer(..))`，见 [路由与错误写法](#路由与错误写法) | 只包住调用时已经登记的路由，所以写在全部 `route` 之后；写在它后面的路由不经过这层，启动时没有提示 |

组内的路由按完整路径登记，`./app routes` 逐条列出方法与路径，组里的路径以 `/` 开头，`"/"` 就是前缀本身。组可以嵌套，外层的中间件也包住内层，多个 `layer` 按书写顺序执行。中间件拿到的 `request.uri()` 是完整路径；它不在未匹配的请求上运行，鉴权类中间件不会把 404 改成 401。

组内的路由同样经过 Security 与 Auth 层，handler 照常写 `AppCtx`。中间件到不了 WebSocket 路由，所以带 `layer` 的组里不能写 `ws`，放行写在 WebSocket handler 里。现成的 axum Router 用 `nest_axum(prefix, ..)` 挂上，它在 `./app routes` 里只有一行挂载。写错的分组与路径冲突都是启动错误，清单见 [配置手册](../CONFIGURATION.md#检查项)。

## 上下文的方法

任何上下文写法相同：`AppCtx`、`Ws`、`Tcp`、`Udp`、`TaskCtx`、`MapCtx`、`ReduceCtx`、`ResidentCtx` 都直接调用下表的方法，方法来自 prelude 匿名引入的 trait。例外是 Livecell 页面动作：它没有 `AppCtx`，先经 `LivecellPlugin::app_ctx()` 取得的 `LivecellAppCtx` 拿到它，见 [页面动作调用 kxed 能力](../LIVECELL.md#页面动作调用-kxed-能力)。

| 方法 | 返回 | 用途 |
|---|---|---|
| `state::<T>()` | `Option<Arc<T>>` | 取 `App::provide`、`App::provide_with` 或 Plugin 装进的 typed state；框架自带 `kxed::config::ConfigRepository`、`kxed::task::TaskService` 与 `kxed::http::HttpDrainSignal` |
| `require_state::<T>()` | `Result<Arc<T>, AppErr>` | 缺失时 500 `state_missing`，日志写出调用位置和改法 |
| `config::<T>()` | `Result<Arc<T>, ConfigError>` | 读一个 `ConfigSection`，结果按类型缓存 |
| `environment()` | `Result<String, ConfigError>` | 本进程的配置环境（`KXED_ENV`），例如 `local`、`production` |
| `app()` | `&AppCtx` | 业务辅助函数统一收 `&AppCtx`，调用处写 `ctx.app()` |
| `require_identity().await` / `require_identity_for(guard).await` | `Result<Arc<Identity>, AppErr>` | 必须已登录：没有身份 401，认证存储暂时不可用 503 |
| `grants().await` / `grants_for(guard).await` | `Result<Grants, AppErr>` | 当前身份的角色与权限，失败时与 `require_identity` 同一判定 |
| `require_role(role).await` / `require_permission(permission).await` | `Result<(), AppErr>` | 缺少角色或权限 403 `forbidden`，没有身份 401 |

`identity()`、`identity_for(guard)` 与 `request_context()` 只在带请求的上下文上有意义，即 `AppCtx` 与 `Ws`。Task 与 Resident 不继承 HTTP 身份，上面的身份与权限方法在这些上下文上返回 401，全部上下文的对照见 [SPEC 第 5.1 节](../SPEC.md#51-http)。

身份与权限方法在任何上下文都是 async，写 `.await?`。HTTP 请求上 `require_identity` 直接返回准入时认证的身份，不访问认证存储，`grants` 与 `require_*` 对 token 身份每次读一次认证记录以取作用域，不再调用账户 validator；WebSocket 连接上每次调用复查身份，登出或撤销后返回 401，见 [认证合同的撤销与活动](../AUTH.md#撤销与活动)。收 `&AppCtx` 的业务辅助函数在两种上下文里得到同样的判定：

```rust
async fn me(ctx: &AppCtx) -> Result<String, AppErr> {
    let identity = ctx.require_identity().await?;
    Ok(identity.subject().to_owned())
}
```

必须已登录的 handler 写 `let me = ctx.require_identity().await?;`，认证存储暂时不可用时的 503 带 `Retry-After`，客户端不会因此清掉登录态。按角色或权限放行写 `ctx.require_role("admin").await?`，见 [认证教程的角色与权限](13-auth.md#角色与权限)。

业务 state 在组装时注入：值现成时写 `App::new().provide(value)`，要从配置构造时写 `provide_with(|config| Ok(Mailer::new(config.config::<MailConfig>()?)))`，闭包参数是 `ConfigRepository`，读 section 与 handler 里一样写 `config::<T>()`。闭包同步执行，预检同样执行它。需要连库、健康检查或停机收尾的资源由 Plugin 提供，见 [`PLUGIN.md`](../PLUGIN.md) 第 1 节。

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

Task 与 Event 的键以 `(声明名字, key)` 为作用域，在全部调用者之间共享：同一个键的重发复用首个提交者的 Task 或事件，内容不同时返回 `IdempotencyConflict`。所以 `IdempotencyKeyHeader` 给客户端键加上调用方作用域，两个已登录用户发出相同的键得到两条记录；键按用户隔离，不按租户隔离。

全部匿名请求共享同一个作用域，两个匿名客户端发出相同的键会命中同一条记录，所以匿名接口的客户端键要用随机 UUID 这类猜不到的值，需要隔离时先让调用方登录。键的格式、长度上限与认证存储故障时的 503 见 [SPEC 第 7.4 节](../SPEC.md#74-deadlineretry-和幂等)。

自己在 handler 里拼键交给 `.key(..)` 时，用同一个作用域：`.key(IdempotencyKeyHeader::scope(ctx.request_context(), &key)?)`。

可运行的版本是 [full-backend 示例](../../examples/full-backend/README.md) 的 `POST /tasks/sleep`。

## 关系数据库

关系数据库用官方的 `SeaOrmPlugin`：打开 facade feature `seaorm-sqlite`（PostgreSQL、MySQL 分别是 `seaorm-postgres`、`seaorm-mysql`），建表要迁移时再加 `seaorm-migration`，在 `config/database.toml` 写 `url`。handler 用 `ctx.db()?` 取连接，SeaORM 的 `DbErr` 直接 `?`。

新增与按 id 查询的写法：

<!-- 不编译：片段，note 实体、NewNote 与 Migrator 由应用自己定义，完整工程见 Search 一篇与 plugin-stack 示例 -->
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

`SeaOrmPlugin::migrate` 在发布连接之前执行迁移，多个进程同时启动时只有取得迁移锁的进程执行。实体与迁移的完整写法是 [Search](12-search.md) 一篇的 `src/archive.rs`，连接池、健康探测与业务表迁移见 [SeaORM plugin](../../plugins/seaorm/README.md#state-与-lifecycle)，带审计列与测试的 CRUD 见 [plugin-stack 示例](../../examples/plugin-stack/README.md)。

## 自动化测试

上面的 curl 是手工验证。自动化测试在 `[dev-dependencies]` 里写 `kxed = { git = "https://github.com/StringKe/kxed.git", features = ["testing"] }`，用 `kxed::testing::TestApp` 在回环临时端口上启动整个 `App`：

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

这段测试放在 binary 自己的模块里：写进 `src/tests.rs`，文件开头写 `use crate::web;` 与 `use kxed::prelude::*;`，再在 `src/main.rs` 加一行 `#[cfg(test)] mod tests;`，然后运行 `cargo test`。不要放进 `tests/` 目录，那里的集成测试引用不到 binary crate 里 `pub(crate)` 的 `web::echo`。

| `TestApp` 方法 | 作用 |
|---|---|
| `start(app)` | 没有调用 `App::config` 时使用 `kxed::testing::config()`：全部 listener 绑 `127.0.0.1:0`，Task 存储为内存 SQLite，不读工作目录的配置文件与环境变量；调用过时按传入的 loader 原样启动 |
| `url(path)` | 完整 URL |
| `get(path)`、`post(path)`、`request(method, path)` | 返回 `reqwest::RequestBuilder`，`kxed::testing::reqwest` 是同一个 crate |
| `ws(path)`、`ws_with(path, headers)` | WebSocket 握手，返回 `TestWs`；握手被拒时返回 `TestWsError::Rejected` |
| `tcp(name)`、`udp(name)` | 连到具名的业务 TCP、UDP 监听 |
| `shutdown()` | 走完整停机路径 |

测试要给某个配置键赋值时，在 `kxed::testing::config()` 上覆盖，回环绑定与内存存储照样保留：

<!-- 不编译：片段，app 与 SECRET 由测试自己定义 -->
```rust,ignore
let loader = kxed::testing::config().with_override("auth.jwt.secret", SECRET)?;
let running = kxed::testing::TestApp::start(app.config(loader)).await?;
```

测试要读应用自己的配置目录时，把读目录的 loader 交给 `kxed::testing::ephemeral(loader)`：目录里的键保留，监听同样改绑回环临时端口，Task 存储换成内存 SQLite。

`TestApp` 解引用到 `Running`，`running.require_state::<T>()` 与 `running.app()` 照常可用。同一测试进程同一时刻只运行一个 `App`，并行测试按顺序排队。注册了 SecurityPlugin 时，带 Cookie 的写请求要显式加 `Origin` 头，否则 CSRF 检查返回 403。

Task 与 Event 在测试里真实执行，断言它们不需要替身：handler 返回 `handle.id()` 时，测试用 `running.app().lookup_task::<T>(&id).await?.output().await?` 等到结果；Event 订阅者执行完后断言它写下的业务状态，轮询等待的上限用 `kxed::testing::EVENT_LIMIT`。

多进程行为用 `kxed::testing::TestCluster`（只支持 Unix）：`TestCluster::builder(binary).nodes(3).start()` 用同一个 binary 起 3 个进程，另有 `kill`、`stop`、`resume`、`restart` 与 `wait_live_nodes` 制造故障并等待成员收敛。

## 参考

- [SPEC 第 5.1 节](../SPEC.md#51-http)：HTTP 合同、`AppErr` 响应规则与上下文表
- [SPEC 第 3.2 节](../SPEC.md#32-官方插件和请求-pipeline)：官方 plugin 错误与数据库错误的状态码
- [SPEC 第 12 节](../SPEC.md#12-有界接纳和错误语义)：框架错误的状态码
- [`PLUGIN.md`](../PLUGIN.md)：Plugin 提供的 state 与资源
- [examples/http-features](../../examples/http-features/README.md)：请求体校验与多语言文案
