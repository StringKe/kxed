# kxed 产品规格

## 1. 产品定义

kxed 是 Rust backend 框架。开发者在一份代码里编写 HTTP、WebSocket、业务 TCP、业务 UDP、Task、Cron、Event 和 Resident，构建一个 binary。facade crate `kxed` 提供私有默认 assembly，但不是强制依赖入口。

`N=1` 是一台普通 backend 进程。增加相同进程只增加执行面，不改变业务 API、handler 签名或类型。运行时可以在进程间完成显式工作投递和连接通知，但成员、mesh、`NodeId`、steal、`tell`、`ask` 和选主都不是业务编程模型，`kxed::prelude` 不导出这些内部概念。

同构指运行时和编程模型同构。不存在 standalone 与 cluster 两套业务写法，也不存在按进程职责分叉的业务源代码。

kxed 不是以下产品：

- 分布式框架、Distributed Actor 或服务网格。
- CLI、文件生成器或脚手架。
- 独立消息数据库或跨进程事务系统。
- 用 Redis、Kafka 或 PostgreSQL 充当框架内部总线的 Web 框架。
- 自动迁移既有 WebSocket、TCP 或 UDP 映射的连接平台。

## 2. 应用依赖和入口

`kxed` 是开箱即用的私有默认 assembly 和便利 re-export。应用可以只依赖它，也可以直接依赖 `kxed-core`、`kxed-task`、`kxed-fabric`、`kxed-presence`、官方 `kxed-plugin-*` package 或第三方 plugin，并按自己的边界组合或替换。默认 assembly 自动安装框架必需能力，但仓库不通过 lint、package gate 或运行时检查强制 facade-only 依赖图；自定义 assembly 注册的 `kxed_task::TaskPlugin` 与 facade 使用的是同一个类型和合同。

```toml
[dependencies]
kxed = { path = "../../crates/kxed" }
```

第三方 plugin 通常只依赖稳定的 `kxed-core` plugin contract；应用可以同时依赖默认组装和独立 plugin：

```toml
[dependencies]
kxed = { path = "../../crates/kxed" }
kxed-core = { path = "../../crates/core" }
kxed-plugin-cache = { path = "../../plugins/cache" }
```

facade feature 与 `kxed::plugins` 只是官方 plugin 的便利入口，直接 package 路径导出的类型与 facade re-export 是同一个 Rust 类型，不产生 wrapper、第二份状态或第二套生命周期。

```rust
use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/", get(|| async { "hello\n" }));
        })
        .run()
        .await
}
```

`kxed::Result<T>` 用于 binary 入口，不进入 prelude，避免覆盖普通 `Result<T, E>`。prelude 提供 App、协议上下文、`TaskContext`、`JobCtx`、`InstanceTrigger`、`CronSchedule`、宏、`Reject`、axum extractor 和常用 routing function，不提供 Fabric 节点 API。

仓库提供五个非 Livecell 可运行应用：

- [`examples/hello`](../examples/hello/README.md) 是最小 HTTP backend。
- [`examples/full-backend`](../examples/full-backend/README.md) 同时覆盖 HTTP、WebSocket、TCP、UDP、Task、Event、push、broadcast 和 `#[resident]` 实体。
- [`examples/custom-tcp-framer`](../examples/custom-tcp-framer/README.md) 展示应用自定义业务 TCP framing。
- [`examples/plugin-lifecycle`](../examples/plugin-lifecycle/README.md) 展示 custom plugin、typed state、依赖、managed task 和完整退出。
- [`examples/plugin-stack`](../examples/plugin-stack/README.md) 直接组合官方 security、session、auth、authz、cache、Redis 与 SeaORM plugin；同一 binary 以 typed config 选择本机或外部资源。

[`examples/full-backend`](../examples/full-backend) 同时是 `cargo xtask task-cluster-smoke` 的被测应用：两个进程在 `placement.quorum=2` 下证明非 coordinator 的 Task lookup/status/result/cancel、owner SIGKILL 后不伪造终态，以及 Cron 跨进程取消不复活与同内容重建。

另有三个 Livecell 可运行应用，行为合同见 [`LIVECELL.md`](LIVECELL.md)：

- [`examples/livecell-foundation`](../examples/livecell-foundation) 是单进程底座，覆盖字段、校验、提交面、morph、navigate、notify、upload、realtime、表格列表页与 Infolist 详情加 Widget 仪表盘页。
- [`examples/livecell-custom-field`](../examples/livecell-custom-field) 在 example crate 内定义框架不存在的字段类型与主题槽位，写法见 [`LIVECELL-COMPONENT.md`](LIVECELL-COMPONENT.md)。
- [`examples/livecell-cluster`](../examples/livecell-cluster) 是 `cargo xtask livecell-cluster-smoke` 的被测应用，覆盖 N>1 下的 Pinned 归址、跨节点代理、共享存储上传与 store 快照重挂。

## 3. App 组合根

一个进程同时只运行一个 `App`。`App` 是所有产品表面的组合根：

| API | 用途 |
|---|---|
| `routes` | 使用 kxed Router 组装 axum route 和 WebSocket route |
| `axum_router` | 接入已有 axum Router |
| `ws` | 注册 WebSocket handler |
| `on_tcp` | 注册业务 TCP 连接 handler |
| `tcp_framer` | 替换业务 TCP 的 streaming frame codec |
| `on_udp` | 注册业务 UDP 数据报 handler |
| `events` | 配置 `#[event]` 订阅注册表 |
| `http_bind`、`ws_bind`、`tcp_bind`、`udp_bind` | 用代码覆盖协议监听地址 |
| `runtime_config` | 接收 facade-owned `RuntimeConfig`，供测试、嵌入或显式 Config Repository 使用 |
| `task_concurrency` | 设置本进程 Normal Task 并发上限；非法值在启动期返回错误 |
| `udp_idle_timeout` | 设置 UDP Presence 空闲回收时间，范围大于 0 且不超过 1 小时 |
| `metrics_renderer`、`metrics_text` | 向核心 `/metrics` 追加应用指标文本 |
| `plugin` | 注册一个静态链接的 custom `Plugin` 实例 |
| `plugins` | 追加一个 `PluginRegistry` collection，供官方或第三方组合包一次注册 |
| `run` | 启动并等待 SIGINT 或 SIGTERM，然后完整退出 |
| `start` | 启动并返回 `Running`，供测试、嵌入和显式退出使用 |

宏通过 inventory 注册类型和 handler。`#[task]` 与 `#[event]` 的 inventory 声明集在 App 启动时由默认 assembly 无条件校验，不需要 builder 调用；不生成文件，也不创建第二套 runtime。Task、result dispatch 和 Event 的内部身份都包含 `module_path`，同一 binary 中不同 module 的同名声明不会误注册或交叉投递。`kxed-task` 缓存并校验完整 `Tasks` declaration set；直接 package consumer 与 facade 获得相同的 reserved kind、duplicate identity、Task mode、Trigger、Cron 数量、id 长度和 5/6/7-field expression拒绝。facade 只增加跨 capability wire kind collision 和 builder 声明一致性校验。未注册类型、重复日程和 128-bit Event codec collision都在启动时返回明确错误，不 panic，并列出完整身份。

`RuntimeConfig` 由 facade 持有且字段不公开。`RuntimeConfig::load()` 使用统一配置入口；`RuntimeConfig::from_repository(repository)` 使用应用已经组装的 Repository；`RuntimeConfig::ephemeral()` 为测试和嵌入分配 loopback 临时端口。`kxed` facade 与 `kxed::prelude` 不公开 FabricConfig、NodeId、generation、成员地址、路由操作或节点职责类型，默认 assembly 只从第 11 节 typed config 派生执行能力，facade 不提供任何读取 Fabric 状态的 typed accessor。直接依赖 `kxed-core` 或 `kxed-fabric` 的 low-level assembly 可以使用公开的 `ProcessCapabilities`、`NodeCapabilities` 和 `FabricConfig`；这些类型不进入 `kxed::prelude` 或 facade 根命名空间。任何显式把 `kxed-fabric` 列入自己 Cargo.toml 的 crate（包括 custom Plugin）都能从通用 `AppState` 经 `TypeId` 取回同一份 `FabricHandle`。这条路径与 direct assembly 同级，不受 N=1/N>1 一致性承诺保护。

`App::start()` 成功后，`Running` 提供实际绑定的 HTTP、WebSocket、TCP 和 UDP 地址以及 `app_ctx()`。`Running::shutdown()` 与 signal 退出使用同一条生命周期。

### 3.1 Plugin 系统

`App::new()` 使用 facade 私有默认 assembly，把 Presence、Event、Resident、Task、runtime view、Mailbox 和 Transport 放入同一个 `PluginManager`。该 assembly 始终安装唯一的 `TaskPlugin`；typed config 独立控制本进程的 Task execution、Task scheduling 和公开连接资格，不创建或删除另一种任务 plugin。`App::start()` 始终校验当前 binary 链接的 Task、Event inventory 及 builder 声明。HTTP、WebSocket、业务 TCP 与业务 UDP 由 Transport plugin 持有；使用 facade 时，现有 builder API 配置这些实例，应用无需重复注册 framework 基础组件。直接组合 capability crate 的 assembly 可只依赖 `kxed-core` 和 `kxed-task`，并按相同 SPI 安装 `TaskPlugin`，不要求依赖 facade。

Fabric 是 PluginManager 下方的 framework substrate，不是 plugin。`App::start()` 先启动 `FabricKernel`，再把 crate-private Fabric state 注入 framework state，随后执行 plugin graph。Fabric 没有 plugin identity，不进入 dependency graph，也不出现在 `Running::plugin_statuses()`。启动失败、正常退出和 Drop 都必须先完成 PluginManager lifecycle cleanup，再停止 Fabric；已经运行的 process-scoped blocking closure 服从第 13 节独立边界。

应用扩展实现 `kxed::plugin::Plugin` 并调用 `App::plugin(value)`，或通过 `App::plugins(registry)` 追加 `PluginRegistry` collection。Plugin concrete type 是 identity，一个 App 内重复 concrete type 会在启动前失败；多个同实现实例必须使用不同 newtype。Plugin 不由 inventory 自动发现，不加载动态库，不生成源码，也不引入另一种 binary 或进程写法。

不使用默认 facade assembly 时，应用可以直接依赖 `kxed-core`。`PluginRegistry::extend` 组合多个 collection；`PluginManager::provide` 在 build 前以同一 `Arc` 注入 host state；`register_all`、`boot`、`app_state` 和 `shutdown` 管理完整 graph。自定义 HTTP host 使用公开的 `PublicHttpGraphs::new/into_parts`、`PluginReady::seal_http_pipeline` 和 `SealedHttpPipeline::apply` 一次构建 HTTP/WebSocket Router。WebSocket handler 从 framework state 的 `WsRoutes` 注册，签名是 `Fn(Ws) -> Future<Output = Result<(), AppErr>>`；host 在 boot 后 `seal` 一次路由表，并为每条连接提供 `ConnectionSink` 实现。这些是正式 public SPI，不是隐藏测试入口，也不要求依赖 `kxed`。

Plugin hook 固定为：

| Hook | 允许的工作 |
|---|---|
| `dependencies` | 用 `require::<P>()` 声明 concrete 依赖，用 `require_capability::<C>()` 和 `provide_capability::<C>()` 声明 typed capability，用 `after::<P>()` 声明可选顺序 |
| `build` | 同步校验配置并提供同步 typed state，不 bind、不 spawn |
| `start` | 按拓扑正序获取异步资源、提供 typed state、注册 managed task |
| `ready` | 完成真实 readiness 检查，不接受尚未完成初始化的流量 |
| `begin_drain` | 按逆拓扑停止接纳新工作，保持已接纳工作可用 |
| `drain` | 按逆拓扑等待在途工作收尾 |
| `shutdown` | 按逆拓扑释放资源；即使其他 plugin 失败也必须执行 |

退出是六阶段：`build -> start -> ready -> begin_drain -> drain -> shutdown`。`begin_drain` 与 `drain` 是两轮独立的逆拓扑遍历：全部 plugin 的 `begin_drain` 都返回之后，才执行第一个 `drain`。`begin_drain` 的语义是「停止接纳，但已接纳的工作继续」：它只关闭本 plugin 的入口，不等待、不释放资源，收尾留给 `drain`。单轮 drain 做不到这件事：逆拓扑下每个 plugin 的「停止接纳」和「收尾」绑在一起，一个 plugin 还在服务已接纳工作时，它依赖的下游可能已经关掉了入口。

两轮共享同一个 shutdown deadline。`begin_drain` 只占其中一段：本轮总预算是剩余时间的 25%，按本轮 plugin 数均分成单体上限，并被总 deadline 夹住，因此一个卡死的 `begin_drain` 吃不掉 `drain` 的窗口。`begin_drain` 失败不跳过其余 hook，错误进入该 plugin 的 health 并汇总到退出错误。

自定义退出窗口在 shutdown 与 rollback 中使用同一时间范围处理：通常转换为平台可表示的绝对 deadline，溢出时沿用 Tokio duration timer 的远期 deadline，不因时间加法 panic 跳过清理。`total_budget()` 保留传入窗口，`remaining()` 以实际 deadline 为准。`slice(fraction, floor)` 的浮点计算即使遇到极大总预算也不得 panic；比例先限定在 0..=1，转换溢出时使用整数总预算作上界，最终仍受 `remaining()` 限制。正常窗口保持原有计算精度。

启动前必须拒绝 duplicate plugin、missing dependency、duplicate capability provider、missing capability、dependency cycle 和重复 state type。Config Repository 只决定进程执行资格及 Transport 是否打开公开协议；内部 bitset 不进入 PluginManager、应用或 custom Plugin API，应用注册的 plugin 在每个进程运行。`after::<P>()` 只在 P 已注册时排序，不构成 capability 依赖。Transport 是 terminal plugin，必须排在全部 custom plugin 之后，退出时最先停止 listener 并等待连接；custom plugin 不允许依赖 Transport。start 或 ready 失败必须对当前和已启动 plugin 执行逆序 rollback；cleanup 错误与 primary error 一起返回。显式 shutdown 幂等，一个 plugin 的 drain/shutdown 错误不能跳过其他 plugin。

`PluginBuild`、`PluginStart` 和其余阶段读取 per-App typed state。`PluginStart::provide<T>()` 发布的值由 `Arc<T>` 共享；`AppCtx::state<T>()` 和 `Running::state<T>()` 允许业务 handler 和嵌入代码读取。state 不跨 App 生命周期，不进入 global registry，shutdown 完成后不可再取得。每个 hook context 只在该次 hook future 活跃期间有效；保存或 clone context 不能在 hook 返回、失败、panic 或 cancel 后继续 provide 或注册 task。

`PluginStart::spawn(name, future)` 和 `PluginReady::spawn` 注册长期 service task。task 先进入 staged；全部 active plugin 的 ready hook 成功后，manager 打开 service activation，并让每个 service future 完成一次受控 poll。首次 poll 已返回、panic 或 `Err` 会在 admission 打开前触发 rollback；返回 Pending 的 future 暂停到 Active。全部 service 都确认 armed 并通过全局 health recheck 后，manager 先发布 Active，再打开 admission。因此 custom consumer 与内建 Task、Event 使用同一个启动屏障，不存在 admission 已开放而 service 尚未被 poll 的窗口。service task 在 Active 期间 panic、返回 `Err` 或在 drain 前正常退出都会把所属 `PluginHealth` 置为 failed，使 `/readyz` 和 `kxed_ready` 同步失败，并在 shutdown 返回聚合错误。

`PluginStart::tasks()` 返回可保存的 `PluginTasks` scope，用于同一 plugin 在 admission active 期间登记有限 work task。每个 plugin 的 managed service 加 work 总计最多同时持有 1024 个 task，task name 最多 256 bytes；达到上限同步返回 `PluginError`。work 的接纳点要求 global activation 仍为 Active 且 plugin health 仍通过；接纳成功后进入 owned registry 并参与 drain，不因随后关闭 admission 而静默遗失，deadline 到期时仍可按合同取消。Staged、Services、Closed 或 failed health 阶段明确返回错误。`PluginTasks::spawn` 和 lifecycle `spawn` 的每个 async future 只创建一个 Tokio task，TaskGroup 直接拥有其 `JoinHandle`；future 每次 poll 必须有界且不得执行 blocking I/O。finish 超时先 abort 仍 pending 的 async handle，再逐一 join 后才继续 dependency cleanup，不留下未受管的 async task。

已经提交 Active 的 service，即使下一次 poll 才同时观察到 Active 和 stop，也必须进入自身的 drain 路径处理已接纳工作。stop 只阻止尚未提交的启动继续，不把已 Active 的 consumer 当成未启动任务直接丢弃。退出窗口到期仍按 managed async task 合同取消并等待析构。

等待受管 task 的 cleanup future 被调用方取消时，TaskGroup 请求取消仍在运行的任务，并保留尚未完成的 handle。随后再次 shutdown 必须等待这些 async task 释放，才能继续 dependency cleanup。

`PluginTasks::spawn_blocking` 是显式的同步工作边界。它使用 process-scoped 有界 worker pool，worker 数为可用并行度且限制在 1..=32，global queue 容量为 1024；提交满载同步返回 `PluginError`，并继续占用所属 plugin 的 managed task 配额。Rust 不能抢占已经开始的 `FnOnce`：operation 必须自行限制输入、计算量和最长耗时，且不能依赖 App、Fabric 或 plugin shutdown hook 才能结束。shutdown 在共享 deadline 内等待；deadline 到达后标记仍排队的 operation 为取消，停止等待已经运行的 closure，记录 timeout 并继续逆拓扑 cleanup，因此 shutdown 有界返回。已经运行的 closure 可以在 App 和 Fabric 停止后继续占用 process worker，捕获的 owned value 也保留到 closure 自行返回；这是 blocking API 的公开边界，不属于 async task 的 abort/join 保证。

