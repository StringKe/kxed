# 编写 kxed 插件

[kxed-core](../README.md) · [插件生命周期示例](../../../examples/plugin-lifecycle/README.md)

需要让多个应用共用路由、连接池或后台任务时，实现 `kxed_core::plugin::Plugin`。应用通过 `App::plugin` 注册。

| 任务 | 查阅位置 |
| --- | --- |
| 建立插件并测试 | [最小示例](#1-五分钟跑通一个-plugin)、[测试清单](#11-用-pluginharness-测试) |
| 提供状态、声明依赖 | [生命周期钩子](#3-plugin-trait-的完整表面)、[依赖声明](#7-声明依赖)、[配置](#8-typed-configsection) |
| 接受请求 | [HTTP](#5-注册-http-路由)、[WebSocket](#6-注册-websocket-handler) |
| 管理后台工作 | [选择任务和角色](#9-managed-task)、[批次暂停和恢复](#按批领取工作)、[周期心跳](#记录健康心跳) |
| 判断能否服务与排查失败 | [就绪检查](#10-health-与-readiness)、[失败回滚](#4-lifecycle-与-rollback)、[调试记录](#为调试请求提供记录) |
| 集成到宿主 | [应用入口](#12-挂进应用)、[运维命令](#13-贡献运维命令)、[存储后端](#15-插件存储后端) |

## 1. 五分钟跑通一个 Plugin

创建插件包，按以下内容设置 `Cargo.toml`。`testing` 只在测试时启用。

```toml
[package]
name = "kxed-plugin-greeting"
version = "0.0.19-alpha"
edition = "2024"

[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git", branch = "main" }

[dev-dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["testing"] }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

在 `src/lib.rs` 中写入插件。`build` 注册问候语，`start` 挂载路由。`merge_main` 接收 `kxed_core::http::Router`。

```rust
use kxed_core::http::{Router, get};
use kxed_core::plugin::{HttpStage, Plugin, PluginBuild, PluginResult, PluginRun};
use kxed_core::{AppCtx, AppErr};

pub struct Greeting {
    pub prefix: String,
}

#[derive(Default)]
pub struct GreetingPlugin;

impl Plugin for GreetingPlugin {
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.provide(Greeting {
            prefix: "hello".to_owned(),
        })?;
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.http_transform(HttpStage::ApplicationHooks, |graphs| {
            graphs.merge_main(Router::new().route("/greeting", get(greeting)))
        })
    }
}

async fn greeting(ctx: AppCtx) -> Result<String, AppErr> {
    let greeting = ctx.require_state::<Greeting>()?;
    Ok(format!("{}\n", greeting.prefix))
}
```

把测试加到同一个文件末尾。它在内存中请求 `GET /greeting`，核对状态和插件提供的问候语，再关闭插件。

<!-- 不编译：测试模块接在上一块 src/lib.rs 末尾，引用 super::GreetingPlugin -->
```rust,ignore
#[cfg(test)]
mod tests {
    use super::GreetingPlugin;
    use kxed_core::http::{Body, Request, Router, StatusCode, to_bytes};
    use kxed_core::testing::PluginHarness;

    #[tokio::test]
    async fn plugin_serves_its_route_through_one_lifecycle() {
        let mut running = PluginHarness::new()
            .plugin(GreetingPlugin)
            .boot_http(Router::new(), None)
            .await
            .unwrap();

        let request = Request::builder()
            .uri("/greeting")
            .body(Body::empty())
            .unwrap();
        let response = running.http().unwrap().call_oneshot(request).await;
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(&bytes[..], b"hello\n");

        running.shutdown().await.unwrap();
    }
}
```

将插件加入应用后，访问 `/greeting` 应收到 `hello` 和换行符。完整注册写法见[应用入口](#12-挂进应用)。

## 2. 依赖边界

插件依赖 `kxed-core`，宿主依赖插件。避免插件反向引入主包 `kxed`。协议适配和任务扩展可按需启用 `kxed-runtime` 的 `procedure` 或 `task`。框架内部的 Fabric 由宿主管理。

- 第三方库版本与宿主保持一致，尤其是设置套接字时的 `socket2`。
- 预执行迁移可用 `DatabaseConfig::connect()` 复用 `database` 配置。SQLite 遇锁时会在 `database.startup_timeout` 内重试。
- 仓库内的依赖规则见[目录职责](../../../docs/maintainers/LAYOUT.md)。

## 3. `Plugin` trait 的完整表面

每个插件类型在一个宿主内只能注册一次。使用 `PluginId::of::<P>()` 标识类型。异步钩子跨 `.await` 保存的值须满足 `Send`。

| 生命周期钩子 | 同步性 | 调用时机与顺序 | 失败后果 |
|---|---|---|---|
| `declare` | 同步 | 注册时立即执行一次，声明依赖、能力与发布项 | panic 转为 `PluginError::Lifecycle{ phase: Register }` |
| `build` | 同步 | 按拓扑正序，仅校验配置与注入同步状态 | 清空 state 进入 `LifecyclePhase::Failed`，不跑停止钩子 |
| `start` | async | 按拓扑正序获取外部资源、挂载路由与受管协程 | 触发已进入 `start` 插件的逆序 rollback |
| `ready` | async | 按拓扑正序核验就绪，全部通过后开放准入 | 触发逆序 rollback |
| `begin_drain` | async（受预算约束） | 逆拓扑停止接纳新工作，整轮完成后才进 `drain` | 记录错误并继续下一个插件 |
| `drain` | async（受预算约束） | 逆拓扑等待在途工作与受管协程排空 | 记录错误并继续下一个插件 |
| `shutdown` | async（受预算约束） | 逆拓扑释放底层连接与外部句柄 | 记录错误并继续下一个插件 |

### 每个阶段允许调用的方法

| 上下文方法 | `PluginBuild` | `PluginRun` (`start`) | `PluginRun` (`ready`) | `PluginStop` |
|---|:---:|:---:|:---:|:---:|
| `provide::<T>(value)` | 可用 | 可用 | 返回 `WrongPhase` | 无 |
| `register_http_listener(name, service)` | 无 | 可用 | 返回 `WrongPhase` | 无 |
| `register_trace_contributor(..)` | 可用 | 可用 | 可用 | 无 |
| `require_state::<T>()`、`app_state()` | 可用 | 可用 | 可用 | 可用 |
| `config::<T>()`、`config_repository()` | 可用 | 可用 | 可用 | 可用 |
| `health()`、`activation()`、`tasks()`、`spawn(..)`、`spawn_worker(..)`、`spawn_batch_worker(..)`、`http_transform(..)`、`http_fallback_route(..)` | 无 | 可用 | 可用 | 无 |
| `seal_http_pipeline()` | 无 | 返回 `WrongPhase` | 可用 | 无 |
| `stop_token()` | 无 | 可用 | 可用 | 可用（`drain`/`shutdown` 期已取消） |
| `deadline()`、`remaining()`、`total_budget()`、`slice(..)`、`abandoned()` | 无 | 无 | 无 | 可用 |

### 启动前检查

- `process_local_surfaces` 报告使用的进程内后端。多实例未明确允许时拒绝启动，详见[扩容指南](../../../docs/how-to/SCALING.md)。
- `check_config` 和 `check_type_config` 负责离线预检。`start` 内的配置错误用 `PluginError::config` 或 `PluginError::into_config` 标记，避免被当作连接故障。
- 组合插件用 `embedded_plugins()` 声明内嵌插件，并转发每个钩子。参考 [FlyDatabaseAccountPlugin](../../plugins/src/livecell/fly/database_plugin.rs)。
- 需要在后台运行的代码，提前保存 `ctx.tasks()?`、`stop_token()` 或 `background_drain()`。钩子返回后不能再用这个 `PluginRun` 注册任务和路由。遇到 `DuplicateState` 时检查同类型状态是否重复注册。

## 4. lifecycle 与 rollback

```mermaid
flowchart LR
    register --> dependencies --> resolve["resolve graph"] --> build --> start --> ready --> admission
    admission --> begin_drain["reverse begin_drain"] --> drain["reverse drain"] --> shutdown["reverse shutdown"] --> stopped["shutdown"]
```

启动按依赖顺序执行，停机按逆序执行。需要异步释放的资源放在 `start` 获取，并在下一次 `.await` 前保存到插件字段。

- 全部插件就绪后，管理器激活常驻任务。等待首次 `poll` 并确认健康后才开始接收请求。
- `begin_drain` 使用剩余时间的 25%，由插件均分。全部插件停止接收新工作后，才执行 `drain` 和 `shutdown`。
- `start` 或 `ready` 失败时，回滚所有已进入 `start` 的插件，包括失败者。清理出错会同时返回原始错误与清理错误。`build` 失败只释放实例。
- 停止钩子超时后先发取消信号，再等阶段预算的 10%，最多 250ms。仍未完成则记录 `LifecycleTimeout`。清理可能重入，用 `Option::take` 防止重复释放。

用 `ctx.slice(fraction, floor)` 分配剩余的清理时间。

<!-- 不编译：impl Plugin 里的一个方法，self.flush() 由该 Plugin 自己实现 -->
```rust,ignore
use kxed_core::plugin::{PluginError, PluginResult, PluginStop};
use std::time::Duration;

// self.flush() 返回 impl Future<Output = ()>。
async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
    let budget = ctx.slice(0.1, Duration::from_millis(250));
    tokio::time::timeout(budget, self.flush())
        .await
        .map_err(|_| PluginError::message("flush timed out"))?;
    Ok(())
}
```

## 5. 注册 HTTP 路由

主端口的路由或中间件在 `start` 中用 `ctx.http_transform` 注册。

要接住所有未命中请求（例如按主机名返回站点页面），用 `ctx.http_fallback_route(router)`。它合并在主路由最内层，应用路由、其他插件路由和按 Host 分发后台的 Livecell 都在它外面，与插件注册顺序无关。主路由已有 fallback 时启动失败，错误里写明插件名。

需要不同端口、请求体上限或启用角色时，用 `ctx.register_http_listener(name, service)` 注册[独立 HTTP 监听](../../../docs/reference/HTTP.md#独立-http-监听)。只在内网管理端口提供的接口使用 `ManagementRoutes`。

```rust
use kxed_core::http::{Router, get, post};
use kxed_core::plugin::{HttpStage, Plugin, PluginResult, PluginRun};
use kxed_core::{AppCtx, AppErr};

pub struct MailPlugin;

impl Plugin for MailPlugin {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.http_transform(HttpStage::ApplicationHooks, |graphs| {
            graphs.merge_main(
                Router::new()
                    .route("/mail/health", get(mail_health))
                    .route("/mail/send", post(mail_send)),
            )
        })
    }
}

async fn mail_health(_ctx: AppCtx) -> Result<&'static str, AppErr> {
    Ok("ok")
}

async fn mail_send(ctx: AppCtx) -> Result<String, AppErr> {
    let identity = ctx.require_identity().await?;
    Ok(identity.subject().to_owned())
}
```

`PublicHttpGraphs` 提供 `merge_main(router)`（合入主路由）、`map_main(|r| ..)`（任意变换主路由）与 `layer_all(layer)`（同时包裹 HTTP 与独立 WS 路由）；执行顺序由 `HttpStage` 固定，与代码注册先后无关：

| `HttpStage` | 职责 | 进程内可注册次数 |
|---|---|---|
| `ErrorPages` | 最外层改写下层非 HTML 4xx/5xx 响应（如 `TemplatesPlugin::with_error_pages`） | 单例（重复返 `DuplicateHttpStage`） |
| `Security` | 安全头、CORS、请求体上限与限流（总超时由宿主 `server.http.handler_timeout` 提供） | 单例 |
| `RequestScope` | 会话与认证之前建立的请求级状态（如 `SeaOrmPlugin` 写后读主库） | 每插件 1 次（重复返 `DuplicateHttpRegistration`） |
| `Session` | 会话读写层 | 单例 |
| `Authentication` | 解析凭据并向 `RequestContext` 的 `IdentitySet` 写入身份（故障调 `mark_unavailable` 回 503） | 单例 |
| `Authorization` | 路径与角色权限裁决 | 单例 |
| `ApplicationHooks` | 业务路由与业务中间件（被依赖方处于外层，需包裹其他插件路由时由路由方声明 `require`/`after`） | 每插件 1 次（重复返 `DuplicateHttpRegistration`） |

### 保留路径与离线展示

- **保留路径拦截**：`/healthz`、`/readyz` 与 `/metrics` 为框架独占路径（可用 `kxed_core::is_reserved_http_path` 预检），transform 占用它们会在启动期失败，错误文本是 `a plugin transform claimed a reserved path`。
- **离线路由导出**：覆写 `Plugin::routes` 返回 `RouteInfo`（`http`、`ws`、`mount`、`grpc`、`management`），即可让不启动插件的 `./app routes` 列出本插件挂载的路径：

<!-- 不编译：接在上一块 MailPlugin 的 impl 里 -->
```rust,ignore
fn routes(&self, _config: &ConfigRepository) -> PluginResult<Vec<RouteInfo>> {
    Ok(vec![
        RouteInfo::http([Method::GET], "/mail/health"),
        RouteInfo::http([Method::POST], "/mail/send"),
    ])
}
```

`RouteInfo::ws` 自动标记长连接，SSE 等 HTTP 流式入口可用 `RouteInfo::http(..).long_lived()` 标记。运行 `./app routes --json` 后从 `long_lived_routes` 查反向代理应配置长超时的路径。还要核对未列出的插件和未展开的挂载点。

## 6. 注册 WebSocket handler

WebSocket 路由表 `WsRoutes` 必须在 `build` 或 `start` 阶段登记（宿主在首个 `ready` 前封存，封存后登记返回 `kxed plugin protocol routes are already sealed`，重名或占保留路径同样报错）：

```rust
use kxed_core::plugin::{Plugin, PluginBuild, PluginResult};
use kxed_core::{AppErr, Ws, WsRoutes};

pub struct ChatPlugin;

impl Plugin for ChatPlugin {
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.require_state::<WsRoutes>()?.ws("/ws/echo", echo)?;
        Ok(())
    }
}

#[derive(serde::Deserialize)]
struct EchoRequest {
    text: String,
}

pub async fn echo(mut socket: Ws) -> Result<(), AppErr> {
    socket.bind("demo-user")?;
    socket.join("lobby")?;
    while let Some(frame) = socket.recv().await? {
        let request: EchoRequest = frame.json()?;
        socket.send_text_wait(format!("echo: {}", request.text)).await?;
    }
    socket.leave("lobby")?;
    socket.unbind()?;
    socket.close()?;
    Ok(())
}
```

`Ws::recv()` 返回 `Ok(None)` 代表对端已断开，连接随即进入终止清理并在下一挂起点取消 handler，故断连必释放的资源应放入 `Drop`：

| `Ws` 方法组 | 核心行为 |
|---|---|
| `send_text` / `send_bytes` / `send_text_wait` | 前两者非阻塞试发（满返 `Reject::Busy`，文本收 `impl Into<Utf8Bytes>`）；`send_text_wait` 最多等 1 秒 |
| `bind` / `unbind` / `join` / `leave` / `subscribe` / `close` | 维护在线 `Uid` 与 `topic` 订阅（`subscribe` 超限回 429 `topic_limit_exceeded`）及主动关闭连接 |
| `identity` / `require_identity` | 读取升级时身份，或异步复查认证记录（撤销规则见 [AUTH 撤销与活动](../../plugins/docs/AUTH.md#撤销与活动)） |
| `state` / `require_state` / `config` / `app` | 经 `kxed_core::AppCtxAccess` 读取应用状态与配置 |

需为同路径普通 HTTP GET 提供自定义降级响应时，使用 `ws_with_get`：

```rust
use kxed_core::http::StatusCode;
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::RequestContext;

async fn upgrade_required(_request: RequestContext) -> Response {
    (StatusCode::UPGRADE_REQUIRED, "websocket upgrade is required").into_response()
}
```

<!-- 不编译：build 方法里的一行，echo 与 upgrade_required 是上面两块定义的函数 -->
```rust,ignore
ctx.require_state::<WsRoutes>()?
    .ws_with_get("/ws/echo", echo, upgrade_required)?;
```

## 7. 声明依赖

在 `declare` 中声明拓扑依赖、能力标记、完成屏障与静态协作元数据（优先使用 `require_capability` 与软顺序 `after` 代替硬绑定具体类型）：

```rust
use kxed_core::plugin::{Plugin, PluginCapability, PluginDeclaration};

pub struct MailPlugin;

pub struct MailCapability;
pub struct DeliveryStore;

impl PluginCapability for MailCapability {}
impl PluginCapability for DeliveryStore {}

impl Plugin for MailPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration
            .require_capability::<DeliveryStore>()
            .provide_capability::<MailCapability>();
    }
}
```

| `PluginDeclaration` 方法 | 作用 | 缺失或冲突时的错误 |
|---|---|---|
| `require::<P>()` | 硬依赖具体插件类型 `P` 并排在其后 | `MissingDependency` / `DependencyCycle` |
| `require_capability::<C>()` | 硬依赖能力标记 `C`，不绑定具体实现类 | `MissingCapability` |
| `provide_capability::<C>()` | 声明本插件提供能力 `C` | 重复提供返回 `DuplicateCapability` |
| `after::<P>()` | 软顺序边，仅在 `P` 已注册时排在其后 | 目标未注册时无操作 |
| `completion_barrier(barrier)` | 将 `Drain` 或 `Shutdown` 标为完成屏障，不按外层超时提前丢弃 future | 不适用 |
| `publish(value)` | 发布构造期静态值，供其他插件在预检与 `start` 经 `probe.published::<T>()` 读取 | 无读者时无操作 |

`publish` 常用于两类跨插件静态协作（离线 `config check` 不执行 `build`）：一是自挂登录页的插件发布 `LoginPageRegistration` 供 `AuthPlugin` 核验放行（见 [AUTH 签发与使用](../../plugins/docs/AUTH.md#签发与使用)）；二是多路 Procedure 传输插件（如 `McpPlugin`、`GrpcProceduresPlugin`）发布公共入口路径，使外层路径策略放行并交由内部 `Session` 逐调用鉴权：

<!-- 不编译：示意多路传输插件在 declare 中发布 ProcedureTransportEndpoint -->
```rust,ignore
impl Plugin for McpPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.publish(kxed_runtime::procedure::ProcedureTransportEndpoint::exact_post(
            self.path.clone(),
        ));
    }
}
```

## 8. typed `ConfigSection`

配置统一通过 `kxed-core` 重导出的 `#[derive(ConfigSection)]` 声明，不在插件内自行读文件、读环境变量或运行期热重载：

