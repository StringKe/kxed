# 第三方 Plugin 编写指南

Plugin 是 kxed 唯一的扩展点。一个 Plugin 拥有自己的 typed state、typed 配置、HTTP 路由、WebSocket handler、后台任务、readiness 与退出顺序，由 framework 的 dependency graph 统一编排。

第三方 Plugin 只依赖 `kxed-core`。它不需要把 `kxed` facade 加进依赖图，也能在 facade 的 `App` 和自建 composition root 里同样工作。

本文是 Plugin 作者的完整合同。放置、Fabric、Task 与 Livecell 的语义分别见 [`RESIDENT.md`](RESIDENT.md)、[`FABRIC-TRANSPORT.md`](FABRIC-TRANSPORT.md)、[`SPEC.md`](SPEC.md) 与 [`LIVECELL.md`](LIVECELL.md)。

## 1. 五分钟跑通一个 Plugin

新建一个普通 library crate。

```toml
[package]
name = "kxed-plugin-greeting"
version = "0.1.0"
edition = "2024"

[dependencies]
axum = "0.8"
kxed-core = { git = "https://github.com/StringKe/kxed.git" }

[dev-dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git", features = ["testing"] }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
tower = { version = "0.5", features = ["util"] }
```

kxed 还没有发布到 crates.io，`kxed-core` 从 git 仓库依赖，写法与 [README 快速开始](../README.md#快速开始)一致。最终组装 binary 的应用启用 PostgreSQL 或 MySQL 的 feature 时，照抄[依赖补丁](../README.md#依赖补丁)的 `[patch.crates-io]` 片段。

示例里的 `Router` 是 `axum::Router`。Plugin 不依赖 facade，所以直接用 axum 的路径；`merge_main` 接收的就是这个类型。它与应用代码里的 `kxed::http::Router`（交给 `App::routes` 的路由表）不是同一个类型，facade 里 axum 的版本只有 `kxed::axum::Router` 一条路径。

`src/lib.rs`：

```rust
use axum::routing::get;
use axum::Router;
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

`src/lib.rs` 末尾加上验证：

<!-- 不编译：测试模块接在上一块 src/lib.rs 末尾，引用 super::GreetingPlugin -->
```rust,ignore
#[cfg(test)]
mod tests {
    use super::GreetingPlugin;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use axum::Router;
    use kxed_core::testing::PluginHarness;
    use tower::ServiceExt;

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
        let response = running.http().unwrap().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);

        running.shutdown().await.unwrap();
    }
}
```

`cargo test` 通过就说明 Plugin 已经走完了真实的 build -> start -> ready -> drain -> shutdown。

在应用里挂上它只有一行：

<!-- 不编译：应用代码里的单个表达式，完整的 facade 组装见第 12 节 -->
```rust,ignore
App::new().plugin(GreetingPlugin)
```

## 2. 依赖边界

合法方向是 `kxed-core <- 第三方 plugin`。

| 依赖 | 允许 | 理由 |
|---|---|---|
| `kxed-core` | 是 | Plugin SPI、lifecycle、config、`AppCtx`/`AppErr`、`Ws`/`WsRoutes`/`ConnectionSink` 全部在这里 |
| 成熟生态库（axum、serde、tokio、tower 等） | 是 | Plugin 自己的实现细节 |
| 其他官方 `kxed-plugin-*` | 是 | 前向依赖，例如 `kxed-plugin-session` 依赖 `kxed-plugin-redis` |
| `kxed-task` | 是 | 它只依赖 `kxed-core` 与 `kxed-macros`，不牵连 Fabric |
| `kxed` facade | 否 | facade 依赖全部官方 plugin，反向依赖形成 Cargo cycle |
| `kxed-fabric` | 否 | Fabric 位于 Plugin 之下，不参加 dependency graph，也不是可替换模块 |
| `kxed-event`、`kxed-presence`、`kxed-resident` | 否 | 它们依赖 `kxed-fabric`，会把 Fabric 拉进 Plugin 的依赖图 |

需要有状态实体时，Resident 声明属于应用 crate（facade 的 `#[resident]`）或 capability crate，不属于 Plugin。Plugin 只提供 service、路由与配置。

有两处依赖版本不能单独升级，Plugin 若直接依赖它们也要跟随：`kxed-core` 的 tungstenite 跟随 axum 内部 tokio-tungstenite 的版本（当前 0.29），因为 WebSocket 写入面要从 `axum::Error` 里 downcast 出 `tungstenite::Error`；Redis 适配器与 Task Redis 存储的 socket2 跟随 fred 的版本（当前 0.5），用来打开 Linux `tcp-user-timeouts` 需要的 `all` feature。

数据库类 Plugin 要在注册之前就用连接池（例如先跑迁移）时，用 `kxed_plugin_seaorm::DatabaseConfig::connect()` 按同一份 `database` 配置建池：它与 `SeaOrmPlugin` 用同一套参数（含归还检查与语句期限，不含健康探测与 graceful close），并在 `database.startup_timeout` 内重试 SQLite 的 BUSY 与 LOCKED。

发布级 Plugin 的完整 manifest：

```toml
[package]
name = "kxed-plugin-mail"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"
license = "MIT"
description = "Mail delivery plugin for kxed"
readme = "README.md"

[dependencies]
axum = { version = "0.8", features = ["ws"] }
bytes = "1"
kxed-core = { git = "https://github.com/StringKe/kxed.git" }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
tokio = { version = "1", features = ["rt", "sync", "time"] }
tracing = "0.1"

[dev-dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git", features = ["testing"] }
tokio = { version = "1", features = ["macros", "rt-multi-thread", "test-util", "time"] }
tower = { version = "0.5", features = ["util"] }
```

`kxed-core` 的 `testing` feature 只在 dev-dependencies 里打开，`PluginHarness` 不会进入产物。