work task 正常完成不是 health failure，panic 或 infrastructure `Err` 是 failure；每条保留的 task/health failure 在 UTF-8 边界截断到 1024 bytes。health history、TaskGroup completed history、owner JoinError history 和 shutdown 返回的最终 task error list 各最多 64 条；shutdown timeout 必须占用最终 list 的一个保留槽，不能被较早失败挤掉。所有 task failure 仍由 `PluginHealth` 的独立饱和 counter 累计，不以截断后的 history 长度冒充总数。scope 在该 plugin 进入 drain 前原子关闭，不能产生晚到 task。`PluginStopToken` 是 service task 的退出信号。`PluginDrain` 和 `PluginShutdown` 暴露同一个绝对 `deadline()`、动态 `remaining()`、进程级总预算 `total_budget()` 和按比例取子预算的 `slice(fraction, floor)`。`total_budget()` 是 `shutdown_timeout` 本身；`slice` 返回 `total_budget() * fraction`，不小于 `floor`，也不超过 `remaining()`，`fraction` 为负、为 `NaN` 或过大时按 `floor` 与 `remaining()` 夹住。需要「主体收尾加一小段兜底 grace」的 cleanup 用 `slice` 派生自己的子预算，不硬编码常量：`shutdown_timeout` 被调小时子预算随之缩小，测试 harness 也能把整个退出压到几百毫秒。内建和 custom cleanup 都不得重新创建逐节点完整超时。所有节点共享一个 shutdown deadline，不按节点叠加 graceful 等待窗口。deadline 已耗尽时，其余 bounded hook 仍按逆序创建并优先 poll 一次；立即完成的 cleanup 被保留，进入 Pending 的 hook 才被取消并记录 timeout，因此一个 plugin 的失败或超时不会跳过其他 hook。取消是在当前 await 点直接丢弃该 hook future，plugin 收不到任何取消回调或第二次 poll 机会，未完成的清理不会重试；因此 hook 实现必须在自己内部用 `deadline()`/`remaining()` 主动收口，不能依赖框架事后通知。这次超时仍会被包装成 `PluginError::LifecycleTimeout{plugin, phase, timeout}` 并计入退出错误聚合，可归因到具体 plugin 与 phase；只有以 `CleanupBarrier::Drain`/`Shutdown` 注册的 plugin 不受这条 deadline 约束，其余 plugin 一律可能被硬取消。terminal Transport 与双 gate Task drain 是 facade assembly 的内部 completion barrier；deadline 结束 graceful wait 后仍必须完成它们拥有的 async task abort 和逐一 join。PluginManager lifecycle 完成后，`FabricKernel` 使用独立 3 秒 deadline 收口 session、ask/ack、membership 与 owned task。

框架分别维护三个状态，不用一个 bool 混合语义：activation 表示全图 ready 后 service task 可以执行，admission 表示本节点可以接纳新 HTTP/WS/TCP/UDP/Fabric 工作，operational 表示依赖资源仍可供已接纳工作和 drain hook 使用。Task 另有 external root 与 internal child 两个 admission gate。shutdown 先关闭全局 admission 和 Task external gate，但 operational 与 Task internal gate继续服务已接纳 graph，直到 graph terminal 或统一 deadline 到期。因此在途 handler 可以完成远端清理、Task timer/Seen 迁移和已有工作的下游调用，同时所有新入站都 fail closed。

默认 backend 的 Plugin context 不提供任何 typed accessor 主动暴露 Fabric handle、NodeId、Dest、Envelope、tell、ask、steal、成员或选主；`kxed::prelude` 与 facade 根命名空间不导出这些类型。`Plugin` authoring contract 的所有者是 `kxed-core`，`kxed::plugin` 便利 re-export 同一组类型；这些类型不进入业务 prelude。需要构建替代 runtime 或底层集成的 crate 可以显式依赖能力 package，从通用 `AppState` 取回 `FabricHandle`；这条路径与 direct assembly 同级，不受 N=1/N>1 一致性承诺保护，但默认业务 handler 不因此暴露节点身份。

### 3.2 官方插件和请求 pipeline

应用可以在 `kxed` dependency 上启用 feature，并从 `kxed::plugins::<name>` 导入，也可以直接依赖对应 `kxed-plugin-*` package；两种路径都用 `App::plugin(...)` 显式注册同一个 Plugin 类型。feature 只负责便利 re-export 与依赖选择，不绕过 PluginManager，也不隐式建立外部连接。第三方 Plugin 只需实现 `kxed_core::plugin::Plugin`，不需要依赖 facade。

| Facade feature | Plugin | Config namespace | 当前能力 |
|---|---|---|---|
| `security` | `SecurityPlugin` | `security` | tower-http body limit、timeout、CORS、安全 header、敏感 header 标记和 tower-governor 有界 rate limit；可信转发 header 合计最多 2048 bytes |
| `session-memory` | `SessionPlugin::new()` | `session` | Tower Sessions memory store、expiry、cookie flags、signed/private protection |
| `session-redis` | `SessionPlugin::redis()` | `session` | 依赖 `RedisCapability`，复用 Fred pool 作为 Tower Sessions Redis store |
| `auth` | `AuthPlugin` | `auth` | JWT Bearer 验证、`RequestContext` identity 注入、有界 Argon2 password verification |
| `authz` | `AuthorizationPlugin` | `authorization` | 依赖 `AuthCapability`，Casbin cached domain RBAC、deny override、default deny 和 uppercase HTTP action 校验 |
| `cache` | `CachePlugin` | `cache` | Moka byte 与 entry 双维有界 local cache、TTL/TTI 与 shutdown cleanup |
| `redis*` | `RedisPlugin` | `redis` | Fred URL parser、pool、startup/command/health timeout、bounded command buffer、reconnect 与可选 TLS/Sentinel/replica/unix socket |
| `seaorm-postgres/mysql/sqlite` | `SeaOrmPlugin` | `database` | 有界 URL、SeaORM connection pool、startup/periodic health probe、timeout 和 close |

HTTP plugin 只在启动时向固定 pipeline stage 注册 transform：`Security -> Session -> Authentication -> Authorization -> ApplicationHooks`。Security、Session、Authentication 和 Authorization 每个 stage 最多一个 provider；同一 custom plugin 的 ApplicationHooks 也只能注册一次。PluginManager 按 stage 和依赖 rank 生成 Axum/Tower graph，seal 后拒绝新增 transform，因此请求热路径不取得 plugin registry lock。

框架在公开 HTTP 和独立 WebSocket Router 上提供同一个 `RequestContext`，以共享 `Arc` state 携带 request id、开始时间、可选 deadline、cancellation、App state 和一次性 `Identity`。身份字段与 metadata 有固定数量和长度上限；clone 共享 allocation。Auth plugin 使用最长 path rule 决定 anonymous/required，JWT key、algorithm、issuer、audience、expiration、not-before、tenant 和 metadata claim 在启动期编译。Password verifier 用 semaphore 限制并发，并在 `spawn_blocking` 中执行 Argon2。Authorization plugin 使用最长 path rule 区分 public/protected，缺失 identity 返回 401，策略拒绝返回 403，engine 不可用返回 503；直接 service 调用也只接受大写 HTTP method，策略 wildcard 不能伪装成请求 action。

Security 的默认 `trusted_proxy.policy=disabled` 不信任来源 header，并让整个进程的 public graph 共用一个 rate key。只有可信入口先删除客户端伪造值并写入来源地址时才启用 `forwarded_headers`；相关 header 合计超过 2048 bytes 或无法解析时返回 503。Cache 同时约束 weighted bytes 与低 payload entry 数，Redis 和 SeaORM 连接 URL 最多 8192 bytes 且错误不回显 secret。各官方 plugin 的全部 typed key、默认值和组合边界由其 package README 定义，并经过同一个 `ConfigRepository` fail-closed 校验。

进程内 store 在 N>1 下是降级语义，框架把这件事变成可读状态而不是只写一条日志。`App::start()` 向 plugin state 注入 `ProcessTopology { clustered }`，`clustered` 为真表示 `fabric.seeds` 非空或运行期已在成员投影里观察到远端成员。`CachePlugin` 据此 provide `CacheScope`，`SessionPlugin` provide `SessionStoreScope`；两者的 `is_degraded()` 在「clustered 且 store 是进程内的且没有被显式承认」时为真，并在 start 时写一条同判据的 warn。`SessionStoreScope` 另外区分 `locality`：`SessionPlugin::new()` 是 `ProcessLocal`，`SessionPlugin::redis()` 是 `Shared`，`SessionPlugin::with_store()` 是 `CallerDefined` 且框架不做判定。

降级信号有两条出路，后果不同。换成全集群可读的 store（cache 走 Redis plugin，session 走 `SessionPlugin::redis()` 或自带共享后端的 `with_store`）之后语义在任意进程上一致，代价是每次读写都变成一次外部调用。设 `cache.allow_process_local_in_cluster = true` 或 `session.allow_process_local_in_cluster = true` 只表示显式承认这是有意为之，行为不变：cache 的命中率仍按进程数摊薄且一个进程上的失效到不了其他进程，session 仍会在请求落到另一个进程时返回空会话、并在进程重启时丢光该进程持有的全部会话。开关只关掉 warn 与 `is_degraded()`，不提供任何补偿。

框架的安全边界不提供 CSRF token lifecycle 或 OIDC redirect/callback/PKCE/state/JWKS discovery，文档和 API 也不宣称这些能力。需要这些协议时由独立 Plugin 在固定 request pipeline 中完整实现。

`testing` feature 从 facade 公开 `kxed::testing::PluginHarness`。测试可以注入 typed config、initial typed state、plugin registry 与 shutdown timeout，启动真实 `build/start/ready`，读取 state、health 和 status，通过 harness 取得完成 pipeline 的 HTTP/WebSocket Router，再走完整 drain/shutdown。测试必须验证公开行为、生命周期和错误结果，不以读取源代码文本或注释作为产品正确性证据。

框架保留以下 HTTP 路径：

- `GET /healthz` 返回进程存活状态。
- `GET /readyz` 在 listener 和内部运行时可接流量、且（对发布 `resident_hosting` 的进程）放置面没有连续 degraded 超过 30 秒时返回 200，否则返回 503。30 秒抖动窗口只在放置面曾经收敛过之后才生效，冷启动到第一次非 degraded 判定之前直接返回 503。活节点数超过产品上限不影响这个判定。
- `GET /metrics` 返回 Prometheus text exposition。

三个路径的全部 HTTP method 和 method fallback 均由框架保留。无论业务路由通过 kxed Router、opaque axum Router、merge 或 nest 引入，也无论公开连接 capability 是否启用，`App::start()` 都在 listener 接流量前完成结构校验；任何占用返回错误并释放已启动资源，不以 panic 终止进程。

这三个路径不进入 sealed HTTP pipeline，官方 Security、Session、Authentication 与 Authorization transform 对它们不生效。框架改用固定的 4096 bytes 请求体上限与 5 秒超时提供同一类有界保护，因此运维面既不被业务鉴权拦截，也不会被无界请求体拖住。

## 4. 入站执行模型

HTTP 请求、WebSocket/TCP 连接和 UDP 数据报落到哪个进程，业务 handler 就在哪个进程执行。kxed 不把普通入站流量改写成远程调用。

```text
client -> proxy or load balancer -> kxed process -> local handler -> response
                                                |
                                                +-> Task, result dispatch, Event
                                                +-> push or broadcast
```

具体规则：

- HTTP handler 在收包进程执行并直接生成响应。
- WebSocket 和 TCP 连接固定在接受它的进程，直到关闭或进程退出。
- 一个 UDP 数据报只在收到它的进程执行一次 handler。
- `#[local]` 显式记录本地执行意图，但不改变 handler 签名。
- 连接所在进程退出时客户端负责重连，kxed 不热迁移 socket。

N>1 的外部入口由 NGINX、Caddy、AWS Load Balancer、Kubernetes Service、Gateway API 或 Ingress 等部署设施提供。外部 LB 是部署选择，不是 N=1 启动前提。

## 5. HTTP 和 WebSocket

### 5.1 HTTP

HTTP 表面直接复用 axum。`Router` 支持 `route`、`get`、`post`、`fallback`、`from_axum`、`into_axum`、`map_axum`、`merge_axum` 和 `nest_axum`。中间件通过 axum/tower 方式组合。

prelude 重导出 `Path`、`Query`、`Json`、`State` 及常用 method routing function。HTTP handler 需要运行时通知能力时提取 `AppCtx`；因为 axum 的 body extractor 必须最后出现，`AppCtx` 应放在 `Json` 等 body extractor 之前。WebSocket/TCP/UDP handler 使用 `ConnCtx`。没有 request 或连接的 Task handler 使用 `JobCtx::current()` 做同样的 `push`/`broadcast`；`JobCtx` 不是 Task handler 上下文，`TaskContext` 才提供 TaskId、mode、attempt 和 cancellation。

`AppErr` 实现 `IntoResponse`。`AppErr::from(Reject)` 的 HTTP 映射为：

| Reject | HTTP 状态 |
|---|---|
| `Busy`、`Closed`、`PeerDead` | 503 Service Unavailable |
| `NoRoute` | 404 Not Found |
| `TooLarge` | 413 Payload Too Large |

`#[dispatch]` 的远端等待错误也转换为 `AppErr`：Busy、Overloaded、Closed 和 PeerDead 为 503，NoRoute 为 404，TooLarge 为 413，Timeout 为 504，Interrupted 为 502，handler 基础设施错误为 500。业务函数返回的 `E` 不经过 `AppErr`。

每个 HTTP request 在进入 route graph 时获得内部短期 `ConnId`，response、错误或 future cancel 时由 request guard 释放。该活动期计入 `conn_count` 和 `kxed_connections`。`AppCtx` extractor 绑定 request 自己的 Runtime，不会在进程内下一次 App 启动后串到另一生命周期。

业务 HTTP 和 WebSocket upgrade 共用独立于 WS/TCP connection slot 的 request semaphore。`server.http.max_in_flight` 默认 4096，范围 1..=`kxed::MAX_HTTP_IN_FLIGHT_LIMIT`，当前公开上限为 65536。最外层 pipeline 在进入 custom middleware 或 handler 前同步 `try_acquire`，满载或 admission 已关闭时固定返回 503，不创建等待 future、queue、per-request task 或 monitor。permit 移入 request guard，再随最终 response body 持有到完整 body、streaming body 或 upgrade response drop；handler 返回不等于 request 完成。`/healthz`、`/readyz` 和 `/metrics` 使用独立固定 64-slot operations semaphore，仍建立相同 request context 并持有 operations permit 到 body drop；业务满载不遮蔽运维面，运维面自身满载也固定返回 503。配置 `server.management.bind` 后这三个路径在独立运维端口提供；`server.public.enabled = true` 时同时从业务端口移除，`false` 时业务 listener 本身就是运维面，两个端口都提供。运维端口的请求仍然建立 request context、带 `x-request-id`、计入 `kxed_connections` 并持有同一个 operations permit，不绕过计量。shutdown 先关闭业务 semaphore，再停止 accept 并释放 listener，然后在统一 deadline 内等待已接纳 response 写完；deadline 到达时取消连接 owner，socket、handler、streaming body 与 permit 一起释放，shutdown 返回前这些 future 与 socket 一定已经不存在。operations semaphore 在连接 drain 结束后关闭，不因 readiness false 提前关闭。body drop 同步归还相应 permit。

### 5.2 WebSocket

WebSocket 默认从 HTTP listener upgrade。设置 `server.websocket.bind` 或 `App::ws_bind` 后，已注册的 WebSocket route 使用独立 HTTP listener。

handler 签名是 `async fn(Ws, ConnCtx) -> Result<(), AppErr>`。`Ws` 提供：

- `recv()`：读取下一条文本或二进制 frame，正常关闭返回 `None`。
- `send(event)`：发送 typed Event。
- `send_bytes(bytes)`：发送二进制 frame。
- `send_text(text)`：发送已校验的文本 frame，非 WebSocket wire 返回 `NoRoute`。
- `send_text_wait(text).await`：唯一的等待型发送路径，最多等待 1 秒，超时返回 `Busy`，连接进入 termination 时立即返回 `Closed`。
- `bind(uid)`、`unbind()`：维护 Presence。
- `join(topic)`、`leave(topic)`：维护本机 topic membership。
- `close()`：幂等请求关闭；不占 outbound data queue 槽，uid 与 topic 在有界物理 drain 结束后清理。

主 Router、独立 WebSocket Router 和框架共享 upgrade helper 都在发送 upgrade response 前把 WebSocket message 与 frame 上限固定为 65536 bytes。fragmented message 按重组后的总长度受同一 message 上限约束；超限数据不会成为 `WsFrame`，WebSocket stack 的 receive error 进入连接 termination。`WsFrame::Text` 直接持有 Axum 的 `Utf8Bytes`，从 socket message 转移所有权，不把 UTF-8 payload 深复制成 `String`；需要 `&str` 时使用该值的 `as_str()` 或 deref。

`ConnCtx` 提供同样的 bind、topic、send 和 close 操作，并提供 `push` 与 `broadcast`。每条 WebSocket/TCP 连接的 outbound 同时受 256 queued items 和 1MiB queued 加 writer-in-flight retained bytes 约束；portable WebSocket Event 的每个 queue entry 同时计 postcard body 与共享 JSON cache，不得只按较小的 wire JSON 计费。全部 WS/TCP/UDP outbound 另共享每 Runtime 64MiB process budget；同一 portable Event fan-out 的 postcard body 与 JSON allocation 通过共享 lease 只计一次，不按 sink 数重复深计费。同步发送只做有界 `try_send`，任一容量不足返回 `Reject::Busy`，关闭后返回 `Reject::Closed`；`Ws::send_text_wait` 是唯一例外，它在同一预算上等待最多 1 秒，超时仍返回 `Reject::Busy`。WS/TCP byte permit 和共享 Event lease 随 frame 跨 dequeue 持有到对应 socket write 成功或 frame drop，不能把 writer-local batch 移出预算。

每条 WebSocket/TCP 连接有独立于 data queue 的 one-bit termination signal。`Ws::close`、`Tcp::close`、`ConnCtx::close`、handler 正常返回、peer EOF、fatal receive validation、writer 退出和 Runtime shutdown 都进入同一终止路径。信号先使 direct、Presence 和 topic sender 返回 `Closed`，owner 随即停止 handler；writer 关闭 receiver admission，并在固定 1 秒 per-connection deadline 内按 FIFO 写信号前已接纳的 outbound frame，再发送 WebSocket close frame 或执行 TCP write shutdown。超时 drop writer 以物理关闭 socket，并写不含业务数据的稳定 warn。即使 256-item queue 已满，close 仍返回 `Ok(())`。Presence unbind、topic leave、Runtime connection removal、`kxed_connections` 计数和 connection slot 都保留到 writer 完成或被 drop，再由独立 once guard 只清理一次；Runtime shutdown 同时受更早的全局绝对 deadline 约束。

每个 Runtime 最多同时接纳 4096 条业务 WebSocket/TCP 连接。WebSocket 在产生 upgrade response 前、TCP 在 accept 后但在 split、connection queue、ConnMap 和 handler task 创建前执行 `try_acquire`。容量用尽时 WebSocket upgrade 返回 503，TCP 立即关闭刚 accept 的 socket；关闭 admission 时采用相同行为。permit 覆盖完整 connection owner future，直到 completed handle 被回收或 shutdown join。owner 在返回 permit 前发布 atomic completion hint；slot 不足时只有 hint 非零才锁 registry、回收 finished handle 并重试一次，锁内重查阻止并发 Busy 请求重复扫描。没有完成提示的稳定满载路径不得扫描最多 4096 项的 registry。hint 先于 handle finished 的竞态保留 hint 供下一次重试。owned task registry 达到 4096 项时先清除已完成 handle 再判断容量，连续短连接不会把历史完成项变成永久拒绝。每条连接只有一个 Runtime owned Tokio task，handler 和 writer 作为同一 task 内的并发 future 运行，不创建 per-connection monitor 或 writer task。