```rust
use kxed_core::plugin::Plugin;
use kxed_core::{ConfigSection, ExposeSecret, SecretString};
use serde::Deserialize;
use std::time::Duration;

const MAX_ENDPOINT_BYTES: usize = 2_048;

pub struct MailPlugin;

impl Plugin for MailPlugin {}

#[derive(Deserialize, ConfigSection)]
#[config(namespace = "plugins.mail", owners = [MailPlugin], check = check_mail)]
pub struct MailConfig {
    pub endpoint: String,
    pub api_key: SecretString,
    #[serde(with = "kxed_duration")]
    #[config(default = Duration::from_secs(5))]
    pub timeout: Duration,
}

fn check_mail(config: &MailConfig) -> Result<(), String> {
    if config.endpoint.is_empty() || config.endpoint.len() > MAX_ENDPOINT_BYTES {
        return Err("endpoint must be 1..=2048 bytes".into());
    }
    if config.api_key.expose_secret().is_empty() {
        return Err("api_key must not be empty".into());
    }
    if !(Duration::from_millis(1)..=Duration::from_secs(300)).contains(&config.timeout) {
        return Err("timeout must be between 1ms and 5m".into());
    }
    Ok(())
}
```

在 `build` 或 `start` 中调用 `ctx.config::<MailConfig>()?` 读取缓存的 `Arc<MailConfig>`（跨 crate 共享同一配置段时用 `kxed_core::config_section!(MailConfig, owners = [DigestPlugin]);` 追加归属，规则见 [配置参考的 section 的归属](../../../docs/reference/CONFIGURATION.md#section-的归属)）：

<!-- 不编译：impl Plugin 里的一个方法，MailClient 由该 Plugin 自己实现 -->
```rust,ignore
async fn start(&mut self, ctx: PluginRun) -> PluginResult {
    let config = ctx.config::<MailConfig>()?;
    let client = MailClient::connect(&config).await?;
    ctx.provide(client)?;
    Ok(())
}
```

### 配置来源优先级

配置来源从低到高叠加如下（第三方插件请使用 `plugins.<domain>` 等独立命名空间，勿占用 `server`、`tasks`、`residents`、`fabric`）：

```mermaid
flowchart LR
    s1["ConfigLoader::with_default"] --> s2["config/**/*.toml"]
    s2 --> s3["config/environments/#lt;KXED_ENV#gt;/**/*.toml"]
    s3 --> s4[".env"]
    s4 --> s5[".env.#lt;KXED_ENV#gt;"]
    s5 --> s6["进程 KXED__* 环境变量"]
    s6 --> s7["ConfigLoader::with_override"]
```

### 错误脱敏

- 密码、密钥、连接串一律使用 `SecretString`（`Debug`/`Display` 自动掩码，仅在连接处调 `expose_secret()`）；嵌套结构体中的敏感字段在顶层补标 `#[config(secret_keys = ["provider.api_key"])]` 供 `config show` 脱敏。
- `check` 校验报错只写字段名与合法范围（如 `timeout must be between 1ms and 5m`）。不要拼入配置原值或底层 `config` 库的报错，它们可能带出密钥和连接串。

### 配置校验失败

配置未知字段（`unknown typed field`）、类型反序列化错误与 `check` 校验失败一律在预检与启动期直接拒绝启动。插件不要为错误配置编写静默降级回退。

## 9. managed task

插件通过受管任务启动后台工作。管理器负责停止、等待与记录失败。每个插件同时最多 1024 个任务，每个任务名最多 256 字节。

| 需要运行的工作 | 入口 | 角色与退出时机 |
| --- | --- | --- |
| 所有角色都要运行的常驻服务 | `PluginRun::spawn` | 在 `start` 或 `ready` 注册。进入插件 `drain` 前返回 `Ok(())` 会被判为提前退出 |
| 仅后台角色需要的服务 | `PluginRun::spawn_worker` | `has_background_workers()` 为假时返回成功并跳过。包括 `web` 角色，以及任务执行和调度都关闭的进程 |
| 反复领取一批工作 | `PluginRun::spawn_batch_worker` | 同样按后台角色筛选，自动等待全图激活，并接入预排空和停机 |
| 按需启动的一次性工作 | `PluginTasks::spawn` | 活跃期和 `begin_drain` 期间可提交，进入本插件 `drain` 后不再接收 |
| 短时同步操作 | `PluginTasks::spawn_blocking` | 在进程级有界池执行，返回 `PluginBlockingTask<T>`。开始后无法强制中断，丢弃句柄也不会取消。把限流许可移入闭包 |

例如所有角色都要维护的连接管理循环，可以自行监听 `stop_token()`。不要在 `start` 等整个应用激活，这会阻止其他插件进入 `ready`。

<!-- 不编译：impl Plugin 里的一个方法 -->
```rust,ignore
async fn start(&mut self, ctx: PluginRun) -> PluginResult {
    let stop = ctx.stop_token();
    ctx.spawn("mail-retry", async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(5));
        loop {
            tokio::select! {
                _ = stop.cancelled() => return Ok(()),
                _ = interval.tick() => { /* 一轮有界工作 */ }
            }
        }
    })?;
    ctx.provide(ctx.tasks()?)?;
    Ok(())
}
```

若本插件 `shutdown` 或下游插件还需时间，可在 `drain` 前用 `PluginTasks::reserve_after_drain(fraction, floor)` 预留至多一半剩余窗口。受管任务报错或 panic 会影响健康度，`kxed::plugin` 日志记录脱敏后的源码位置。排空超时的异步任务会被中止，记录 `TaskTimeout`。各阶段的时间限制见[生命周期预算](../../../docs/reference/LIMITS.md#2-生命周期预算)。

### 按批领取工作

例如轮询待处理邮件，每批只读一页。处理完仍有积压时立即领取下一批，空闲时等 5 秒。每条邮件之间先检查是否需要让出。已经领取的记录须在返回前完成确认或释放租约。

<!-- 不编译：放在 Plugin::start 内，send_one_page 由应用实现并返回是否仍有积压 -->
```rust,ignore
use kxed_core::plugin::{BatchLoopControl, BatchLoopOptions};
use std::time::Duration;

let options = BatchLoopOptions::fixed_delay(Duration::from_secs(5));
ctx.spawn_batch_worker("mail-dispatch", options, |batch| async move {
    if batch.should_yield() {
        return BatchLoopControl::Continue;
    }
    if send_one_page(&batch).await {
        BatchLoopControl::Immediate
    } else {
        BatchLoopControl::Continue
    }
})?;
```

| 调度选项 | 行为 |
| --- | --- |
| `fixed_delay(delay)` | 每轮结束后再等指定时长 |
| `fixed_rate_skip(period)` | 按固定周期推进，单轮过长时跳过错过的节拍，避免连续补跑 |
| `with_initial_delay(delay)` | 全图激活后等待再执行首轮，默认立即执行。关闭 `with_wait_for_activation` 会允许提前执行，启动回滚时不能撤回外部副作用 |
| `with_wake(Arc<Notify>)` | 可提前唤醒首轮或轮间等待。唤醒不会绕过排空与停机检查 |

回调返回 `()` 或 `Continue` 表示按计划等待。`Immediate` 让出执行权后立即尝试下一批，`Stop` 永久结束这个循环。`spawn_batch_worker` 的外层受管任务会等到插件停止信号，避免误报提前退出。

### 暂停、恢复和停机

管理端口的 `POST /drain/tasks` 暂停领取新批次。`GET /drain/tasks` 里 `in_flight` 合计任务和持有 `BackgroundBatchGuard` 的后台批次。启动等待、批次间隔和暂停都不占批次计数。`DELETE /drain/tasks` 或 `POST /drain/tasks/resume` 可以解除预排空。进入正式停机后无法恢复。

长批次可在记录之间检查 `BatchLoopCtx::should_yield()`，等待用 `wait_for(duration)`，提前返回 `false` 时结束本批。区分暂停与停机用 `is_draining()` 和 `is_stopping()`。回调的任意异步操作不会因预排空自动中断，仍要限制本批耗时。

自定义循环先取 `BackgroundDrain`。每批用 `try_enter_batch()` 同时检查并登记，返回 `None` 时等待 `wait_resumed()` 或停机信号。完成后释放守卫。`enter_batch()` 只增加计数，不检查暂停。恢复后重新取得 `token()`，旧令牌仍然是已取消状态。见[批次运行与恢复测试](../../kxed/tests/batch_worker_loop.rs)。

### 记录健康心跳

一次性记录可以用 `emit_heartbeat(service, heartbeat)`，或用 `emit_app_heartbeat(ctx, heartbeat)` 选择应用标识。`HeartbeatLoop::for_app` 从 `app.slug`、由 `app.name` 推导的标识、`kxed` 依次取值。也可用 `HeartbeatLoop::new` 指定服务名。

在受管任务中执行 `run(stop, drain, tick)`。每轮返回 `HeartbeatOutcome::Healthy` 才发出 `kxed::heartbeat` 的 INFO 记录。部分降级时返回 `Suppress`，避免错误表示本轮健康。每次完成后等待一个间隔，预排空时暂停领取新一轮。需要和计划任务绑定时用 [Cron 心跳](../../runtime/docs/TASK.md#暂停和恢复计划)。

### 为调试请求提供记录

1. 实现 `kxed_core::debug_trace::TraceContributor`，在 `panels` 声明面板。默认 `summarize` 统计次数、累计耗时、最高严重级别和重复分组。
2. 在 `build`、`start` 或 `ready` 之一调用 `register_trace_contributor`。只注册一次。注册表随 `AppState` 隔离，无需依赖调试条插件实现。
3. 对可能昂贵的事件用 `record_with` 延迟构造 `TraceEntry`。按需用 `record_span`、`record_log`。把敏感字段、SQL 参数、Cookie 和 URL 先交给 `debug_trace::redact` 的对应函数处理。
4. 用开启记录和关闭记录的两种请求核对。前者应显示预期分组，后者不应执行 `record_with` 的构造闭包。还要检查快照里没有原始令牌。

## 10. health 与 readiness

`ctx.health()` 返回可克隆进后台探测协程的 `PluginHealth`（连续失败去抖可复用 `kxed_core::plugin::HealthGate`；应用级探针可直接用 `App::health_check`，见 [SPEC 第 3.2 节](../../../docs/reference/SPEC.md#32-官方插件和请求-pipeline)）：

| `PluginHealth` 方法 | `/readyz` 与 `kxed_ready` | 节点放置与执行资格（`accepting`） | 是否可恢复 | 适用场景 |
|---|:---:|:---:|:---:|---|
| `ready()` | 全部插件就绪时恢复 200 | 未进入 drain 时恢复开启 | 是 | 探针恢复正常（`ready` 钩子成功后框架自动调一次） |
| `not_ready_soft(reason)` | 置 503 / 0（负载均衡摘流） | 保持开启（防 Resident 大规模冷迁移） | 是 | 数据库或 Redis 等外部依赖短暂抖动 |
| `not_ready(reason)` | 置 503 / 0 | 立即关闭（drain 期除外） | 是 | 本节点暂时无法承担集群放置与执行 |
| `fail(message)` | 置 503 / 0 | 立即关闭并触发 `terminal_failure()` 停机退出 | 否（终局） | 后台核心循环崩溃或不可恢复故障 |

对外网络准入在进入停机 drain 时立即关闭（[SPEC 第 13 节](../../../docs/reference/SPEC.md#13-生命周期)），而内部 `accepting` 保持到全部 `drain` 完成后才关闭以保障在途任务收尾。

## 11. 用 `PluginHarness` 测试

`kxed_core::testing::PluginHarness`（facade 同名重导出）驱动真实的 `PluginManager` 依赖图、健康状态与逆序清理；要断言日志字段用 `kxed_core::testing::CapturedLogs::install()`，它在当前线程收下事件并按消息子串取字段。返回的 `RunningPluginHarness` 必须显式调用 `.shutdown().await`（漏调会在 `Drop` 时 panic，消息是 `RunningPluginHarness must be shut down explicitly`）：

```rust
use kxed_core::testing::PluginHarness;
```

| Builder 方法 | 用途 |
|---|---|
| `config(section)` / `config_override(path, value)` | 注入完整配置段或覆盖单个点分键（默认隔离本地文件与进程环境变量） |
| `state(value)` / `plugin(p)` / `register_all(reg)` | 预注入宿主状态，注册被测插件及其依赖 |
| `topology(ProcessTopology::cluster())` / `shutdown_timeout(d)` | 模拟多实例拓扑拦截，或收紧停机预算验证超时行为 |
| `boot()` / `boot_http(router, ws)` | 仅运行生命周期，或组装完整 HTTP 流水线返回可 `oneshot` 的 `Router`（真实 WS 帧收发在 `TestApp` 测） |

### 按行为验收

| 场景 | 预期 |
| --- | --- |
| 缺少必须的依赖 | 启动失败，未执行任何生命周期钩子 |
| 外部服务不可用后恢复 | 就绪状态先失败再恢复，业务请求按状态处理 |
| 后台任务运行时停机 | 用 `Drop` 探针确认协程已停止，之后再释放依赖 |
| [Resident 归属](../../runtime/docs/RESIDENT.md) | 由应用验证。仅依赖 `kxed-core` 的插件标记 `SKIP` 并说明原因 |
| `start` 获得资源后失败 | 按逆序释放，包括失败插件自身已获取的资源 |
| 正常或超时停机 | 正常进入 `Stopped` 且状态清空。超时报告插件名和阶段名 |

## 12. 挂进应用

应用通过 `App::new().plugin(GreetingPlugin)` 注册示例插件。

自定义宿主需提供 `ConfigRepository`、`ProcessTopology` 和 `WsRoutes`。在 `start` 与 `ready` 之间调用 `WsRoutes::seal()`，限制单帧与消息大小为 64 KiB。封存失败也要执行停机清理。

完整代码见[独立宿主测试](../tests/integration/open_composition.rs)和[外部 WebSocket 插件](../../../tests/repo/fixtures/ws-plugin-consumer)。最后一个宿主插件在 `ready` 阶段调用一次 `seal_http_pipeline`。

```rust
use kxed_core::plugin::{
    Plugin, PluginResult, PluginRun, PublicHttpGraphs, SealedHttpPipeline,
};
use std::sync::{Arc, Mutex};

struct HostPlugin {
    pipeline: Arc<Mutex<Option<SealedHttpPipeline>>>,
}

impl Plugin for HostPlugin {
    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        *self.pipeline.lock().unwrap() = Some(ctx.seal_http_pipeline()?);
        Ok(())
    }
}
```

<!-- 不编译：host 自己的 server 代码，pipeline 是交给 HostPlugin 的同一个 Arc -->
```rust,ignore
let sealed = pipeline.lock().unwrap().take().expect("sealed HTTP pipeline");
let graphs = sealed.apply(PublicHttpGraphs::new(kxed_core::http::Router::new(), None));
let (http, websocket) = graphs.into_parts();
```

## 13. 贡献运维命令

使用 `#[derive(Command)]` 加 `owners = [P]` 为应用二进制贡献 CLI 子命令，命令仅在 `P` 被注册、按类型声明或内嵌时展示（属性全集见 [宏参考](../../macros/README.md#derivecommand)，官方参考见 `crates/plugins/src/search/commands/mod.rs`）：

<!-- 不编译：片段，MailQueue 是本 plugin 在 start 里提供的 state -->
```rust,ignore
use kxed_core::command::{Command, Output, Record};
use kxed_core::{AppCtx, AppErr};

kxed_core::command_group!("mail", "Inspect the outgoing mail queue");

#[derive(Command)]
#[command(name = "mail queue stat", owners = [MailPlugin], about = "Show how many mails wait to be sent")]
pub struct MailPending {
    #[arg(long, default = 100, range = 1..=1000, help = "Most queues to count")]
    limit: usize,
}

impl Command for MailPending {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let queue = ctx.require_state::<MailQueue>()?;
        Ok(Record::new().field("pending", queue.pending(self.limit)).into())
    }
}
```

- **离线与启动分档**：缺省为启动档命令；带后台消费循环的插件在 `start` 用 `CommandProcess::is_active(&ctx.app_state())` 跳过启动消费者；只读配置的命令标 `#[command(offline, owners = [P])]`，改写状态的命令标 `#[command(destructive)]`（退出码见 [SPEC 第 2 节](../../../docs/reference/SPEC.md#2-应用依赖和入口)，遇到进程内后端无法跨进程读取时返回 503）。
- **运维端口与 `/stat` 接入**：在 `start` 向 `StatSections` 注册段落接入 `stat --remote`，或向 `ManagementRoutes` 合入只读诊断路由并在 `Plugin::routes` 返回 `RouteInfo::management`；运维端口没有鉴权，这些输出不能包含凭据或业务数据。

## 14. 发布检查

| 项目 | 发布要求 |
|---|---|
| 命名与依赖 | 包名 `kxed-plugin-<domain>`，类型 `<Domain>Plugin`，配置前缀独立。`testing` 仅放 `[dev-dependencies]`，不反向依赖 `kxed` |
| 配置与后台协程 | 配置全进 `ConfigSection` 且 fail-closed；后台工作全走受管任务并监听 `stop_token()`（进行中的外部 I/O 同样需 `select!` 监听取消，避免拖慢下游 Resident 停用） |
| 资源回收与预算 | `start` 获取的资源在 `drain`/`shutdown` 幂等释放并有 `Drop` 兜底；停机超时从 `slice(fraction, floor)` 派生，不占满全部 `remaining()` |
| 就绪与状态边界 | 外部短暂抖动用 `not_ready_soft`；不使用全局静态变量保存状态，不在请求热路径重解析配置，不占用 `/healthz`、`/readyz`、`/metrics` |
| 文档与外部验证 | README 列全配置键默认值与 `N>1` 行为，公开项带 rustdoc；发布前跑通 `cargo test --locked`、`cargo clippy --locked -- -D warnings` 与仓库外应用编译 |

## 15. 插件存储后端

官方插件需要持久化运行状态时，按以下约定实现内存、SQL 和 Redis 存储。Valkey 复用 Redis 协议。

| 约束项 | 标准写法 |
|---|---|
| Trait 与类型命名 | 抽象为 `<Domain>Store`，内置适配依次命名 `Memory<Domain>Store`、`Sql<Domain>Store`、`Redis<Domain>Store`（`valkey` 与 `redis` 走同一协议实现） |
| 配置枚举与别名 | 后端选择枚举 `<Domain>BackendKind` 的 `Database` 项接受 `sql` 别名、`Redis` 项接受 `valkey` 别名 |
| 连接池与命名空间 | SQL 复用 `SeaOrmPlugin`，KV 复用 `RedisPlugin`（`fred`）；KV 键前缀默认调用 `AppConfig::redis_prefix` 跟随 `app.slug` 隔离 |
| Cluster 与命令集 | 多键脚本或事务必须携带相同且非空的 `{...}` 槽位标签并对动态片段中的花括号转义；禁止 `KEYS *` 与单厂商专有指令 |
| 多实例预检与门面 | 进程内内存实现须声明 `ProcessLocalSurface` 并在 `docs/how-to/SCALING.md` 建行；后端 Cargo feature 同步转发到 `kxed` 与 `about` 清单 |