kxed 不发布到 crates.io，Plugin 同样以 git 仓库分发；`cargo publish` 不接受 git 依赖，因此 Plugin 也不发布到 crates.io。使用者在自己的根 `Cargo.toml` 写 Plugin 的 git 依赖；依赖图里开了 PostgreSQL 或 MySQL 的 sqlx 驱动时，照抄 [README 依赖补丁](../README.md#依赖补丁)的 `[patch.crates-io]`。

## 3. `Plugin` trait 的完整表面

<!-- 不编译：签名摘要，默认实现的方法体用 .. 省略 -->
```rust,ignore
pub trait Plugin: Send + 'static {
    fn declare(&self, _declaration: &mut PluginDeclaration) {}
    fn embedded_plugins() -> Vec<PluginId> { .. }
    fn build(&mut self, _ctx: &mut PluginBuild) -> PluginResult { .. }
    fn process_local_surfaces(&self, _probe: &ProcessLocalProbe) -> PluginResult<Vec<ProcessLocalUse>> { .. }
    fn check_config(&self, _probe: &ProcessLocalProbe) -> PluginResult { .. }
    fn check_type_config(_probe: &ProcessLocalProbe) -> PluginResult { .. }
    fn routes(&self, _config: &ConfigRepository) -> PluginResult<Vec<RouteInfo>> { .. }
    fn start(&mut self, _ctx: PluginRun) -> impl Future<Output = PluginResult> + Send { .. }
    fn ready(&mut self, _ctx: PluginRun) -> impl Future<Output = PluginResult> + Send { .. }
    fn begin_drain(&mut self, _ctx: PluginStop) -> impl Future<Output = PluginResult> + Send { .. }
    fn drain(&mut self, _ctx: PluginStop) -> impl Future<Output = PluginResult> + Send { .. }
    fn shutdown(&mut self, _ctx: PluginStop) -> impl Future<Output = PluginResult> + Send { .. }
}
```

7 个 lifecycle hook、3 种上下文：注册期 `declare`，同步 `build` 拿 `PluginBuild`，`start` 与 `ready` 共用 `PluginRun`，`begin_drain`、`drain` 与 `shutdown` 共用 `PluginStop`。

另有三个只读配置、不连外部服务的判定方法，参数是 `ProcessLocalProbe`（配置、注册清单与各 plugin 在 `declare` 里 `publish` 的值，后者经 `probe.published::<T>()` 按注册顺序读出）：`process_local_surfaces` 报出会选用的进程内实现，交给 `ProcessTopology::check_process_local`；`check_config` 报出只凭配置与构造参数就能确定的错误，默认实现调用 `check_type_config`；启动时框架在每个 plugin 的 `build` 之前调用 `check_config` 与 `process_local_surfaces`，实现方不必自己调用；`check_type_config` 是不带 `self` 的关联函数，放对这个类型任何实例都成立的判定，默认 `Ok`，覆写 `check_config` 时在开头调用 `Self::check_type_config`。`config check` 预检对注册实例调用 `process_local_surfaces` 与 `check_config`，对 `App::plugins_with` 的闭包返回或 `App::declare_plugin` 声明、预检时没有实例的类型调用 `check_type_config`，其余由 `start` 判定。

配置类失败的退出码与[配置预检](CONFIGURATION.md#配置预检)相同，三种写法对应三个位置：

- `build` 阶段的失败整体算配置类；`check_config` 与 `process_local_surfaces` 的结论由框架在 build 之前给出，同样算配置类。
- 只能在 `start` 里下结论的配置判定（例如要看另一个 plugin 提供的 state）写 `PluginError::config("..")`，或对已有结果写 `.map_err(PluginError::into_config)?`；`ctx.config::<T>()` 的失败经 `?` 已经是配置类。
- 没有标的 `start` 失败按连接类处理：`serve` 以 1 退出，启动档命令以 69 退出。

`routes` 列出本 plugin 在 `start` 里合入的路由，供离线的 `./app routes` 显示，默认返回空，见第 5 节末尾。`embedded_plugins` 也是不带 `self` 的关联函数，默认返回空：内部承担其他 plugin 职责的组合 plugin（例如 `FlyAccountPlugin::database` 内含 `SessionPlugin` 与 `AuthPlugin`）列出它们的 `PluginId`，这些 plugin 的配置 section 随它一起算作有读者，预检与 `start` 都按类型取，不参与依赖图判定；应用另外单独注册了其中一个时，重复 capability 的报错写明去掉单独注册的那个，或改用组合入口的 builder。

组合 plugin 在自己的每个 hook 里转发内嵌 plugin 的同名 hook，包括 `check_type_config`、`check_config`、`process_local_surfaces`、`ready`、`begin_drain`、`drain` 与 `shutdown`，不能只转发 `build` 与 `start`。框架只对注册的组合 plugin 调用这些方法，漏转发时内嵌 plugin 的配置判定不执行，N>1 进程内 session 与 auth store 的 fail-closed 也被跳过。写法见 [`FlyDatabaseAccountPlugin`](../plugins/livecell/plugin/src/fly/database.rs) 的 `impl Plugin`。

`PluginRun::phase()` 与 `PluginStop::phase()` 返回当前所在的 `PluginPhase`。`PluginResult<T = ()>` 是 `Result<T, PluginError>`；SeaORM 的 `DbErr` 与 Search 的 `SearchError` 直接 `?`，`DbErr` 转换后只带错误类别与数据库错误码；其他依赖的错误用 `.map_err(|error| PluginError::context("articles migration failed", error))?` 转成带上下文的 `PluginError`。`context` 原样拼接错误文本，不要把 `DbErr` 交给它：`DbErr` 原文可能带连接串与 SQL，会进启动错误与日志。

异步 hook 是 trait 里的 `impl Future`（RPITIT），实现方直接写 `async fn start(&mut self, ctx: PluginRun) -> PluginResult { .. }`；返回的 future 必须是 `Send`，所以 hook 里跨 `.await` 持有的值都要是 `Send`。manager 存放 `dyn` 擦除后的 plugin 由 `kxed-core` 内部承担，不对外公开。全部方法都有默认实现，只写需要的那几个。

Plugin 的身份是它的 Rust 类型：`PluginId::of::<P>()`。同一类型在一个 composition root 里只能注册一次，改 module 路径不改变身份。

| 方法 | 同步性 | 调用时机 | 失败后果 |
|---|---|---|---|
| `declare` | 同步 | 注册时立刻调用一次，写依赖、顺序、能力与 completion barrier（第 7 节） | panic 转成 `PluginError::Lifecycle{ phase: Register }` |
| `build` | 同步 | 拓扑顺序，全部 plugin 依次执行 | 立即清空 app state 并进入 `LifecyclePhase::Failed`；不执行任何 drain/shutdown hook |
| `start` | async，无单独超时 | 拓扑顺序 | 触发 rollback |
| `ready` | async，无单独超时 | 拓扑顺序，之后才放行 admission | 触发 rollback |
| `begin_drain` | async，受退出预算 | 逆拓扑，整轮跑完才进入第一个 `drain` | 记录错误并继续下一个 plugin |
| `drain` | async，受退出预算 | 逆拓扑 | 记录错误并继续下一个 plugin |
| `shutdown` | async，受退出预算 | 逆拓扑 | 记录错误并继续下一个 plugin |

每个 hook 都被 `catch_unwind` 包住。panic 转成 `PluginError`，不会掀翻整个进程的退出流程。

各上下文能做的事互不相同：

| 能力 | `PluginBuild` | `PluginRun`（`start`） | `PluginRun`（`ready`） | `PluginStop` |
|---|:---:|:---:|:---:|:---:|
| `provide::<T>(value)` | 有 | 有 | `WrongPhase` | 无 |
| `require_state::<T>()` | 有 | 有 | 有 | 有 |
| `app_state()` | 有 | 有 | 有 | 有 |
| `config::<T>()`、`config_repository()` | 有 | 有 | 有 | 有 |
| `health()` | 无 | 有 | 有 | 无 |
| `activation()`（全图 Active 的只读信号，业务准入以它为准，而不是本 plugin 的 `ready` 返回） | 无 | 有 | 有 | 无 |
| `stop_token()` | 无 | 有 | 有 | 有 |
| `tasks()`、`spawn(name, future)` | 无 | 有 | 有 | 无 |
| `http_transform(stage, transform)` | 无 | 有 | 有 | 无 |
| `seal_http_pipeline()` | 无 | `WrongPhase` | 有 | 无 |
| `deadline()`、`remaining()`、`total_budget()`、`slice(fraction, floor)`、`abandoned()` | 无 | 无 | 无 | 有 |

`PluginRun` 在不对的阶段调用 `provide` 或 `seal_http_pipeline` 返回 `PluginError::WrongPhase`，错误里写明方法名与当前阶段。`drain` 与 `shutdown` 拿到的 `stop_token()` 已被取消，与该 plugin 是否还有存活的 managed task 无关；`begin_drain` 时尚未取消。

`PluginRun` 只在本次 hook 执行期间有效。把它克隆出去在 hook 返回后再调用 `spawn` 或 `http_transform`，返回 `PluginError::InactiveContext`。要在运行期继续登记后台工作，在 `start` 里取 `ctx.tasks()?` 并把 `PluginTasks` 放进 state。

state 的键是类型：`provide::<T>` 每种类型只能成功一次，第二次返回 `PluginError::DuplicateState`。`require_state::<T>()` 缺失时返回 `PluginError::MissingState`；handler 侧的 `AppCtx::require_state::<T>()` 缺失时返回 500 的 `AppErr`（code `state_not_registered`），可选依赖用 `AppCtx::state::<T>()` 取 `Option`。Plugin 之间共享的是 `Arc<T>`，不是副本。

## 4. lifecycle 与 rollback

```text
register -> dependencies -> resolve graph -> build -> start -> ready -> admission
                                                                          |
shutdown <- reverse shutdown <- reverse drain <- reverse begin_drain <-----+
```

启动侧的精确顺序：

1. 注册：`declare` 逐个执行，重复类型立即或在 build 时报 `DuplicatePlugin`。
2. 解析：检查 required plugin、capability provider 唯一性、capability 可满足性，再做拓扑排序；`required` 与 `after` 的目标不存在时分别是硬错和无操作。
3. `build`：按拓扑顺序同步执行，只做校验与 `provide`。
4. `start`：按拓扑顺序执行，获取资源、注册 managed task 与 HTTP transform。
5. `ready`：按拓扑顺序执行，每个 plugin 跑完立即被置为 ready；随后统一激活 service task，等待每个 service 的首次 poll，再复查全部 readiness。
6. 全部就绪后打开 admission，`LifecyclePhase` 变为 `Ready`，`/readyz` 返回 200。

退出侧是两轮独立的逆拓扑遍历，共享同一个 deadline：

1. `begin_drain`：只停止接纳新工作，已建立的连接保持可写。整轮返回之后才执行第一个 `drain`。facade 的 Transport 在 drain 轮排在所有 custom plugin 之前并关闭连接，需要给客户端发最后一帧的 plugin 必须在这一轮发。这一轮的预算是剩余窗口的四分之一，按本轮 plugin 数均分。
2. `drain`：关闭本 plugin 的 task scope、等待在途工作、abort 并 join 超时 task。
3. `shutdown`：释放资源。
4. 清空 app state，`LifecyclePhase` 变为 `Stopped`；有错误时是 `Failed`。

`start` 或 `ready` 失败会触发 rollback。rollback 走的是与正常退出完全相同的两轮遍历，范围是全部已经进入过 `start` 的 plugin，**包括失败的那一个自己**。之后清空 app state 并进入 `Failed`。返回值是失败的原始错误；如果清理本身也失败，返回 `PluginError::Rollback { primary, errors }`。

`build` 失败不走 rollback：此时还没有任何 plugin 进入 `start`，manager 直接清空 state 并返回 `PluginError::Lifecycle { phase: Build, .. }`。已经 `build` 过的 plugin 只会被 `Drop`。所以需要显式释放的资源在 `start` 里获取，不在 `build` 里获取。

停止阶段的 hook 超时时，manager 先取消 `ctx.stop_token()`，再给一段宽限（本阶段预算的十分之一，至多 250ms）；hook 在宽限内响应取消就正常返回，仍不返回时 future 在当前 await 点被丢弃，得到一条可归因的 `PluginError::LifecycleTimeout` 与一条 warn。被丢弃的阶段记进之后 `shutdown` 拿到的 `ctx.abandoned()`，`shutdown` 总会运行，据此补做被打断的收尾。需要两段式收尾时从预算里切一份，不要写死常量：

<!-- 不编译：impl Plugin 里的一个方法，self.flush() 由该 Plugin 自己实现 -->
```rust,ignore
use kxed_core::plugin::{PluginError, PluginResult, PluginStop};
use std::time::Duration;

// self.flush() 返回 impl Future<Output = ()>。
async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
    // 主体收尾占一成预算，下界 250ms，上界由 remaining() 夹住。
    let budget = ctx.slice(0.1, Duration::from_millis(250));
    tokio::time::timeout(budget, self.flush())
        .await
        .map_err(|_| PluginError::message("flush timed out"))?;
    Ok(())
}
```

外层期限丢弃的 hook 不重跑，只经 `abandoned()` 通知 `shutdown`；调用方取消整个 shutdown 或丢弃 manager 则不同：manager 会再执行一次 cleanup（manager 被丢弃时在后台执行），同一实例的 `begin_drain`、`drain`、`shutdown` 可能被调用多次，重跑范围见 [SPEC 第 3.1 节](SPEC.md#31-plugin-系统)。hook 必须可以重复执行，例如用 `Option::take` 取出资源，取不到时直接返回成功。

`Drop for Plugin` 是最后一道兜底。lifecycle 被取消或 manager 被丢弃时它仍会执行，因此持有外部句柄的 Plugin 应当同时实现 `Drop` 并在其中 abort，官方的 `RedisPlugin` 就是这么做的。

## 5. 注册 HTTP 路由

在 `start` 里用 `http_transform` 把自己的 `Router` 合并进公网 graph。

```rust
use axum::routing::{get, post};
use axum::Router;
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

`PublicHttpGraphs` 有三个组合器：

- `merge_main(router)`：把 `Router` 合并进主 HTTP graph，最常用；
- `map_main(|router| ..)`：对主 graph 做任意变换；
- `layer_all(layer)`：同时给 HTTP graph 与独立 WebSocket graph 挂 `tower` layer。

stage 决定顺序，与注册代码的书写位置无关：

| stage | 用途 | 同一进程内可注册次数 |
|---|---|---|
| `HttpStage::ErrorPages` | 套在 Security 外侧，改写下层返回的错误响应（如 `TemplatesPlugin::with_error_pages`） | 1 |
| `HttpStage::Security` | header、CORS、body limit、timeout、rate limit | 1 |
| `HttpStage::Session` | session store | 1 |
| `HttpStage::Authentication` | 认证并写入 `Identity` | 1 |
| `HttpStage::Authorization` | 授权 | 1 |
| `HttpStage::ApplicationHooks` | 业务路由与业务 middleware | 每个 plugin 各 1 次 |

前五个是 singleton stage：两个 plugin 抢同一个 stage 返回 `PluginError::DuplicateHttpStage { stage, first, second }`。同一个 plugin 对 `ApplicationHooks` 注册两次返回 `PluginError::DuplicateHttpRegistration { plugin, stage }`。pipeline 已被 seal 之后再注册返回 `PluginError::HttpPipelineSealed { plugin }`。

多个 plugin 的 `ApplicationHooks` 按依赖 rank 叠放：被依赖的 plugin 后应用，它的 `layer_all` 在外层。`layer_all` 只包裹应用时 graph 里已有的路由，所以一个 plugin 的业务 middleware 要覆盖另一个 plugin `merge_main` 加入的路由时，路由所在的 plugin 必须对 middleware 所在的 plugin 声明 `require` 或 `after`。两者没有依赖边时相对顺序不作保证，覆盖结果也不作保证。

`AppCtx` 是 handler 的上下文，用 `require_state::<T>()` 取必需的 typed state（缺失时是 500 的 `AppErr`）、`state::<T>()` 取可选的 `Option`、`config::<T>()` 取 typed 配置、`environment()` 取本进程的配置环境、`identity()` 取 primary guard 的身份、`require_identity().await` 取必需身份（没有时返回 401，认证存储不可用时返回 503；WebSocket 连接上的身份与权限方法会复查认证记录，见 [AUTH 撤销与活动](AUTH.md#撤销与活动)）、`identity_of(guard)` 取指定 guard 的身份、`request_context()` 取 request id、deadline 与 cancellation。`AppErr::new(status, message)` 决定 HTTP 状态码并把 message 原样写进响应体；`AppErr::internal(detail)` 是 500，响应体固定为 `internal error`，`detail` 只写 error 日志，按调用位置每 10 秒至多一条。

每个 `Identity` 属于一个 guard（`GuardName`，1..=32 bytes 的 `[a-z][a-z0-9_]*`），一套 guard 是一套用户体系。`RequestContext` 以 `IdentitySet` 保存本次请求各 guard 的身份，每个 guard 至多一个、最多 16 个，只能设置一次；primary 由认证 plugin 按路由决定，不按客户端带了哪些凭据推断。认证 plugin 遇到某个 guard 的存储暂时不可用而放行请求时，用 `IdentitySet::mark_unavailable` 记下该 guard，读身份的一方据此回 503 而不是 401（`RequestContext::is_identity_unavailable_of`）。`system`、`cron`、`scheduler`、`janitor`、`event`、`resident` 保留给框架自身的操作者，不能作 guard 名。handler 需要固定 guard 时用 `Authenticated<G>` extractor，`G` 实现 `Guard` 并声明 `NAME`，该 guard 没有身份时返回 401，被标为不可用时返回带 `Retry-After: 1` 的 503；`NAME` 不满足 `GuardName` 规则或属于保留名时返回 500 并记录 error 日志。

`/healthz`、`/readyz` 与 `/metrics` 是 `RESERVED_HTTP_PATHS`，由框架独占。transform 里占用它们会在 Transport 启动期失败，错误文本是 `a plugin transform claimed a reserved path`。用 `kxed_core::is_reserved_http_path(path)` 可以提前自查。

transform 合入的路由要等 `start` 才存在，离线的 `./app routes` 看不到它们。覆写 `Plugin::routes` 把这些路由报给它：只读配置与构造参数，不连外部服务。`App::plugins_with` 构造的 plugin 在离线命令里没有实例，`Plugin::routes` 不会被调用，`routes` 把它们的类型名列在表后的 note 与 `--json` 的 `unlisted_plugins` 里。

<!-- 不编译：接在上一块 MailPlugin 的 impl 里 -->
```rust,ignore
fn routes(&self, _config: &ConfigRepository) -> PluginResult<Vec<RouteInfo>> {
    Ok(vec![
        RouteInfo::http([Method::GET], "/mail/health"),
        RouteInfo::http([Method::POST], "/mail/send"),
    ])
}
```

`RouteInfo` 在 `kxed_core::command`，facade 下是 `kxed::plugin::RouteInfo`；它是 `#[non_exhaustive]`，用 `RouteInfo::http`、`ws`、`mount` 或 `grpc` 构造。

## 6. 注册 WebSocket handler

WebSocket 路由表 `WsRoutes` 是 framework state，只能在 `build` 或 `start` 里注册：host 在全部 `start` 之后、第一个 `ready` 之前把路由表 seal 一次，`ready` 及之后的注册都被拒绝。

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

handler 的签名固定为 `Fn(Ws) -> Future<Output = Result<(), AppErr>>`，与 facade 的 `App::ws` 相同，plugin 与应用写的 WebSocket handler 可以互换。

`Ws` 的读侧是 `recv()`，返回 `Ok(None)` 表示对端已离开，包括不发 close 帧直接断开与 RST。连接随即进入终止路径，handler future 在下一个挂起点被取消，因此 `None` 之后只能做同步收尾；进程关停时框架直接停止 handler，不保证它先看到 `None`。断开时必须释放的资源放进 `Drop`，future 被取消时同样会执行。写侧全部走 `ConnectionSink`：

| 方法 | 语义 |
|---|---|
| `send_text(text)` / `send_bytes(bytes)` | 同步试探写入，队列满返回 `Reject::Busy` |
| `send_text_wait(text).await` | 唯一的等待型发送，等待窗口与连接终止由 host 收口 |
| `bind(uid)` / `unbind()` | 把连接登记到 uid（`impl Into<Uid>`，`&str` 与 `String` 可直接传），供 `push` 定位 |
| `join(topic)` / `leave(topic)` | topic 成员关系，供 `broadcast` 扇出 |
| `close()` | 请求关闭连接 |
| `identity()` / `identity_of(guard)` / `request_context()` | 读取本连接的 request 作用域：request id 与身份取自 upgrade 请求，cancellation 在连接清理时才取消 |
| `state::<T>()` / `require_state::<T>()` / `config::<T>()` / `environment()` / `app()`，以及 `require_identity().await` / `require_identity_of(guard).await` / `grants().await` / `require_role(role).await` / `require_permission(permission).await` | 与其他上下文同一写法；连接上的身份与权限方法会复查认证记录（见 [AUTH 撤销与活动](AUTH.md#撤销与活动)），来自 `kxed_core::AppCtxAccess`；只依赖 `kxed-core` 的 plugin 写 `use kxed_core::AppCtxAccess as _;` 引入 |
| `is_identity_unavailable_of(guard)` | 升级请求时该 guard 的认证存储不可用：身份缺席不代表未登录，连接应按暂时不可用处理而不是按匿名处理 |

`Ws::send_text` 与 `send_text_wait` 接受 `impl Into<Utf8Bytes>`（Axum 的 `axum::extract::ws::Utf8Bytes`），`ConnectionSink::send_text` 与 `send_text_wait` 直接接收 `Utf8Bytes`：文本的 UTF-8 性质由类型保证，实现只判帧长与队列，不再校验一次。

`ConnectionSink` 的实现由 host runtime 提供，Plugin 不需要也不应该实现它。只有自建 composition root 且自己跑 socket 时才需要实现一份，`tests/repo/fixtures/ws-plugin-consumer/src/sink.rs` 是完整参考。

同路径上的普通 HTTP GET 用 `ws_with_get` 提供降级响应：

```rust
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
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

注册被拒绝的三种情况都返回 `PluginError::Message`：路径重复是 `duplicate plugin WebSocket route {path}`，占用保留路径是 `{path} is reserved by kxed`，seal 之后注册是 `kxed plugin protocol routes are already sealed`。

## 7. 声明依赖

`declare` 里有六个动作：

```rust
use kxed_core::plugin::{Plugin, PluginCapability, PluginDeclaration};

pub struct MailPlugin;

pub struct MailCapability;

impl PluginCapability for MailCapability {}

impl Plugin for MailPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration
            .require::<kxed_plugin_redis::RedisPlugin>()
            .require_capability::<kxed_plugin_authz::AuthorizationCapability>()
            .provide_capability::<MailCapability>()
            .after::<kxed_plugin_cache::CachePlugin>();
    }
}
```

| 动作 | 含义 | 目标缺失时 |
|---|---|---|
| `require::<P>()` | 硬依赖某个具体 plugin 类型，排在它之后 | `PluginError::MissingDependency { plugin, dependency }` |
| `require_capability::<C>()` | 硬依赖某种能力，不关心由谁提供 | `PluginError::MissingCapability { plugin, capability }` |
| `provide_capability::<C>()` | 声明自己提供某种能力 | 两个提供者时 `PluginError::DuplicateCapability { capability, first, second, composite }`，`composite` 是其中内嵌另一方的组合 plugin，有它时报错附带改法 |
| `after::<P>()` | 软顺序边，只在目标已注册时成边 | 无操作，不报错 |
| `completion_barrier(barrier)` | 声明 `CleanupBarrier::Drain` 或 `Shutdown` 的那个 hook 是 completion barrier：manager 不再用外层超时丢弃它的 future，hook 必须自己按 `ctx.remaining()` 收尾；用于持有业务 future、需要 abort 并 join 完的 plugin | 不适用 |
| `publish(value)` | 发布一个只凭构造参数就确定的值，其他 plugin 的 `check_config` 与 `start` 经 `ProcessLocalProbe::published::<T>()` 按注册顺序读到同一组；预检没有 `build`，要让另一个 plugin 在 `config check` 里核对本 plugin 的声明只能走这里 | 没有读者时无操作 |

`publish` 的例子是登录页：自己挂载登录页的 plugin 发布 `kxed_plugin_auth::LoginPageRegistration::new(guard, login)`，`AuthPlugin` 在 `check_config` 与启动里读出全部登记，用同一个判定核对并把登录页登记为匿名，规则见 [AUTH 的签发与使用](AUTH.md#签发与使用)。

优先用 capability 表达依赖。它让使用者可以替换具体实现，而 `require::<P>()` 把调用方钉死在一个类型上。官方 Session、Cache 与 Security 就是用 `after::<RedisPlugin>()` 排在 Redis 之后，配置写了 `backend = "redis"` 时在预检里经 `ProcessLocalProbe` 确认 `RedisPlugin` 会提供连接池、在 `start` 里取 `RedisPool` state，不把 Redis 钉成硬依赖。

重复注册同一 plugin 类型的错误是 `PluginError::DuplicatePlugin { plugin }`，文本为 `duplicate plugin {plugin}`。它的报出时机取决于入口：`PluginManager::register` 与 `PluginRegistry::try_register` 立即返回，`PluginRegistry::register`、`App::plugin` 与 `PluginHarness::plugin` 把错误留到 `build` 阶段再返回。留到 `build` 的错误只有一条时原样返回，多条时汇总成 `PluginError::Registration { errors }`，文本为 `plugin registration failed: ` 加各条错误以 `; ` 连接。

依赖成环返回 `PluginError::DependencyCycle { plugins }`，文本是 `plugin dependency cycle: A -> B -> A`。

## 8. typed `ConfigSection`

配置进入 typed section，不读环境变量、不读文件、不在运行期重载。Plugin 与应用用同一个 `#[derive(ConfigSection)]`，它由 `kxed-core` 再导出，不需要另外依赖 `kxed-macros`；`#[config(owners = [P])]` 声明读取它的 plugin。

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
    #[serde(with = "humantime_serde")]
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

`endpoint` 与 `api_key` 没写 `default`，是必填项，缺失时报错写出点分键与环境变量名。编入 binary 的 section 都认领自己的 namespace；写了 `owners` 的 section 只在其中任一 plugin 注册时由框架读取校验，规则见 [配置参考的 section 的归属](CONFIGURATION.md#section-的归属)。

另一个 crate 的 plugin 也读同一个 section 类型时，derive 所在 crate 不认识它，在这个 plugin 自己的 crate 里写 `kxed_core::config_section!(MailConfig, owners = [DigestPlugin]);` 追加登记。参数与 derive 的 `owners = [..]` 同名同形，同一类型的多次登记合并 owner；这个宏在 rustdoc 里隐藏，derive 展开也调用它，跨 crate 追加 owner 是应用与 plugin 直接写它的唯一场合。

在 `build` 或 `start` 里读它，读到的 `Arc<T>` 按类型缓存，同一个 section 只解析和校验一次：

<!-- 不编译：impl Plugin 里的一个方法，MailClient 由该 Plugin 自己实现 -->
```rust,ignore
async fn start(&mut self, ctx: PluginRun) -> PluginResult {
    let config = ctx.config::<MailConfig>()?;
    let client = MailClient::connect(&config).await?;
    ctx.provide(client)?;
    Ok(())
}
```

### source precedence

从低到高固定为：

```text
ConfigLoader::with_default
-> config/**/*.toml
-> config/environments/<KXED_ENV>/**/*.toml
-> .env
-> .env.<KXED_ENV>
-> process KXED__* environment
-> ConfigLoader::with_override
```

文件路径形成 namespace：`config/plugins/mail.toml` 是 `plugins.mail`。环境变量用双下划线映射层级：`KXED__PLUGINS__MAIL__TIMEOUT=5s`。时长字段用 `humantime_serde` 读 `500ms`、`5s` 这类文本，键名不带单位后缀；字节数用整数字节，键名以 `_bytes` 结尾。`#[config(default = ..)]` 生成的缺省值位于这条链之下，是所有来源都没给值时的兜底。

一个 namespace 只有一个 schema 类型。两个登记了 `ConfigSection` 的类型认领同一个 namespace 时，`config check` 与启动都以 `ConfigError::NamespaceConflict` 失败；没有登记的类型用 `config::<T>()` 读一个已被认领的 namespace 会得到 `ConfigError::NamespaceOwner`，因此 Plugin 的 namespace 要带自己的前缀，不要占用 `server`、`tasks`、`residents`、`fabric` 这类框架名字。

### 错误脱敏

错误消息只能包含键名与约束，不能包含取值。

- 密码、token、URL、cookie key 用 `SecretString`。它的 `Debug` 与 `Display` 不泄露内容，取值必须显式 `expose_secret()`。
- `check` 函数的消息写 `timeout must be between 1ms and 5m`，不写 `timeout=0s is invalid`。
- 底层解析错误由框架统一脱敏后才进入 `ConfigError`，Plugin 不要自己把 `config` crate 的原始错误 `to_string()` 拼进消息。

### fail-closed

三条 fail-closed 规则同时生效，且全部发生在启动期，不在请求路径上：

- 未知字段：section 里出现 typed 结构没有的键，返回 `ConfigError::Section`，`Display` 输出是 `config section` 加 namespace，再加 `unknown typed field` 与反引号包住的键路径，进程不启动。拼错的配置不会被静默忽略。
- 校验失败：`check` 函数返回 `Err` 时 `ctx.config::<T>()` 直接失败，`build` 阶段失败即拒绝启动，`start` 阶段失败即触发 rollback。
- 类型错误：无法反序列化的取值同样在首次读取时报错。

不要给非法配置写兼容回退。启动期拒绝比运行期降级更容易被发现。

## 9. managed task

Plugin 自己 `tokio::spawn` 出去的 task 不属于任何人，退出时不会被等待。所有后台工作都要登记进 task scope。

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

两种登记方式语义不同：

| 入口 | 类别 | 语义 |
|---|---|---|
| `PluginRun::spawn`（`start` 与 `ready`） | service | 长期运行。启动期会等它跑到第一次 poll，首次 poll 就失败会让整个 boot 进入 rollback。在 drain 之前正常返回 `Ok(())` 被记为失败 `exited before plugin drain` |
| `PluginTasks::spawn` | work | 一次性工作，正常完成不算失败。要求 admission 已激活且本 plugin 没有调用过 `fail`，否则返回 `plugin {name} work requires active admission`。`not_ready`、`not_ready_soft` 与 `begin_drain` 一轮都不拒绝 work；manager 在调用本 plugin 的 `drain` 之前关闭它的 managed task scope，此后登记返回 `plugin {name} is no longer accepting managed tasks` |
| `PluginTasks::spawn_blocking` | 阻塞 work | 在进程级有界 worker 上跑短时阻塞操作，返回 `PluginBlockingTask<T>`，本身是 `Future`。准入条件与 `spawn` 相同。开始执行后无法抢占，操作必须自带硬上限。丢弃 `PluginBlockingTask` 不取消已提交的作业，需要随请求限流的调用方把 permit 移进 closure |

`PluginTasks` 可以 clone、可以放进 state，供 HTTP handler 在运行期登记工作。这也是 `ctx.tasks()?` 存在的原因：`PluginRun` 本身在 hook 返回后就失效了。

约束：每个 plugin 同时最多 1024 个未完成 managed task，task 名字最多 256 字节，超出分别返回 `reached its 1024 managed task limit` 与 `managed task name exceeds 256 bytes`。

service task 必须响应 `stop_token()`。`drain` 会先 `request_stop()` 再等待，等不到就在 deadline 处 abort 并 join，超时记为 `PluginError::TaskTimeout`，同时以 target `kxed::plugin` 写一条 warn，`tasks` 字段列出仍在运行的 task 名。这段等待默认用到全局 deadline；managed task 可能卡住、自己的 `shutdown` 或排在后面的 plugin 又需要预算的 plugin，用 `PluginTasks::reserve_after_drain(fraction, floor)` 声明预留：drain hook 返回后的等待期限是剩余预算减去 `slice(fraction, floor)`，预留不超过当时剩余预算的一半，到期未结束的 task 同样 abort 并记 `TaskTimeout`。

managed task 返回 `Err`、panic 或 service 提前退出时，除了拉低 readiness，还当场以 target `kxed::plugin` 写一条 error，字段为 `plugin`、`task`、`status="failed"` 与 `error`；panic 的 `error` 是 `panicked at <源码位置>`（位置不可得时只有 `panicked`），不含 panic 原文：payload 可能带业务数据，与 handler panic 同一脱敏口径。lifecycle hook 与 `spawn_blocking` operation 的 panic 同样只留位置。

## 10. health 与 readiness

`ctx.health()` 返回 `PluginHealth`，可以 clone 进后台任务持续更新。

| 方法 | 影响本 plugin readiness | 影响进程 admission | 可恢复 |
|---|:---:|:---:|:---:|
| `ready()` | 置为 ready | 进程已激活、全部 plugin ready 且未进入 drain 时重新打开 | 是 |
| `not_ready_soft(reason)` | 置为 not ready，`/readyz` 返回 503、`kxed_ready` 为 0 | 不关闭 | 是 |
| `not_ready(reason)` | 置为 not ready | 立即关闭；drain 期间不关闭 | 是 |
| `fail(message)` | 置为 not ready | 立即关闭；drain 期间不关闭 | 否，终局 |

这里的「进程 admission」指 `PluginReadiness::accepting`，即本机是否仍是有效的放置与执行成员。它和 facade 对外的请求准入是两件事：drain 一开始 readiness 就进入 draining，facade 随即停止接纳新的 HTTP、WS、TCP 与 UDP 请求，`/readyz` 返回 503（[SPEC 第 13 节](SPEC.md#13-生命周期)第 1 步）；而 `accepting` 只由 manager 在全部 `drain` hook 结束、进入 `shutdown` 之前关闭，drain 期间已接纳的 Resident 调用、Event 与本机 Task 仍能收尾，drain 中的失败只记入该 plugin 的 health 与退出错误。激活被拒（`ready` 阶段仍有 plugin 未 ready）时 admission 不会因之后的 `ready()` 自行打开。

依赖探测抖动用 `not_ready_soft`：进程 readiness fail closed，负载均衡摘掉本进程的流量，但 admission 保持打开，已建连接与直接到达的请求仍被服务，本进程也留在放置候选集里。`not_ready` 和 `fail` 会关闭 admission，等于把本进程移出放置候选集并触发实体冷迁移，一次数据库抖动不值得付这个代价。`kxed_core::plugin::HealthGate` 实现这条去抖规则：`record(healthy)` 在连续失败达到阈值时返回 `HealthVerdict::NotReady`，降级后一次成功返回 `HealthVerdict::Ready`，其余探测返回 `None`，调用方据此分别调 `not_ready_soft` 与 `ready()`。官方 `RedisPlugin` 与 `SeaOrmPlugin` 的健康轮询都用它。应用只想把自己的依赖探测接进 `/readyz` 时不必写 plugin，用 facade 的 `App::health_check(name, check)`，它按同一条规则去抖，见 [SPEC 第 3.2 节](SPEC.md#32-官方插件和请求-pipeline)的保留路径。

`fail` 是不可逆的：调用之后 `ready()` 不会再生效。只在确认 plugin 无法继续服务时使用。drain 之外的 `fail`（包括 managed task 返回 `Err`、panic 与 service 提前退出）会让 `App::run` 执行正常停机并返回 `plugin failed terminally: ...` 错误，进程以非零状态退出，交给 systemd 或 k8s 重启；用 `App::supervise` 在启动后做额外工作的调用方由 `Supervised::wait` 得到同样的退出；直接用 `App::start` 持有 `Running` 的调用方用 `Running::terminal_failure()` 等待同一事件。除 plugin 的 `fail` 外，Fabric 自有 task 失败也是终局失败，走同一条退出路径（[SPEC 第 13 节](SPEC.md#13-生命周期)）。

`ready` hook 返回 `Ok(())` 之后框架会自动调用一次 `ready()`：hook 期间留下的 `not_ready` 与 `not_ready_soft` 标记被它清除，不阻止启动；只有 hook 期间调用过 `fail`（`ready()` 对终局失败不生效）时 boot 才立即进入 rollback。要在 ready 阶段拒绝启动，hook 返回 `Err` 或调用 `fail`。

## 11. 用 `PluginHarness` 测试

`PluginHarness` 跑的是真实的 `PluginManager`，不是模拟层：真实依赖图、真实 health、真实 task ownership、真实退出顺序。

```rust
use kxed_core::testing::PluginHarness;
```

facade 用户也可以用 `kxed::testing::PluginHarness`，需要打开 `kxed` 的 `testing` feature，两者是同一个类型。

builder 面：

| 方法 | 作用 |
|---|---|
| `config(section)` | 注入一整个 typed section，要求 `ConfigSection + Serialize` |
| `config_override(path, value)` | 按点分路径覆盖单个键 |
| `state(value)` | 注入 host 侧 typed state，模拟框架或其他 plugin 提供的值 |
| `plugin(p)` / `register_all(registry)` | 注册被测 plugin 与它的依赖 |
| `topology(ProcessTopology::cluster())` | 让读 topology 的 plugin 在测试里也能区分 N=1 与 N>1；保留一份 `ProcessTopology::single_process()` 的 clone 再调用 `mark_clustered()`，可以模拟运行期才加入的远端成员 |
| `shutdown_timeout(duration)` | 收紧退出预算，用来断言超时行为 |
| `boot()` | 只跑 lifecycle |
| `boot_http(router, websocket)` | 额外应用 HTTP pipeline，返回可 `oneshot` 的 `Router` |

harness 默认使用 `ConfigLoader::testing()`：environment 是 `test`，不读文件、不读 `.env`、不读进程环境变量，测试之间互不串味。它还预先提供 `ConfigRepository`、`ProcessTopology` 与 `WsRoutes` 三份 framework state，并与 facade 一样在全部 `start` 之后、第一个 `ready` 之前 seal 一次 WebSocket 路由表；seal 失败时先 shutdown 已启动的 plugin 再返回错误。`boot_http` 按 facade 的方式在应用 pipeline 之前把 WebSocket 路径挂进 graph（传入 `websocket` router 时挂在它上面，否则挂在 HTTP router 上）：非升级 GET 走路由的 `get` 降级，没有 `get` 时回 426；与 HTTP 路由同路径冲突时启动失败。升级请求需要 facade runtime 提供的连接写入面，harness 回 501；`RunningPluginHarness::ws_routes()` 只用来断言注册结果，handler 的收发行为要在 facade 进程里验证。

`RunningPluginHarness` 必须显式 `shutdown()`。忘记会在 `Drop` 里 panic，消息是 `RunningPluginHarness must be shut down explicitly`。

仓库的测试合同要求新增 Plugin 覆盖六件事。逐条的写法如下。

### dependency

<!-- 不编译：被测 Plugin 的测试函数，MailPlugin 及其构造函数与探针由该 Plugin 自己定义 -->
```rust,ignore
#[tokio::test]
async fn missing_dependency_fails_before_any_hook_runs() {
    let error = PluginHarness::new()
        .plugin(MailPlugin)
        .boot()
        .await
        .err()
        .expect("a missing capability must fail closed");
    assert!(error.to_string().contains("requires missing capability"));
}
```

顺序断言用一份共享日志，在每个 hook 里记录，最后比对整个序列。`examples/plugin-lifecycle` 的测试断言的就是完整的 15 步序列。

### readiness

<!-- 不编译：被测 Plugin 的测试函数，MailPlugin 及其构造函数与探针由该 Plugin 自己定义 -->
```rust,ignore
#[tokio::test]
async fn a_failing_probe_marks_this_plugin_not_ready_without_closing_admission() {
    let mut running = PluginHarness::new().plugin(MailPlugin).boot().await.unwrap();
    assert!(running.readiness().is_ready());
    assert!(running.status::<MailPlugin>().unwrap().ready);

    running.require_state::<MailProbe>().unwrap().force_failure();
    assert!(!running.status::<MailPlugin>().unwrap().ready);
    assert!(running.readiness().is_ready());
    assert_eq!(
        running.status::<MailPlugin>().unwrap().transient_reason.as_deref(),
        Some("mail endpoint unreachable")
    );

    running.shutdown().await.unwrap();
}
```

`PluginStatus` 有 `plugin`、`ready`、`failure_count` 与 `transient_reason` 四个字段，断言用它，不要去读日志文本。

### task ownership

<!-- 不编译：被测 Plugin 的测试函数，MailPlugin 及其构造函数与探针由该 Plugin 自己定义 -->
```rust,ignore
#[tokio::test]
async fn shutdown_stops_and_joins_the_plugin_owned_service() {
    let stopped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut running = PluginHarness::new()
        .plugin(MailPlugin::with_stop_signal(stopped.clone()))
        .boot()
        .await
        .unwrap();

    running.shutdown().await.unwrap();
    assert!(stopped.load(std::sync::atomic::Ordering::Acquire));
}
```

证明的是 task 归 plugin 所有：退出时被停止并 join，而不是被进程退出顺手丢弃。信号用 `Drop` 里翻转的 `AtomicBool`，这样即使 task 是被 abort 的也能观察到。

### resident 归属

对只依赖 `kxed-core` 的 Plugin 这一条是 SKIP：Plugin 不能依赖 `kxed-resident`，因此不会拥有实体归属。需要有状态实体的应用在自己的 crate 里用 facade 的 `#[resident]` 声明，覆盖要求见 [`RESIDENT.md`](RESIDENT.md)。在测试报告里写明 SKIP 与理由，不要留空。

### rollback

<!-- 不编译：被测 Plugin 的测试函数，MailPlugin 及其构造函数与探针由该 Plugin 自己定义 -->
```rust,ignore
#[tokio::test]
async fn a_start_failure_releases_everything_this_plugin_acquired() {
    let released = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let error = PluginHarness::new()
        .config_override("plugins.mail.endpoint", "")
        .plugin(MailPlugin::with_release_signal(released.clone()))
        .boot()
        .await
        .err()
        .expect("an invalid endpoint must fail closed");

    assert!(error.to_string().contains("endpoint must be"));
    assert!(released.load(std::sync::atomic::Ordering::Acquire));
}
```

失败的 plugin 自己也会被 drain 与 shutdown，所以它在 `start` 里已经拿到的资源必须在自己的 `drain`/`shutdown`/`Drop` 里释放。这条断言就是为了证明这一点。

### shutdown

<!-- 不编译：被测 Plugin 的测试函数，MailPlugin 及其构造函数与探针由该 Plugin 自己定义 -->
```rust,ignore
#[tokio::test]
async fn state_is_released_and_the_lifecycle_reaches_stopped() {
    use kxed_core::plugin::LifecyclePhase;

    let mut running = PluginHarness::new().plugin(MailPlugin).boot().await.unwrap();
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Ready);
    running.require_state::<MailClient>().unwrap();

    running.shutdown().await.unwrap();
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
    assert!(running.state::<MailClient>().is_none());
}
```

超时行为单独测：`shutdown_timeout(Duration::from_millis(50))` 加一个故意慢的 `drain`，断言错误文本同时包含 plugin 名与阶段名。

测试禁止读源码文本、注释或函数拼写来断言实现存在。断言的对象只能是返回值、state、health、路由表、真实 HTTP 响应与退出结果。

## 12. 挂进应用

使用 facade 的应用：

<!-- 不编译：kxed_plugin_mail 是读者自己的 Plugin crate -->
```rust,ignore
use kxed::prelude::*;
use kxed_plugin_mail::MailPlugin;

fn build_app() -> App {
    App::new().plugin(MailPlugin::new())
}
```

自定义 plugin 在默认 assembly 里排在框架 plugin 之后、Mailbox 与 Transport 之前。因此 `start` 里可以读取框架已经发布的 state，注册的 HTTP transform 与 WebSocket 路由也能被 Transport 收走。

不使用 facade 的应用自建 composition root：

<!-- 不编译：kxed_plugin_mail 是读者自己的 Plugin crate；可运行的同类组装见 crates/core/tests/integration/open_composition.rs -->
```rust,ignore
use kxed_core::plugin::{LifecyclePhase, PluginManager};
use kxed_core::{ConfigLoader, ProcessTopology, WsRoutes};
use kxed_plugin_mail::MailPlugin;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let repository = ConfigLoader::new().load()?;
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository)?;
    manager.provide(ProcessTopology::default())?;
    manager.provide_framework_state(WsRoutes::default())?;
    manager.register(MailPlugin::new())?;
    manager.build()?;
    manager.start().await?;
    let ws_routes = match manager.app_state().require::<WsRoutes>().and_then(|routes| routes.seal()) {
        Ok(routes) => routes,
        Err(error) => {
            manager.shutdown().await?;
            return Err(error.into());
        }
    };
    manager.ready().await?;
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Ready);

    // 自己的 server 循环，把 ws_routes 挂到自己的 server 上。

    manager.shutdown().await?;
    Ok(())
}
```

自建 host 需要自己提供三份 framework state：读配置的 plugin 需要 `ConfigRepository`，读拓扑的 plugin 需要 `ProcessTopology`，注册 WebSocket 路由的 plugin 需要 `WsRoutes`。没有提供 `ConfigRepository` 时 `build` 前的 `check_config` 照样执行，按只有缺省值的配置判定，拒绝缺省值的 plugin 让 `build` 以配置错误失败。`PluginManager` 启动时自己把 `declare` 里发布的值交给 probe；host 不启动 plugin、自己做预检时用 `ProcessLocalProbe::new(config, registered).with_published(registry.published())` 构造 probe 再调 `registry.check_config(&probe)`，漏了 `with_published` 时 `published` 为空，依赖它的判定只在启动时报出。

host 自己限制 HTTP 请求体时可以再提供 `HttpBodyLimit`，Livecell 据此在启动期校验上传上限，不提供时跳过该校验。host 与 facade 一样在 `start` 与 `ready` 之间调用 `WsRoutes::seal()` 取回 `Vec<WsRoute>`，每条包含 `path`、`handler` 与可选的 `get`，由 host 挂到自己的 server 上；seal 失败时先 `shutdown` 已启动的 plugin 再返回错误。`WsRoute` 与 `Ws` 不携带帧与消息上限，上限由 host 在 upgrade 时设置：facade 对全部 WebSocket 路径把 `max_message_size` 与 `max_frame_size` 都设为 64 KiB（见 [`DESIGN.md` 第 6 节](DESIGN.md#6-http-和-websocket-实现)），自建 host 用 Axum 的 `WebSocketUpgrade` 挂载时要在 `on_upgrade` 之前自己设置，否则继承 Axum 的 64 MiB message 与 16 MiB frame 默认值。

HTTP pipeline 由 host 自己的 plugin 在 `ready` 里 seal，取到的 `SealedHttpPipeline` 再由 host 应用到自己的 graph：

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
let graphs = sealed.apply(PublicHttpGraphs::new(axum::Router::new(), None));
let (http, websocket) = graphs.into_parts();
```

host plugin 必须排在所有注册 transform 的 plugin 之后，用 `require::<P>()` 或 `after::<P>()` 表达。每个 composition root 只能成功 seal 一次，第二次返回 `PluginError::HttpPipelineAlreadySealed`。完整可运行样例见 `tests/repo/fixtures/ws-plugin-consumer/` 与 `crates/core/tests/integration/open_composition.rs`。

## 13. 贡献运维命令

Plugin 给应用 binary 加运维命令，写法与应用自己的命令相同：`#[derive(Command)]` 加 `impl Command`，再写 `owners = [P]`（与 `#[config(owners = [P])]` 同一写法）。命令只在 `P` 被应用注册、按类型声明或被内嵌时出现，与 section 认领用同一份清单。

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

- 缺省是启动档：命令进程改写执行面后启动全部 plugin 再执行命令体，命令里读得到本 plugin 提供的 state。只读配置的命令写 `#[command(offline, owners = [P])]`，不启动任何 plugin。
- 带后台工作的 plugin 在 `start` 里用 `CommandProcess::is_active(&ctx.app_state())` 判断自己是否在命令进程里，例如不启动消费队列的循环；命令进程不领 Task、不接公开连接，后台工作留给服务进程。
- 要在 `stat --remote` 的 `/stat` 快照里出现，在 `start` 里取 framework state `StatSections` 登记一个段落：`ctx.require_state::<StatSections>()?.register("mail", || json!({"pending": ..}))?`，闭包同步只读进程内计数；`/stat` 不带认证，段落只放计数与状态，不放配置值、凭据、连接串与用户数据。
- 要在运维端口挂自己的只读端点（例如 `kxed-plugin-inspect` 的 `GET /inspect/requests`），在 `start` 里取 framework state `ManagementRoutes` 登记一个 axum `Router`：`ctx.require_state::<ManagementRoutes>()?.merge(router)?`，`routes` 返回 `RouteInfo::management([Method::GET], path)` 让 `./app routes` 在配置了运维端口时列出它。端点只挂在分离的 `server.management.bind` 上，不经 Security、Session、Auth 与 Authz，也不带认证，返回内容由 plugin 自己脱敏；与框架的运维路径或已登记的路径重复时 start 失败。
- 命令返回的 `AppErr` 按错误的类别决定退出码，各取值见 [SPEC 第 2 节的退出码表](SPEC.md#2-应用依赖和入口)，参数不合法时返回 `usage_error(..)`；`AppErr::internal(..)` 与 `?` 带出的 `String`、`io::Error` 的原文显示在 `error:` 行，带连接串等敏感内容的错误先换成固定文案。本 plugin 的存储是进程内实现时，命令自己判定并以 503 拒绝，读命令也不输出命令进程自己的空结果；框架不替命令判定，官方命令里 `task`、`cron`、本机 `stat`、`auth` 与 `session` 做了这项判定。部分成功时返回 `output.failed()`：结果照常输出，命令以 1 退出。改写状态的命令写 `#[command(destructive)]`，终端上要确认，非终端要带 `--force`。
- 结果用 `Record` 或 `Table`，只有一个数也写成 `Record`，`--json` 下才是带键的对象；`Output::text` 在 `--json` 下只是一个 JSON 字符串，留给结果本身就是一个要被 shell 原样接走的值的命令。
- 官方 plugin 的帮助、提示与错误写英文，与框架的其余输出一致：说明写在 `about`、`long_about` 与 `#[arg(help = "..")]` 里，不取 rustdoc；组的说明用 `kxed_core::command_group!` 登记，按用户名或 `--id` 指定一条账户的命令用 `kxed_core::username_or_id_command!` 声明这两个参数。取值范围写 `#[arg(range = 1..=N)]`，只有下限时写半开的 `#[arg(range = 1..)]`，由命令行解析拒绝，不在命令体里手写判断；`#[command]` 与 `#[arg]` 的全部键见 [宏参考](../crates/macros/README.md#derivecommand)。
- 配置 section 里嵌套结构体的 secret 不会被 `#[derive(ConfigSection)]` 识别，在结构体上写 `#[config(secret_keys = ["provider.api_key"])]`，否则 `config show` 只按键名兜底（见 [配置预检](CONFIGURATION.md#配置预检)）。

官方 plugin 的写法可以对照 `plugins/search/src/commands/mod.rs` 与 `plugins/search/src/plugin.rs`。

## 14. 发布 checklist

命名与形状：

- crate 名用 `kxed-plugin-<domain>`，plugin 类型用 `<Domain>Plugin`，能力标记用 `<Domain>Capability`；
- 配置 namespace 带自己的前缀，例如 `plugins.mail`，不占用 `server`、`tasks`、`residents`、`fabric`；
- feature 名用小写连字符，只用于选择依赖，不用于绕过 lifecycle、不用于隐式创建外部连接；
- 默认 feature 保持最小，外部连接只在应用显式注册对应 plugin 后创建。

版本与依赖：

- `kxed-core` 写不带 `rev` 的 git 依赖，由应用的 `Cargo.lock` 固定 commit，让应用能与 facade 统一到同一份；
- 不把 `kxed`、`kxed-fabric` 或依赖 `kxed-fabric` 的 capability crate 放进 `[dependencies]`；
- `kxed-core/testing` 只出现在 `[dev-dependencies]`。

文档：

- README 写清 typed 配置键的完整表格、默认值、上下限、提供的 state 类型与 capability、需要的依赖，以及 N>1 下的行为；
- 每个公开类型有 rustdoc，注释只解释 WHY；
- 声明能力边界时不宣称未实现的东西。

行为：

- 全部配置进 `ConfigSection` 并 fail-closed，不在运行期重载；
- 所有后台工作走 managed task，响应 `stop_token()`；外部调用进行中也要同时等待 stop，drain 排在 Resident 之前，卡住的调用会占用实体停用的预算；
- `start` 获取的资源在 `drain`/`shutdown` 释放，并有 `Drop` 兜底；
- 退出预算从 `remaining()` 与 `slice(fraction, floor)` 派生，不写死常量；等待外部系统（关闭连接池、发送 quit）只取自己的 `slice`，不等满 `remaining()`，剩余期限由其后的 plugin 共用；
- 依赖探测抖动用 `not_ready_soft`，不用 `not_ready` 或 `fail`。

不能做：

- 不用 global registry 或 `static mut` 保存 state，state 属于当前 composition root；
- 不在 handler 热路径上扫描 plugin registry 或重新解析配置；
- 不占用 `/healthz`、`/readyz`、`/metrics`；
- 不吞掉 lifecycle 错误换取「启动成功」，也不用降级日志替代修复；
- 不假设自己是进程里唯一的 plugin，也不假设注册顺序，顺序只由 `require`、`require_capability` 与 `after` 表达。

推送前至少运行 `cargo test`、`cargo clippy --all-targets -- -D warnings`，并在仓库外按 README 的依赖写法建一个真实 consumer 编译运行一次，确认 `[dependencies]` 没有遗漏。