typed Event 在 WebSocket 上编码为 JSON text：

```json
{"kind":"TypeName","body":{}}
```

最终 JSON text 必须不超过 65536 bytes，JSON escaping 和 envelope 字段都计入。当前 WebSocket 的 direct `send` 已知唯一 wire，只执行一次 bounded JSON serialization 和 UTF-8 validation，并把已验证的 `Utf8Bytes` 放入只供本机 writer 使用的 `LocalWebSocketText` frame；该路径不生成 postcard body。`push`、跨节点投递和 mixed topic fan-out 保留 portable `ClientFrame` 的 postcard body，共享的 JSON cache 最多计算一次；本机 topic 已持有原始 Event 时直接预填 cache，远程收到 postcard 后才 lazy decode。portable frame 还共享成功的 `Utf8Bytes` 或确定性 validation error，同一 frame 的 N 个 WebSocket sink 只执行一次 UTF-8 validation 和 `Utf8Bytes` conversion，writer 只做 O(1) clone。所有路径都在任何连接 queue 接纳前完成对应 wire 校验。bounded JSON writer 明确区分 codec 未注册、postcard decode 失败、JSON encode 失败和超过上限；只有最终 text 超限返回 `Reject::TooLarge`，不会被折叠为 `NoRoute`。codec 不可用、UTF-8 无效或内容无效的内部结果不会产生部分 enqueue，也不会删除仍有连接的 Presence owner。成功 JSON 使用共享 `Bytes`，`send_bytes` 保持 binary frame。框架不强制客户端使用 channel 协议。

## 6. 业务 TCP 和业务 UDP

### 6.1 业务 TCP

业务 TCP 与内部 Fabric TCP 是两套独立协议和端口。handler 签名是 `async fn(Tcp, ConnCtx) -> Result<(), AppErr>`，每条连接使用独立 handler task 和 outbound queue。

默认 frame：

```text
u32 little-endian payload length | payload
```

payload 上限为 65536 bytes，空 frame 有效。超长入站 frame 关闭该业务连接，超长出站返回 `Reject::TooLarge`。`Tcp::recv()` 返回一帧 `Bytes`；`send(event)` 使用 postcard；`send_bytes` 原样成帧。默认 writer 以 4-byte header 加原始 `Bytes` 分段发送，不复制 payload；最多 32 帧组成一次固定大小 vectored-write batch，并正确延续跨 header、payload 和 frame 的 partial write。bind、topic、每连接 256 items 加 1MiB queued wire bytes 和 close 语义与 WebSocket 相同。

应用可通过 `App::tcp_framer(F)` 安装 `TcpFramer`。`max_frame_len()` 限制 incomplete wire frame，`decode(&mut BytesMut)` 必须消费至多一个完整 frame，`encode(payload, &mut BytesMut)` 必须追加一个完整 wire frame。自定义 framer 保持连续 `BytesMut` encode 和逐帧完整写入语义。partial read、一次 read 中的多个 frame、codec error、超长 payload、wire buffer 到达上限、socket read error、EOF 半帧和 shutdown 都由运行时统一处理；fatal receive result 在返回 `Err` 前先触发连接 termination，因此业务即使捕获错误也不能继续持有活动连接。无论 wire codec 如何，解码后的 payload 仍不得超过 65536 bytes。默认实现是 `LengthPrefixTcpFramer`。

### 6.2 业务 UDP

业务 UDP 与成员 gossip UDP 是两套独立协议和端口。handler 签名是 `async fn(Datagram, UdpCtx) -> Result<(), AppErr>`。一个数据报触发一次 handler，入站不跨进程转发。

`Datagram` 提供来源 `src` 和原始 `bytes`。`UdpCtx` 提供：

- `reply(event)`：向当前来源发送 postcard payload。
- `reply_bytes(src, bytes)`：向指定来源发送原始数据报。
- `bind(uid)`、`bind_addr(src, uid)`：把活动来源地址纳入 Presence。

UDP outbound writer queue 容量为 256。Runtime 的 datagram sender 使用 `ArcSwapOption` 发布；direct reply 与 Presence push 每次只取得 O(1) `Arc` snapshot，不取得全局 sender mutex。shutdown 在 binding cleanup 前原子 swap 为 `None`，之后的新 snapshot 同步返回 `Reject::Closed`；swap 前已取得的 snapshot 仍服从相同 queue 和 byte admission。direct reply path 有 1MiB byte budget，每个 Presence 地址绑定也各有独立 1MiB byte budget，并共同计入 Runtime 64MiB process outbound budget；byte permit 从 queue 跨 dequeue 持有到 `send_to` 完成或 datagram drop。Presence push 直接进入同一个 datagram queue，不创建每地址中间 channel 或 writer task。框架发送 payload 上限为 65507 bytes，即 IPv4 UDP 的可移植 payload 上限。65507 bytes 可接纳，65508 bytes 同步返回 `Reject::TooLarge`。UDP 不保证交付、顺序或不重复；需要确认和重试的业务在 payload 层定义协议与幂等键。

每个 Runtime 最多保留 4096 个 UDP 地址绑定，按 64 个 shard 存储；新地址容量用尽时 `bind` 返回 `Reject::Busy`，不会创建 Presence entry 或 per-address byte budget。同一地址 rebind 不额外占用容量，并用新 `ConnId` 替换旧映射。地址默认 30 秒无新入站数据报后解除绑定。反向代理或 Load Balancer 的 UDP association timeout 必须覆盖该活动期，否则 server push 无法回到客户端。

每个入站数据报只锁定它所在的 binding shard 来刷新 `last_seen`，不争用全局 binding mutex。expiry task 每 tick 最多从一个 shard 取出 64 个到期映射，复用回收 buffer，并在锁外执行 Presence unbind；满批时继续同一 shard，否则推进到下一 shard。因此清理成本有固定单次上限，不每秒扫描或复制整张表。

## 7. Task、result dispatch 和 Event

Task 是唯一后台任务 capability。它与 result dispatch 和 Event 具有不同等待点，不合并成万能消息抽象：Task 返回可查询、可取消的生命周期 handle；result dispatch 等待一次函数结果；Event 只做有界通知。

默认 assembly 和 `TaskService::new` 使用进程内队列。本节的内存 ledger、owner 控制协议与停机取消规则适用于该模式。`TaskPlugin::with_storage` 或 `TaskService::with_storage` 为 NormalTask 的 Now、At、After、Cron 接入持久队列，保留相同提交与句柄 API；其共享幂等、租约恢复、重试检查点、Cron 原子触发与补跑、数据库确认、容量与限制见 [Task 存储协议](../capabilities/task/STORAGE.md)。持久模式不接纳 Map、MapReduce 或 linked cancellation，不会静默退回内存执行。

### 7.1 封闭类型和声明

`TaskMode` 恰好包含 `Normal`、`Map`、`MapReduce`，trigger family 恰好包含 `Now`、`At`、`After`、`Cron`。一次性 trigger 与 Cron schedule 使用不同 public 类型。不得增加隐藏 mode、把 reduce 表示为第四种 mode，或用 plugin 类型表达这些差异。

```rust
pub enum TaskMode { Normal, Map, MapReduce }
pub enum InstanceTrigger { Now, At(SystemTime), After(Duration) }
pub struct CronSchedule { /* validated UTC expression */ }
```

Task trigger family 恰好包含 Now、At、After 和 Cron，但 public 类型按 cardinality 分开。`#[task]` 把可序列化输入、静态 identity、mode、handler bridge 和结果上限注册到进程级 `Tasks` declaration set；`TaskPlugin` 和 direct `TaskService` 创建时校验并安装同一集合。Cron 不作为类型级 declaration，因为带字段 Task 必须由调用方提供具体实例；调用方以同一个 Task 类型和实例调用 `schedule_cron`。`submit`、`submit_at` 和 `submit_after` 每次恰好创建一个 Task instance 并返回 `TaskHandle<T>`；`schedule_cron` 接受 `CronSchedule`，每次恰好创建一个内存 schedule 并返回 `CronHandle<T>`。`CronHandle<T>` 本身没有 Task result，每个 accepted occurrence 才创建一个独立 `TaskId` 和 `TaskHandle<T>`。不存在同时表示一次 Task 和无限 occurrence schedule 的 public `Trigger` enum。

`TaskOptions` 在 admission 时冻结，包含一次性 absolute deadline 或 relative execution timeout、`RetryPolicy`、可选 bounded idempotency key、可选放置亲和 `TaskAffinity`（见 7.7 节）和显式 cancellation linkage，两种时间限制不能同时设置，relative execution timeout 与单 attempt deadline 的上限都是 24h。`RetryPolicy` 固定 `max_attempts`、backoff、单 attempt deadline 和可重试的 typed failure set；默认一次 attempt。handle Drop 不取消 Task。调用方只有显式 `cancel()` 或在 options 中选择 linked `CancellationToken` 才传播取消；token 在 admission 前已经 cancelled 时同步拒绝且不创建 TaskId。Map/MapReduce child 总是链接 root cancellation，不能覆盖为 detached。Cron 只接受 relative timeout，并拒绝 absolute deadline 和进程内 linked token；每个 occurrence 被接纳时才把 timeout 转为自己的 absolute deadline。

声明的 `MAX_ENCODED_INPUT_BYTES` 必须落在 `1..=MAX_REMOTE_ENCODED_BYTES`，`MAX_ENCODED_RESULT_BYTES` 必须落在 `MIN_ENCODED_RESULT_BYTES..=MAX_REMOTE_ENCODED_BYTES`（`64..=64512` bytes；`MAX_REMOTE_ENCODED_BYTES` 是 64KiB 减去 1KiB wire 头预留），registry 校验时越界即失败。结果上限的下界高于输入是因为它同时要容纳 terminal ledger 的 `ResultTooLarge` 与 `Lost` 兜底 envelope，低于 `MIN_ENCODED_RESULT_BYTES` 时这两个终态无法发布。这两个上限决定同一份 handler 在 N=1 与 N>1 下行为一致：超出它们的 payload 在 N=1 也许还能排队，跨进程执行时却装不进一个 Fabric frame。

入站远端执行在取得容量和调用 handler 前，按接收端的 Task 声明验证 payload 不超过 `MAX_ENCODED_INPUT_BYTES`，result 上限落在 `MIN_ENCODED_RESULT_BYTES..=MAX_ENCODED_RESULT_BYTES`。不符时返回内部 `RemoteRejection::SchemaMismatch`，该次执行不会进入 handler。

`TaskPlugin` 是唯一 provider。facade 私有 assembly 自动注册它；直接 package assembly 可以注册 `kxed_task::TaskPlugin` 并提供同一 `kxed-core` capability。两条入口公开相同 `TaskService`、`TaskHandle`、状态机和错误类型，不创建 wrapper 或第二份运行时状态。

`TaskContext::app()` 返回实际执行进程的 `AppCtx`。Normal handler、Cron occurrence、Map mapper、Normal child 和 MapReduce reducer 都通过它读取该进程的 typed state 与 config。状态来自同一 App 的 plugin graph，包括在 TaskPlugin 之后启动的业务 plugin。远端执行只传输任务声明、输入和执行元数据，接收端注入自己的 AppState；数据库连接、service 实例、request scope 和 HTTP identity 不跨进程传输。需要用户或租户身份的任务必须在输入中显式携带经过授权的业务标识，并在执行时按业务策略校验。standalone `TaskService::with_app_state` 接受调用方的 AppState；其他 standalone constructor 使用空 AppState。

`TaskSettings` 的全部 duration 必须非零，且在创建服务时能转换为当前平台可表示的 `Instant` deadline；超出范围返回包含字段名的 `TaskSettingsError`，不启动 scheduler。facade 的 typed config 继续执行其公开上限。显式 `drain_for` 和 `shutdown_for` 的调用窗口沿用 Tokio duration timer 的溢出处理，无法表示的远期时刻使用 Tokio 的未来 deadline，不因时间加法 panic 而跳过准入关闭或任务清理。

`TaskPlugin` 通过 managed supervisor 检查 scheduler 的存活状态。首次受控 poll 发现 scheduler 已停止时，App 启动失败。Active 期间每 50ms 检查一次；在 plugin drain 之外停止 TaskService 或 scheduler 异常退出，会关闭 Task external 与 Cron admission，并通过 PluginHealth 使 readiness 失败，App shutdown 返回相应错误。正常 plugin drain 先发出 supervisor 的 stop 信号，再执行 Task 的 drain 和 shutdown，不把正常退出报告为故障。

TaskService 在 spawn scheduler 前建立退出 guard。scheduler 正常返回、panic 或首次 poll 前被取消时，都关闭 root、Cron、child 和 remote admission，并发布 owner 完成通知。退出不是由 `shutdown` 发起时，guard 另外把 ready、scheduled、retry、running 与 promotion 在飞的那个 Task 结算为 `Lost`：`result()` 返回 `TaskOutcome::Lost`，`status()` 返回 `Lost`，`cancel()` 返回 `TooLate { status: Lost }`，业务 handler 不重放。已发布的结果继续可读到各自 TTL；一个后台 janitor 接管这段 TTL，按时释放 result item/byte、幂等 retention 与 Cron occurrence 槽位。shutdown 仍等待实际 JoinHandle、janitor 和远端 owned future，每一段各自有界，超时作为 `Timeout` 返回，不把完成通知当作全部资源已经释放；scheduler 异常退出返回 `OwnerUnavailable`。

`TaskPlugin` 在 start 把 plugin 图的 activation 信号绑定到 TaskService。全图 Active 之前，`submit`、`submit_at`、`submit_after`、`schedule_cron` 在 encode 与 TaskId 分配之前返回 `TaskSubmitError::Closed` / `CronScheduleError::Closed`，入站远端执行返回 `RemoteRejection::Closed`。`TaskService::drain_for` 只关闭 external 与 Cron admission，不关闭 activation gate，入站远端执行在 drain 窗口内继续接纳。不经 plugin 图创建的 `TaskService` 没有绑定 activation，视为已激活。`TaskPlugin` 的 drain 是 completion barrier：先按剩余窗口等待工作，再停止 scheduler、janitor 和入站远端任务；等待超时也必须执行 abort 和 join。全部 plugin 进入 shutdown、关闭业务资源之前完成这轮清理；超时或 owner 故障如实汇总到 cleanup error。

### 7.2 TaskId、handle、状态和结果

`TaskId` 是 opaque、可复制、可序列化的 16 字节逻辑 identity。runtime 用 UUID v4 生成一次性 root id，不把进程身份或本机时钟编码进 id。Cron occurrence 使用 schedule identity 与 `CronOccurrenceId` 稳定派生 TaskId。Map child 使用稳定内部键 `MapChildKey { root_id, ordinal }`；attempt 是独立且单调递增的 execution generation。所有 wire frame、cancel、settlement 和 result lookup 都携带完整 identity、coordinator generation 与 attempt，旧 generation、旧 attempt 和 duplicate settlement 不能命中当前执行。

`TaskService::lookup::<T>(TaskId).await` 是唯一公开 lookup，返回 `Result<TaskHandle<T>, TaskLookupError>`，在 coordinator 与非 coordinator 进程上写法相同。本进程持有记录时直接返回；否则向其余成员各发一次控制请求，命中的成员即 owner。ledger 保存 declaration identity、result type identity 和 schema version；类型不匹配返回 `TypeMismatch`，schema 不匹配返回 `SchemaMismatch`，全部成员都回答「没有」才是 `NotFound`，只要有一个成员没给出结论就返回 `OwnerUnavailable`，不把「问不到」写成「不存在」，也不能把 bytes 按调用方指定的任意类型解码。Cron 使用对应的 `lookup_schedule::<T>(CronScheduleId).await`；`CronHandle<T>::occurrences(CronOccurrenceCursor, limit)` 按 occurrence identity 返回 retained window 内的 typed `CronOccurrence<T> { occurrence_id, task_id, handle }`，`limit` 只能为 1..=32。

`TaskHandle<T>` 可 clone，提供 `id()`、`status()`、`cancel()` 和 `result().await`。`result()` 的类型固定为 `Result<Arc<TaskOutcome<T>>, ResultReadError>`；同一进程内同一结果的多个 waiter O(1) clone 同一个 `Arc`，非 coordinator 进程上的 handle 在首次读到终态后同样缓存并共享同一个 `Arc`。`TaskOutcome<T>` 恰好是 `Succeeded(T)`、`Failed(TaskFailure)`、`Cancelled`、`DeadlineExceeded` 或 `Lost`。`ResultReadError::ResultExpired` 只表示 terminal outcome 已离开 result retention，不是 status、outcome 或 TaskFailure。`TaskHandle<T>` 在任何进程上都提供同一组 `status()`、`result()`、`cancel()`。非 coordinator 进程上四种结局分别是 `TaskStatusError::NotFound` / `ResultReadError::NotFound` / `TaskControlError::NotFound`（owner 可达但 retention 已清理）、`ResultReadError::ResultExpired`（只有仍持有本地 handle 的 owner 进程能观测到）、各错误类型的 `OwnerUnavailable`（问不到 owner）与终态 `Lost`（只由本进程 coordinator 提交）。控制请求失败绝不折成任何 outcome。

可观察 `TaskStatus` 为 `Scheduled`、`Queued`、`Running`、`Mapping`、`WaitingChildren`、`Reducing`、`Succeeded`、`Failed`、`Cancelled`、`DeadlineExceeded`、`Lost`。其中后五项是 immutable terminal state，只能由一次 compare-and-set 提交。`Lost` 表示本进程 coordinator 观察到容量租约丢失、graph 不可恢复，或 scheduler 非正常退出后对仍未结算 Task 的就地结算；瞬时 transport error 只影响当前调用，不产生公开 `Unavailable` status，也不折成 `Lost`。跨进程观察其他 coordinator generation 是否已退休不在当前实现内：coordinator 进程本身 crash 时，`TaskHandle` 随进程内存一起消失，没有第二个进程会为它提交 `Lost`。panic、codec、transport、capacity、handler、mapper 和 reducer 错误由 typed `TaskFailure` 区分，不用字符串或日志代替 outcome。

`cancel()` 幂等：graph 已 terminal 且终态为 `Cancelled` 时返回 `Cancelled`，其余终态返回 `TooLate { status }`，否则关闭该 graph 的 child/retry admission、传播 cancellation，并与 handler、最后 child、reducer、deadline 和 shutdown争夺同一个 terminal CAS。只有 winner 发布 status/outcome；late result只释放 ownership。瞬时无法访问 coordinator 返回 `CancelError::Unavailable`，不提交 status。terminal status 和 encoded outcome 从 terminal publish 时刻保留到 `tasks.results.ttl`；handle clone 和 result read 都不延长 TTL，TTL 到期后 store ownership 释放，已返回给调用方的 `Arc` 仍由调用方拥有。

本机 Normal、mapper、child 和 reducer 在执行选择时优先处理已经成立的取消信号，不能随机选择同样就绪的业务 future。所有 Task 执行入口在每次 poll 业务 future 前检查执行 deadline，已经过期时不开始或恢复业务执行。该边界不抢占已经进入的同步 poll，也不能撤回此前提交的外部副作用。

admission 在返回 handle 前预留 input item/精确 byte、coordinator、idempotency ledger、result item和 declaration声明的最大result bytes ownership。result ownership 的 TTL 在 terminal publish 后才开始，Pending lease 不得被 eviction。completion 不等待 result capacity；实际 outcome encode 成功后把 reservation缩减到精确encoded bytes，多余permit立即归还。Map/MapReduce child outcome另由graph pin持有到summary或reducer消费完成，不能因public TTL提前evict。这样runner不会在持有execution permit时等待result permit，也不会丢失最后一个child result。超过声明上限产生已预留空间可容纳的typed `TaskFailure::ResultTooLarge`。

同一次 admission 的幂等等待和各项配额预留共享一个绝对准入期限。root、Cron template、child 与远端执行在每次恢复 poll 前检查该期限；配额在期限后变为可用不能使过期请求获得接纳。发布新记录前再次检查期限，失败时释放本次已取得的所有配额和未发布的幂等 reservation。本机返回 `AdmissionTimeout`，远端返回 `Busy`；child 的 root execution deadline 更早到期时返回 `DeadlineExceeded`。这些检查不抢占已经进入的同步 poll。

状态机固定为：

```text
InstanceTrigger::At/After -> Scheduled -> Queued
InstanceTrigger::Now             -> Queued
Cron occurrence                  -> Scheduled -> Queued

Normal:    Queued -> Running -> terminal
Map:       Queued -> Mapping -> WaitingChildren -> terminal MapReport
MapReduce: Queued -> Mapping -> WaitingChildren -> Reducing -> terminal output
```

### 7.3 Normal、Map 和 MapReduce

Normal 执行一个 handler 并产生一个 bounded encoded result。Map root 的 mapper 只能通过 bounded async `MapSink` 分批产生 Normal child；`emit` 在 child item、payload byte、result item、result byte或全局执行 permit不足时施加 backpressure或返回 typed capacity error，不接受无界 `Vec`。mapper 必须显式 seal；seal 前 root 不能进入 `WaitingChildren`。每个已接纳 child 都必须到达一个 terminal settlement。

Map 不保留 child 业务 result，也不执行 reduce。mapper seal 且全部 accepted child terminal 后形成固定大小 `MapReport { accepted, succeeded, failed, cancelled, deadline_exceeded, lost, attempts }`，其中五个 terminal 计数之和等于 accepted。全部 child 成功时 root 返回 `Succeeded(report)`；任一 child 非成功时 root 返回 `Failed(TaskFailure::Children { report })`，调用方仍能取得完整计数摘要。mapper failure、root cancel、root deadline或root Lost产生各自root outcome。`MapReport` 不含 child list、key、result或error，cardinality不随child数增长。

MapReduce 复用与 Map 完全相同的 mapping、Normal child、admission、routing、retry 和 settlement ledger。mapper seal 且全部 accepted child terminal 后只调用一次 reducer，即使 child outcomes 混合成功、业务失败、取消、deadline exceeded或Lost也不跳过。reducer通过按ordinal排序的bounded async stream读取`MapChildOutcome<T> { child_key, attempts, outcome: Arc<TaskOutcome<T>> }`，一次只decode和pin一个outcome，不把全部output收集成第二个`Vec`。root cancel、root deadline、root Lost、mapper未seal或mapper failure跳过reduce。reducer output执行一次bounded encode；最后一个child settlement、cancel、deadline与shutdown只允许一个terminal winner，late result不能覆盖`Cancelled`、`DeadlineExceeded`或`Lost`。

### 7.4 Deadline、retry 和幂等

每个 root 在 admission 时把 absolute deadline 或 relative timeout 冻结为一个绝对 execution deadline。At 和 After 的等待时间由 schedule horizon 约束；Cron occurrence 到期进入 ready admission 后才从 schedule 的 relative timeout生成自己的 deadline。root deadline 覆盖排队、mapping、child admission、全部 attempt、result settlement 和 reduce，不为每个阶段重新获得完整 timeout。deadline 到期原子关闭 graph，停止新 child 和 retry，传播取消，等待已接纳 settlement 或在 lifecycle deadline 到达时丢弃观察，最终只提交 `DeadlineExceeded`。

retry 只能来自 `TaskOptions::retry`，其 `max_attempts`、backoff、attempt deadline 和 retryable set 都必须在 root deadline 内。它作用于 Normal root 和 Map/MapReduce 的 Normal child；mapper 与 reducer failure 不隐式重放，分别产生 typed Map 或 Reduce failure。TaskId 和 child key 在 retry 间稳定，attempt 严格递增；只有当前 attempt 的第一次 terminal settlement 可以更新 ledger。旧 attempt、duplicate reply、cancel 后 reply和 coordinator generation不匹配的 reply只增加固定低基数 ignored counter，不递减 pending、不覆盖 result、不触发 reduce。框架不把 unknown completion静默重跑；启用retry表示业务明确接受Normal handler可能执行多次。

`TaskContext` 提供 TaskId、mode、attempt、deadline、cancellation、application-supplied idempotency key 和 `TaskOrigin`。`TaskOrigin::Instance(InstanceTrigger)` 与 `TaskOrigin::Cron(CronOccurrenceId)` 保留调度来源，但不暴露 owner、NodeId 或 Fabric route。非空 key 以 `(declaration identity, key)` 为 scope；retention内相同key、相同payload digest和等价frozen options返回已有typed handle，不创建第二个Task，内容不同返回`IdempotencyConflict`。fingerprint 对 cancellation 只区分 linked 或 detached，不包含 token identity；fresh admission 的首个 linked token 是 canonical linkage，重复提交不替换或合并 token。已经 cancelled 的 token 在payload encode和dedupe lookup前同步拒绝。

该保证的边界是提交进程：ledger 是进程内内存态，不按 scope 路由到统一 coordinator。因此 N>1 部署下，同一个 `(declaration identity, key)` 在两个进程上分别提交会各自创建一个 Task，两个 handler 都会执行。框架内存 ledger 只覆盖当前 coordinator 进程生命周期和 result TTL，不能使数据库、HTTP 调用或其他外部副作用 exactly-once。需要跨进程、跨重启或跨分区幂等时，业务先提交 durable outbox/ledger，并以稳定 key 执行条件写。

### 7.5 Trigger 和 Cron occurrence

Now 直接进入 external ready admission。At 和 After 进入有界 scheduled queue；过去或等于当前时刻的 At 等价于 Now，`After(Duration::ZERO)` 是 `InvalidTrigger` 并在encode和TaskId分配前同步拒绝。超过horizon、item或byte budget也同步拒绝。到期时原encoded `Bytes` 从scheduled ownership移到ready ownership，不重新序列化或深复制。取消、到期、handoff、drop和shutdown对item与byte permit只释放一次。

`CronSchedule::parse`只接受UTC 5、6或7 field expression：5 field前置seconds `0`并追加year `*`，6 field追加year `*`，7 field原样规范化；TZ prefix、命名timezone和local-time解释全部拒绝。一次`schedule_cron`产生一个opaque `CronScheduleId`和`CronHandle<T>`，最多1024个active schedule。每个UTC scheduled instant产生至多一个`CronOccurrenceId { schedule_id, scheduled_unix_millis, sequence: 0 }`；accepted occurrence恰好创建一个root TaskId，经过与Now相同的execution deadline、retry、idempotency和result合同。cancel schedule只阻止future occurrence，不取消已accepted Task。

每条Cron schedule在具有scheduling资格的进程集合上用HRW独立选择owner，没有全局leader。N=1 owner是本进程。N>1 时 owner 判定只在放置视图一致性 quorum 成立时有效：与本机视图指纹一致的成员数低于 `fabric.placement.quorum` 的进程既不创建 occurrence 也不发起 handoff，主循环以 250ms 退避等待而不是热自旋。成员或generation变化时，旧owner停止创建occurrence，并以acknowledged handoff传递容量8的Seen window；pending snapshot使用单调revision，旧target的late Ack不能删除更新snapshot。单轮scan、catch-up和transfer各最多32项，同时accepted occurrence最多1024项。owner存活时capacity满让cursor停在最后一个accepted或Seen occurrence；进程停机期间没有持久catch-up或replay。crash、时钟变化和owner收敛仍可能丢失或重复：接管发生时若接任者cursor落后于已触发位置，最多重复`tasks.cron.catch_up_limit`（默认32、上限32）个occurrence，超出部分由catch-up直接跳过；默认occurrence idempotency key由schedule identity与occurrence id组成，但ledger是进程内内存态，跨进程接管时不去重，需要跨进程幂等的副作用必须由业务用同一个occurrence id做durable条件写。

schedule 模板必须在每个可能成为 owner 的进程上都存在，否则 HRW 会把 owner 判给一个没有该 record 的进程，schedule 静默永不触发。因此 `schedule_cron` 在返回前用 `KIND_TASK_CRON_ADMIT` 向全部具备 scheduling 资格的成员扇出一次模板，owner 另外每 30 秒轮转重宣告自己拥有的 schedule，让晚加入的进程在一轮内收敛。`CronScheduleId` 由 `(declaration identity, VERSION, 规范化表达式, payload, options)` 内容派生，接收侧按同一组字段重新派生，因此重复宣告幂等，既不占第二个 schedule slot 也不产生第二条 record；接收侧还按自己的注册表 fail-closed 校验声明，identity、`VERSION` 或字节上限不匹配时拒绝落地。

本进程没有 scheduling 资格且没有任何成员接纳这条模板时，`schedule_cron` 撤销本地 record 并返回 `CronScheduleError::NoScheduler`，而不是交出一个永不触发的 handle。

取消同样是跨进程的。`CronHandle::cancel` 先停掉本进程的 record，再用 `KIND_TASK_CRON_CANCEL` 向全部具备 scheduling 资格的成员扇出一轮，只有每个成员都回话且每个回话都解码成确定结论时才返回 `Ok`；任何一个成员这一轮没回话，返回 `Err(CronControlError::Unavailable)`，表示本机已经不再触发但集群还没确认。重试同一次取消是幂等的，后台每 30 秒也会重跑一次还没确认的取消，发起进程在扇出中途 crash 也能收敛。`Ok(Cancelled)` 表示这一轮停掉了一条还在跑的记录，`Ok(AlreadyCancelled)` 表示它早就停了。

每个 `CronScheduleId` 带一个单调递增的 incarnation。`CronScheduleId` 仍由内容派生，同内容重建复用同一个 id，但取得下一代 incarnation：旧代次的迟到取消、旧代次的重宣告和旧 `CronHandle` 都只作用于自己那一代，不会误伤新一代。接收侧为已取消的代次保留一条有界 tombstone，重宣告撞上它时被拒绝，宣告方据此停掉自己那一份。

调度器主循环以 1 秒心跳自检。一拍心跳到期后又过了 `tasks.cron.resume_fence`（默认 3 秒，下限 1 秒）仍没被处理时判定本进程停摆过，实际阈值因此是一个心跳加 `resume_fence`（SIGSTOP、宿主挂起、长时间停顿），全部 active schedule 先失效，向对端发一次只读探针重新确认后才恢复触发，不补跑停摆期间积压的 occurrence。集群里只剩本机有调度资格时（含 N=1）本机就是最终权威，确认自己即可。

取消有三种丢失条件：L1 一轮里连不上的成员在重试成功前继续持有该记录，但它不再是 owner 时不会触发；L2 tombstone 存量有界，被逐出后同代次的迟到重宣告会重新落地，直到下一轮取消再次收敛；L3 全部成员在同一轮里都失联时取消停在 `Unavailable`，本机已经停止触发，集群侧要等重试。

同内容计划在取消后重新创建时复用 `CronScheduleId`，但 `CronHandle` 只控制创建它时绑定的记录。旧 handle 再次取消返回 `AlreadyCancelled`，不会取消新记录。模板发布失败的迟到回滚也只能撤销它自己的记录。

重建后的计划若遇到本进程仍保留的相同 occurrence，跳过该 instant 并推进游标。该分支不重复占用 occurrence 槽位，也不把旧记录的历史移入新记录。

### 7.6 有界 ownership 和 Bytes

Task runtime分别限制ready items/bytes、scheduled items/bytes/horizon、active Cron schedules/occurrences、同时root、Normal runner、Map root、child per root/process、map batch items/bytes、result reservations/items/bytes/TTL、retry attempts、Cron scan/catch-up/Seen、transport inflight和deadline。每个限制都由nonzero typed config或public type上限与compile-time maximum共同校验；item、byte和TTL任一缺少上限都阻止启动。

所有 Task input在首次 admission前执行一次 bounded encode，之后只保存 `Bytes`；本机排队、远端发送、handoff、retry和fan-out只移动或 O(1) clone相同 allocation。child result在执行面只编码一次，coordinator以 `Bytes` ownership结算；N=1和N>1不采用不同 payload模型。encode、decode、网络 await、用户 handler、mapper和reducer全部在 runtime lock外执行。permit随 retained payload/result跨queue、inflight、ledger和writer持有，直到terminal cleanup或TTL expiration。

### 7.7 N=1、N>1、Fabric adapter 和 durability

N=1与N>1使用同一Task API、TaskId、状态机和coordinator。N=1的Fabric adapter只返回local route并跳过socket/Fabric frame；N>1由scheduling owner持有timer或graph coordinator，Normal root和Map child按最新有界load snapshot选择execution plane。负载来源是每个进程每 100ms 采样并经 gossip 发布的 `queue_depth`，选路按 `(queue_depth, NodeId)` 取最小值，同深度时按 `NodeId` 稳定打破平局。业务API不暴露NodeId、generation、tell、ask或owner选择。

`TaskOptions::with_affinity(TaskAffinity)` 声明一次放置亲和。`TaskAffinity::new(namespace, key)` 的 `namespace` 取对应 `Resident::NAMESPACE`，`key` 取实体 id 的字节；框架用与 Resident 归属完全相同的 `key_digest(namespace, key)` 和相同的候选集 `resident_hosts()` 做一次 HRW，算出的赢家是本机就本机执行，是别的进程就走跨进程执行路径。因此稳态下同一个 key 的 Task 与同名实体由同一个进程判定，房间结算这类工作不必跨进程回读实体状态。

亲和是 best-effort 提示，不是归属唯一保证。Task 没有 Resident 的租约与 fence，框架不为亲和 Task 提供串行化、抢占或双写防护；需要唯一性的操作仍必须发生在实体的 `handle` 里，或由业务用 `fence()` 做外部存储 CAS。放置面 degraded（quorum 未成立、候选集为空、活进程超过 32）时亲和退化为本机执行而不是失败，因为 Task 自己有 `RetryPolicy` 与 ledger，让整条链失败比在本机多跑一次更糟。

`namespace` 必须是非空 ASCII 且不超过 256 字节，`key` 必须非空、是合法 UTF-8 且不超过 256 字节；这三条在 `TaskAffinity::new` 构造期 fail-closed，跨进程帧上的 affinity 在解码时按同一组边界重新校验。key 必须是 UTF-8 是因为放置 digest 只接受 `&str`，非 UTF-8 的 key 永远算不出与实体一致的 digest，构造期拒绝比运行期静默落到别的进程安全。构造错误只说明违反了哪一条边界，不回显 namespace 或 key 内容，亲和 key 就是业务实体 id。声明期的 payload 上限另外扣掉 affinity 的信封开销，满额 payload 带上 affinity 也不会在远端超帧。

亲和目标算得出来时，跨进程发送只打这一个目标，绝不改投最闲的次优候选：换目标会让亲和无效且无声。目标在发送前被拒（`Busy`、`PeerDead`、`NoRoute`、远端 `Rejected`）时在同一目标上最多重试 3 轮且不加退避，用来吸收一次 session 抖动；仍不通就以 `kxed_task_remote_execute_total{outcome="affinity_unavailable"}` 计数，按「结果未知」交回 `RetryPolicy`，不回落本机执行，本机多半没有这个 key 的实体，在本机跑等于把亲和当成不存在。目标算不出来（放置面 degraded 或候选集为空）时才退回按 queue depth 选路，与 `route` 在同一情形下退回本机同源。

`TaskAffinity` 与边界常量 `MAX_AFFINITY_NAMESPACE_BYTES`、`MAX_AFFINITY_KEY_BYTES` 由 facade `kxed` re-export，`TaskAffinity` 同时进 `kxed::prelude`，只依赖 facade 的应用不需要额外声明 `kxed-task` 依赖。

远端执行的 `KIND_TASK_EXECUTE` 携带完整声明 identity（kind、identity、`VERSION`）与执行上下文（TaskId、attempt、`TaskOrigin`、context deadline、幂等 key、result 上限）。接收侧按自己的注册表 fail-closed 解析 runner，声明不匹配直接 `Rejected`；随后走与本机提交同一组 admission（ready bytes、result bytes、running 并发槽），拿不到额度就在执行 handler 前拒绝。因此远端 `TaskContext` 的这五项与 N=1 完全一致，`tasks.concurrency` 也真正约束入站远端执行。handler 在独立 task 内运行，源端 ask future 被 drop 时通过 `ctx.cancellation()` 协作取消，配额随 handler 一起释放。

入站远端执行在登记 executor task 前固定执行 deadline，等待首次调度不重置预算。已过期的请求不启动 handler；执行期间到期则不再 poll 业务 future，均使用既有 `Aborted` 应答。coordinator 按结果未知处理，不因此在同一次 attempt 内回落本机。

传输失败按三类分开处置，不一律折成终态 `Lost`：发送前拒绝（`Busy`、`PeerDead`、`NoRoute`、远端 `Rejected`）表示帧从未到达 handler，源端在同一 attempt 内本地执行；`Timeout` 与 `Interrupted` 表示结果未知，按 `RetryPolicy` 处理；远端 panic 还原为对应 `TaskFailure`。这些结局分别计入 `kxed_task_remote_execute_total{outcome="executed|fallback|indeterminate|panic|no_executor|affinity_unavailable"}`。

`TaskPlugin`只依赖`kxed-core` SPI；facade私有assembly提供Fabric adapter，直接assembly可以提供同一adapter capability或使用local adapter。adapter负责load selection、远端 admission、Cron HRW、Cron 模板宣告和Seen transfer，不能把这些内部概念提升为业务contract。跨进程的 Task status、result 读取与 cancel 经 `KIND_TASK_STATUS`、`KIND_TASK_RESULT`、`KIND_TASK_CANCEL` 三条 wire 由 owner 应答：请求携带完整声明 identity，owner fail-closed 比对后回 `Found`/`NotFound`/`Mismatch`。三个操作都是纯读或幂等取消，重发安全。result 在 owner 侧按调用方随请求下发的预算 long poll，该预算是 `tasks.control_timeout` 扣除 RTT 余量后的真子集，owner 的 `Pending` 一定早于调用方期限到达，调用方轮询率恒 ≤ 1/control_timeout；扇出对每个成员各发一次并受并发上限约束。未到期 timer 交接仍不在当前实现内。coordinator 进程 crash 后其他进程只返回 `OwnerUnavailable`，不接管、不重建、不替它提交 `Lost`。

Task、timer、Cron Seen、coordinator和result ledger全部是进程内内存状态。coordinator crash后framework不接管graph、不重建reduce，也不承诺其他进程上的child停止；orphan或late result按generation/attempt丢弃。未到期的 At/After timer 在任何 N 下都不做跨进程 handoff：shutdown 时越过退出窗口才到期的定时项被结算为 `Cancelled` 并报告，不宣称 graceful 或 durable。强制终止和deadline耗尽同样只能报告drop或error。

### 7.8 Result dispatch

`#[dispatch]`标注一次请求响应async function。参数和远端`Result<T, E>` wire envelope经过postcard编码，函数在具有Task execution资格且queue depth最小的进程执行；本机最闲时不经过TCP。远端业务`Err(E)`恢复原错误类型，不降级为字符串或`AppErr`。route selection后建立统一deadline，本机直接调用与远端Fabric ask消耗同一预算。

两条本机 dispatch 入口在每次 poll 业务 future 前检查统一 deadline，过期时不开始或恢复业务执行，返回既有 504 timeout 错误。该检查不能抢占已经进入的同步 poll。

超时表示调用方停止等待，不证明本机或远端函数没有执行。具有副作用的result dispatch必须幂等。它不创建TaskId，不进入Task queue，不参与Task retry、result TTL或graph settlement。

facade 根命名空间另外导出 `MapReduce`、`Mapper`、`MapReduceRun`、`MapReduceCancel`、`MapReduceError`：一个建立在 result dispatch 之上的客户端有界并发聚合器，不进入 `kxed::prelude`。调用方为每个 input item 各发起一次 dispatch 调用，按 `max_in_flight` 限流、按最小 queue depth 选路，全部结果到达后由调用方提供的同步 reducer 顺序聚合；`MapReduceCancel` 只停止发起新调用，不撤销已经在途的远端执行。它与 7.3 节 Task 的 `MapReduce` mode 是两套不共享状态的机制：不创建 TaskId，不进入 Task queue，不参与 Task 的 retry、result TTL 或 graph settlement，超时与幂等要求与本节 result dispatch 相同。

### 7.9 Event

`#[event]` 标注 typed payload，宏提供同步 `emit() -> Result<(), Reject>`；`#[on(EventType)]` 只接受恰好一个 Event 参数、返回 `()` 的 async server-side handler。返回类型可以省略或显式写成 `-> ()`；fallible 或其他 non-unit 返回类型在编译期报错，框架不吞业务结果。

`emit` 对每个活进程上的对应本地 handler 各进行一次 best-effort 有界接纳尝试，适合刷新本机 cache、更新进程内索引和本机观测；只有成功进入 subscriber queue 的 delivery 才会执行。每个 subscriber queue 同时受 256 items 和 1MiB payload budget 约束，全部 subscriber 共享 64MiB process payload budget。一次 emit 的 process permit 只随唯一 payload allocation 保留一次，所有 subscriber 通过 `Bytes` 和共享 lease 做 O(1) fan-out；每个 queue item 另持有自己的 subscriber permit，直到 handler 完成。subscriber registry 按 identity 分为 64 个 shard，发送前只取得不可变 `Arc` snapshot，实际 fan-out 不持 registry lock；一个大 Event fan-out 不阻塞无关 identity。任一 admission 满时只丢弃对应本地通知并增加 `kxed_event_drop_total` 与固定 scope 的 `kxed_event_admission_reject_total`；`kxed_event_inflight_bytes` 报告共享 process budget 当前用量。Event 不保存历史，离线进程不会补收。Fabric 内部不再保留无调用方、无 cardinality 上限的 legacy dynamic topic subscriber registry；server Event 的本机 fan-out 只由 EventPlugin 拥有。

宏生成的 bridge 用结构化内部 outcome 区分 handler 已执行和 postcard decode reject。decode reject 不调用业务 handler，增加无 label 的 `kxed_event_decode_reject_total`，并写只含稳定分类与静态 Event identity、不含 payload 的 warn；同一 subscriber consumer 随后继续处理下一条 Event。handler panic 仍由独立 unwind boundary 隔离并增加 `kxed_event_panic_total`，不创建 per-event task、retry 或 payload copy。

跨进程 Event 帧带 identity 加 version 信封：固定 magic 前缀、`Event::IDENTITY`、`Event::VERSION`，payload 以 tail 形式附在头后，接收方零拷贝切片取回。接收侧先按 identity 命中本机订阅，再逐字比较 version；不匹配时静默丢弃该帧并让 `kxed_event_version_mismatch_total{identity}` 加一，同时写一条只含稳定分类与 identity、不含 payload 的 warn。丢弃而不是回错是有意取舍：Event 是 fire-and-forget，`emit` 侧没有应答通道能承接拒绝，把错误回传给本机 mailbox 只会污染日志而救不回那一帧；滚动升级期两个版本共存时，宁可少投递也不能按旧版本尽力解析一段语义已经变了的 payload。帧本身解不开或 identity 与 topic 不同名是坏帧而不是版本取舍，返回 `NoRoute` 并计入 `kxed_event_wire_reject_total`。

本机 fanout 不经信封：`emit` 在编码 payload 后直接把原始 `Bytes` 交给本进程的 subscriber，同一个 binary 内版本恒等，多一层编解码只是纯开销。信封只加在交给 Fabric 的那一份字节上。因为信封占用同一个 65536 bytes 帧预算，单个 Event 的有效 payload 上限相应减小：上限是 `MAX_PAYLOAD` 减去 13 字节信封头再减去 identity 的字节数，超过时 `emit` 在本机 fanout 之前就返回 `TooLarge`。

`emit` 在本机 fanout 前完成实际跨进程 frame 编码与总长度检查。空 payload 也必须经过该检查，不能因 body budget 饱和减法得到 0，就让过长 identity 的信封绕过拒绝。实际 frame 超限返回 `TooLarge`，不产生本机 delivery；可编码的完整 65536-byte frame 保持可用。

bounded postcard 编码区分容量耗尽和无法编码：只有输出超过 buffer 预算返回 `Reject::TooLarge`，业务 serializer 主动报错或 postcard 不支持该编码形状时返回 `Reject::NoRoute`。server Event、客户端 Event body、带前缀编码和 UDP typed reply 使用相同分类。编码失败在投递前返回，不写入 subscriber 或连接 queue，不移除有效连接归属。

Event 的内部 `Event::IDENTITY` 是 `module_path::TypeName`，服务端 emit、`#[on]`、跨节点 topic 和客户端 codec 选择都使用这个完整身份。同短名 Event 因而不会选错 handler 或 JSON codec。客户端 JSON envelope 的 `kind` 保持 `Event::KIND = "TypeName"`，不暴露 Rust module path；客户端若要只凭 `kind` 区分业务事件，应在应用协议中使用唯一类型短名。

`emit` 不向客户端连接写数据。客户端通知使用 `push` 或 `broadcast`。`#[on]` handler future 自身的 task-local scope 内禁止通过 `TaskService::submit` 或宏生成入口接纳 Task；这些入口在该 scope 中同步返回 `TaskSubmitError::ForbiddenOrigin`，不编码 payload、不选择节点、不修改 queue。handler 内用 `tokio::spawn` 另起的 task 离开该 scope，框架不再拦截；需要从 Event 派生一次性全局 Task 时，由发出 Event 的业务路径直接 submit，或由 HRW Cron owner 创建 occurrence，不能从每个进程都会执行的 subscriber 放大。这道闸门只覆盖 Task：`emit` 在每个进程各触发一次本地 fanout，`#[on]` handler 里调用 `ResidentRef::call`/`call_until`/`notify`、`JobCtx::push`/`broadcast` 或直接写库同样会被放大 N 次，框架不拦截，由业务保证幂等或改为由发出 Event 的一侧单点执行；`call_until`/`notify` 在 `ExecutionOrigin::EventHandler` 下会让 `kxed_resident_call_from_event_total` 加一，只用于让放大在指标上可见，不改变调用结果。

## 8. Presence、push 和 broadcast

Presence 是连接位置索引，不是用户数据库、鉴权系统或离线消息存储。

`Uid` 是不透明 bytes，最大 65408 bytes。超限 bind 在修改本机连接表和发布 Presence 前返回 `Reject::TooLarge`，因此任何合法 Put、Evict 和权威快照都能放入 Fabric frame。

每个 Runtime 的 canonical Presence table 同时受 262144 条 route 和 64MiB uid 原始字节约束。新 route 在修改 route shard 或 owner index 前一次性取得两份 RAII permit，permit 随 route 持有到 Evict、成员死亡清理或 table drop；已有 uid 的 LWW 更新不重复计费。任一预算不足返回 `Busy`，增加 `kxed_presence_admission_reject_total`，当前 `kxed_presence_uid_bytes` 作为 gauge 输出。

同一 uid 可以绑定在一个进程的多条 WebSocket/TCP/UDP 通道，本机 `ConnMap` 以 copy-on-write `Arc<[ConnEntry]>` 保留该 uid 的全部连接。投递热路径只 O(1) clone 不可变 snapshot 并在 shard lock 外校验和 enqueue；bind、unbind 或清理 Closed 时才重建该 uid 的有界列表。rebind 先接纳并提交新 uid，失败时旧 uid 保持可投递，成功后才移除旧 uid；同 uid 重复 bind 是 no-op。同步 bind/unbind 的结果表示本机 mutation 是否提交，提交后的 Put/Evict 广播失败不伪装成未绑定，而是记录稳定 warn、提升 recovery revision 并由反熵修复。跨进程 Presence 对每个 uid 只保存一个 canonical owner：

```text
uid -> { canonical owner process, latest sequence }
canonical owner process -> all matching local connections or UDP mappings
```

`PresencePut { uid, node, seq }` 使用全局 LWW：sequence 更大者覆盖，sequence 相等时较小 `NodeId` 获胜。`PresenceEvict` 仅在 node 匹配 canonical owner 且 sequence 不小于当前值时删除，旧 owner 的晚到 Evict 不能删除新 owner。进程死亡也只删除仍由该进程持有的 canonical route。

sequence 是混合逻辑时钟：高 48 位取本次变更时刻的墙钟毫秒，低 16 位在同一毫秒内本地递增；每次 apply Put、Evict 或 Sync 以及每次 bind 之前，本地时钟先吸收已观测到的远端 sequence。因此「另一进程的新 bind 抢占旧 canonical owner」成立的前提是新节点已经观测到当前 canonical owner 的 route，而不是跨主机时钟同步，也不是进程启动时刻的先后。抢占只改变 canonical route，不迁移或关闭旧进程的本机连接。

任意进程调用 `AppCtx::push`、`ConnCtx::push` 或 `JobCtx::push` 时，已知 route 只向 canonical owner 投递一次，再由该 owner 写其全部匹配本机连接；本机 owner 直接调用 connection hook，远程 owner 写一条 session frame。已知 route 非空时不探测其他进程，发送结果就是这一条 owner 路径的同步接纳或 Reject。三种入口走同一 Presence 合同，不暴露 NodeId。

连接 bind 已完成但 Presence Put 尚未到达另一进程时，该进程的 route 可能暂时为空。此时 push 做一次收敛期 fallback：尝试本机 connection hook，并向当前允许的每个活远程进程各非阻塞 enqueue 一帧，最多覆盖 32 个进程，不重试。已知 canonical owner 时绝不运行这条 fallback。本机 hook 的 `NoRoute` 只表示本机不是 owner；没有本机连接且没有活 peer 发送路径时返回 `NoRoute`。候选路径的同步错误按 Busy、TooLarge、Closed、PeerDead、NoRoute 的固定优先级聚合。远程 enqueue 成功仍只表示该 peer 的有界发送路径接纳，非 owner peer 的拒绝由 `kxed_connection_push_reject_total` 观察。

Put 和 Evict 是增量传播。新 peer、新 generation 或明确发送失败触发权威快照，运行时另以 5 秒周期修复晚加入和丢帧；普通成功 mutation 不发送全量。接收端把每个 Put、Evict 和 Sync 的 claimed node、generation 与实际 Fabric Session peer identity 绑定，不能代报其它活节点。单 owner snapshot 最多声明 8192 条 route，对应 4096 个 WS/TCP connection slot 加 4096 个 UDP binding；超限返回 `TooLarge`。快照使用 generation、revision 和 Begin/Entry/End 边界；Entry 容量失败使本轮无效，End 只有在 exact route 完整应用后才获得 mailbox Ack，否则返回 `Busy`。不完整、过期或与更新 mutation 竞争的快照不能删除较新 route，旧 owner 的快照也不能覆盖更新的 canonical route。End 与 Empty 在 Ack 前只登记一次待清扫；该 owner 剩余 stale route 的实际删除由 Presence reconcile task 每 256 条一批推进，最长延迟一个 250ms tick，不在 Fabric session reader 内同步扫描全表。

`join(topic)` 只保存本机连接 membership。每条连接最多加入 256 个 topic，每个 Runtime 最多保留 65536 个 connection-topic membership，全部 canonical topic key 合计最多 16MiB；重复 join 返回 Ok 且不重复占用额度。框架先完成重复检查、membership 和 key-byte admission，再分配或共享 `Arc<str>` 并写 registry。该 canonical allocation 同时支撑 TopicState 的共享 `TopicId(Bytes)`，snapshot 只 O(1) clone 它；已 join topic 的 warm broadcast 不再复制 topic bytes。没有本机 membership 的 remote-only broadcast 必须为 Fabric destination 做一次必要的 owned copy。key permit 随 topic state 持有到最后一个 membership leave，即使 Closed sink 已从发送 snapshot 清理也不提前释放。每个 topic 的连接 map 是 copy-on-write `Arc<HashMap<...>>`，broadcast 只 O(1) clone snapshot，不预扫描或复制 sink map；实际 enqueue 发现 Closed 后才在独立清理步骤通过 `Arc::make_mut` 更新。join 和 leave 使用相同 mutation 路径。任一容量不足返回 Busy；leave 和 connection cleanup 精确归还额度。`kxed_topic_key_bytes` 输出当前 canonical key 原始字节，key 预算拒绝计入 `kxed_topic_admission_reject_total{scope="key_bytes"}`。

`broadcast(topic, event)` 在本机 fan-out，并向每个活远程进程发送一帧，由目标进程对本机 topic 连接 fan-out。源进程任一路径 Busy 时返回 Busy；已接纳部分不回滚。`broadcast` 一律使用 `KIND_BROADCAST_EVENT`；`KIND_BROADCAST` 只保留 facade 的 topic fan-out route，产品代码没有生产者。远程 AppMailbox 对这两个 kind 的 frame decode 和本机 fan-out 产生任意 Reject 时，都在该目标进程增加一次 `kxed_topic_partial_busy_total` 并写稳定 warn，不只统计 Busy。

push 和 broadcast 成功表示源进程的有界发送路径以及本机连接 queue 已完成同步接纳尝试，不表示远端 owner 的连接 queue 或客户端已读取数据。远端 owner 的连接 queue、decode 或 codec 拒绝分别增加 `kxed_connection_push_reject_total` 或 `kxed_topic_partial_busy_total`，日志只含 kind、Reject、category 和 status，不含 payload、uid 或 topic 内容。Fabric 对 `KIND_BROADCAST` 和 `KIND_BROADCAST_EVENT` 跳过本机 mailbox topic 回送，因此源进程显式执行的本机 fan-out 不会被同一路径重复计数。需要离线送达、设备清单或读取回执时，业务使用自己的持久模型。

混合 wire 的 `TooLarge` 按 sink 降级，不是全 uid 或全 topic 的原子失败。同一 uid 或同一 topic 里某条 WebSocket sink 的最终 JSON 超过 65536 bytes 时，只跳过这一条 sink 并计入 `kxed_connection_wire_drop_total` 或 `kxed_topic_wire_drop_total`；其余 sink、以及跨节点的 `tell_tagged` 扇出照常执行。调用方仍然收到该 wire 的 `TooLarge`，因为对被跳过的客户端而言这一帧确实没有送达。

push 与 broadcast 是无序、无 fence、无补偿的尽力投递。Resident 归属迁移期间旧 owner 的 `deactivate` 与新 owner 的 `activate` 可以各自 push，两批帧经不同 mesh session 到达持有连接的进程，顺序不确定。需要顺序或去重的业务必须在 payload 内自带单调序号，框架不提供。

## 9. Resident：有状态长期实体

Resident 是进程集合上的有状态长期实体：每个 `(NAMESPACE, ResidentId)` 在任意时刻至多在一个进程上处于激活状态，同一实体的 `handle` 严格串行。归属由放置视图上的 HRW 现算，不被复制、存储或 gossip；框架不搬运内存状态，新 owner 通过 `Resident::activate` 从业务存储重建，停用、迁移或抢占时业务在 `deactivate` 决定是否落盘。`N=1` 候选集恒为本机，`N>1` 同一套 API 在视图变化时把归属迁给新赢家。

业务只实现 `Resident` trait 并用 `#[kxed::resident(...)]` 声明；`NAMESPACE` 是实体类别的唯一身份，默认 wire `KIND` 由它派生。`idle` 参数可以省略，省略时该声明改用进程级 `residents.idle_timeout`。`ResidentRef::call` 有截止时间并按 `residents.placement.max_redirects` 重定向；`Timeout` 与 `Interrupted` 是终局，框架不重发；远端 owner 的实例、mailbox 或 id 字节预算耗尽时返回 `Busy` 而不是 `Unavailable`。`notify` 是 at-most-once，接收方视图切换时转发恰好一跳。`ResidentCtx` 与 `ResidentRef` 只暴露 `ResidentId`、`&str`、`u64`、`bool`、`Arc<T>` 与业务类型。

`Resident::TICK_INTERVAL` 非零时框架在 owner 进程上按该间隔调用 `Resident::tick(&mut self, &ctx)`，声明写法是 `#[resident(tick = "5s")]`，省略即不需要周期回调。tick 与 `handle` 在同一个 actor loop 里被同一个 `select!` 选中，任何时刻只有其中一个持有 `&mut self`，因此不需要业务再加锁。tick 不重置空闲计时：只有真正的调用才推进 `IDLE_TIMEOUT`，带 tick 的实体照样会被空闲回收，需要常驻的实体必须显式声明 `idle = "0s"`。tick 返回 `Err` 只让 `kxed_resident_tick_error_total` 加一并写 warn，不停用实体；tick 里 panic 被独立 unwind boundary 兜住，同样只计数。失去归属或进入 `deactivate` 后 tick 立刻不再触发。ticker 使用 `MissedTickBehavior::Delay`，进程被节流或被一次长调用卡住之后不补跑积压的 tick，恢复后从当前时刻重新起算一个间隔。

`ResidentRef::call` 与 `call_until` 在框架内部做有界重试。只有 `Unavailable` 与 `Busy` 会被重试，这两类都确定没有进过任何 owner 的 handler；`Timeout` 与 `Interrupted` 的 owner 可能已经执行，框架绝不重试，业务错误与其余终局错误也不重试。重试预算是 `residents.call_retry.*`：`attempts` 含首次尝试，退避从 `initial_backoff` 指数增长到 `max_backoff` 并带确定性半程抖动。全程受同一个调用 deadline 约束，次数没用完不代表还等得起，deadline 先到就立刻把上一次的错误返回给调用方。每次真正发生的重试让 `kxed_resident_call_retried_total` 加一，因此「本来就没事」与「靠重试才稳定」在指标上分得开。`ResidentCallError::Unavailable` 的公开语义没有改变，它仍表示暂时没有可用的托管进程，区别只是框架已经替调用方重试过。

入站的远端 `call` 与 `notify` 在放置面尚未 primed 时同样等待重判，而不是立刻拒绝：本机还没算过第一次视图属于启动窗口，与「已知失去归属」不是一回事。等待窗口取 `residents.placement.release_timeout`，它严格小于 `call_timeout`，因此等待不会把调用方的 ask 拖成语义更差的 `Timeout`。等待后仍未就绪的 notify 计入独立的 `kxed_resident_notify_dropped_total{reason="bootstrapping"}`，不与 `unavailable` 混在一起。

`ctx.fence()` 的高 32 位是本次激活时刻的 unix 秒，低 32 位是同一秒内的自增序列。跨节点单调由两条路径保证：走 release 握手时前任在应答里回报 fence 高水位，接管方吸收后再发放；跳过握手时由 takeover window 的 1 秒下限保证激活秒严格增大。前提是集群时钟偏斜小于一个 takeover window。

放置正确性依赖视图一致性 quorum：每个进程发布自己的 membership 投影指纹，只有与本机指纹一致的成员数达到 `fabric.placement.quorum` 时视图才有效；未达 quorum、候选集为空、活进程超过 32、或 `fabric.placement.quorum` 持续不是活节点数的多数派，都使视图 degraded；degraded 进程拒绝新的激活与接管、不刷新租约，已激活实体不再接受调用但不被主动停用。进程租约 `residents.placement.lease_ttl` 过期后所有调用返回 `Unavailable`，冻结进程因此在 TTL 内自然失去资格；租约失效后视图恢复时先把全部残留实体以 `Relocated` 停用再续约，失效期间在别处激活的实例不会与残留实例并存服务。`Absent -> Activating` 只经过一个接管门控：除从未观察到远端成员的单进程部署，或视图稳定超过一个 takeover window（`max(lease_ttl + claim_grace, 1s)`，且该 window 不短于 agreement 探针 TTL 加推送间隔加 `lease_tick` 加一个 fence 秒，默认值下为 4.6s；默认 4s 窗口因此一律走握手）外，新 owner 必须先取得全部前任的 release 结论，并等启动满一个 takeover window 且 `(视图 epoch, 租约代次)` 未变；稳定起点在每次租约失效后续约时重新起算。

声明了至少一个 `#[resident]` 的进程要求 `residents.hosting.enabled = true` 与 `tasks.execution.enabled = true` 同时成立，两者矛盾时启动失败；没有 Resident 声明的进程不受该校验约束。发布 `resident_hosting` 的进程在放置面连续 degraded 超过 30 秒后 `/readyz` 返回 503。

`residents.*` 与 `fabric.placement.quorum` 的完整配置表见第 11 节；状态机、握手结局、容错边界、指标与容量见 [`RESIDENT.md`](RESIDENT.md)。

## 10. N=1、N>1 和进程能力

### 10.1 N=1

零配置时 Fabric 在 loopback 启动 gossip 和节点 TCP listener，成员视图只有本进程，不建立 peer session，也不发送外部 gossip。HTTP、WebSocket、业务 TCP、业务 UDP、Task、Event、push 和 broadcast 仍使用完整同一套 API。本机 Task 仍在 admission 时执行一次 bounded encode，之后以同一 `Bytes` allocation 排队和执行；local adapter 只跳过 socket 与 Fabric frame。

默认协议地址：

| Config key | 默认值 |
|---|---|
| `server.http.bind` | `127.0.0.1:8080` |
| `server.websocket.bind` | 空，使用 HTTP upgrade |
| `server.tcp.bind` | `127.0.0.1:9443` |
| `server.udp.bind` | `127.0.0.1:9444` |
| `fabric.cluster.bind` | `127.0.0.1:7900` |
| `fabric.gossip.bind` | `127.0.0.1:7901` |

### 10.2 N>1

配置私网 bind、advertise 和 seeds 后，多进程通过成员网络互相发现。每个活进程通过 chitchat gossip 发布内部 capability mask、Fabric 地址、Task admission gates、`resident_hosting`、放置视图指纹 `placement_view`、Task queue depth 和 `conn_count`，并与其他活进程维持最多一条双向 Fabric TCP session。queue depth 和 connection count 每 100ms 采样；它们只用于负载与观测，不触发 Cron owner 重算。采样直接借用 chitchat 已维护的有序 live-node watch snapshot，流式计算完整 logical node count，同时只保留最小 32 个 candidate；不会再构造随错误节点数增长的第二份 HashMap 或 Vec。随后一次构建有界 `MembershipProjection`，同时保存 remote peer map 和预排序的 Task execution/Cron scheduling eligible inline slice，并通过 `ArcSwap` 发布；mesh、路由和资格读取使用 lock-free snapshot guard。seed 只是加入入口，不是协调器或固定节点名单。

每次成员采样和 Session 安装都从已连接、当前 generation、external accepting 且具备 Task execution 资格的进程中预计算最佳远端 `(queue_depth, NodeId)`。Task submit 热路径以无锁标量快照读取该候选，只与本机原子 queue depth 比较，按 NodeId 稳定打破同深度平局，不逐次扫描成员。快照不持有 Session；尚未建立 Session 的成员不会替代可立即执行的本机或其他远端。实际发送只短暂读取当前 session map，并由 Session 内的 admission gate 原子镜像及不可变 capability mask 防御成员变化。成员离开、换 generation 或关闭 external admission 时先关闭镜像再退休 Session，因此过期选择返回 `Busy` 或 `PeerDead`，不会向已退休 generation 新增入队。

发布的 Task queue depth 包含本机 ready、运行中的本机 Task，以及已取得 running 槽的入站远端执行；未到期的 scheduled Task 不计入。`kxed_task_running` 同时计入本机和远端执行，远端容量只在 handler 结束或取消完成后归还。

产品支持最多 32 个活进程。每次成员采样按 NodeId 选择全局一致的最小 32 个节点作为有界 allowed projection；其中的进程最多保存 31 个远端成员，projection 外的本机不保存远端路由。观测到的完整活节点数仍进入 metric 和容量判断。topic、Presence 和 Task 都只消费有界 projection，session 也不超过 31 条。晚加入、进程退出和同 `fabric.node_id` 新 generation 都通过成员视图收敛。

超过 32 个活进程只让放置面 fail-closed：`resident_hosts()` 返回 `over_limit` degraded，Resident 与 Cron 拒绝新的激活与接管并返回 `Unavailable`。HTTP、WebSocket、业务 TCP、业务 UDP 与本机 Task 继续服务，`/readyz` 不因此返回 503。这些面不依赖候选集在进程间一致，把它们一起摘掉会让第 33 个进程上线即打掉整个执行面。可观测性由 `kxed_fabric_over_capacity` 承担：它在超限时为 1，并在进入该状态时写一条 error 日志。新 peer 建 session 时仍按 31 条远端上限拒绝，超限期间是新节点连不上，而不是已在线的节点被拖垮。

### 10.3 配置派生能力

框架从 typed config 派生内部 process capability mask，不解析节点职责枚举，也不公开对应 enum。三个独立开关的默认值都是 `true`：

| Config key | 业务 HTTP/WS/TCP/UDP | Task execution | Task scheduling |
|---|---:|---:|---:|
| `server.public.enabled` | 是 | 不影响 | 不影响 |
| `tasks.execution.enabled` | 不影响 | 是 | 不影响 |
| `tasks.scheduling.enabled` | 不影响 | 不影响 | 是 |

`residents.hosting.enabled`（默认 `true`）与这三个开关不是同级独立开关：声明了至少一个 `#[resident]` 的进程要求 `residents.hosting.enabled = true` 与 `tasks.execution.enabled = true` 同时成立，否则启动期 fail-closed。因此 `tasks.execution.enabled = false` 的进程若要承载 `#[resident]` 声明，必须显式把 `residents.hosting.enabled` 设为 `false`；没有 `#[resident]` 声明的进程不受该校验约束。

三项全开就是普通 backend。execution 与 scheduling 完全独立：execution-only进程运行Normal handler与Map child但不拥有timer/graph，scheduling-only进程拥有At/After/Cron timer与Map/MapReduce coordinator并把Normal工作路由到execution进程；两项都关闭的进程仍保留typed submission client、lookup、health、metrics和接收侧拒绝。部署可以把相同artifact配置为`public`或`background`preset，但这些名称不是API、环境变量枚举、plugin identity或Fabric identity。公开连接关闭时，HTTP listener仍挂载health、readiness和metrics，业务Router、WebSocket、TCP和UDP listener不启动。

Task、result dispatch、未开始工作 handoff 和 Cron Seen 只允许发往具有相应 capability 的 Session。发送端在占用 peer credit、远端 mailbox、AckTable 或 AskTable 前完成同步 preflight；不合格目标返回 `Busy`。接收端保留 capability 防御检查，误到达的 Task frame 不进入 queue，并增加 `kxed_task_remote_reject_total{reason="busy"}`。

## 11. 统一 Config Repository

`ConfigLoader` 使用 `config-rs`、`dotenvy`、`serde_ignored` 与 `secrecy`，一次性构造不可变 `ConfigRepository`。框架、官方 plugin 和业务 plugin 都实现 `ConfigSection`，以 namespace 提供默认值、typed deserialization 和启动期 `validate()`；每个 namespace 只有一个完整 schema owner，不能用多个 partial section 分别消费同一 namespace。解析结果按 Rust type 缓存为 `Arc<T>`。`AppCtx::config<T>()` 与 `Running::config<T>()` 读取同一个 Repository。

覆盖优先级从低到高固定为：

```text
ConfigLoader::with_default
-> <config-dir>/**/*.toml
-> <config-dir>/environments/<environment>/**/*.toml
-> <root>/.env
-> <root>/.env.<environment>
-> process KXED__* environment
-> ConfigLoader::with_override
```

默认 `root` 是当前目录，`config-dir` 是 `config`，`environment` 是 `local`。`KXED_CONFIG_DIR` 和 `KXED_ENV` 可选择它们；builder 的 `root`、`config_dir`、`environment` 显式值优先。`ConfigLoader::testing()` 固定 environment 为 `test`，默认不读取文件、dotenv 或 process environment。文件相对路径形成 namespace：`config/server.toml` 映射 `server`，`config/plugins/mail.toml` 映射 `plugins.mail`。

没有任何 `ConfigSection` 认领的顶层 namespace 保留为 raw config，不 fail-closed，例如拼错第一段的 `KXED__SERVR__HTTP__BIND` 不属于任何 schema，进程会静默用默认值跑起来。`App::start()` 在全部 plugin boot 完成后用 `ConfigRepository::unclaimed_namespaces()` 枚举这类 namespace 并各写一条 `target: "kxed::config"` 的 warn；这只是启动期诊断，不拒绝启动，也不覆盖已认领 namespace 内部的 unknown field（那条路径仍是本节开头所述的 fail closed）。

环境变量使用 `KXED__<NAMESPACE>__<PATH>`：

| Config key | Environment key | 默认值或合同 |
|---|---|---|
| `server.public.enabled` | `KXED__SERVER__PUBLIC__ENABLED` | `true` |
| `server.http.bind` | `KXED__SERVER__HTTP__BIND` | `127.0.0.1:8080` |
| `server.http.max_in_flight` | `KXED__SERVER__HTTP__MAX_IN_FLIGHT` | `4096`，范围 1..=65536 |
| `server.websocket.bind` | `KXED__SERVER__WEBSOCKET__BIND` | 空，使用 HTTP upgrade |
| `server.tcp.bind` | `KXED__SERVER__TCP__BIND` | `127.0.0.1:9443` |
| `server.udp.bind` | `KXED__SERVER__UDP__BIND` | `127.0.0.1:9444` |
| `server.udp.idle_timeout` | `KXED__SERVER__UDP__IDLE_TIMEOUT` | `30s`，范围大于 0 且不超过 `1h` |
| `server.management.bind` | `KXED__SERVER__MANAGEMENT__BIND` | 空，配置时独立绑定运维端口，将 `/healthz`、`/readyz`、`/metrics` 与公网业务端口物理隔离 |
| `tasks.execution.enabled` | `KXED__TASKS__EXECUTION__ENABLED` | `true` |
| `tasks.scheduling.enabled` | `KXED__TASKS__SCHEDULING__ENABLED` | `true` |
| `tasks.concurrency` | `KXED__TASKS__CONCURRENCY` | `64`，范围 1..=4096 |
| `tasks.ready.items` | `KXED__TASKS__READY__ITEMS` | `1024`，范围 1..=`u32::MAX` |
| `tasks.ready.bytes` | `KXED__TASKS__READY__BYTES` | `64MiB`，范围 1..=`u32::MAX`，按 encoded payload 的精确长度计费 |
| `tasks.scheduled.items` | `KXED__TASKS__SCHEDULED__ITEMS` | `4096`，范围 1..=`kxed::MAX_TASK_SCHEDULED_CAPACITY_LIMIT`（当前 4096） |
| `tasks.scheduled.bytes` | `KXED__TASKS__SCHEDULED__BYTES` | `128MiB`，范围 1..=`u32::MAX`，按 encoded payload 的精确长度计费 |
| `tasks.scheduled.horizon` | `KXED__TASKS__SCHEDULED__HORIZON` | `30d`，大于 0、不超过 `kxed::MAX_TASK_SCHEDULED_HORIZON_LIMIT`（365d）且 Instant/SystemTime 加法不溢出 |
| `tasks.results.items` | `KXED__TASKS__RESULTS__ITEMS` | `4096`，范围 1..=`u32::MAX` |
| `tasks.results.bytes` | `KXED__TASKS__RESULTS__BYTES` | `128MiB`，范围 1..=`u32::MAX`，按 encoded result 的精确长度计费 |
| `tasks.results.ttl` | `KXED__TASKS__RESULTS__TTL` | `5m`，大于 0 且不超过 `24h` |
| `tasks.idempotency.items` | `KXED__TASKS__IDEMPOTENCY__ITEMS` | `4096`，范围 1..=`u32::MAX`，仅 fresh keyed Task 计费 |
| `tasks.idempotency.key_bytes` | `KXED__TASKS__IDEMPOTENCY__KEY_BYTES` | `1MiB`，范围 1..=`u32::MAX`，按 idempotency key UTF-8 精确长度计费 |
| `tasks.cron.schedules` | `KXED__TASKS__CRON__SCHEDULES` | `1024`，范围 1..=1024 |
| `tasks.cron.occurrences` | `KXED__TASKS__CRON__OCCURRENCES` | `1024`，范围 1..=1024 |
| `tasks.cron.resume_fence` | `KXED__TASKS__CRON__RESUME_FENCE` | `3s`，不低于 `kxed::MIN_TASK_CRON_RESUME_FENCE`（1s）；调度器 1s 心跳间隔超过它即判定本进程停摆，全部 schedule 先失效再向对端探针确认 |
| `tasks.map.child_items` | `KXED__TASKS__MAP__CHILD_ITEMS` | `4096`，范围 1..=`u32::MAX` |
| `tasks.map.child_payload_bytes` | `KXED__TASKS__MAP__CHILD_PAYLOAD_BYTES` | `128MiB`，范围 1..=`u32::MAX` 且不超过 `map.total_bytes` |
| `tasks.map.child_result_items` | `KXED__TASKS__MAP__CHILD_RESULT_ITEMS` | `4096`，范围 1..=`u32::MAX` |
| `tasks.map.child_result_bytes` | `KXED__TASKS__MAP__CHILD_RESULT_BYTES` | `128MiB`，范围 1..=`u32::MAX` 且不超过 `map.total_bytes` |
| `tasks.map.per_root_children` | `KXED__TASKS__MAP__PER_ROOT_CHILDREN` | `1024`，范围 1..=`u32::MAX` 且不超过 `map.child_items` |
| `tasks.map.per_root_in_flight` | `KXED__TASKS__MAP__PER_ROOT_IN_FLIGHT` | `32`，范围 1..=`u32::MAX`，且不超过 `map.per_root_children` 与 `tasks.concurrency` |
| `tasks.map.per_root_bytes` | `KXED__TASKS__MAP__PER_ROOT_BYTES` | `64MiB`，范围 1..=`u32::MAX` 且不超过 `map.total_bytes` |
| `tasks.map.total_bytes` | `KXED__TASKS__MAP__TOTAL_BYTES` | `256MiB`，范围 1..=`u32::MAX` |
| `tasks.map.reorder_window` | `KXED__TASKS__MAP__REORDER_WINDOW` | `64`，范围 `map.per_root_in_flight`..=`map.per_root_children` |
| `tasks.admission_timeout` | `KXED__TASKS__ADMISSION_TIMEOUT` | `1s`，大于 0 且不超过 `kxed::MAX_TASK_ADMISSION_TIMEOUT_LIMIT`（60s） |
| `tasks.control_timeout` | `KXED__TASKS__CONTROL_TIMEOUT` | `1s`，大于 0 且能转换为当前平台可表示的 `Instant` deadline；约束无参的 `TaskService::drain`/`shutdown`、跨进程 status/result/cancel 的单次 ask 期限，以及退出时远端 tracker join 的下限；不截断 lifecycle 给的退出窗口 |
| `tasks.remote_execute_timeout` | `KXED__TASKS__REMOTE_EXECUTE_TIMEOUT` | `5s`，大于 0 且不超过 `kxed::MAX_TASK_REMOTE_EXECUTE_TIMEOUT_LIMIT`（24h） |
| `tasks.storage.lease_duration` | `KXED__TASKS__STORAGE__LEASE_DURATION` | `30s`，范围 1ms 到 24h；持久 TaskService 要求至少为 `tasks.control_timeout` 的三倍 |
| `tasks.storage.poll_interval` | `KXED__TASKS__STORAGE__POLL_INTERVAL` | `100ms`，大于 0 且不超过租期的三分之一；约束持久任务领取和控制状态轮询 |
| `fabric.cluster_id` | `KXED__FABRIC__CLUSTER_ID` | `kxed` |
| `fabric.cluster.bind` | `KXED__FABRIC__CLUSTER__BIND` | `127.0.0.1:7900` |
| `fabric.cluster.advertise` | `KXED__FABRIC__CLUSTER__ADVERTISE` | 从 bind 或 pod IP 推导 |
| `fabric.gossip.bind` | `KXED__FABRIC__GOSSIP__BIND` | `127.0.0.1:7901` |
| `fabric.gossip.advertise` | `KXED__FABRIC__GOSSIP__ADVERTISE` | 从 bind 或 pod IP 推导 |
| `fabric.seeds` | `KXED__FABRIC__SEEDS` | 空字符串或空 list 表示无 seed |
| `fabric.pod_ip` | `KXED__FABRIC__POD_IP` | Kubernetes downward API 来源 |
| `fabric.node_id` | `KXED__FABRIC__NODE_ID` | 与 generation 同时省略或设置 |
| `fabric.generation` | `KXED__FABRIC__GENERATION` | 正整数，稳定 identity 每次重启严格递增 |
| `fabric.placement.quorum` | `KXED__FABRIC__PLACEMENT__QUORUM` | `1`；`fabric.seeds` 非空时必须 `>= 2`，为空时必须为 `1` |
| `fabric.placement.expected_nodes` | `KXED__FABRIC__PLACEMENT__EXPECTED_NODES` | 空；给出时必须 `>= 1`，且要求 `quorum * 2 > expected_nodes` |
| `fabric.detector.phi_threshold` | `KXED__FABRIC__DETECTOR__PHI_THRESHOLD` | `8.0`，范围大于 0 且不超过 `64.0` |
| `fabric.detector.gossip_interval_ms` | `KXED__FABRIC__DETECTOR__GOSSIP_INTERVAL_MS` | `500`，范围 50..=5000 |
| `fabric.detector.dead_node_grace_secs` | `KXED__FABRIC__DETECTOR__DEAD_NODE_GRACE_SECS` | `3600`，范围 60..=86400 |
| `fabric.session.retire_deadline_ms` | `KXED__FABRIC__SESSION__RETIRE_DEADLINE_MS` | `3000`，范围 100..=60000；应当小于进程 shutdown deadline，框架不做这条交叉校验 |
| `fabric.psk` | `KXED__FABRIC__PSK` | 空，至少 8 字符；配置时为 Fabric TCP 握手加连接绑定的双向 MAC 质询，并给每个被解析的 gossip kv 加 keyed MAC，见第 15 节 |
| `residents.hosting.enabled` | `KXED__RESIDENTS__HOSTING__ENABLED` | `true` |
| `residents.capacity.instances` | `KXED__RESIDENTS__CAPACITY__INSTANCES` | `16384`，范围 1..=262144 |
| `residents.capacity.mailbox` | `KXED__RESIDENTS__CAPACITY__MAILBOX` | `64`，范围 1..=4096 |
| `residents.capacity.id_bytes` | `KXED__RESIDENTS__CAPACITY__ID_BYTES` | `8MiB`，范围 1..=256MiB |
| `residents.call_timeout` | `KXED__RESIDENTS__CALL_TIMEOUT` | `5s`，范围大于 0 且不超过 `60s` |
| `residents.activate_timeout` | `KXED__RESIDENTS__ACTIVATE_TIMEOUT` | `5s`，范围大于 0 且不超过 `60s` |
| `residents.deactivate_timeout` | `KXED__RESIDENTS__DEACTIVATE_TIMEOUT` | `2s`，范围大于 0 且不超过 `30s`，不大于 `call_timeout` |
| `residents.idle_timeout` | `KXED__RESIDENTS__IDLE_TIMEOUT` | `5m`，不超过 `24h`，`0s` 常驻；只对省略 `idle` 的 `#[resident]` 声明生效，声明里写了 `idle` 就以声明值为准 |
| `residents.placement.lease_tick` | `KXED__RESIDENTS__PLACEMENT__LEASE_TICK` | `500ms`，范围 `50ms`..=`5s` |
| `residents.placement.lease_ttl` | `KXED__RESIDENTS__PLACEMENT__LEASE_TTL` | `3s`，不超过 `60s` 且 `>= 4 * lease_tick` |
| `residents.placement.claim_grace` | `KXED__RESIDENTS__PLACEMENT__CLAIM_GRACE` | `1s`，不超过 `30s` |
| `residents.placement.release_timeout` | `KXED__RESIDENTS__PLACEMENT__RELEASE_TIMEOUT` | `1s`，不超过 `60s` 且小于 `call_timeout` |
| `residents.placement.max_redirects` | `KXED__RESIDENTS__PLACEMENT__MAX_REDIRECTS` | `3`，范围 0..=8 |
| `residents.placement.claim_concurrency` | `KXED__RESIDENTS__PLACEMENT__CLAIM_CONCURRENCY` | `4`，范围 1..=64 |
| `residents.call_retry.attempts` | `KXED__RESIDENTS__CALL_RETRY__ATTEMPTS` | `3`，范围 1..=16；`1` 表示不重试 |
| `residents.call_retry.initial_backoff` | `KXED__RESIDENTS__CALL_RETRY__INITIAL_BACKOFF` | `50ms`，范围 `1ms`..=`5s` |
| `residents.call_retry.max_backoff` | `KXED__RESIDENTS__CALL_RETRY__MAX_BACKOFF` | `400ms`，范围 `1ms`..=`30s`，且不小于 `initial_backoff` |
| `cache.allow_process_local_in_cluster` | `KXED__CACHE__ALLOW_PROCESS_LOCAL_IN_CLUSTER` | `false`；`true` 表示显式承认进程内 cache 语义 |
| `session.allow_process_local_in_cluster` | `KXED__SESSION__ALLOW_PROCESS_LOCAL_IN_CLUSTER` | `false`；`true` 表示显式承认每进程 session 语义 |
| `livecell.assets.local_dir` | `KXED__LIVECELL__ASSETS__LOCAL_DIR` | 空串表示不覆盖；目录必须存在、可读且内容为 UTF-8，且全集群一致 |
| `livecell.assets.publish_dir` | `KXED__LIVECELL__ASSETS__PUBLISH_DIR` | 空串表示不导出；启动时把当前生效资产写成 `<hash>/<public path>` |
| `livecell.assets.base_url` | `KXED__LIVECELL__ASSETS__BASE_URL` | 空串表示用内置 `/_livecell/assets/`；只接受站内绝对路径或 http/https 绝对 URL |
| `livecell.recovery.mode` | `KXED__LIVECELL__RECOVERY__MODE` | `auto`，可选 `true` / `false`（`auto` 随 `fabric.seeds` 开启） |
| `livecell.recovery.max_store_bytes` | `KXED__LIVECELL__RECOVERY__MAX_STORE_BYTES` | `256KiB`，范围 `4KiB`..=`4MiB` |
| `livecell.forward.enabled` | `KXED__LIVECELL__FORWARD__ENABLED` | `auto`，可选 `true` / `false`（`auto` 随 `fabric.seeds` 开启） |
| `livecell.forward.timeout` | `KXED__LIVECELL__FORWARD__TIMEOUT` | `5s`，范围 `100ms`..=`30s` 且小于前端 8s 超时 |
| `livecell.forward.gone_grace` | `KXED__LIVECELL__FORWARD__GONE_GRACE` | `3s`，范围 `500ms`..=`60s` |
| `livecell.forward.stream_window` | `KXED__LIVECELL__FORWARD__STREAM_WINDOW` | `8`，范围 1..=32 |
| `livecell.forward.stream_budget_bytes` | `KXED__LIVECELL__FORWARD__STREAM_BUDGET_BYTES` | `64MiB`，范围 `1MiB`..=`512MiB` |
| `livecell.forward.max_inflight` | `KXED__LIVECELL__FORWARD__MAX_INFLIGHT` | `256`，范围 1..=1024 |
| `livecell.forward.source_rps` | `KXED__LIVECELL__FORWARD__SOURCE_RPS` | `32`，范围 1..=4096 |
| `livecell.forward.max_channels` | `KXED__LIVECELL__FORWARD__MAX_CHANNELS` | `4096`，范围 1..=65536 |
| `livecell.forward.max_attachments` | `KXED__LIVECELL__FORWARD__MAX_ATTACHMENTS` | `4096`，范围 1..=65536 |
| `livecell.forward.connection_ttl` | `KXED__LIVECELL__FORWARD__CONNECTION_TTL` | `30s`，范围 `5s`..=`300s` |
| `livecell.forward.max_pending_uploads` | `KXED__LIVECELL__FORWARD__MAX_PENDING_UPLOADS` | `256`，范围 1..=4096 |
| `livecell.forward.trusted_proxy` | `KXED__LIVECELL__FORWARD__TRUSTED_PROXY` | `disabled`，可选 `forwarded_headers`；语义与 `security.trusted_proxy.policy` 对齐 |

`livecell.assets` 的三个键在 plugin build 期解析一次，优先级是 local path > binary。资产 hash 按覆盖之后实际生效的内容重算，因此换了本地文件页面里的 URL 就变，`immutable` 缓存头仍然安全。读盘只发生一次，改了本地文件要重启进程；本地覆盖目录内容必须全集群一致，否则各节点算出的 hash 不同。只有已注册资产的 logical path 参与磁盘拼接，浏览器请求路径从头到尾不参与。

`livecell.forward.source_rps` 的限流表是定长 4096 桶的哈希表，来源字符串按哈希落桶：桶数与来源基数无关，因此没有清扫路径，远端可控的字符串也推不高内存。限流 key 在 `trusted_proxy = disabled` 时取请求自带的 page 或 session token，在 `forwarded_headers` 时取 `X-Forwarded-For` 首段。WebSocket 代理按本机通道号取 key，超速时是背压等待而不是断连；`POST /_livecell/upload` 在读取 body 之前先过同一个闸门。

Cron 单轮 scan、catch-up 和 transfer 的上限 32 是代码常量，内部按 `1..=32` 校验，不提供配置项。

旧的扁平环境变量和节点职责枚举是被拒绝的 legacy 入口。当前读取的 `KXED__*` 非 UTF-8 值与非法 environment/path 立即阻止 Repository 构造；RuntimeConfig 和已注册 Plugin 实际读取的 typed section 中，unknown field、validation error 和 required empty secret 阻止启动，不静默回退。没有 schema owner 读取的 namespace 保留为 raw config，供应用或其他 Plugin 显式取得。

这条 unknown-field fail-closed 不自动穿透 `#[serde(tag = "...")]` 内部标签枚举：serde 先把整个 map 缓冲成 `Content` 再按 variant 反序列化，未包装的 `ContentDeserializer` 不触发 `serde_ignored` 的回调，variant 内部拼错的字段会被静默忽略而不是拒绝。`ConfigSection` 的实现者要求这类 typed field 时必须自行处理：或对该枚举加 `#[serde(deny_unknown_fields)]`（要求它不与 defaults 深合并出的多余字段冲突），或用一个显式的 raw-fields struct 手写 `Deserialize` 并校验 `kind` 与随附字段的一致性。`plugins/session` 的 `SessionExpiry`/`CookieProtection` 采用这种写法，是本仓库覆盖这条边界的参照实现。

零配置 listener 只绑定 loopback。N>1 使用 wildcard listen 时必须显式配置可达 advertise，或提供 `fabric.pod_ip` 保留端口并生成地址；advertise 不得是 unspecified 或 multicast。seed 启动期只校验 hostname/IP、括号 IPv6 与非零端口，不触发 DNS；运行时持续解析。`fabric.node_id` 与 `fabric.generation` 必须同时省略或设置，单边设置、空值和 generation 0 均失败。成员 gossip 固定使用 chitchat `ProtocolVersion::V0`，同一执行面不得混用不兼容协议。

## 12. 有界接纳和错误语义

kxed 不使用无界 queue 隐藏压力。Fabric 本机 mailbox 同时受 4096 条和 16MiB queued payload 约束；每个远端 session 的 application outbound 与 inbound 各自同时受 256 条和 8MiB 约束。连接队列、Task、Event、Ask、Ack、Reply 和 UDP handler 也都有固定 item 容量和按 retained allocation 精确计费的 byte budget。开发者可见 Reject：

| Reject | 含义 |
|---|---|
| `Busy` | 当前有界 queue、queued-byte budget、credit 或 fan-out 路径没有容量 |
| `Closed` | 本进程或 channel 正在关闭 |
| `PeerDead` | 目标 session 不存在或投递期间失效 |
| `NoRoute` | uid route 及其收敛期发送路径、资格进程或注册 kind 不存在 |
| `TooLarge` | Fabric payload 超过 65536 bytes、destination key 超过 65535 bytes、TCP/框架受控 WebSocket payload 超过 65536 bytes、UDP payload 超过 65507 bytes，或 uid 超过 65408 bytes |

同步 `dispatch`、`emit`、`push` 和 `broadcast` 是有界试探，不等待远端业务 handler。投递分为三层：

1. 同步拒绝：帧没有进入该路径的有界发送 queue。
2. 发送路径接纳：返回 Ok，但业务 handler 或客户端尚未确认执行或读取。
3. 业务执行完成：只有 result dispatch 等等待结果的 API 提供。

Fabric 内部还提供 opt-in mailbox ack，用于明确需要 mailbox acceptance 的 fan-out 和验证。Task handoff 使用 acknowledged admission，并校验目标 accepted identity，不把 tell enqueue 当成接纳成功。ack 只在 exact route 存在、receive-side item 与精确 byte admission 成功且 frame 进入有界 inbound queue 后发送，不等待普通 route consumer、Event subscriber、Task handler 或其它异步业务副作用。保留的 Presence control route 会在 admission 中完成身份、容量和 snapshot 状态接纳，queued handler 只消费已标记 frame；其它 route 的业务处理仍发生在 Ack 后。Busy、Closed、NoRoute 和 TooLarge 使用结构化 wire reject，分别还原为 `AckErr` 或 `AskErr`，不会伪装成成功 Ack 或 `AskErr::Handler`。超时或连接中断仍无法证明副作用没有发生。

Fabric reader 只在完整读取 length-prefix 和 frame body，并通过 codec 校验后才接纳 Envelope。EOF 留下半截 length-prefix、半截 frame 或收到非法 frame 时拆除该 session，该 Envelope 不送达；进程内 queue 的丢失单位也是一条完整 Envelope。这是帧中断边界，不改变发送路径 Ok、mailbox ack 或 crash durability 的含义。count slot、credit 和 byte permit 必须在 enqueue 前一起保留，并由 queued entry 持有到 dequeue 或 drop；临时检查后立即释放不算有界接纳。每个 session 的发送 credit 始终在 0..=256，接收超额或溢出的 Credit control frame 会关闭 session。若信用暂时失同步使 256-entry inbound queue Full，reader 丢弃最旧的完整 Tell 或 Ask、归还它的 permit 和 credit、增加 `kxed_fabric_inbound_drop_total`，再接纳当前 frame，连接不断；被淘汰的 Ask 收到结构化 Busy，Tell 遵循 at-most-once。Ack 只证明生成 Ack 时 entry 已进入 mailbox，不取消这个明确的异常溢出丢失边界。8MiB byte budget 不足时不淘汰旧 entry，而是拒绝当前 frame。Remote Ask 从 queue 取出后仍必须在等待全局 handler permit、执行 handler 和 Reply queue admission 的完整区间持有 inbound lease、byte permit 和 credit；成功、reject、panic、close 或 owner drop 都只能释放一次。

跨节点 Tell、Ask 和 Reply 必须保留原 `Bytes` payload，不得为 wire encode 或每个 fan-out peer 深复制 payload。生产 wire item 最多由固定 header、destination、payload 三段组成，队列 budget 按三段完整长度计算；control frame 可以保持 contiguous。session writer 用固定有界的 vectored I/O 跨 segment 和 frame 推进 partial write，空 payload 合法，write zero 作为 session I/O failure 处理。禁止为单帧创建 task、把整批 flatten，或按 peer 构造 payload 副本。

Capability preflight 的 `Busy` 属于第一层同步拒绝。tell 和 tell_acked 走同一 `kxed_fabric_tell_busy_total{dest="node"}` 与 reject 计数；ask 在创建 correlation slot 前返回 `AskErr::Busy`，因此不会留下 ask 或 ack inflight。

Remote Ask 的 caller future 使用 RAII correlation owner。正常 Reply 只完成 slot，不发送 cancel；future Drop 或 deadline 通过原 Session 的高优先级 `CancelAsk` control frame请求取消。接收侧每 Session 最多跟踪 1024 个 remote Ask，不为每个 Ask spawn task；cancel-before-handler、等待全局 handler permit 和正在 poll handler 都通过同一 registry 实际 drop future 并释放 inbound lease。cancel queue 独立有界且不消耗 application credit，queue 满、unknown 或 late cancel 都只增加固定低基数 metric。Session 断开立即 drop 该 peer 的全部 inbound Ask。取消是协作停止和资源回收，不是业务事务回滚证明。

Fabric payload 上限为 65536 bytes，与 destination key 的 u16 长度上限独立。wire length 上限是固定 header、实际 destination key 和 65536-byte payload 之和；Node、User 与 Topic 都能携带完整 65536-byte payload。业务 TCP frame 和 typed Event 的 postcard body 上限为 65536 bytes；跨节点客户端 Event 的 128-bit codec id 放在固定 Fabric header，不占 payload，因此 push 和 broadcast 仍可携带完整 65536-byte postcard body。WebSocket 以最终 JSON text 的 65536-byte 上限为准，因此 escaping 后可能更早拒绝；UDP 是 65507 bytes。确定性的 TooLarge 在本机 Event handler 或任何连接 queue 接纳前返回。更大内容存入对象存储、数据库或文件服务，消息只携带引用、版本和校验值。

## 13. 生命周期

`App::run()` 捕获 SIGINT 和 SIGTERM。`Running::shutdown()` 执行相同阶段。PluginManager 的 drain 和 shutdown 共用一个 12 秒绝对 deadline；manager 完成 hook、async task cleanup 和 state 清理后，Fabric final shutdown 使用独立 3 秒 deadline。部署示例的 20 秒退出窗口为这 15 秒生命周期等待保留 5 秒 signal、调度和收尾余量。已经开始的 `spawn_blocking` closure 不受 15 秒上限约束，因此 operation 自身的硬上限必须落在采用者的进程终止预算内：

1. admission 立即关闭，`/readyz` 变为 503，peer eligibility 同步失效；Fabric receive-side 在 Ack 或 Ask handler 前结构化拒绝新工作。
2. 全部 plugin 按逆拓扑各跑一遍 `begin_drain`，只停止接纳新工作，不等待也不释放资源。`ResidentPlugin` 在这一步撤销 `resident_hosting`、拒绝新的冷激活与接管，已激活实体继续接受调用。这一轮全部返回之后才执行第一个 `drain`。
3. terminal Transport 停止 HTTP/WS/TCP/UDP accept，以 per-connection termination signal 关闭 WS/TCP handler admission，并等待已接纳 outbound、物理 close/shutdown 和一次性 Presence/topic cleanup。每条 WS/TCP 的普通 drain 最多 1 秒，Runtime shutdown 则取该 deadline 与全局绝对 deadline 中的更早者；期间连接仍占 registry、指标和 slot。UDP 先等待已接纳 handler，使其仍能 reply，再关闭 outbound sender 并排空 writer；全部步骤共用同一个绝对 deadline，超时由 owned task abort 收口。
4. facade assembly 的 Task completion barrier 关闭 external root admission 和 Cron occurrence admission，不再接纳新的 Normal、Map 或 MapReduce root。已经接纳的 Map/MapReduce root 保持 internal child admission gate 打开，只能提交该 graph 的 Normal child、retry 和 settlement；它们不能借此创建新 root。Cron owner 在 Mailbox 和 Fabric 仍 operational 时把 Seen 迁移给仍 external-accepting 的 owner；handoff 是一次性尽力而为发送，失败只计入 metrics，不保留也不重试，正确性由内容派生的 occurrence id 幂等与 HRW 重算保证。
5. Task 在同一个绝对 lifecycle deadline 内 drain scheduled/ready queue、Running attempt、coordinator、child settlement 和一次 reducer。所有 terminal、cancel、panic、duplicate、stale attempt、handoff reject、TTL eviction 和 forced-drop 路径都以 RAII 精确归还 item 与 byte permit。drain 成功后关闭 internal gate；deadline 到达则先关闭 internal gate，再原子 cancel 尚未 terminal 的 graph、跳过未开始的 reduce、丢弃晚到 result，abort 并 join owned task。
6. Task barrier 完成后 Mailbox 才停止本机与远端业务路由并等待已经接纳的 tell 和 ask handler；随后按逆拓扑逐个执行 plugin drain。async service/work 在进入 dependency drain 前 finish 或 abort 后 join；blocking work 在 deadline 前等待，随后取消排队项并停止观察已运行 closure。
7. 全部 plugin node 完成 drain 后按逆拓扑执行 shutdown；Presence、Event 和 custom state 只在其 dependent 的 async work 结束后释放。已运行 blocking closure 捕获的 owned value 可以保留到该 closure 自行返回，不能依赖这些 shutdown hook。
8. PluginManager 清空 per-App state 后，`FabricKernel` 最后关闭 Fabric session、等待中的 ask/ack、成员和全部 owned task；失败与 plugin cleanup error 一起汇总为 shutdown error。

Presence 的 drain 与 shutdown 各取 `min(lifecycle 剩余预算, 1s)`：即使对端持续 Busy，Presence 也不能吃掉 12 秒全局退出预算。它在该窗口内流式发布本机 Evict，不按 uid 排序，也不缓存全部编码 payload；每 256 项检查 deadline 并让出 executor，随后以 AckBatch 确认最终 Empty snapshot。这样退出内存峰值只包含 canonical route 的 O(1) `Bytes` key snapshot 和单个编码 frame，不再额外复制全部 uid payload。Presence 的 Put/Evict/Sync 是集群状态同步而不是新工作：admission 已关闭或 Mailbox 已 drain 的进程仍在 reader 内同步应用它们，因此多个进程同时收到 SIGTERM 时，对端的最终 Empty snapshot 仍能取得 Ack，退出不会因为对端也在退出而报错。

standalone `PresenceRuntime::new` 的 shutdown 等待自有 reconcile task。调用方取消等待时，runtime 请求 abort 并保留 JoinHandle；后续 shutdown 必须等待实际析构，并发 shutdown 不得因另一个调用方持有 handle 而提前报告成功。显式退出窗口包含 shutdown 所有权和 lifecycle 锁的等待，超时返回 `PresenceShutdownError::Timeout`。超大窗口按 Tokio duration timer 的远期 deadline 执行清理，不在关闭前因时间加法 panic。managed runtime 的任务仍由其注册者等待，默认 assembly 使用 PluginManager 的 managed task ownership。

最终 Empty snapshot 对各目标独立尝试，一个对端的永久拒绝不能取消其他对端仍在期限内的发送和 Busy 重试。全部目标共用原 deadline，尝试结束后再返回错误；单个错误保留原类型，多个错误使用 `PresenceShutdownError::Multiple`。Ack 只确认待清扫状态接纳，远端旧路由的删除仍遵守 Presence reconcile 的分批清扫合同。

TCP session 缺失产生的 `PeerDead` 和等待 Ack 时断线产生的 `Interrupted` 不代表 membership 已判死，也不代表远端路由已清理。最终 Empty 在原 deadline 内以相同 generation/revision 重试这两种错误；期限内未取得 Ack 就报告失败，不标记 drain 完成。调用方可在连接恢复后再次 drain 或 shutdown。对端在关闭 session 之前发过 `Departing` 时不适用这条：它已经自己清理完毕，最终 Empty 不把它列为目标，也不因为它的 `PeerDead` 重试或报错。整批 SIGTERM 因此不再让每个进程各自撞满一遍重试预算。

显式 `Running::shutdown()` 和 `App::run()` 是可等待、可报告错误的完整退出合同。`Running` 在 Tokio runtime 内被 Drop 时会启动同一 async shutdown；cleanup future 被 cancel 或 runtime 正在销毁时转入逆拓扑同步 emergency stop。Tokio runtime 外 Drop 直接关闭 admission、abort async task、标记排队 blocking task 取消、关闭 Transport/Fabric 并释放 App state；已经运行的 blocking closure 仍自行完成。该路径无法等待 hook 或返回聚合错误。因此服务进程和测试不得用隐式 Drop 代替显式退出。

启动中任何配置、listener 或 route 错误都执行资源清理并释放单 App slot。EC2 systemd、Docker Compose 和 Kubernetes 示例提供 20 秒进程终止窗口。部署层必须先从 readiness 流量池移除进程，再发送终止信号。

## 14. 可观测性

`/metrics` 始终输出核心 Prometheus series：

- Runtime：`kxed_ready`、`kxed_connections`、`kxed_http_requests_in_flight`、`kxed_http_request_limit`、`kxed_http_request_admission_reject_total{reason}`、`kxed_http_operations_in_flight`、`kxed_http_operations_limit`、`kxed_http_operations_admission_reject_total{reason}`、`kxed_handler_panic_total`、`kxed_connection_admission_reject_total{protocol,reason}`。
- Fabric：tell ok/busy/reject、ask ok/timeout/inflight、ack inflight、session、live node、per-peer credit、inbound drop、`kxed_fabric_handshake_reject_total`、`kxed_fabric_auth_reject_total`、`kxed_fabric_gossip_auth_reject_total`、`kxed_fabric_foreign_settle_total`、`kxed_fabric_peak_live_nodes`、`kxed_fabric_over_capacity` 和 `kxed_fabric_placement_quorum_undersized`。
- Task：`kxed_task_ready_items`、`kxed_task_ready_bytes`、`kxed_task_scheduled_items`、`kxed_task_scheduled_bytes`、`kxed_task_running`、`kxed_task_roots`、`kxed_task_children`、`kxed_task_results_items`、`kxed_task_results_bytes`、`kxed_task_result_reserved_bytes`、`kxed_task_started_total{mode,trigger}`、`kxed_task_terminal_total{mode,status}`、`kxed_task_reject_total{scope,reason}`、`kxed_task_attempt_total{outcome}`、`kxed_task_settlement_ignored_total{reason}`、`kxed_task_route_total{scope}`、`kxed_task_cancel_total{outcome}`、`kxed_task_result_read_total{outcome}`、`kxed_task_cron_schedules`、`kxed_task_cron_occurrences`、`kxed_task_cron_occurrence_total{outcome}`、`kxed_task_cron_migration_total`、`kxed_task_cron_cancel_total{outcome}`、`kxed_task_cron_fence_total{outcome}`、`kxed_task_cron_tombstone_evicted_total{state}`、`kxed_task_remote_execute_total{outcome}` 和 `kxed_task_duration_seconds`。
- Presence：uid 数、远端 connection push reject 和 `kxed_connection_wire_drop_total`。
- Resident 与放置：`kxed_resident_active`、`kxed_resident_instances_limit`、`kxed_resident_activate_total{outcome}`、`kxed_resident_activate_reject_total{reason}`、`kxed_resident_deactivate_total{reason}`、`kxed_resident_deactivate_forced_total`、`kxed_resident_deactivate_panic_total`、`kxed_resident_call_total{outcome}`、`kxed_resident_call_from_event_total`、`kxed_resident_mailbox_reject_total{reason}`、`kxed_resident_mailbox_dropped_total`、`kxed_resident_notify_forwarded_total`、`kxed_resident_notify_dropped_total{reason}`、`kxed_resident_superseded_total`、`kxed_resident_redirect_total`、`kxed_resident_release_total{outcome}`、`kxed_resident_tick_total`、`kxed_resident_tick_error_total`、`kxed_resident_call_retried_total`、`kxed_placement_epoch`、`kxed_placement_candidates`、`kxed_placement_degraded`、`kxed_placement_degraded_reason{reason}`、`kxed_placement_quorum_agreeing`、`kxed_placement_quorum_required`、`kxed_placement_lease_expired_total`、`kxed_placement_lease_teardown_total`、`kxed_placement_left_at_evicted_total`、`kxed_placement_fence_skew_total`、`kxed_placement_fence_skew_max_seconds`、`kxed_placement_primed`、`kxed_placement_unstable_identity`、`kxed_placement_readiness` 和 `kxed_placement_claim_total{outcome}`。
- Fan-out：Event drop、Event inflight bytes、Event admission/decode reject、Event panic、`kxed_event_wire_reject_total`、`kxed_event_version_mismatch_total{identity}`、UDP drop、UDP binding 数与 admission reject、topic membership、topic admission reject、topic partial busy 和 `kxed_topic_wire_drop_total`。
- Livecell（只在启用 `livecell` feature 时输出）：`kxed_livecell_locate_total{result}`、`kxed_livecell_forward_total{op,outcome}`、`kxed_livecell_relay_total{target,outcome}` 和 `kxed_livecell_remount_total{outcome}`。

`metrics_renderer` 或 `metrics_text` 的输出追加到核心文本，不替换核心指标。facade 重导出的 `metrics` 宏不自动把任意业务 recorder 连接到该 endpoint；应用需要把自己的 recorder render function 传给 `metrics_renderer`。

Plugin kernel 另输出 `kxed_lifecycle_phase`、`kxed_plugin_ready{plugin}` 和 `kxed_plugin_failure_total{plugin}`。Redis、SeaORM 等依赖探测失败会把对应 plugin health 置为 not ready，并使全局 readiness fail closed；恢复探测可以重新置 ready，但 shutdown 期间不会重新开放 admission。

运行时日志记录 lifecycle、peer、kind、目标类别和错误，不记录 Fabric payload。Fabric Session 的 reader、writer 或 consumer panic、以及未关闭时意外返回，会先物理关闭该 Session、清除匹配 route、触发重连，并进入有界 Fabric task failure history，使 readiness fail closed。该日志只记录 peer、稳定 task 名和 task id，不渲染 panic message。框架生成的 WebSocket、TCP 和 UDP handler、writer、framer 与 child-task 事件只记录稳定的 `category`、`status`、`handler`、`protocol` 和 `lifecycle` 字段，不渲染 `AppErr` message、panic message、payload、body 或 uid 原值。Task handler、mapper 或 reducer panic 记录 ERROR，并包含 mode、numeric kind、TaskId 和完整 Rust type identity，不包含 Task payload、result 或 body。应用 handler 自己负责业务日志脱敏。

[`deploy/observability/prometheus-rules.yaml`](../deploy/observability/prometheus-rules.yaml) 提供 readiness、live-node decline、session mismatch、节点数超上限、静默 session 回收、dial 失败、Busy ratio、inbound drop、Presence 收敛期扇出、panic、Livecell 转发失败、foreign settle、gossip 认证拒绝、quorum 欠配、放置面不可用、放置面 degraded、放置面从未 primed、fence 时钟回拨、Resident 调用重试比、接管握手背压比、Resident tick 失败比与跨进程 Event 版本不匹配共二十二条告警。公网 NGINX、Caddy、Gateway API 与 Ingress 示例不暴露 `/metrics`；EC2 从 localhost 抓取，Kubernetes 从集群内直接抓取每个 Pod。

## 15. 安全和部署示例

Fabric TCP 和 gossip UDP 没有 mTLS，握手后的数据帧也没有加密与完整性保护。配置 `fabric.psk` 后握手取得连接绑定的双向 MAC 质询，每个被解析的 gossip kv 也带 keyed MAC，因此 PSK 提供的是端点准入而不是通道安全。两个端口无论是否配置 PSK 都必须只存在于可信私网，并由 Security Group、NetworkPolicy 或等价控制限制到同一应用执行面。把 7900/tcp 或 7901/udp 暴露到公网是部署 blocker。PSK 的具体安全属性、边界与轮换流程见 [`SECURITY.md`](../SECURITY.md) 与 [`FABRIC-TRANSPORT.md`](FABRIC-TRANSPORT.md)。

官方 security、auth、authz 与 session plugin 提供 HTTP 请求级的 body/CORS/rate/header、JWT identity、Casbin policy 和 session 集成。它们不代替 TLS termination、secret manager、业务 TCP/UDP 身份、应用输入校验或租户数据隔离。kxed 的有界 queue 和 frame limit 是资源边界，不代替业务认证授权。

仓库提供与 `examples/full-backend` 配套的可运行部署示例：

- [`deploy/ec2`](../deploy/ec2/README.md)：systemd、NGINX、stock Caddy、EC2 private advertise、HTTP/WS/TCP/UDP 暴露策略。
- [`deploy/compose`](../deploy/compose/README.md)：N=1、NGINX、stock Caddy、public/background split 和 PostgreSQL/Redis full stack。
- [`deploy/k8s`](../deploy/k8s/README.md)：Kustomize app/split、Gateway API HTTPRoute/TCPRoute/UDPRoute、Ingress 加 L4 LoadBalancer Service。
- [`deploy/observability`](../deploy/observability/README.md)：Prometheus scrape 边界和告警规则。

这些文件演示 image digest 固定、私网 metrics、入口隔离、split 到 N=1 的两阶段切换、EC2 checksum、`LimitNOFILE`、SIGTERM 和 20 秒退出窗口。它们是可复制的配置示例，不是 framework runtime 验收，也不是对任意云账号、网络策略、证书、控制器版本或生产容量的认证；采用者必须按自己的环境完成安全和容量验证。仓库维护者若执行 Kubernetes runtime 或 server-side dry-run，只能在本机现有 OrbStack 集群上显式使用 `--context orbstack`，不得访问、切换或修改其他集群。

回到 N=1 不依赖核心 feature flag。Kubernetes 使用一个默认 capability 的 `app` replica 并清空 `fabric.seeds`；EC2 只保留一个默认 `app` 实例、停止其他 peer 并清空 seeds。滚动替换和退出期间内存 Task、timer、coordinator、Cron Seen 与 result 仍可能丢失，要求保证的业务必须在发布前使用 durable outbox、ledger 和幂等键。完整操作清单见对应部署 README。

## 16. 完成和验收

产品完成必须同时满足：

- 每个代码文件最多 350 个物理行，每个连续 line comment 或 block comment 最多 3 行；`cargo xtask code-shape` 扫描全仓并拒绝 scope 参数；超限实现按职责拆分，长说明写入 Markdown。
- 根 workspace 的 fmt、strict Clippy、tests 和 rustdoc 全部 PASS。
- 所有 product library crate 能生成 distributable crate tarball；仓库外分别运行只声明 `kxed = "=0.1.0"` 的默认 assembly consumer，以及直接声明 `kxed-core` 与官方 Plugin package 的开放组合 consumer。
- 五个非 Livecell `examples/*` 应用能够在根 workspace 构建；hello 完成真实 HTTP 启动和 signal 退出，full-backend 完成全部公开协议、三种 TaskMode、四种 Trigger 和 push，custom framer 验证 partial/multiple frame，plugin lifecycle 覆盖 custom dependency、typed state、managed service/work task、测试 harness 和逆序退出，plugin-stack 覆盖直接 package 与 facade re-export 两种官方 Plugin 组合、HTTP pipeline、cache、Redis 与 ORM state，并验证缺失外部 resource secret 时 fail closed。example 构建或静态 QA 不替代真实进程运行门禁。
- package 门禁从实际 `.crate` artifact 在仓库外编译并运行两类 consumer：只使用默认 `kxed` 组装的普通 backend，以及直接依赖 `kxed-core` 与官方 `kxed-plugin-*` package 的开放组合。两类测试都断言运行行为，不检查源码文本，也不动态生成虚构 consumer source。
- HTTP、WebSocket、TCP、UDP、Task、Event、Presence、process capability、配置拒绝、过载和 shutdown 有功能测试；Task 测试覆盖typed submit/lookup、`TaskHandle<T> -> Arc<TaskOutcome<T>>`、`Lost`、`ResultReadError::ResultExpired`、TaskOptions/retry/idempotency/linked cancellation、过去At与非法After(0)、UTC Cron normalization、schedule/occurrence cardinality、execution/scheduling独立组合、固定计数MapReport、mixed-outcome streaming reduce、result预留、stale/duplicate settlement、late result、双admission gate和全部permit release；`cargo xtask task-cluster-smoke` 用两个真实 OS 进程证明非 coordinator 的 lookup/status/result/cancel、owner SIGKILL 后只回 `OwnerUnavailable`/`NotFound` 不伪造终态，以及 Cron 跨进程取消确认后旧调度不复活。
- Livecell 的 `examples/livecell-foundation`、`examples/livecell-custom-field` 与 `examples/livecell-cluster` 能在根 workspace 构建；`plugins/livecell/engine` 的 browser bundle 由 `vp check`、`vp test`、`vp run bundle` 重跑后与仓库内 `assets/` 逐字节一致；`cargo xtask livecell-cluster-smoke` 用两个真实 OS 进程证明 Pinned 归址转发、owner SIGKILL 后带 `event_id` 的 remount 信号、带 store 快照的真实重挂与同 `event_id` 重放幂等。
- release Fabric gates 和 N>=10 真实 OS 进程编排达到 [`BENCH.md`](BENCH.md) 的门槛。
- deployment examples 具备独立静态 QA，覆盖 Compose topology、EC2 proxy、Kustomize render、入口隔离、两阶段 rollback 和 image 引用；该 QA 只证明示例自洽，不计作 framework 行为或生产环境验收。
- 根 `Cargo.lock` 使用 `cargo audit --ignore RUSTSEC-2026-0235` 后不得存在其他 vulnerability；同时 `cargo tree --workspace --all-features --target all -i rkyv@0.7.46` 必须证明被 ignore 的 package 没有 active path。出现 active path 时 ignore 立即失效并阻止交付；package 从 lockfile 消失时删除 ignore。完整依据见 [`SECURITY.md`](../SECURITY.md)。
- [`DESIGN.md`](DESIGN.md)、[`MODEL.md`](MODEL.md)、[`BENCH.md`](BENCH.md) 和 [`LAYOUT.md`](LAYOUT.md) 与本规格、当前代码和运行命令一致。

顶层 `benchmark/` 直接链接当前产品实现，属于根 workspace 并共享根 `Cargo.lock`。仓库不保留已被替代的 transport prototype 或第二份依赖图。
