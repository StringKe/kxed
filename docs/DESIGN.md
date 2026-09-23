# kxed 实现设计

## 1. 设计目标

kxed 把普通 Rust backend 的协议、后台工作和进程内生命周期放进一个 Tokio runtime。facade crate `kxed` 提供私有默认 assembly 并自动安装框架必需能力；直接依赖能力 crate、官方 plugin crate 或第三方 plugin 的应用仍使用同一组 contract，并可按自己的边界组合，不强制依赖 facade。

核心边界：

- HTTP、WebSocket、业务 TCP 和业务 UDP 是开发者协议表面。
- Task、result dispatch 和 Event 是三种不同工作语义；Task 内部只有三种 mode 和四种 trigger。
- Presence、push 和 broadcast 解决连接位置与通知，不成为用户数据库。
- Fabric 只在运行时内部提供本机 mailbox、成员、节点 session、背压和等待结果。
- Typed config 派生内部 process capabilities，只裁剪同一 binary 的运行组件。
- 所有 queue、slot、frame 和退出等待有明确上限。

应用模型：

```text
business crate -> kxed default assembly -> capability crates
custom assembly or plugin -> kxed-core contracts -> selected capability crates
client -> public listener -> local handler
local handler -> local response
local handler -> Task, result dispatch, Event, push or broadcast
explicit cross-process operation -> private Fabric
```

## 2. Workspace 和依赖方向

根 Cargo workspace 是产品 workspace：

| Crate | 所有权 |
|---|---|
| `kxed-core` | Config Repository、plugin SPI、request pipeline、health、lifecycle、`AppCtx`/`AppErr` handler 合同、`Ws`/`WsRoutes`/`ConnectionSink` WebSocket 合同与测试 harness |
| `kxed` | facade、App、Router、协议上下文、运行时组合、prelude |
| `kxed-macros` | `#[local]`、`#[task]`、`#[dispatch]`、`#[event]`、`#[on]`、`#[resident]` |
| `kxed-event` | typed Event registry、bounded fan-out 和 subscriber lifecycle |
| `kxed-presence` | uid、连接、UDP 地址和本机 fan-out |
| `kxed-resident` | Resident 声明 registry、actor、HRW 放置视图、租约、接管门控和 wire |
| `kxed-task` | Task declaration、queue、timer、Cron owner、Map coordinator、result ledger 和 drain |
| `kxed-fabric` | 本机 mailbox、成员、session、codec、credit、ask/ack |
| `kxed-bench` | 当前产品的 release 性能和多进程门禁 |
| `kxed-smoke` | facade 运行时 smoke 与 HTTP 对照 |

所有 product crate 都是可独立依赖的 package。普通 examples 可以选择 `kxed` 简化 manifest；`plugin-stack` 和 package consumer 还证明应用能直接组合官方 plugin，第三方 plugin 只依赖 `kxed-core` 即可实现 contract。顶层 `benchmark/` 直接链接所测能力 crate，属于根 workspace 并共享根 `Cargo.lock`。

官方 `kxed-plugin-*` package 与 SDUI framework 的 `kxed-livecell`、`kxed-livecell-sdui` 都在 `plugins/` 下，不在上表的框架内核里。它们只前向依赖 `kxed-core`、成熟生态库和其他官方 plugin，绝不反向依赖 `kxed` 或 `kxed-fabric`；`kxed-livecell` 与 `kxed-livecell-sdui` 连 `kxed-core` 都不依赖，接进 kxed 进程由官方 integration plugin `kxed-plugin-livecell` 负责。

完整目录所有权见 [`LAYOUT.md`](LAYOUT.md)。

## 3. Facade 和 prelude

facade 是便利面，公开：

- `App`、`Running`、`Router`、`AxumRouter`。
- `AppCtx`、`ConnCtx`、`Ws`、`WsFrame`、`Tcp`、`TcpFramer`、`LengthPrefixTcpFramer`、`Datagram`、`UdpCtx`、`JobCtx`。
- `TaskContext`、`TaskMode`、`InstanceTrigger`、`CronSchedule`、`TaskId`、`TaskHandle`、`TaskStatus`、`TaskOutcome`、`TaskAffinity`、`MapReport`、`Event` 及宏生成所需 registration 类型。
- `Resident`、`ResidentRef`、`ResidentCtx`、`ResidentId`、`ResidentCallError`、`DeactivateReason` 及 `#[resident]` 声明所需类型。
- `AppErr`、`TaskFailure`、`ResultReadError`、`Reject`、`Uid`、opaque `RuntimeConfig`。
- `ConfigLoader`、`ConfigRepository`、`ConfigSection`、`SecretString`、`Identity` 和 `RequestContext`。
- `plugin` module 中的 `Plugin`、阶段 context、typed `AppState`、typed plugin capability、`PluginHealth` 和 `PluginError`。
- `MAX_TCP_PAYLOAD`、`MAX_UDP_PAYLOAD`。
- `axum`、`tokio`、`serde`、`serde_json`、`tower_http`、`metrics`、`Bytes` 和 `BytesMut` 的 facade re-export。

`kxed::prelude` 只导出业务常用表面，包括 axum extractor、routing function、`TaskContext`、`JobCtx`、`InstanceTrigger` 和 `CronSchedule`。`JobCtx` 是进程内 push/broadcast 定位器，不是 Task handler 上下文。它明确不导出 `NodeId`、`Dest`、`Envelope`、`tell`、`ask` 或 steal API。`kxed::Result` 也不进入 prelude，避免覆盖标准 Result。

`kxed::plugin` 与 `kxed::plugins::*` 分别 re-export `kxed-core` contract 和官方 `kxed-plugin-*` 类型，不创建新类型。应用可以改用原 package path；Cargo package 门禁同时编译并运行 facade consumer 与 direct plugin consumer，禁止把依赖拓扑当成产品限制。

`RuntimeConfig` 是 facade-owned wrapper，内部 `FabricConfig` 和全部字段保持 crate private。公开构造包含 `load()`、`from_repository(repository)` 与 `ephemeral()`；`App::runtime_config` 消费该 opaque value。生产地址、advertise、seed、cluster identity 和 process capabilities 从统一 Config Repository 读取，应用无法取得 NodeId、generation 或 Fabric handle。不存在 public 节点职责 enum。

### 3.1 Router

`Router` 持有一个 axum Router、一组 WebSocket route 和启动错误：

- `route`、`get`、`post` 直接映射 axum routing。
- `from_axum` 与 `into_axum` 允许完整接入已有 Router。
- `map_axum` 支持 layer 等任意 `AxumRouter -> AxumRouter` 变换。
- `merge_axum`、`nest_axum` 和 `fallback` 保留 axum 组合能力。
- `ws` 保存路径和 typed handler，在启动时挂到共享或独立 listener。

`/healthz`、`/readyz` 和 `/metrics` 的全部 method 与 method fallback 都是保留路由。直接通过 kxed Router 注册时记录启动错误；opaque axum Router 在公开连接开启或关闭时都先与占满全部 method 和 fallback 的一次性 guard graph 合并校验，随后才组装实际 operations 与业务 graph。route、merge、nest 或 fallback 的任何 exact-path 占用都由 axum collision 变成 `AppErr`。失败先逆序清理 plugin，再关闭 Fabric 和已绑定资源，最后释放全局 App slot。

### 3.2 App 单实例

进程内使用 Tokio owned mutex 保证同时只有一个 active App。active runtime 存为 `Weak<Runtime>`，供宏生成的 Task/Event 和 `JobCtx::current()` 定位当前 runtime；startup、replacement 和 shutdown 用 generation 更新全局 weak slot，每个 executor thread 按 generation 缓存 Weak。稳定生命周期内的 submit/emit 热路径只做 thread-local Weak clone、Arc upgrade 和 operational atomic check，不争用 process-global RwLock；slot 不持强引用，shutdown 后清空，下一次测试或嵌入启动可以复用进程。HTTP `AppCtx` 始终从 request extension 取得自己的 Runtime，不读取该 slot。

`App::start()` 返回实际绑定地址，支持端口 0 测试。`App::run()` 只是 `start -> wait SIGINT/SIGTERM -> shutdown` 的便利入口。

### 3.3 Plugin 组合内核

`App::plugin(value)` 注册一个静态链接的应用 plugin，`App::plugins(registry)` 追加一个可复用 collection。Plugin 不是动态库、源码扫描、CLI package 或 inventory 自动发现项；它是同一个 binary 内由 Rust concrete type 标识的生命周期模块。一个 App 内每个 concrete type 只能注册一次，需要多个实例时由应用定义不同 newtype。

```rust
pub trait Plugin: Send + 'static {
    fn dependencies(&self, deps: &mut PluginDependencies) {}
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult { Ok(()) }
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a>;
    fn ready<'a>(&'a mut self, ctx: PluginReady) -> PluginFuture<'a>;
    fn begin_drain<'a>(&'a mut self, ctx: PluginDrain) -> PluginFuture<'a>;
    fn drain<'a>(&'a mut self, ctx: PluginDrain) -> PluginFuture<'a>;
    fn shutdown<'a>(&'a mut self, ctx: PluginShutdown) -> PluginFuture<'a>;
}
```

五个 async hook 有空的 `Ok(())` 默认实现。`dependencies` 通过 `require::<P>()` 声明 concrete 依赖，通过 `require_capability::<C>()` 与 `provide_capability::<C>()` 声明 typed Plugin capability dependency，通过 `after::<P>()` 声明可选顺序。强依赖不存在、capability 缺 provider 或有重复 provider都会阻止启动；顺序约束只在目标已注册时形成边。registry 用 `TypeId` 和完整 `type_name` 生成不可伪造的 `PluginId`。Manager 在执行任何 hook 前做稳定拓扑排序，并拒绝 duplicate、missing dependency 和包含完整路径的 dependency cycle。进程执行能力只控制私有 assembly 内已注册能力的 admission 与 Transport，不进入 PluginManager、custom Plugin 或应用 API。

`PluginManager` 和 `PluginRegistry` 是 `kxed-core` 正式 public SPI。替代 assembly 用 `PluginRegistry::extend` 合并 collection，用 `PluginManager::provide` 在 build 前注入 host-owned typed state，再通过 `register_all/boot/shutdown` 取得同一 lifecycle。自定义 HTTP host 以 `PublicHttpGraphs::new` 提供 Router，在 host Plugin 的 ready 阶段 seal pipeline，随后通过 `SealedHttpPipeline::apply` 与 `into_parts` 取得最终 HTTP/WebSocket graph；request 热路径不再访问 manager。

`PluginBuild` 只做同步配置校验和 state 声明。`PluginStart` 获取异步资源，并可通过 `provide<T>()` 发布 per-App typed state。其他 plugin 和 handler 只拿到 `Arc<T>`；相同 state type 由两个 plugin 提供会阻止启动。Start/Ready context 由 manager 发放 phase lease，hook 返回、失败、panic 或 cancel 时原子失效；保存或 clone context 不能在 phase 外 provide 或 spawn。

`PluginStart::spawn` 和 `PluginReady::spawn` 登记长期 service task；future 在全图 service activation 前不被 poll。manager 打开 Services 后对每个 future 做一次受控 poll，Pending 表示 armed 并暂停到 Active，正常退出、panic 或 `Err` 直接 rollback；只有全部 armed 且 health recheck 成功才依次发布 Active 和 admission。Runtime 与 Transport supervisor 在首次 poll 先检查现有 owned-task failure/exit，再进入 50ms monitor sleep，因此启动期已经发生的失败不会用一个盲 Pending 穿过屏障；首次检查后发生的异步故障按实时 health 关闭 admission。`PluginStart::tasks()` 返回可保存的 `PluginTasks` scope，供 active service 动态登记有限 work task；work 只在 global activation Active 且 health 通过时接纳，接纳后进入 owned registry 并参与 drain，其他阶段明确拒绝。每个 plugin 同时最多拥有 1024 个 managed task，name 最多 256 bytes。lifecycle `spawn` 与 `PluginTasks::spawn` 要求协作式 async future，每次 poll 有界且不执行 blocking I/O；每个 future 对应一个 Tokio task 和一个 owned `JoinHandle`，不额外创建 monitor task。work 正常完成不降 readiness，panic 或 infrastructure `Err` 会失败。scope 在本 plugin drain 前关闭并拒绝晚到 task。async task 共享 `PluginStopToken`、实时 health 和 shutdown deadline；task 返回、startup report、owner JoinError 和 health 中每条保留消息都先在 UTF-8 边界截断至 1024 bytes。`TaskState.completed`、finish 期间的 owner JoinError 和最终 task error list 分别使用同一 64 条上限；组合最终 list 时先为 timeout 保留一槽，再按 completed、owner 顺序填充。finish deadline 到期时 manager abort 全部剩余 async handle 并继续 join，取消产生的 JoinError 不重复记为 task failure。`PluginHealth` 在 history 满后仍用独立 `AtomicU64` 饱和累计全部 task failure，因此 retained diagnostics 有界而总失败数不丢失。

service 完成首次受控 poll 后，等待 Active 的 select 优先读取 activation，再检查 stop。两者同时就绪且 activation 已经 Active 时，继续运行原 service future，由其关闭队列并排空已接纳工作；未提交 Active 的 rollback 仍可由 stop 结束等待。此顺序防止 ready 返回后立即 shutdown，把已经可接纳工作的 consumer 当成 staged task 丢弃。

`PluginTasks::spawn_blocking` 把短时同步 operation 提交到 process-scoped worker pool。pool 使用容量 1024 的 `sync_channel`，worker 数是 `available_parallelism` 并限制在 1..=32；提交使用 `try_send`，global queue 或所属 plugin 的 1024 项 managed task 配额满时同步失败。每个 entry 保存取消标记、完成 observation 和 result channel，不占 Tokio blocking pool。worker 执行前检查取消标记；panic 在 worker boundary 转成固定 `TaskFailed` 并更新 health。

已经开始的 Rust `FnOnce` 无法被抢占。blocking operation 必须自行限制输入、计算量和最长耗时，且不能依赖 App、Fabric 或 plugin shutdown hook 才能结束。manager 在共享 deadline 前等待 observation；deadline 到达后标记仍排队的 operation 取消，丢弃运行中 operation 的 observation，记录 timeout 并继续 cleanup。运行中的 closure 可以越过 App 和 Fabric shutdown，捕获的 owned value 保留到 closure 返回；process worker 是其最终 owner。这个例外不改变 async future 必须 abort 并 join 的合同。

应用 plugin state 只属于当前 App。`AppCtx::state<T>()` 和 `Running::state<T>()` 能读取它，shutdown 完成后 state map 被清空；没有 process-global state registry。默认 App 的 Plugin context 不暴露 Fabric、NodeId、tell、ask、steal 或选主；直接依赖 `kxed-fabric` 构建替代 runtime 是允许的独立 package 用法，不改变默认 handler API。

生命周期固定为：

```text
register -> resolve graph -> build -> start -> ready -> activate services -> admit
                       failure -> reverse begin_drain -> reverse quiesce+finish -> shutdown -> failed
active -> admission false -> reverse begin_drain -> reverse quiesce+finish -> shutdown -> stopped
```

`begin_drain` 与 `drain` 是两轮独立的逆拓扑遍历，整轮 `begin_drain` 返回之后才执行第一个 `drain`。`begin_drain` 的语义是「停止接纳，但已接纳的工作继续」：只关闭本 plugin 的入口，不等待、不释放资源。单轮 drain 把「停止接纳」和「收尾」绑在一起，一个 plugin 还在服务已接纳工作时它的下游可能已经关掉入口；两轮把这两件事分开。`begin_drain` 的本轮总预算是剩余时间的 25%，按本轮 plugin 数均分成单体上限并被总 deadline 夹住，卡死的 `begin_drain` 吃不掉 `drain` 的窗口；失败进入该 plugin 的 health 并汇总到退出错误，不跳过其余 hook。当前只有 `ResidentPlugin` 实现它（撤销 `resident_hosting`、拒绝新的冷激活与接管握手），新连接与新请求由更早的全局 draining 标志挡住。

build、start 和 ready 按依赖拓扑正序执行。全部 ready 成功后 manager 先打开 Services，等待所有 service 首次受控 poll 并再次检查全局 health，最后才打开 Active 和 admission。退出时先关闭 admission，再对每个节点按逆拓扑执行 `close task scope -> drain hook -> finish task observation`；dependent 的 async task 完成或 abort 后 join，blocking task 则等待到共享 deadline、取消排队项并停止观察已经运行的 closure，随后才进入 dependency 的 drain。全部节点完成 drain 后再按逆拓扑 shutdown 释放 manager 持有的 state；运行中 blocking closure 捕获的 owned value 可以延长自身资源寿命。没有依赖边的节点保持注册顺序。start、ready 或 service startup barrier 失败时，当前 plugin 和所有已启动 plugin 都进入同一路 rollback；一个 hook 失败不阻止其他 plugin 释放资源，最终错误保留 primary failure 和全部 cleanup failure。shutdown 幂等，`PluginDrain::deadline/remaining` 与 `PluginShutdown::deadline/remaining` 来自同一个 manager deadline，不能按 plugin 或 task 串行叠加超时。两个 context 另外暴露 `total_budget()`（等于 `shutdown_timeout`）与 `slice(fraction, floor)`（`total_budget() * fraction`，不小于 `floor`，不超过 `remaining()`，`fraction` 为负、`NaN` 或过大时按 `floor` 与 `remaining()` 夹住）。需要「主体收尾加一段兜底 grace」的 cleanup 从这里派生子预算：`ResidentPlugin` 的停用屏障用 `deactivate_timeout + slice(0.1, 250ms)`，`PresencePlugin` 的 drain 与 shutdown 各取 `min(remaining(), 1s)`。下游不再写死常量，`shutdown_timeout` 调小时子预算随之缩小。即使 deadline 已耗尽，bounded hook 也先创建并 biased poll 一次；同步 cleanup 可以完成，返回 Pending 才被取消并形成 timeout error，所以不会因前序 hook 耗尽时间而完全跳过其余 hook body。

shutdown 和 rollback 共用 `cleanup_deadline`：可表示的窗口使用 `Instant::checked_add`，溢出时取 Tokio duration timer 的远期 deadline。两条路径不会在 begin_shutdown 后因时间加法 panic 而跳过实际 cleanup。context 的总预算保留原值，剩余预算按实际 deadline 计算；slice 使用与当前标准库 mul_f32 一致的 f64 计算精度和 fallible Duration 转换，浮点舍入溢出时回退到整数总预算，再被 remaining 夹住，不放大实际退出窗口。

TaskGroup 等待 cleanup 时继续持有完整的 `OwnedTask`，等待集合只借用 handle。cleanup future 被取消后，请求 abort，并把尚未完成的 handle 放回已关闭的 registry；恢复 shutdown 时仍能等待真实结束。关闭后的 scope 不接纳新任务。

activation、admission 和 operational 是三个独立状态。activation 先控制 staged service 首次执行，通过 startup barrier 后再允许 dynamic work；admission 组合 lifecycle、health、listener、Fabric 和成员上限，控制所有新入站与 peer eligibility；operational 只在资源实际 shutdown 时关闭，使已接纳工作和 drain hook 可以继续调用尚未退出的 dependency。动态 health failure 关闭 admission，但不伪造 lifecycle stop，也不取消其他健康 service。

`App::new()` 绑定 facade 私有默认 assembly。它始终注册 `PresencePlugin`、`EventPlugin`、`ResidentPlugin`、唯一的 `TaskPlugin`、`RuntimeViewPlugin`、`MailboxPlugin` 和 `TransportPlugin`；`routes`、`events` 和 bind API 是这些实例的配置表面，不创建旁路。typed config 只开关公开 listener、Task execution 与 Cron scheduling admission，不改变 plugin identity。独立 assembly 可直接注册同一个 `kxed_task::TaskPlugin`，plugin contract 不以 facade 为前提。

Fabric 不在默认集合内。`FabricKernel` 在任何 plugin hook 之前 boot，只把 crate-private `FabricState` 提供给 built-in plugin；它没有 `PluginId`、health row 或 graph node。正常 shutdown、startup rollback、Tokio 内 Drop 和 runtime 外 emergency Drop 都由 `RuntimeOwner` 保证 `PluginManager -> FabricKernel` 的释放顺序。

### 3.4 HTTP request pipeline

`kxed-core` 的 `HttpPipelineRegistry` 让 plugin 在 start/ready 阶段提交一次性 Router transform。stage 顺序固定为：

```text
Security -> Session -> Authentication -> Authorization -> ApplicationHooks
```

前四个 stage 是 singleton，第二个 provider 直接形成启动错误。`ApplicationHooks` 允许多个 plugin，但同一 plugin 只能注册一次。registration 保存 graph rank，seal 时按 stage 与 rank 排序，随后构建主 HTTP Router 和可选独立 WebSocket Router。Transport ready 后 registry 永久 sealed；request 热路径只经过生成的 Axum/Tower graph，不查 plugin registry，不取得 pipeline mutex。

框架最外层 request guard 分配短期 request id，创建 `RequestContext`，并在 response、error 或 cancellation 时释放连接计数。`RequestContext` 内部是一个 `Arc`，共享 started time、可选 deadline、CancellationToken、AppState 与 `OnceLock<Arc<Identity>>`。Identity subject、tenant、scheme 和 metadata 有固定数量与字节限制；clone 复用 Arc allocation。`AppCtx` 与官方 HTTP plugin 从 request extension 取得同一个 context，不使用当前进程的 global runtime slot。

官方 plugin 都实现 `kxed-core` contract，并同时通过独立 `kxed-plugin-*` package 和 facade feature 公开；两种路径都显式使用 `App::plugin(...)`：

| Plugin | 底层 library | graph/state 设计 |
|---|---|---|
| `SecurityPlugin` | tower-http、tower-governor | 在显式注册它的每个进程执行 lifecycle；transform 只作用 public HTTP/WebSocket graph；启动期编译 body、timeout、CORS、header 与 bounded rate key policy；forwarded header 总解析量最多 2048 bytes |
| `SessionPlugin` | Tower Sessions | memory/custom store 直接 layer；Redis variant 需要 `RedisCapability` 并共享同一个 Fred pool |
| `AuthPlugin` | jsonwebtoken、Argon2 | 启动期解析 JWT key/policy；请求只做最长 prefix 匹配与验证；password work 由 semaphore 加 `spawn_blocking` 限制 |
| `AuthorizationPlugin` | Casbin `CachedEnforcer` | 需要 `AuthCapability`；启动期编译 domain RBAC，读路径使用 cached enforcer；deny override、default deny 和 uppercase request action |
| `CachePlugin` | Moka | byte/entry 双维 weigher，`Arc<str>` key 与 `Arc<[u8]>` value；shutdown invalidate 后在剩余 deadline 内执行 pending cleanup |
| `RedisPlugin` | Fred | 8192-byte URL 与 typed parser、bounded command buffer、pool、startup/command/health timeout、reconnect；health task 归 PluginManager 所有 |
| `SeaOrmPlugin` | SeaORM | 8192-byte URL、pool timeout 与 lifecycle；关闭 request-acquire ping，周期 probe 负责 readiness，shutdown close connection |

Security、Auth 和 Authorization transform 同时覆盖 HTTP 与 WebSocket upgrade route。Security 默认不信任代理 header，并使用一个 process-global rate key；只有可信入口重写来源 header 后才启用 fixed-bucket forwarded policy，超出解析预算 fail closed。框架内置身份协议是 JWT Bearer，password verifier 是可注入的 state；内置授权协议是 Casbin domain RBAC。CSRF 和 OIDC 属于独立协议 Plugin 的边界，因此默认 API 和部署示例不宣称这两类流程。`CorsLayer` 覆盖 HTTP 与独立 WebSocket graph 只表示两处都会按 `cors.allow_origins` 决定要不要写 `Access-Control-Allow-Origin` 响应头；浏览器的 WebSocket 握手本就不走 CORS 预检，`CorsLayer` 不能阻止跨来源 upgrade 本身送达。默认防线是 session cookie 的 `SameSite=Strict`（跨站握手带不上 cookie）；把它放宽到 `lax`/`none` 的部署需要显式打开 `cors.enforce_websocket_origin`（默认 `false`），开启后要求 `cors.allow_origins` 非通配、非空，并在 `CorsLayer` 之前对带 `Upgrade: websocket` 的请求校验 `Origin`，不在白名单直接 403。

### 3.5 Config Repository

`ConfigLoader` 使用 `config-rs` 叠加 source，使用 `dotenvy` 解析 dotenv，使用 `secrecy` 承载 secret。优先级从低到高是 builder defaults、普通 TOML tree、environment TOML tree、`.env`、`.env.<environment>`、process `KXED__*`、builder overrides。默认 `root=.`、`config_dir=config`、`environment=local`；显式 builder 设置覆盖 selector 环境变量。TOML 文件的相对目录和 stem 组成 namespace。

`ConfigRepository` 构造后不可变。`ConfigSection::defaults()` 只为该 typed section 补默认值，不重排全局 source；`section<T>()` 的 warm path 通过 `RwLock` read guard 取得缓存的 `Arc<T>`，cold path 在 write guard 下只解析和验证一次。Plugin build/start/ready/drain/shutdown、`AppCtx` 与 `Running` 都读取同一个 Repository。错误只保留 sanitised source message，不 Debug secret value。

`server.public.enabled`、`tasks.execution.enabled` 和 `tasks.scheduling.enabled` 由 facade 私有 assembly 的完整 typed schema 转换为 internal capability bitset，并交给 Transport、Task runtime 和 Fabric。execution 与 scheduling 相互独立；前者拥有 Normal handler 和 Map child worker，后者拥有 At/After/Cron timer 与 Map/MapReduce coordinator，并可把 Normal 工作路由到 execution 进程。`tasks.*` 的 concurrency、ready、scheduled、results、idempotency、cron、map 字段组与 admission_timeout、control_timeout、remote_execute_timeout 配置由 `TaskPlugin` 的单一 schema owner 完整解析；Fabric config reader 只拥有 `fabric` namespace，不读取 framework Plugin 开关。这个 bitset 不进入 PluginManager，不是业务身份、custom Plugin API 或部署枚举。listener、pool、cookie、JWT、policy 和其他已注册 official plugin namespace 都通过同一个 Repository 解析，unknown field 在启动前 fail closed。没有 schema owner 读取的 namespace 保留为 raw config，不 fail-closed：`App::start()` 在全部 plugin boot 完成后（namespace 归属只在某个 `ConfigSection` 首次被读取时登记）用 `ConfigRepository::unclaimed_namespaces()` 枚举顶层 key 里未被任何 section 认领的 namespace，逐个写一条 `target: "kxed::config"` 的 warn；这条诊断只覆盖第一段拼错（例如 `KXED__SERVR__HTTP__BIND` 落进未知的 `servr` namespace、进程静默回退到默认值）这类完全无人读取的情形，不覆盖已知 namespace 内部的 unknown field（那条路径仍是 fail closed）。旧 flat environment name 直接报 legacy error，避免双配置源。

### 3.6 进程内状态的降级信号

`App::start()` 在 Fabric boot 之后、默认 assembly install 之前，向 plugin state 注入 framework-owned `ProcessTopology { clustered }`，值取 `FabricHandle::is_clustered()`。官方 plugin 据此判断自己的进程内 store 在当前部署下是不是降级语义，判据是可读状态而不是只写一条日志。

`CachePlugin` provide `CacheScope { clustered, acknowledged }`，`SessionPlugin` provide `SessionStoreScope { locality, clustered, acknowledged }`。`locality` 由构造入口决定而不是靠类型名字符串猜：`SessionPlugin::new()` 是 `ProcessLocal`，`SessionPlugin::redis()` 是 `Shared`，`SessionPlugin::with_store()` 是 `CallerDefined` 且框架不做判定。`is_degraded()` 在「clustered 且确定是进程内 store 且未被 `cache.allow_process_local_in_cluster` / `session.allow_process_local_in_cluster` 显式承认」时为真，start 时按同一判据写一条 warn。

两条出路的后果不同：换成全集群可读的 store 之后语义在任意进程上一致；打开开关只表示显式承认这是有意为之，行为不变，cache 的命中率仍按进程数摊薄、一个进程上的失效到不了其他进程，session 仍在请求落到另一个进程时返回空会话、并在进程重启时丢光该进程持有的会话。开关只关掉 warn 与 `is_degraded()`，不提供补偿。

## 4. 宏和 registration

所有类型 registration 使用 `inventory`，不生成文件，不扫描源码目录。

### 4.1 `#[task]`

`#[task]` 只接受 struct declaration，attribute grammar 固定如下；未知参数、重复参数、缺失必填参数和不适用于当前 mode 的参数都在编译期拒绝：

```rust
#[task(mode = "normal", output = Receipt, error = WorkError,
       max_input = 65536, max_result = 65536,
       kind = 6000, version = 1)]
struct Work { /* input */ }

#[task(mode = "map", child = Work, error = MapError,
       max_input = 65536, max_result = 4096)]
struct FanOut { /* input */ }

#[task(mode = "map_reduce", child = Work, output = Summary, error = ReduceError,
       max_input = 65536, max_result = 65536)]
struct Aggregate { /* input */ }
```

`mode`、`error`、`max_input` 和 `max_result` 必填；Normal 与 MapReduce 要求 `output`，Map 的 output 固定为 `MapReport`；Map 与 MapReduce 要求 `child` 且 child 必须是 `NormalTask`。`kind` 可选，`version` 省略时为 1。Cron expression 不是 attribute 参数：带字段 Task 无法由静态 declaration 构造实例，调用方必须把具体实例和独立 `CronSchedule` 交给 `schedule_cron`。

宏只生成 `TaskSpec`、registration bridge 和 typed convenience methods，不伪造业务 handler。用户按 mode 实现唯一公开执行 trait：Normal 实现 `NormalTask::run(self, TaskContext)`，Map 实现 `MapTask::map(self, MapContext<Child>)`，MapReduce 实现 `MapReduceTask::{map(&mut self, ...), reduce(&mut self, ...)}`。这些 trait 就是 handler ABI，不再引入同名 inherent handler 约定。

typed convenience methods 固定消费 `self`，显式接收 `&TaskService` 和 `TaskOptions`：`submit(self, service, options)`、`submit_at(self, service, at, options)`、`submit_after(self, service, after, options)` 与 `schedule_cron(self, service, schedule, options)`。它们只转发到唯一 `TaskService`，不读取 global/current runtime。

宏：

- 通过 `proc-macro-crate` 解析 Cargo.toml 中 facade 或 direct package 的实际依赖名，补充 serde Serialize/Deserialize derive；依赖 rename 不改变展开语义。
- 生成静态 identity、`TaskMode`、bounded registration bridge；实际 encode/decode 和 handler、mapper、reducer bridge仍由 `kxed-task` 的唯一 registry 生成。
- 生成调用唯一 `TaskService` 的 typed convenience method；`submit`、`submit_at` 和 `submit_after` 返回 `TaskHandle<R>`，`schedule_cron` 返回 `CronHandle<R>`。
- 提交 `TaskDeclaration { kind, identity, version, mode, register }` 到进程级 `Tasks` declaration set。安装时先注册全部 Normal，再注册 Map 和 MapReduce，因而不依赖链接顺序。

kind 0..=31 是框架保留区。未指定 kind 时按 `module_path::TypeName` 完整身份的 xxhash64 低 16 位生成，落入保留区时平移。Task 与 result dispatch 共用 kind 空间；保留 kind、duplicate identity、非法 mode、Cron declaration 冲突或不同 registration 的 kind collision 都在 `App::start()` 返回错误并释放 App slot，不 panic。错误包含完整 identity，并提示为碰撞 Task 指定非保留 kind。

宏不能创建第四种 mode 或第五种 trigger family member，也不能把 `CronSchedule` 塞入一次性 `InstanceTrigger`。Map 和 MapReduce 的 mapper 只能通过 `MapSink` 接纳 Normal child；Map 没有 reducer bridge，MapReduce 恰好有一个 ordered streaming reducer bridge。facade 与 direct package consumer 调用相同 registration cache 和 `TaskService`。

### 4.2 `#[event]` 和 `#[on]`

`#[event]` 为 struct 补充 serde，生成完整的 `Event::IDENTITY = module_path::TypeName`、客户端短名 `Event::KIND = TypeName`、`emit()` 和 postcard 到 JSON codec registration。`#[on(EventType)]` 接受一个 Event type path，以及恰好一个参数并返回 unit 的 async function；省略返回类型和显式 `-> ()` 都合法，fallible 或其他 non-unit 返回在宏展开时直接报错。宏按完整 identity 生成 bounded subscriber 调用桥，bridge 返回 `Handled` 或 `DecodeRejected` 的结构化内部 outcome，不丢弃业务返回值。

subscriber bridge 的完整 future 在 Tokio task-local Event handler scope 中 poll。`TaskService::submit` 在读取 Runtime、编码 payload 或选择节点前检查该 scope；命中时，宏生成的 submit convenience method 也经同一入口同步返回 `TaskSubmitError::ForbiddenOrigin`。这保持 `#[on]` 禁止接纳 Task 的硬边界，同时不在正常 Task 热路径分配额外 payload。

同一 Event 的客户端编码与服务端 emit 共享类型，但生命周期分开：

- server-side subscriber、跨节点 Event topic、inventory 和 builder 校验都以完整 identity 为键。
- 客户端 `ClientFrame::Event` 携带完整 identity 稳定派生的 128-bit codec id，WebSocket typed send 据此选择注册 codec；启动拒绝派生不一致或 codec collision。
- WebSocket JSON envelope 仍只输出短 `kind` 和 `body`，不暴露 Rust module path。
- TCP/UDP typed send 使用 postcard body。
- `emit` 只触发 server-side subscriber。

### 4.3 `#[dispatch]` 和 `#[local]`

`#[dispatch]` 只接受没有 receiver 的 async free function，参数 pattern 必须是 identifier。参数 tuple、成功值和错误必须支持 postcard 所需 serde；返回类型是 `Result<T, E>`，错误需要从 `AppErr` 转换。唯一 attribute 参数是可选的 `kind = <u16>`。

wire kind 与 `#[task]`、`#[resident]` 共用同一张 u16 表：省略 `kind` 时按 `module_path::name` 的 xxhash64 低 16 位派生，落进 `0..=31` 保留段时抬到 32 以上。三种声明的派生结果碰撞会在 `App::start()` fail closed，错误按声明种类给出对应补救文案；`#[dispatch]` 与 `#[task]` 一样可以显式指定非保留 kind，因为改函数名会连带改掉全部调用点。

宏保留一个本机实现并提交 `DispatchReg`。调用时先比较资格节点 queue depth：目标是本机就直接 await 本机函数，目标是远程就通过 Fabric ask，解码 Reply 后恢复原返回类型。

`#[local]` 是显式语义标记，不改变函数 ABI 或执行位置。所有宏拒绝未知 attribute 参数，不静默忽略拼写错误。

## 5. Runtime 和私有 assembly

`PluginManager` 是 `App` 唯一的运行时组合器。它持有 plugin registry、稳定依赖图、per-App typed state、每个 plugin 的 health 和 task group，以及当前生命周期 phase。`Runtime` 是 facade handler 使用的受限运行视图，只持有组合后的内部 capability、连接表、停止信号、metrics renderer 和 `AppState`；它不再负责手写一套与 PluginManager 平行的启动或退出顺序。

`FabricKernel` 位于 plugin graph 下方。它先启动 bounded mailbox、membership 和 session substrate，再把 crate-private `FabricHandle` 与 `FabricState` 两份 framework state 提供给私有 assembly。依赖图如下，`->` 表示 `require` 的强依赖、`..>` 表示 `after` 的软顺序：

```text
FabricHandle -> PresencePlugin
FabricHandle -> EventPlugin
FabricHandle -> ResidentPlugin
PresencePlugin + EventPlugin -> RuntimeViewPlugin
TaskPlugin ..> RuntimeViewPlugin
FabricState -> RuntimeViewPlugin
RuntimeViewPlugin ..> custom plugins ..> MailboxPlugin
RuntimeViewPlugin -> MailboxPlugin -> TransportPlugin
FabricState -> MailboxPlugin
```

`TaskPlugin` 不消费任何 Fabric framework state；Fabric 接线由 facade 私有 assembly 以 `FabricTaskAdapter` 与 `FabricCronPlacement` 反向注入（`crates/kxed/src/assembly/default.rs`）。`TaskPlugin` 是唯一 Task capability provider，始终注册；`tasks.execution.enabled` 和 `tasks.scheduling.enabled` 独立控制 execution 与 scheduling admission。`RuntimeViewPlugin` 强依赖 Presence 与 Event；对 `TaskPlugin` 只用 `after` 排序，`TaskService` 缺席时仍构建 Runtime，只是不发布 `queue_depth`。`MailboxPlugin` 强依赖 `RuntimeViewPlugin`（`ctx.state::<RuntimeViewState>()` 在 start 内必须可用），并用 `PluginManager::register_all_after` 对全部 custom plugin 建立不依赖注册下标的显式 `after` 边，动态排在其后；`TransportPlugin` 强依赖 `MailboxPlugin` 并作为唯一 terminal plugin；custom plugin 不能依赖这两个 private 节点。listener 在 start 只 bind，ready 才启动 gated accept。退出时 Transport completion barrier先收口公开协议，随后 `MailboxPlugin` 在自己的 drain hook 里先驱动 Task completion barrier、再关闭业务 route admission；这样accepted graph可以完成child、settlement和Seen handoff，又不会重新开放external root。顺序由 Mailbox 主动驱动而不是靠注册顺序表达：逆拓扑要求 Mailbox 排在 `TaskPlugin` 之后 start，而 drain 走同一拓扑序的逆序，单靠注册顺序只能得到相反的结果。

| Plugin | build/start 所有权 | drain/shutdown 所有权 | 注册条件 |
|---|---|---|---|
| `PresencePlugin` | connection ownership、uid LWW、topic state | Presence sync 和映射清理 | 始终 |
| `EventPlugin` | subscriber queue、codec 和 consumer task | 停止接纳、清空 sender、join consumer | 始终 |
| `ResidentPlugin` | 实体表、placement watch、claim/lease、actor 生命周期 | 停止接纳新实体、以 Shutdown 停用全部实体并 join placement watch | 始终（无 `#[resident]` 声明时 start 立即空转） |
| `TaskPlugin` | declaration、ready/scheduled queue、runner、Cron owner、Map coordinator、result ledger、Fabric adapter | 双 admission gate、graph drain、permit release 和 owned task join | 始终 |
| `RuntimeViewPlugin` | 组合 handler-facing Runtime 和 metrics | 清理 runtime view | 始终 |
| `MailboxPlugin` | 安装 exact tell/ask route | 先驱动一次 Task completion barrier，再关闭 route admission 并等待 handler | 始终 |
| `TransportPlugin` | operations HTTP 与配置允许的 HTTP/WS/TCP/UDP listener | 摘除 readiness、停止 accept、关闭连接、join writer/handler | 始终 |

公开连接 capability 关闭时，`TransportPlugin` 只启动 `/healthz`、`/readyz` 和 `/metrics` 的 operations HTTP，不 bind WebSocket/TCP/UDP，也不安装业务 Router。公开连接开启时，它同时安装业务 Router 和公开协议。配置改变 capability，不产生另一套 App 或 server 实现。

private mailbox router 按 exact kind 保存 tell/ask handler。`MailboxPlugin` 从 Presence、Event 和 Task registration 组装 route，并把每个 exact route 归属到对应 framework PluginId；不具备 Task execution 或 Cron scheduling capability 时 policy handler 在接纳前返回 Busy。禁止使用 `kind > reserved` 的 catch-all route 把未知业务帧误当 Task，也不允许 custom plugin 取得任意 Fabric route API。

启动顺序：

1. 获取单 App guard，用 Config Repository 解析 server、`tasks.*`、Fabric 与 capability 配置，并统一校验当前 binary 的 Task/Event inventory、builder 声明和跨 registry kind。
2. 全部声明合法后启动 `FabricKernel`，但保持 receive admission 受 PluginReadiness gate 控制。
3. facade 私有 assembly 注册 Task、Presence、Event、runtime view、Mailbox 与 Transport，并与 custom、official plugin 组成同一个 registry，再解析 dependency/capability graph。
4. 正序 build/start，`TaskPlugin` 在 runtime view、custom/official plugin、Mailbox 和 terminal Transport 之前提供唯一 Task state。
5. 正序执行 ready；Transport seal HTTP pipeline、启动 gated listener，每个 plugin health、Fabric 和成员上限共同决定 readiness。
6. 进入 Services，让每个 managed service future 完成一次受控 poll；任一 service 首次 poll 就退出、返回错误或 panic 时 rollback。全部 service 都返回 Pending 且 health recheck 通过后，原子推进到 Active，打开全局 admission、Task internal gate 与 external gate，最后返回 `Running` 和实际绑定地址。

任一步失败都先走 PluginManager 逆序 rollback，再停止 `FabricKernel` 并释放 App guard。N=1 不等待 peer；readiness 仍组合 `FabricHandle::is_ready()` 与放置面判定，不能因 HTTP listener 已绑定就提前返回 ready。direct assembly 注册相同 `TaskPlugin` 并提供 local 或 Fabric adapter capability，获得相同状态机、限制和 lifecycle。

## 6. HTTP 和 WebSocket 实现

HTTP 使用框架自有的 accept 循环：`hyper::server::conn::http1::Builder` 逐条连接 `serve_connection(..).with_upgrades()`，连接 future 登记在 Runtime 的 `TaskTracker` 上，watch 信号触发 per-connection `graceful_shutdown`。只提供 HTTP/1，与此前 axum 未开 http2 feature 的行为一致。共享 WS route 通过 `WebSocketUpgrade` 挂到主 Router；配置 `server.websocket.bind` 或 `App::ws_bind` 时使用第二个 listener，只挂 WS route。

主 HTTP graph、health/metrics graph 和独立 WS graph 的最外层都安装 request tracking middleware。每个 request 从统一 allocator 获得短期 `ConnId`，进入时增加 `conn_count`，response、error 或 future cancel 的 Drop 时减少。middleware 把绑定当前 Runtime 的 request extension 交给 `AppCtx` extractor，避免进程内下一次 App 生命周期覆盖全局 weak pointer 后发生串线。WebSocket upgrade request 只在 HTTP response 阶段计数，升级后的长连接由 `ConnInner` 单独计数。

Runtime 另持有只服务业务 HTTP 和 WebSocket upgrade 的 semaphore，默认 4096，配置上限 65536，不与 WS/TCP connection slot、UDP handler 或 Task concurrency 共享。最外层 middleware 在进入 plugin pipeline 前 `try_acquire_owned`；Busy 或 Closed 直接生成固定 503。owned permit 移进 `HttpRequestGuard`，guard 再移进最终 `HttpRequestBody`，因此 handler future 完成后仍覆盖 streaming body 的每次 poll，直到 body 正常完成、client cancel、server abort 或 response drop。

`/healthz`、`/readyz` 和 `/metrics` 使用独立固定 64-slot operations semaphore，并持有 operations permit 到 response body drop。业务满载不会遮蔽运维 series，运维请求自身也不能无界累积。两条路径都不 spawn per-request task；每条连接的 future 是它上面全部 request future、response body 与 permit 的唯一 owner，连接 future 由 Runtime 的 HTTP connection tracker 拥有。shutdown 先关闭业务 semaphore，再让 accept 循环退出并释放 listener，随后在统一 deadline 内等待 tracker 排空；deadline 到达时取消 token，连接 future 在当前 await 点被 drop，socket、handler、streaming body 与 permit 同时释放，并继续等到 tracker 真正为空。operations semaphore 在这之后关闭，所以 readiness false 不会提前切断运维请求。

所有框架 WebSocket upgrade 路径在 `on_upgrade` 前同时设置 `max_message_size=65536` 和 `max_frame_size=65536`，不继承 Axum 的 64MiB message 与 16MiB frame 默认值。fragmented input 由 message limit 约束重组总量；frame 或 message 超限产生 receive error，并复用 termination 路径关闭连接。

WebSocket upgrade 后：

1. 分离 sink 和 stream。
2. 创建 `ConnInner`，分配 `ConnId`、one-bit termination signal 和同时受 256 queued items、1MiB queued 加 writer-in-flight retained bytes 约束的 outbound channel；portable WebSocket Event 的 connection permit 覆盖 postcard body 与 JSON cache。Runtime 64MiB process budget 对同一 portable Event 的共享 body 加 cache 只取得一份 lease，fan-out clone 不重复深计费。
3. 单一 owner task 同时 poll handler、writer、connection termination 和 Runtime shutdown。
4. writer future 把 portable `ClientFrame` 或本机 `LocalWebSocketText` 转成 text/binary wire frame。
5. 任一结束原因请求 termination；writer 关闭 receiver admission，在 1 秒内 drain 已接纳 frame 后发送 WebSocket close；成功或 timeout drop writer 后，owner guard 才执行一次 cleanup。

termination 使用共享 atomic bit 作为 direct、Presence 和 topic sender 的无锁 admission gate，并用 watch notification 唤醒 owner 和 writer；它不向 bounded data channel 插入 control frame。因此 queue 满时 close 仍成功，信号后开始的发送同步返回 Closed。handler return、显式 close、peer EOF、WebSocket receive error、writer exit、shutdown、owner panic 和 owner abort 都汇入同一入口。普通 owner 给 writer 固定 1 秒完成 FIFO drain 和物理 close，timeout 直接 drop writer；Runtime shutdown 的全局 deadline 可以更早 abort owner，不产生 monitor task。cleanup 使用独立 once bit，并延后到 writer 完成或 drop，保证 uid unbind、topic leave、Runtime map removal、连接计数和 slot 归还恰好执行一次；draining owner 因而仍由 registry 和 `kxed_connections` 反映。

`Ws::recv` 同时观察 socket 和 runtime shutdown。文本、二进制和 close 映射为 `WsFrame`；ping/pong 由 WebSocket stack 处理。binary frame 直接取得 Axum 持有的 `Bytes`，text frame 直接移动 Axum 持有的 `Utf8Bytes`，两者都不为公开 frame 再复制 payload。typed Event JSON 结构固定为 `kind` 加 `body`。当前 WebSocket 的 direct send 已知唯一 wire，直接从原始 `&Event` 做一次 bounded JSON serialization 和 UTF-8 validation，入队语义明确的本机 `LocalWebSocketText(Utf8Bytes)`，不生成 postcard body。topic fan-out 若同时需要 binary、remote 或 WebSocket wire，则生成一次 postcard，并在仍持有原始 Event 时预填共享 JSON cache；远程收到的 postcard 因原值已不可用，只在首个 WebSocket sink 校验时 decode 一次。

portable `ClientFrame` 的共享 state 以一个 `OnceLock<Result<Bytes, EventJsonError>>` 缓存 JSON bytes 或 render error，再以第二个共享 cache 保存已验证的 `Utf8Bytes` 或 validation error；direct `LocalWebSocketText` 不携带 codec、postcard 或 cache。为保持 Presence 层不依赖 Axum，第二个 cache 为每个实际走 WebSocket 的 portable frame 分配一次 type-erased metadata box；它不复制 JSON payload，N 个 sink 不再分配或扫描 payload。`EventJsonError` 分开表示 `MissingCodec`、`Decode`、`Encode` 和 `TooLarge`；bounded writer 用独立 overflow 状态区分容量失败和 serde 失败。escaping 后超过 65536 bytes 和无效 UTF-8 都在任一 queue admission 前同步失败，其他 codec 错误不会被误判成超限，也不会触发 Presence owner eviction。topic fan-out 按 Binary/WebSocket wire 类型各校验一次，不按连接重复 render；N 个 writer 读取同一 validated cache，成功路径只做 `Utf8Bytes` 的 O(1) clone。

`AppCtx` 使用 `FromRequestParts`，不消费 body，因此必须排在 axum body extractor 之前。

## 7. 业务 TCP 实现

TCP listener 每个 accept 创建一个 Runtime-owned connection task 和 `ConnInner`；handler 与 writer 是该 task 内并发的 future，不创建额外 per-frame task。默认 codec：

```text
u32le payload_length
payload_length bytes
```

read buffer 可以跨多次 socket read 拼 frame，也可以保留一次 read 中的剩余 frame。长度大于 65536 返回 InvalidData；EOF 结束连接。默认 writer 把 4-byte header 和原始 `Bytes` 保持为两个 segment，不复制 payload；一个固定 batch 最多 32 帧和 64 个栈上 `IoSlice`，write zero 终止连接，partial write 按跨 header、payload 和 frame 的 offset 精确推进。空 payload 仍发送完整 4-byte header。

`App::tcp_framer` 接受任意 `TcpFramer`。运行时先校验 `max_frame_len() > 0`，以该值限制不完整 wire buffer；每轮先调用 `decode`，`Ok(None)` 才继续读取，`Ok(Some)` 返回一帧。codec error、decoded payload 超限、wire buffer 达到上限、socket read error 或 EOF 半帧先请求 termination，再向 handler 返回错误；owner select 随即 drop handler，业务不能捕获错误后继续使用该连接。自定义 writer 对每条 outbound payload 调用 `encode`，复用单个连续 `BytesMut`，并把结果完整写入 socket；它不经过默认 length-prefix segmented fast path。自定义 codec 不能突破 65536 bytes decoded payload 上限。`examples/custom-tcp-framer` 提供 newline-delimited 实现和 partial/multiple-frame 回归。

outbound 的 count permit 随 queue entry 持有到 dequeue；connection byte permit 按该 entry 保留的全部 payload representation 计费，并随 frame 跨 dequeue 移入 writer。portable Event 的 process lease 由共享 frame state 在首次 admission 时非阻塞取得，覆盖唯一 postcard body 与已缓存 JSON；N 路 Presence/topic fan-out 只 clone `Bytes`、cache 和 lease，不取得 N 份 process permit。lease 与 connection permit 都持有到对应 socket write 成功或 frame drop；瞬时 process Busy 不缓存为 frame 的确定性失败，permit 释放后重试可重新 admission。默认 batch 只移动原始 `Bytes` 和 permit，不复制 payload；整个最多 32 帧的 batch 在 vectored write 完成前仍计入 1MiB connection 与 64MiB process budget。termination 不进入 queue；writer 观察信号后关闭 receiver admission，在 1 秒 deadline 内写已接纳 frame 并 shutdown write half，timeout drop write half。

TCP `send(event)` 只发送 postcard body，不附带 Event kind；业务协议若需要 kind，应把 kind 放进自己的 payload。`send_bytes` 原样发送。所有框架控制的 TCP/WS 连接出站在进入 channel 前检查 65536 bytes 上限。

## 8. 业务 UDP 实现

UDP 使用一个 socket、一个容量 256 的 outbound writer queue 和一个 receive loop。receive buffer 在 listener 生命周期内分配一次并重复使用；每个成功接纳的数据报只把实际长度复制到一块独立 `Bytes`，因为下一次 `recv_from` 会覆盖共享 buffer。

receive loop 内部用容量 256 的 `FuturesUnordered` 直接持有 handler future。饱和时丢弃当前数据报并增加 `kxed_udp_drop_total`；正常退出先停止 receive，再 drain 已接纳 handler，不为每个数据报创建 execution task 和 monitor task。receive loop 是 Runtime owned task，cancel 或 emergency stop 会 drop 全部未完成 handler。

`reply` 和 `reply_bytes` 都先检查 payload 不超过 65507 bytes，再 `try_send` 到 outbound queue。Runtime 通过 `ArcSwapOption` 发布 datagram sender；direct reply 和 Presence sink 每次只取得 O(1) `Arc` snapshot，不锁全局 sender mutex。shutdown 在清理 binding 前原子 swap 为 `None`，之后的新发送同步返回 Closed；已取得的 snapshot 只允许已进入并发边界的调用完成有界 admission。direct path 和每个 Presence 地址各有 1MiB budget，且共同保留 Runtime 64MiB process permit；permit 随 queued datagram 跨 dequeue 持有到 `send_to` 完成或 drop。typed UDP push 使用同一上限；65508 bytes 同步返回 TooLarge。socket send 失败只记录稳定的 writer、protocol、lifecycle、category 和 status，不记录来源地址或 payload。

UDP Presence 以 source `SocketAddr` 为本机映射键，固定最多 4096 个 binding。registry 使用 64 个独立 hash shard；数据报热路径只锁定一个 shard 更新 `last_seen`。bind 在任何 Presence 或 per-address budget 分配前完成全局原子容量 admission，新地址容量不足返回 Busy；同一地址 rebind 复用容量并以新 `ConnId` 替换旧映射。安装的 `FrameSink` 直接引用共享 datagram sender，不创建每地址中间 channel、writer 或 child task，per-address byte budget 仍隔离单一地址。

`server.udp.idle_timeout` 默认 30 秒，config 与 `App::udp_idle_timeout` 的范围都是大于 0 且不超过 1 小时。expiry task 的 tick 为 `idle_timeout / (64 × 2)` 并限制在 10ms 到 1s。每个 tick 只检查一个 shard，最多移出 64 个到期 binding；满批继续相同 shard，否则环形推进。固定大小 key buffer 位于栈上，移出的 binding buffer 由 task 复用，Presence unbind 在 shard lock 外执行。正常 shutdown 关闭 admission、drain 已接纳 handler 并 join receive、writer 和 expiry task；emergency stop 通过 Runtime owned task handle abort，不留下 detached task。

## 9. 连接、Presence 和 topic

### 9.1 本机连接表

`ConnMap` 使用 64 个 hash shard，每个 shard 保存：

```text
uid -> { ConnId -> Arc<dyn FrameSink> }
```

同一 uid 的所有本机 WebSocket、TCP 和 UDP binding 都保留在 copy-on-write `Arc<[ConnEntry]>`。bind 同一连接到新 uid 时先解除旧 uid。send_all 在 shard lock 内只 O(1) clone 不可变 snapshot；没有 Closed sink 时不复制列表，bind、unbind 或清理 Closed 才重建该 uid 的有界列表。随后在锁外完成最终 wire validation、JSON serialization、byte reservation 和 `try_send`：

- 至少一个 Full 时返回 Busy，但其他已接纳连接不回滚。
- Closed sender 被移除。
- uid 已没有 sender 时删除本机 entry 并触发 owner eviction。
- codec validation failure 与真实的空 uid route 使用不同内部错误；前者返回给发送路径但不删除 owner。

每个 `ConnInner` 另存已加入 topic 集合、共享 termination gate 和独立 cleanup once guard。termination 原子关闭全部 connection sender admission 并唤醒 owner/writer，但不提前移除 ownership；writer 完成或 timeout drop 后，cleanup 才解除 uid、从所有 topic 删除并从 Runtime connection registry 删除，任何结束路径重复进入都不重复执行。

Runtime 的业务 WS/TCP admission 是容量 4096 的 semaphore。WS route 在返回 upgrade response 前取得 owned permit；TCP accept loop 在 split socket、创建 queue/ConnInner 和 spawn 前取得 permit。Busy 时 WS 固定返回 503，TCP 关闭刚 accept 的 socket。permit 移入 connection owner task，writer drain 期间继续占用；完成或 1 秒 timeout drop 后，cleanup 从 connection registry 和计数移除，owner 在返回 permit 前发布 atomic completion hint，返回的 permit 留在 `JoinHandle` output，registry 回收 finished handle 时释放。因此 `kxed_connections`、connection registry、slot 和 owned task 对 draining owner 保持一致。slot 首次不足时只有 hint 非零才锁 registry；锁内再次检查 hint，回收 finished handle 后重试一次。hint 早于 `JoinHandle::is_finished` 的竞态不会清除 hint，下一次 admission 继续尝试回收；并发等待者在首个回收者清零 hint 后不重复扫描。没有完成提示的稳定满载 Busy 路径不锁 registry，也不执行最多 4096 项扫描。task registry 达到 4096 项时仍先 reap 已完成 handle 并重新判断，连续短连接不会耗尽历史项。normal shutdown take 并 join 全部 handle，emergency drop abort handle。handler、shutdown watch 和 writer 是单一 owner task 内的 future，不存在 per-connection writer 或 monitor task。

Runtime 用 `AtomicU64` 维护 active count，覆盖 HTTP request guard、WebSocket、TCP 和活动 UDP mapping。连接 ownership map 的 insert/remove 与对应 atomic add/sub 在同一短临界区内线性化；指标发布用独立 gate 合并并发变化，并补发发布期间出现的最终值。HTTP request 热路径不取得计数 mutex，也不进入 uid/topic map。

### 9.2 Single-owner LWW Presence

Fabric PresenceTable 的 canonical route 和 owner index 分别使用 64 个 hash shard，每个 shard 是独立 `RwLock`，逻辑模型是：

```text
Uid -> { canonical NodeId, latest sequence, snapshot revision marker }
```

LWW 在整个 uid 上比较：新 sequence 更大时覆盖，sequence 相等时较小 NodeId 覆盖。PresencePut 和 PresenceEvict 使用保留 kind 经内部 topic 广播；Evict 必须匹配当前 canonical node 且 sequence 不小于当前值。旧 owner 的 Evict 即使 sequence 更大，也不能删除新 owner。

sequence 是混合逻辑时钟：高 48 位取本次变更时刻的墙钟毫秒，低 16 位在同一毫秒内本地递增。每次 apply Put、Evict、Sync 以及每次 bind 之前，本地时钟先 `fetch_max` 吸收已观测到的远端 sequence。因此「另一进程的新 bind 抢占旧 canonical owner」只要求新节点已经观测到当前 canonical owner 的 route，不依赖跨主机 NTP，也不依赖进程启动时刻的先后。

owner index 保存 `NodeId -> Set<Uid>`，key 仍是共享 `Bytes` 的 O(1) clone。route insert、owner move 和 remove 在对应 uid shard 锁内同步维护索引；跨 owner move 从不同时持有两个 owner shard。权威 snapshot 的 End、Empty、owner_entries 和成员死亡清理只遍历该 owner 的候选 uid，并在 canonical shard 重新校验 route、sequence 和 revision，因此一轮全成员同步的清理总量是 O(total uid)，不是 O(peer × total uid)。

Uid 是不透明 bytes，最大 65408 bytes。bind 在取得 mutation lock 前先校验长度；锁内只线性化 sequence、单 uid ConnMap/Presence 更新和对应 control encode，Fabric tell 在释放锁后执行。snapshot 只在锁内分配 revision，O(total uid) 的分片读取和 `Bytes` O(1) key clone 在锁外进行，协议不要求排序；revision 之前的 mutation 已完成，之后的 mutation 取得更大 sequence，因此接收端不会把并发新 route 当成缺失项删除。这个 uid 上限保证 Put、Evict 和 Sync control payload 都不超过 Fabric payload 上限。

PresenceTable 对新 canonical route 同时执行 262144 条 route 和 64MiB uid bytes admission。slot 与 byte permit 存在 route state 中，owner move 不重复取得，删除 route 自动归还。Put、Evict 和 Sync 只接受 claimed `NodeId + generation` 与接收它的实际 Session identity 完全一致的 control frame；单 owner snapshot 的 count 上限为 8192。远端 Presence control 在 reader 的 exact-route admission 内 apply，并把 queued frame 标记为已应用；Sync Entry 的容量失败会使 pending snapshot 失效，End 只有在完整 count 和 LWW apply 成功后才进入 queue 并生成 opt-in Ack，不完整 End 返回 Busy 并等待下一轮反熵。

本机 `ConnMap` 在对应 shard 内保留 `Uid -> Arc<[ConnEntry]>`，同一 owner 的多条连接全部保留。connection rebind 在持有该连接 uid lock 时先提交新 uid 的 ConnMap 和 canonical Put；任一长度、关闭或容量 admission 失败时旧 uid 原样保留，成功后才替换 current uid 并移除旧映射，同 uid 重复 bind 不重建 COW snapshot。Put/Evict 的 Fabric publish 位于本机 mutation lock 外；publish 失败提升 recovery revision 并返回本机提交成功，避免 API 返回失败却留下实际已绑定状态。另一进程的更新 bind 只抢占 canonical route，不迁移或关闭旧 owner 的本机 fd。unbind 最后一条本机连接时，仅当 canonical route 仍指向本机才发布 Evict；成员离开或 generation 替换时，`evict_node` 也只删除仍指向该进程的 canonical route。

`Dest::User` 已知 route 只投递 canonical owner。本地 owner 调用启动期一次性安装的 `OnceLock` local push hook；hook 只持 Presence Weak，不需要 shutdown 清除，热路径不取得 mutex，也不 clone callback Arc。远程 owner 写一条 session frame；不会同时写其他进程，也不运行额外探测。该路径返回 local hook 或单个远程 enqueue 的结果。

route 为空表示可能处于 bind -> Presence Put 的传播窗口。路由器从当前 membership 的允许节点快照构造一次 convergence fallback，先尝试本机 hook，再向每个活远程进程各 enqueue 一次；候选数受 32 节点上限约束，没有 timer、重试或第二轮扫描。本机 hook 返回 NoRoute 时从候选结果中移除，因为它只证明本机没有连接；剩余错误按 Busy、TooLarge、Closed、PeerDead、NoRoute 的固定优先级聚合。没有本机连接且没有 peer 路径时为 NoRoute；任一 peer enqueue 成功且没有更高优先级同步错误时为 Ok。接收端非 owner 的拒绝只增加 `kxed_connection_push_reject_total`，日志不含 uid 或 payload。

内部 acked User 路径对已知 canonical owner 最多建立一个 `(peer, id)` ack slot；仅 convergence fallback 会对多个 candidate 分别建 slot。调用方 deadline 有界，Ack 只确认远端 exact route 的同步 adapter 接纳，不确认客户端读取或异步业务副作用完成。

Presence reconcile task 记录每个 peer generation 的同步状态。新 peer、新 generation、明确 mutation send failure 或 5 秒周期触发权威快照；普通成功 Put/Evict 不发全量。每个 owner 只快照当前指向自己的 canonical route，帧采用 Begin/Entry/End、generation、revision 和 entry count，End 通过 AckBatch 确认 exact snapshot route 已完整接纳。同一逻辑快照按 Entry 流式编码，每个 frame 只编码一次，再用 `Bytes` O(1) clone 并发投递至最多 31 个 due peer；一个 frame 的 Busy 等待是各 peer 等待时间的最大值，不按 peer 串行累加，也不缓存整份快照。接收端在 Begin 校验实际 Session identity 和成员 generation，Entry 只检查该 snapshot 的有界 pending state，End 再校验实时 generation 与完整 count；不会为每个 uid 读取全局 membership。只有完整、未落后于并发 mutation 的 snapshot 才删除仍指向该 owner 的缺失旧 route。End 与 Empty 在 Ack 前只按 owner 登记一次待清扫 revision（同一 owner 只保留最新一条），实际删除由 Presence reconcile task 每 256 条一批推进并在批次之间让出 executor，因此 Fabric session reader 不会在自己的循环里同步扫描全表。失败保留有限重试并由下一周期继续修复。

### 9.3 Topic

业务 topic membership 只存在于各连接 owner 的本机 map。每连接上限 256，Runtime 总 membership 上限 65536，canonical topic key 原始字节合计上限 16MiB；重复 join 在 admission 前由连接 map 命中，不消耗 permit。新 membership 先检查连接容量，再取得 process membership permit；新 topic 还必须取得 key byte permit，之后才分配 `Arc<str>` 并进入 shard。已有 topic 直接 clone shard 中的 canonical `Arc<str>`，连接 joined map 和 shard key 共享字符串 allocation；`Bytes::from_owner` 让 TopicState 的 canonical `TopicId` 复用同一 allocation。snapshot 同时 O(1) clone connection map 和 `TopicId`，因此 warm broadcast 不复制 topic bytes；remote-only broadcast 因没有 canonical local state 而复制一次 destination。TopicState 独立记录 membership count，因此 Closed sink 可以从发送 snapshot 清理，但 key permit 只在最后一个 membership leave 时归还。leave 和 cleanup 不依赖全表扫描。

registry 使用 64 个 hash shard，每个 topic 的 `ConnId -> TopicSink` map 由 copy-on-write `Arc<HashMap<...>>` 持有。broadcast 在 shard lock 内只 O(1) clone snapshot，不在取得 snapshot 时预扫描或清理 sink；join、leave 或锁外 enqueue 实际发现 Closed 后才用 `Arc::make_mut` 更新。所有 validation、serialization、budget reservation 和 enqueue 都在锁外；随后对每个活远程进程发送一条 `Dest::Topic` frame，远程 AppMailbox 再 fan-out 到本机连接。

server-side Event 也使用 Fabric topic 路由，但本进程 subscriber 已由 emit 显式投递，因此 Fabric local fan-out 对 `KIND_EVENT`、`KIND_BROADCAST` 和 `KIND_BROADCAST_EVENT` 跳过，避免重复。客户端 typed Event 的 postcard body 原样占 Fabric payload，128-bit codec id 放在 Tell header 的 corr/tag 槽；不把 codec wrapper 算进 65536-byte payload。

远程 AppMailbox 把错误 destination、非 UTF-8 topic 和 `KIND_BROADCAST` frame decode 失败归类为 `NoRoute`，并保留 fan-out 返回的 Busy、TooLarge、Closed 或其他 Reject。任一 Reject 都恰好增加一次 `kxed_topic_partial_busy_total`，并记录只含 kind、Reject、`category=delivery`、`status=rejected` 的稳定 warn；不渲染 payload、uid 或 topic。源进程已在业务 API 中显式执行本机 fan-out，而上述 Fabric skip 阻止相同 broadcast 回到本机 mailbox，所以该本机结果不会重复统计。

## 10. Task 实现

默认 assembly 使用下面的进程内 queue 与 ledger。安装 `TaskStore` 后，三种 Task mode 的 Now、At、After 及 Cron occurrence 由 `durable` 模块领取持久记录；NormalTask 和图内子任务进入同一个 worker、retry 和 route adapter。图协调器在领取前预留内存，保存 mapper 完成态，按 ordinal 读取持久子结果；等待子任务时释放执行槽。公开查询与取消使用数据库确认的状态。持久 Cron 的扫描以数据库时间为准，单个事务同时接纳 Task、写 occurrence 并推进游标。持久模式的 envelope、检查点、租约、故障恢复与支持范围见 [Task 存储协议](../capabilities/task/STORAGE.md)。

`kxed-task::validate_registry()` 首次访问 inventory 时拒绝 reserved kind、duplicate kind/identity、非法 mode、非法或重复 Cron declaration，并缓存 `kind -> TaskReg` 和 identity 索引。所有 public constructor 与 facade 共用该 fallible cache；remote decode 热路径只做 O(1) lookup。`TaskPlugin` 持有 ready/scheduled queue、runner、Cron owner、root coordinator、result ledger、双 admission gate 和一个 `TaskFabricAdapter`。

TaskPlugin 在 start 登记 managed scheduler supervisor。它在首次 poll 中先检查 scheduler JoinHandle，再进入 50ms 检查周期；提前停止的 scheduler 因此会被 startup barrier 拒绝，运行期停止则关闭 Task external 与 Cron admission，并返回 PluginError 交由 TaskGroup 记录 health failure 和 cleanup error。supervisor 只观察状态，不接管或消费 JoinHandle，scheduler 的 join 仍由 TaskService 执行。plugin stop token 优先结束监督，正常 drain 和 shutdown 保持原有 Task ownership。

scheduler 的外层 future 在 spawn 前持有 SchedulerExit，并在首次受控 poll 时安装一个 result janitor。退出 guard 在 admission 写锁内关闭 external gate、标记 stopping、关闭 Cron，再关闭及取消 remote task registry；退出不是由 `shutdown_for` 发起时额外标记 owner failed 并把队列与 running 中的 entry 就地结算为 `Lost`，最后发布 done 和完成通知。正常返回、unwind 和未首次 poll 就取消都经过此路径。TaskService 收到通知后按 owner failed 标志判定 `OwnerUnavailable`，不依赖 `JoinError` 的具体形状，随后仍 join 原 handle、join janitor，并在退出窗口与 `tasks.control_timeout` 中较晚的一个之前完成 remote task tracker 的 join；join 超时作为 `Timeout` 返回，不吞。

进程仍存活而 scheduler 已故障时，退出 guard 把 ready、scheduled、retry、running，以及一个已经离开 scheduled 队列、还没进 ready 的 promotion 在飞 entry，全部结算成 `Lost`。ready 额度耗尽时 promotion 会一直等 byte permit，这一段窗口里 entry 不在任何队列中，必须单独登记才能扫到。业务 handler future 在此之前随 scheduler 栈析构，不重放。`result()` 因此拿到稳定终态，`cancel()` 返回 `TooLate { status: Lost }`。已经发布的结果保持可读到各自 TTL；janitor 接管这段 TTL，继续回收 result item/byte permit、幂等 retention、entry 索引与 Cron occurrence 槽位，`shutdown_for` 与 `ServiceInner::drop` 负责停止它。这条保证只覆盖进程存活且服务未 shutdown 的窗口：`shutdown_for` 在 scheduler 没能在退出窗口内 join 时走 `force_cleanup`，一并过期全部结果，因为服务此后不再对任何调用方可读。跨进程恢复仍不在实现内：coordinator 进程本身 crash 时没有第二个进程替它提交 `Lost`。

`TaskPlugin::start` 把 `PluginStart::activation()` 绑定到 TaskService，并把同一份 AppState 注入运行时。绑定后 root、`submit_at/after`、Cron schedule 与入站远端执行都要求全图 Active，rollback 阶段不会留下已接纳但无人收尾的业务。未绑定 activation 的 standalone TaskService 视为已激活，direct assembly 用 `TaskService::bind_activation` 自行接入。每个执行阶段构造不含 request scope 的 AppCtx；远端 handler 使用接收进程的 AppState，mapper 与 reducer 使用 coordinator 的 AppState。

`TaskService::drain_for` 只关 external gate，不关 activation gate。`TaskPlugin` 声明 `CleanupBarrier::Drain`，在 drain hook 中先等待，再无条件执行 `shutdown_for`，把 handler 的取消与等待放在业务 plugin 关闭资源之前。Cron handoff、scheduler join 与 janitor join 用 `ctx.remaining()`，远端 tracker 的 join 使用退出窗口与 `tasks.control_timeout` 中较晚的一个。零预算退出也执行 abort 和 join，manager 不在 deadline 到达时丢弃该 hook；drain 与 cleanup 的错误分别保留，shutdown hook 可重复收尾。远端 tracker 在窗口内仍未清空时返回 `Timeout`，不把发出 abort 当作 handler 已析构。

### 10.1 Admission、TaskId 和 Bytes ownership

`TaskService::submit` 先校验 declaration、`InstanceTrigger` 和冻结后的 `TaskOptions`，再对 input 做恰好一次 bounded encode。options 包含 execution deadline、`RetryPolicy`、bounded idempotency key 和显式 cancellation linkage；已经 cancelled 的 linked token 在 encode 与 TaskId 分配前同步拒绝。成功的 encoded payload 是一个 `Bytes` allocation；runtime 按 `Bytes::len()` 的精确值同时预留 queue item/byte、root/coordinator、idempotency ledger、result item 和 declaration 声明的最大 result bytes ownership，全部成功后才生成 `TaskId` 并提交 entry。任何失败不留下 id、timer、ledger、allocation 或 permit。scheduled 到期、ready dequeue、local handoff、remote frame、retry 和 child dispatch 只移动或 O(1) clone 这个 allocation。

准入用同一个绝对 deadline 覆盖幂等等待及全部容量预留。私有 deadline guard 在每次 poll 前先检查时钟，timer 只负责唤醒 Pending；不能由 `timeout_at` 先 poll 配额 future，使过期等待者抢到刚释放的容量。root、Cron template、child 与远端执行在发布前再次检查期限，超时退出由 RAII 归还已取得的 item、byte 和幂等 reservation。scheduled 转入 ready 时也使用该 guard，并保留取消优先及原有 execution deadline 结果。

TaskSettings 在 scheduler 创建前检查全部 duration 的非零与平台时钟范围，无法表示的 deadline 以字段级配置错误返回。准入和退出窗口通过私有 `deadline_after` 生成绝对时刻：通常路径只做 checked_add，溢出时复用 Tokio duration timer 的未来 deadline。这样显式超大退出窗口仍会关闭准入并等待 owned task，不会在开始清理前 panic；不增加自定义时间上限，也不改变 facade 已有的公开上限。

一次性 root 的 `TaskId` 使用随机 UUID v4，保持 16 字节 opaque wire identity，业务不解析其中字段。Map child identity 从 root 与稳定 child key 派生；attempt 是独立的 execution generation。跨进程只存在 `KIND_TASK_EXECUTE` 一种执行 frame，携带 TaskId、attempt、声明 identity 与 `VERSION`；跨进程 settlement frame 与内存 timer 交接不在当前实现内，`KIND_TASK_ROOT_ADMIT`、`KIND_TASK_CHILD_ADMIT`、`KIND_TASK_SETTLE`、`KIND_TASK_TIMER_HANDOFF` 是保留 kind。跨进程 status、result 与 cancel 已实现，见 10.2。进程内 ledger 只接受当前 generation/current attempt 的第一次 terminal settlement；stale attempt、duplicate settlement 和旧 coordinator result只增加 `kxed_task_settlement_ignored_total{reason}`，不递减 pending、不覆盖 result、不触发 reducer。

`TaskService::lookup::<R>(TaskId).await -> Result<TaskHandle<R>, TaskLookupError>` 是唯一公开 Task lookup。ledger 同时校验 declaration identity、result type identity 与 schema version；不匹配返回 `TypeMismatch`，不存在或 retention 已清理返回 `NotFound`，成员未给出结论返回 `OwnerUnavailable`，不能按调用方指定的任意类型 decode bytes。

非 coordinator 进程的 `lookup` 经 `TaskControlAdapter` SPI 扇出一次 Status，命中的成员写进 `TaskOwnerTag`，之后 `status`/`result`/`cancel` 只打这一个目标。`kxed-task` 不认识 `NodeId`，facade 的 `FabricTaskControlAdapter` 负责 tag 与 `NodeId` 互转、`buffer_unordered` 并发上限，以及把 `AskErr` 按 `is_never_delivered` 或 `is_backpressure` 归 `NotDelivered`、其余归 `Indeterminate`。两者都只映射为 `OwnerUnavailable`，绝不推断 outcome。result 的等待发生在 owner 侧：非终态时挂在 entry 的变更通知上，等满调用方随请求下发的预算（`control_deadline` 的 0.75，下限 50ms 只在仍短于调用方期限时生效，且不超过 owner 本机 `control_deadline`）才回 `Pending`，因此 `Pending` 一定早于调用方的 ask 期限到达；long poll 期间占用 owner 侧一个入站 ask handler permit，与 `KIND_TASK_EXECUTE` 共用每 session 的额度，follower 的并发 result 等待因此会挤占远端执行额度；调用方 drop 请求时 owner 侧只释放一个 `Arc<Entry>` 与一个 `Notified`。owner 的 result retention 到期会同时清掉台账记录，因此没读过结果的远端 handle 报 `NotFound`，已经读到终态的远端 handle 缓存并共享同一个 `Arc`，不会反悔；`ResultExpired` 只有仍持有 handle 的 owner 进程能观测到。Cron schedule 由 `lookup_schedule::<R>(CronScheduleId).await` 查询，occurrence window 只返回有界数量的 typed `CronOccurrence<R> { occurrence_id, task_id, handle }`。

N=1 和 N>1 使用相同 encode、queue entry、ledger 与 decode bridge。local adapter 只跳过 socket 与 Fabric frame，不跳过 admission encode，也不保留 typed payload。queue、timer、handoff 和 writer 中的 payload 都引用同一 allocation；跨进程 frame 用 vectored I/O 引用 payload segment，不 flatten 或深复制。

### 10.2 Handle、状态、result TTL 和 cancel

`TaskHandle<R>` 是可 clone 的 coordinator reference，提供 `id()`、`status()`、`cancel()` 和 `result().await`。Drop 不取消；调用方只有显式 `cancel()` 或 `TaskOptions` 中的 linked `CancellationToken` 才传播取消。Map/MapReduce child 始终链接 root cancellation，不能 detached。`result()` 固定返回 `Result<Arc<TaskOutcome<R>>, ResultReadError>`，多个 waiter 只 O(1) clone 同一个 `Arc`。状态图只包含：

```text
Scheduled, Queued, Running, Mapping, WaitingChildren, Reducing,
Succeeded, Failed, Cancelled, DeadlineExceeded, Lost
```

terminal state 由 graph 的单一 compare-and-set 提交，随后 publish 一个 bounded encoded outcome。`TaskOutcome<R>` 恰好是 `Succeeded(R)`、`Failed(TaskFailure)`、`Cancelled`、`DeadlineExceeded` 或 `Lost`。`cancel()` 在非 terminal graph 上先关闭 child/retry admission，再传播 cancellation，并与 handler result、最后一个 child settlement、reducer result、deadline 和 shutdown争夺同一个 terminal CAS；只有 winner 能发布状态和 outcome。loser 作为 late result 丢弃并精确释放自己的 ownership。重复 cancel 返回稳定结果，terminal 后返回 `TooLate`；coordinator 暂时不可达返回 `TaskControlError::OwnerUnavailable` 而不提交 status。`TaskStatus::Lost` 只由本进程 coordinator 在观察到容量租约丢失或 graph 不可恢复时提交；跨进程观察其它 coordinator generation 是否已退休不在当前实现内，coordinator 进程本身 crash 时 `TaskHandle` 随进程内存一起消失，没有第二个进程会替它提交 `Lost`。

result reservation 从 admission 持有到 terminal cleanup，不进入普通 TTL eviction；TTL 只在 terminal publish 后开始。outcome encode 后 reservation 缩减为实际 encoded bytes，多余 permit 立即归还，因此 completion 不等待 result capacity，也不会在持有 execution permit 时与 result store 互相等待。超过声明上限时使用预留 failure envelope 发布 `TaskFailure::ResultTooLarge`。Map/MapReduce child outcome 另由 graph pin 保留到 Map summary 或 reducer 消费完成，public TTL 不能提前 eviction 最后一个 child result。

terminal status 与 encoded outcome 由 result item、精确 byte budget 和 `tasks.results.ttl` 共同保留。handle clone 和 result read 都不延长 TTL；expiry 原子删除 ledger entry并精确归还 permit，已经返回给调用方的 `Arc` 继续由调用方拥有。owner 本地读取到期后返回 `ResultReadError::ResultExpired`，跨进程读的是 owner 台账，记录已随 retention 移除，返回 `NotFound`；两者都不是 status、outcome、TaskFailure 或 cancel error。coordinator 进程 crash 后，进程内 ledger 一起丢失，其他进程不为它恢复或发布终态。

### 10.3 Deadline、retry 和幂等

root admission 冻结一个绝对 execution deadline。At、After 与 Cron 的等待只受 schedule horizon 约束；occurrence 到期进入 ready admission 后，deadline 覆盖排队、mapping、child、全部 attempt、settlement 和 reduce。到期关闭 graph admission、传播 cancellation并以 `DeadlineExceeded` 争夺 terminal CAS，不给每个阶段重置完整 timeout。

`RetryPolicy` 只能来自 `TaskOptions::retry`，必须同时限制 `max_attempts`、backoff、单 attempt deadline 和可重试 typed failure set，且不能越过 root deadline。TaskId 与 child key 跨 retry 稳定，attempt 每次加一；unknown completion 不自动 retry。retry 表示 Normal handler 可能执行多次；mapper 和 reducer failure 本身不隐式重放，Normal child 复用同一 policy。`TaskContext` 提供 TaskId、mode、attempt、deadline、cancellation 和业务 idempotency key。非空 key 以 `(declaration identity, key)` 为 scope；retention 内相同 key、相同 payload digest 和等价 frozen options 返回已有 typed handle，内容不同返回 `IdempotencyConflict`。fingerprint 对 cancellation 只记录 linked presence；fresh admission 的首个 token 是 canonical linkage。内存 ledger 的作用域是提交进程加 result TTL，不跨进程去重，因此 N>1 下同一个 key 在两个进程上分别提交会各自创建一个 Task。它也不为数据库、HTTP 或其他外部副作用提供 exactly-once。持久接纳、跨重启或跨分区幂等由业务 durable outbox/ledger 与条件写负责。

一次性 root 可以把 absolute deadline 或 relative execution timeout 冻结为 absolute deadline。Cron schedule 只接受 relative timeout，并拒绝 absolute deadline 与进程内 linked cancellation；每个 occurrence 在 ready admission 时生成自己的 deadline。`TaskContext::origin()` 返回 `TaskOrigin::Instance` 或 `TaskOrigin::Cron`，不暴露 coordinator、NodeId 或 Fabric route。

### 10.4 Normal、Map 和 MapReduce

Normal runner 从 ready queue 取得 entry 后减少 ready item/byte gauge，并把同一 payload allocation及其全局byte lease移入running entry，decode一个input，直接poll handler future，不创建per-Task Tokio task。ready item permit在dequeue时释放，payload byte permit持续覆盖running阶段。completion guard在success、business failure、panic、cancel、deadline、abort和drop上精确释放running、payload和attempt permit；成功result只编码一次并转交coordinator ledger。

Normal worker 与 graph stage 的执行选择优先处理已经成立的 cancellation，业务 future 同时就绪也不能继续执行。Normal、mapper、child、reducer 与入站远端执行共享 deadline poll guard，在每次业务 poll 前拒绝已经过期的执行；Tokio timeout 只负责在业务 pending 时提供 timer 唤醒，不能单独承担这个准入条件。入站远端的绝对执行 deadline 在登记 task 前计算，首次 poll 延迟不延长预算。过期仍沿用原有 deadline、attempt timeout 或远端 Aborted 结果，不修改 wire。

取消与 deadline 只控制后续 poll。已经进入且不让出的同步代码不能被 Tokio 抢占，已经提交的外部写入也不自动回滚。

Map mapper 只持有 bounded input iterator、`MapSink` 和最多 `tasks.map.max_in_flight` 个 child admission future。`MapSink` 分批生成 Normal child，并受每 root/process 的 child items、payload bytes、result items、result bytes 和 batch limits约束；mapper必须 seal。每个 accepted child 最终产生一个 settlement。全部 child terminal 后生成固定大小 `MapReport { accepted, succeeded, failed, cancelled, deadline_exceeded, lost, attempts }`，五个 terminal 计数之和等于 accepted。全部 child 成功时 root 发布 `Succeeded(report)`；任一 child 非成功时发布 `Failed(TaskFailure::Children { report })`，报告仍可由调用方取得。报告不含 child list、key、result 或 error。Map 没有 reducer；mapper failure、root cancel、root deadline 或 root Lost 产生各自 root outcome。

MapReduce 复用相同 mapper、Normal child、route、retry 和 ledger。mapper sealed 且全部 accepted child terminal 后，coordinator 恰好进入一次 `Reducing`，即使 child outcome 混合成功、业务失败、取消、deadline exceeded 或 Lost 也不跳过。reducer 读取按 child ordinal 排序的 bounded async stream `MapChildOutcome<R> { child_key, attempts, outcome: Arc<TaskOutcome<R>> }`；stream 每次只 pin 和 decode 一个受预算保护的 outcome，不会把全部 output 再收集成 `Vec`。消费后的前缀释放 graph pin，reducer output 执行一次 bounded encode。root cancel、root deadline、root Lost、shutdown、mapper failure或未 seal 跳过 reducer；最后一个 child settlement 与 cancel 并发时，只有 terminal/state CAS winner 可以开始或提交 reducer，late settlement不能把 `Cancelled`、`DeadlineExceeded` 或 `Lost` 改回成功。

### 10.5 Trigger、Cron occurrence 和 routing

trigger family 恰好是 `Now`、`At`、`After`、`Cron`，public API 用 `InstanceTrigger::{Now, At, After}` 和独立 `CronSchedule` 表达不同 cardinality。`submit`、`submit_at` 和 `submit_after` 各创建一个 Task instance并返回`TaskHandle<R>`；`schedule_cron` 创建一个 schedule并返回`CronHandle<R>`。Now进入external ready admission；过去或等于当前时刻的At等价于Now，`After(Duration::ZERO)`在encode与TaskId分配前以`InvalidTrigger`同步拒绝。其他At/After进入有界scheduled timer，超horizon或容量同步拒绝。timer到期前先取得ready ownership，再移动同一`Bytes` allocation并释放scheduled ownership；ready满时保留timer entry并由permit notification唤醒，不轮询。

`CronSchedule::parse`只接受UTC 5、6或7 field expression：5 field前置seconds `0`并追加year `*`，6 field追加year `*`，7 field原样规范化；TZ prefix、命名timezone和local-time解释全部拒绝。一次`schedule_cron`产生一个opaque `CronScheduleId`，最多1024个active schedule。`CronHandle<R>`本身没有Task result；每个UTC scheduled instant产生至多一个`CronOccurrenceId { schedule_id, scheduled_unix_millis, sequence: 0 }`，accepted occurrence恰好创建一个独立TaskId和typed handle。schedule cancel只阻止future occurrence，不取消已accepted Task。每条schedule在scheduling eligible set上独立使用HRW选择owner。owner loop在单一owned task中poll timer、membership、Seen transfer和bounded occurrence admission，不创建per-occurrence task。

HRW 只有在每个可能成为 owner 的进程都持有该 schedule 的 record 时才有意义。因此 `schedule_cron` 在返回前用 `KIND_TASK_CRON_ADMIT` 向全部具备 scheduling 资格的成员各发一次模板 ask，owner 另外每 30 秒轮转重宣告自己拥有的 schedule，让晚加入的进程在一轮内收敛。`CronScheduleId` 由 `(declaration identity, VERSION, 规范化表达式, payload, options)` 内容派生，接收侧按同一组字段重新派生并按自己的注册表 fail-closed 校验声明，因此重复宣告幂等，identity、`VERSION` 或字节上限不匹配时拒绝落地。本进程没有 scheduling 资格且没有任何成员接纳该模板时，`schedule_cron` 撤销本地 record 并返回 `CronScheduleError::NoScheduler`。

schedule id 可以在取消后重建时复用，handle 取消与发布失败回滚因此同时校验记录身份，不能撤销占据相同 id 的另一条记录。重建后的记录若命中仍保留的 occurrence TaskId，只推进该记录的时间游标；旧 occurrence 的容量和历史继续归原记录持有，重复接纳取得的槽位立即归还。

取消走 `CronPlacement::cancel_schedule`，facade 实现扇出给全部 scheduling 资格成员（不含本机），并发上限 8。它不按 HRW 收窄到单个 owner，也不受 `placement_agreement` 约束：每一份副本都要停，quorum 不成立时更需要广播出去。一轮的结果是 `CronRound { replies, unreachable }`，`unreachable == 0` 且每条 reply 都能解码才算 settle。第三方 `CronPlacement` 不实现它时默认空轮次，`N=1` 行为不变。`LocalCronControl::cancel` 在 `CronRuntime` 一把锁内完成读代次、停本地 record、写 pending tombstone，再用实际取消掉的代次扇出一轮并 settle；一轮没收齐返回 `CronControlError::Unavailable`，主循环随 30 秒重宣告周期重跑 pending 取消。「已取消」只以取消决定为来源：本机 admission 永久失败或 fence dropped 的 record 不参与对端的取消判定，单机失败不会放大成全集群取消。

每条 record 带 incarnation，随 `CronAdmitRequest`、seen handoff 与取消帧一起上线，前两者是尾字段，旧进程发来的帧补零解码成第 0 代非探针。`CronAdmitReply` 新增 `Present(g)`、`Cancelled(g)` 与 `Unknown` 三个判别，索引 0/1/2 保留给既有的 `Accepted`/`AlreadyPresent`/`Rejected`。`schedule_cron` 的发布最多 3 轮：对端持有更高代次就采纳它，对端已取消这一代就跳到取消之后重发，轮次耗尽返回 `AdmissionTimeout`。跨代 seen handoff 一律 `Stale`，否则上一代的 seen window 与 cursor 会盖掉新一代的调度进度。取消帧走 `KIND_TASK_CRON_CANCEL`，严格 `decode_bounded`，没有需要补零兼容的旧帧。兼容只有单向：新进程能解旧帧，旧进程会把 `probe = true` 当成真实 admit 落地，因此携带 incarnation 与 probe 的 Cron wire 与之前的 binary 不能同集群运行，滚动升级必须整批替换，与 Resident release fence 的口径相同。

tombstone 是每进程有界的 LRU，容量与 `tasks.cron.schedules` 相同，`Pending`（本机发起、还没收齐）与 `Passive`（已确认）两态，逐出按最近命中排序、先逐 `Passive`，计入 `kxed_task_cron_tombstone_evicted_total{state}`；更高代次落地只清 `Passive` tombstone，`Pending` 保留原代次继续重试。取消轮次计入 `kxed_task_cron_cancel_total{outcome}`，调用方直接发起的轮次记 `settled`/`unavailable`，后台重试轮次记 `retry_settled`/`retry_unavailable`。

resume fence 由主循环 1 秒心跳驱动，检测排在本轮触发之前。一拍心跳到期后又过了 `tasks.cron.resume_fence` 仍没被处理（阈值为一个心跳加 `resume_fence`）时全部 active record 置 suspect，`due()` 对 suspect 返回 `None`，它们既不进入到期扫描也不进入主循环 timer；suspect record 也不参与重宣告，本机认知还没重新确认时重宣告等于替集群做主。重新确认走 `CronPlacement::probe_schedule`，帧是 `probe = true` 的只读 admit，轮次结构与取消相同（默认实现把 `announce_schedule` 的回话包成 `unreachable == 0`），接收侧只回报自己知道的代次，不落地任何状态。每一拍心跳只要还有 suspect 就再推一批 `cron_transfer_limit` 条，直到清空；fence、重宣告与取消重试各自单槽在飞，上一轮未完成就跳过本拍。结果分五类计入 `kxed_task_cron_fence_total{outcome}`：`cancelled`（对端确认这一代已取消，本机就地落地取消）、`adopted`（对端持有更高代次，本机换代；代次只增不减）、`confirmed`（对端确认还在，或 replies 为空且 `unreachable == 0` 即没有可问的对端）、`unresolved`（任一对端不可达或回话解码失败，保持 suspect 等下一拍）、`dropped`（每个对端都成功回话且都说没有这条 schedule，本机停掉自己那一份但不写 tombstone，因为没人确认过它被取消）。

每条schedule的Seen window固定最多8项，catch-up、pending transfer和每轮scan各最多32项，同时accepted occurrence最多1024项。owner迁移使用单调revision和acknowledged handoff；旧target的late Ack不能删除新snapshot。capacity满时cursor停在最后一个accepted/Seen occurrence，不静默跳过。归属判定返回 `Unavailable` 时主循环以 250ms 退避等待而不是热自旋，occurrence 槽位改用非阻塞获取，一个满载的 occurrence 预算不会冻住整个 cron 循环。crash、wall-clock变化和owner收敛仍可能重复或丢失 occurrence：接管发生时若接任者cursor落后于已触发位置，最多重复`tasks.cron.catch_up_limit`（默认32、上限32）个occurrence，超出部分由catch-up直接跳过；默认occurrence idempotency key由schedule identity与occurrence id组成，但ledger是进程内内存态，跨进程接管时不去重，需要跨进程幂等的副作用必须由业务用同一个occurrence id做durable条件写。

`TaskOptions::with_affinity(TaskAffinity)` 让一次提交带上放置亲和。`FabricTaskAdapter::route(Some(affinity))` 用与 Resident 归属完全相同的 `placement::key_digest(namespace, key)` 和相同的候选集 `resident_hosts()` 做一次 `hrw_winner`：赢家是本机返回 `TaskRoute::Local`，是别的进程返回 `TaskRoute::Affine`。`Affine` 与 `Remote` 共用同一条跨进程发送路径，只有目标的选法不同：`execute_remote` 收到 affinity 时只打 HRW 赢家这一个目标，发送前被拒时在同一目标上最多重试 3 轮且不加退避（吸收一次 session 抖动，真正的退避由 `RetryPolicy` 在下一个 attempt 提供），耗尽后返回 `RemoteExecuteError::AffinityUnavailable`。coordinator 把它按「结果未知」收尾并单独计数，不回落本机执行，本机多半没有这个 key 的实体，在本机跑等于把亲和当成不存在。

放置面 degraded 或候选集为空时算不出亲和目标：`route` 返回 `Local`（本机没有 execution 资格时返回 `Remote`），`execute_remote` 退回按 queue depth 选路。两处同源，都是「退化而不是失败」：Task 自己有 `RetryPolicy` 与 ledger，整条链失败比多跑一次更糟。亲和因此是 best-effort 提示：Task 没有 Resident 的租约与 fence，框架不为亲和 Task 提供串行化、抢占或双写防护。

`TaskAffinity::new` 在构造期 fail-closed：`namespace` 非空 ASCII 且不超过 256 字节，`key` 非空、合法 UTF-8 且不超过 256 字节；跨进程帧上的 affinity 在 `Deserialize` 时按同一组判据重建，越界的值进不了放置判据。key 必须是 UTF-8 是因为 `key_digest` 的 id 参数是 `&str`，非 UTF-8 的 key 永远算不出与实体一致的 digest。错误只报违反了哪一条边界，不带 namespace 或 key 内容，亲和 key 就是业务实体 id。`RemoteExecuteRequest::affinity` 是尾字段，postcard 按顺序解码，旧 coordinator 发来的帧按 `None` 补齐，新帧发给旧进程时多出的尾字节被忽略；落点本来就由 coordinator 选定，旧进程不读它也不改变执行结果。声明期从 `MAX_REMOTE_ENCODED_BYTES` 里扣掉 `AFFINITY_ENVELOPE_OVERHEAD`，满额 payload 带上 affinity 也不会在远端超帧。

`TaskFabricAdapter` 从 accepting、connected、generation/capability匹配的有界 snapshot选择 execution/scheduling route，相同queue depth以NodeId稳定打破平局。负载来源是 `RuntimeViewPlugin` 每 100ms 采样一次本机 `TaskService::queue_depth()` 并经 `FabricHandle::set_queue_depth` 发布的 gossip 值。N=1返回local route；N>1的root coordinator留在接纳进程，Normal root与Map child可remote execute。

idempotency ledger 属于接纳提交的那个进程，不按 scope 路由到统一 coordinator：同一个 `(declaration identity, key)` 在两个进程上分别提交会各自创建一个 Task，两个 handler 都会执行。pending root 固定在原 coordinator 直到 terminal；当前实现没有 graceful coordinator handoff，crash 会丢失内存 ledger，符合 non-durable 声明。远端执行目标只有在完整预留 ready byte、result byte 与 running 并发槽之后才算接纳；`Rejected`、reject 或失联不遗留 peer credit、frame、ledger 或 permit。业务API不暴露NodeId、generation、tell、ask或owner选择。

`KIND_TASK_EXECUTE` 携带完整声明 identity（kind、identity、`VERSION`）与执行上下文（TaskId、attempt、`TaskOrigin`、context deadline、幂等 key、result 上限）。接收侧按自己的注册表解析 runner，并验证 payload 与 result 上限符合接收端声明；kind、identity、version、mode 或容量不符时在执行前返回 `Rejected`。接纳共用本机 ready/result 预算，running 则使用独立的远端并发槽，默认上限与 `tasks.concurrency` 相同；同时承担本机执行与远端执行的进程，总并发上限是两者之和。远端 `TaskContext` 的五项保持 coordinator 给定的值。handler 在独立 task 内运行，源端 ask future 被 drop 时通过 `ctx.cancellation()` 协作取消，配额随 handler 一起释放。传输失败分三类处置：发送前拒绝（`Busy`、`PeerDead`、`NoRoute`、远端 `Rejected`）表示帧从未到达 handler，源端在同一 attempt 内本地执行；`Timeout` 与 `Interrupted` 表示结果未知，按 `RetryPolicy` 处理；远端 panic 还原为对应 `TaskFailure`。这些结局分别计入 `kxed_task_remote_execute_total{outcome="executed|fallback|indeterminate|panic|no_executor|affinity_unavailable"}`，瞬时错误不折成终态 `Lost`。

Fabric 的 Task 负载采样同时包含本机队列与执行项、远端 running 槽占用。`kxed_task_running` 也包含远端槽占用；仅承担远端执行的进程不会以零负载参与后续选路。远端计数读取既有 semaphore 的可用容量，不新增每次请求的全局锁。

### 10.6 双 admission gate、drain 和无持久化保证

Task runtime分别维护external root gate和internal child gate。shutdown先关闭external gate与Cron occurrence admission，从membership/session eligibility同步摘除本进程；已经接纳的Map/MapReduce root继续通过internal gate提交其Normal child、retry和settlement，但不能创建新root。drain等待scheduled/ready、running attempt、coordinator、child settlement与正在提交的一次reducer，共用PluginManager绝对deadline。

drain成功后关闭internal gate。deadline到达则先关闭internal gate，再原子cancel所有非terminal graph、跳过未开始的reduce、drop late result、abort并joinowned task。所有terminal、cancel、deadline、panic、decode/encode error、stale/duplicate settlement、remote reject、handoff rollback、TTL eviction和forced drop路径都由RAII精确释放root、child、queue、result item与byte permit；任何路径不得double-release或遗留gauge。Task、timer、Cron Seen、coordinator和result ledger都只在内存中，进程crash或force kill不提供接管、replay、durability或exactly-once。

`TaskService::shutdown_for` 在等待 scheduler 前，原子关闭远端任务登记并请求取消已登记任务。远端执行的 spawn 与登记使用同一关闭锁；退出前已开始等待容量的请求也不能在关闭后启动 handler。退出随后等待 `TaskTracker` 确认 handler future 已析构，ready/result/running 配额才算释放。完成任务不由 tracker 缓存结果。此等待要求业务 future 的每次 poll 有界，Tokio abort 不能抢占同步阻塞代码。

## 11. Result dispatch 和 Event

### 11.1 Result dispatch

eligible set 由启用 `tasks.execution.enabled` 且 execution gate 仍 accepting 的进程构成。queue depth最小者获选，相同depth使用NodeId稳定打破平局。route selection后建立统一deadline；目标为本机时在该deadline内直接调用registration，目标为远程时把剩余预算交给Fabric ask。

本机 typed dispatch 与本机 DispatchRoute 共用 poll guard，每次执行业务 future 前检查绝对 deadline。已经到期时直接返回既有 timeout，不因为业务 future 立即就绪而执行它。外层 Tokio timeout 只负责 pending 期间的 timer 唤醒。该边界不抢占单次同步 poll，也不撤回此前已经提交的副作用。

参数按0个、1个或tuple编码。远端handler成功执行后通过Fabric Reply的`ok=true`分支返回postcard `DispatchReply<T, E>`，其中`Ok(T)`与`BusinessErr(E)`是互斥tag；调用侧恢复原`Result<T, E>`。Fabric Reply的`ok=false`只表示解码失败、未注册、panic等基础设施错误，不能承载业务`E`。超大Reply使用专用ReplyTooLarge control结果，不构造非法frame。超时表示调用方停止等待，不证明函数未执行。result dispatch不创建TaskId，不进入Task retry、result TTL或graph settlement。

### 11.2 Event

每个 `EventOn` registration 创建独立容量 256、payload budget 1MiB 的 mpsc queue 和单 consumer task；全部 subscriber 共享 64MiB process payload budget。每个唯一 payload 只取得一个 process permit 并放入共享 lease，fan-out 只 clone `Bytes` 和 lease；每个已接纳 delivery 再持有 subscriber permit 到 handler 完成。因此同一 payload 的 N 路 fan-out 不被误算成 N 份物理 allocation，不同 identity 的慢 consumer 也不能累计到 16GiB 理论队列。subscriber registry 使用 64 个 identity hash shard，每个 identity 的 sender 在启动后冻结为 `Arc<[EventSubscriber]>`；emit 在 shard lock 内只做一次 Arc snapshot，全部 admission、`try_send` 和 drop metric 在锁外执行，Closed 时再短暂锁回并重建该 identity 的 slice。Fabric 不再持有 legacy dynamic topic subscriber map。注册表和 Fabric Event topic 都使用完整 `module_path::TypeName` identity，不同 module 的同短名 Event 不会交叉投递。

跨进程那一份字节套 identity 加 version 信封：`EventFrameHead { magic, identity, version }` 用 postcard 编码，payload 以 tail 形式附在头后不再套长度前缀，接收方按头长切片零拷贝取回。5 字节 varint magic 常量前缀让接收侧把没有信封的裸 payload 一眼判成坏帧而不是错解。接收侧 identity 命中订阅后逐字比较 version，不匹配则静默丢弃并让 `kxed_event_version_mismatch_total{identity}` 加一，同时写一条只含稳定分类与 identity 的 warn。丢弃而不回错是有意取舍：Event 是 fire-and-forget，发送方没有应答通道能承接拒绝，把错误回传给本机 mailbox 只会污染日志而救不回那一帧。帧解不开或 identity 与 topic 不同名是坏帧而不是版本取舍，返回 `NoRoute` 并计入 `kxed_event_wire_reject_total`。本机 fanout 不经信封：`emit` 把原始 payload 直接交给本进程 subscriber，同一个 binary 内版本恒等。信封占同一个帧预算，因此单 Event 有效 payload 上限收窄为 `MAX_PAYLOAD - 13 - identity.len()`，超限在本机 fanout 之前就返回 `TooLarge`。

subscriber item/byte 或 process byte admission 满时丢弃相应投递并增加 event drop；固定 `scope=process_bytes|subscriber_bytes|subscriber_items` counter 区分原因，`kxed_event_inflight_bytes` 读取 process permit 用量。Closed subscriber 被移除。consumer 在原 task 内把 payload 直接移入 bridge，并显式把两级 permit 保留到 handler 完成，不创建 per-event task 或 payload copy。`DecodeRejected` 不调用 handler，增加无 label 的 `kxed_event_decode_reject_total` 并写包含稳定分类和静态 identity、但不含 payload 的 warn。每次 bridge 调用有 unwind boundary，panic 增加 `kxed_event_panic_total`；decode reject 或 panic 后 consumer 都继续处理下一条 Event。handler future 在 task-local scope 中直接 poll，因此 `TaskService::submit` 和宏生成 submit method 都不能从 `#[on]` 接纳 Task。handler task 由 Runtime 持有并在 shutdown join。Event 不做 replay、retry 或持久化。

Event 的发送顺序为 body 预算预检、service 准入检查、完整 frame 编码、本机 fanout、Fabric tell。完整 frame 编码包含 identity、version 与 payload 的总长度检查，发生在第一次本机 enqueue 前；body budget 的饱和减法不能证明空 payload 的信封一定可编码。这只提前已有的一次 frame 编码，不增加编码次数或 payload 副本。

Event capability 与 facade 的 bounded postcard writer 都只把 `SerializeBufferFull` 映射为 `TooLarge`，其余编码错误映射为 `NoRoute`。普通 body、带前缀 body 和 UDP 的不同尺寸预算保持原样，错误分类不改变编码次数，也不把失败的半成品交给投递路径。

facade 的 Fabric accepting closure 读取 PluginReadiness，全图 Active 提交前 Event 因此拒绝接纳。直接组装 EventPlugin 时，`EventPlugin::start` 把 kxed-core 发放的 `PluginActivation` 绑定进 EventService；`is_accepting()` 在 plugin 自身 open、health failure 与 Fabric accepting 之外还要求该 activation 处于 Active，只有全部 plugin ready、health 复检通过且 manager 提交全图 Active 之后才为真。direct assembly 因此不依赖 facade 的启动屏障，同样在启动提交前拒绝 emit 与 accept：service startup 失败或 rollback 之前不会有已入队的 Event 被 subscriber 提前执行。未绑定 activation 的 standalone `EventService::new` 视为一直 active。

## 12. Resident 放置与接管

### 12.1 候选集与 quorum

`FabricHandle::resident_hosts()` 从 membership 投影计算放置候选集：`accepting`、具备 `EXTERNAL_ROOT` gate、具备 Task execution capability 且 `resident_hosting` 的成员加本机，按 NodeId 升序，不依赖 TCP session。它同时给出 `PlacementAgreement { view, agreeing, quorum }`：`view` 是本机投影指纹，`quorum` 来自 `fabric.placement.quorum`。`agreeing < quorum`、候选集为空、活节点超过 32、或 quorum 持续不是活节点数的多数派都返回 degraded 及其原因（`Quorum`、`Empty`、`OverLimit`、`QuorumUndersized`）。`fabric.placement.quorum` 在 `FabricConfig` 解析时 fail-closed：seeds 非空要求 `>= 2`，seeds 为空只接受 `1`；另外声明了 `fabric.placement.expected_nodes` 时要求 `quorum * 2 > expected_nodes`，把「配错 quorum 会选出两个 owner」从部署 manifest 下沉到框架启动校验。

没有声明规模时配置层比不了实际规模，复核落在 mesh tick，并刻意用两个不同口径。告警口径用活节点数高水位：`peak > 1 && quorum <= peak / 2` 时 `kxed_fabric_placement_quorum_undersized` 置 1 并写一条 error。用当前值会让告警恰好在最危险的一侧熄灭，因为对称分区后少数派一侧的 `observed_nodes` 同样缩小，判据在那一侧反而不成立。高水位只增不减，真实缩容后由 `reset_peak_live_nodes()` 显式复位，不做基于时间的自动衰减。fail-closed 口径用当前 `observed_nodes` 并要求连续成立 `QUORUM_UNDERSIZED_GRACE`（30 秒）：满足后 `resident_hosts()` 返回 `QuorumUndersized`，放置面停止发放新归属。这里不能用高水位，它不衰减，一次滚动扩容的瞬时峰值会把放置面永久关死；30 秒 grace 让滚动扩容与冷启动正常经过 undersized 而不制造放置中断。

`agreeing` 不读 gossip 里的 `placement_view` kv 副本：那份副本只在值变化时才推进版本，稳态下可以停留在任意久之前的一次视图变化，两个进程能各自用一份陈旧副本同时凑满 quorum、在不同候选集上算出不同 owner。`agreeing` 改为读每个 mesh tick（100ms）由 `publish_placement_view` 经 `KIND_PLACEMENT_VIEW` 直接 tell 给每个成员的本机指纹，接收方记录 `(digest, 接收时刻)`；`agrees(peer, view)` 要求记录的 digest 与本机当前指纹相等且未超过 3 秒 TTL 才计入 `agreeing`，成员离开投影时对应记录随之清除。这条探针跳过应用 mailbox，不进入 handler 路由。

声明了至少一个 `#[resident]` 时，`residents.hosting.enabled = true` 与 `tasks.execution.enabled = false` 的组合在 `ResidentPlugin::start` 就 fail-closed：候选集要求 Task execution capability，这样的进程会宣称 `resident_hosting` 却永远进不了自己的候选集。

同一份候选集上的 HRW 结果对所有非 degraded 进程一致：`agreeing >= quorum` 时，本机指纹在过去 3 秒内被至少 `quorum` 个成员（含本机）直接确认过，而候选集是投影的纯函数，指纹相等意味着投影逐字段相等；这条一致性受 3 秒 TTL 与网络延迟约束，不是瞬时线性化。Cron owner 判定（`FabricCronPlacement::ownership`）与 Seen handoff 同样在 agreement 不成立时返回 `Unavailable`。

### 12.2 视图、租约与 admit

`kxed-resident` 的 watch loop 是 `subscribe_membership()` 的唯一消费者：每次 epoch 变化或 `lease_tick` 重算一份 `PlacementView`（候选集、epoch、degraded、`since`、窗口内离开的节点），先发布视图再刷新租约，degraded 时不刷新并把重算间隔缩短到 `min(lease_tick, 25ms)`。租约一旦失效（`primed` 且 lease 过期），watch loop 在下一轮 tick 立即先对全部 slot 发 `Relocated` 并等 `active == 0` 才允许续约，回收判定排在 degraded 早退之前，不等视图恢复非 degraded，多数情况下这一轮的视图仍是 degraded；每次失效只回收一轮（`kxed_placement_lease_teardown_total`）：失效期间别的进程可能已接管，残留 actor 的内存状态不能再当 owner 使用。每个激活 slot 记住 `verified_epoch`：命中时 `admit()` 只做租约校验与视图指针读取，未命中且非 degraded 才重算 HRW 并回写。视图发布后 watch loop 每轮最多检查 256 个 slot，用代际标记跨 tick 连续轮转直到覆盖本轮视图下的全部激活实体，覆盖性不依赖表的迭代序；未跑完期间 tick 间隔缩短到 `min(lease_tick, 25ms)`。`SweepPlan` 在轮次开始时一次性拍下全部 `(shard, key)` 快照，之后每次采样只从游标继续走 `limit` 条，因此跑完一轮是 O(n)；没有它每次采样都要从第 0 个分片重扫全表，一轮的代价是 O(n²)。快照是这条路径的内存上界，最多 `residents.capacity.instances` 个 key，只在该轮期间存在。正确性只由 `route()`/`admit()` 保证：判定某个 key 归属其他节点时主动让出本机残留 slot，sweep 只做主动回收。

`route()` 把「本机是否 owner」与「不是的话谁是」放在同一次视图快照里判定；`ResidentRef::call` 与入站 `KIND_RESIDENT_CALL` 走同一个 `route()`。进程首次成功刷新租约前为 bootstrapping，调用方在截止时间内等待而不是终局失败。

入站 Resident call 与 notify 在业务解码和 route 之前检查本机声明的 call 字节上限。call 超限使用既有 `TooLarge` 应答；notify 超限使用既有 codec drop 指标，不冷激活、不入邮箱、不转发。调用方的声明或编码检查不能替代 owner 的容量边界。

`route()` 是唯一冷激活入口，框架不保存实体清单，因此没有「获得归属即自动 activate」的因果链；`ResidentService::subscribe_placement()` 发布视图 epoch 变化，`ResidentRef::owned_locally()` 是不触发冷激活的纯归属查询，两者组合让业务在自己维护的清单上驱动重建，见 `docs/RESIDENT.md` 5.4 节。`ResidentCtx::ownership()` 提供归属失效信号（`OwnershipToken`），供业务的自驱读循环与 `deactivate` 之外的外部 IO 竞争，见 `docs/RESIDENT.md` 3.3 节；`fence()` 只保护外部存储 CAS，不覆盖这一层。

冷激活在分片锁内提交 slot 前再次检查 closed、冷激活准入、视图 epoch 与租约代次。slot 提交完成并释放分片锁后才 spawn actor。actor 的 cleanup guard 在 spawn 前构造，覆盖尚未被 poll 就取消的路径；正常结束、panic、取消或 runtime 销毁都撤销归属，并按 fence 移除本次 slot、归还容量。最后一个 ResidentService 被 Drop 时同步关闭准入并广播归属撤销与 Shutdown，避免 actor 保留的 table 让 inbox 永远保持打开。同步 Drop 不等待 async deactivate。

`ResidentPlugin` 声明 `CleanupBarrier::Shutdown`，drain 在有界预算内等待在册实体归零并为强制取消预留一段窗口；预算耗尽时同步 abort 全部 actor 并在预留窗口内 join，返回包含剩余实体数与 join 结果的 cleanup error。shutdown hook 再做一次 abort 加有界 join，返回时残留 actor 的 future 已经析构而不是被进程退出丢弃。

### 12.3 接管门控

`Absent -> Claiming` 只在 `route()` 判定本机是 owner 且没有 slot 时发生。takeover window 是 `max(lease_ttl + claim_grace, 1s)`；1 秒下限来自 fence 的秒基数分辨率，见下文。`fabric.seeds` 为空且运行期从未观察到远端成员，或 `max(view.since, ready_at, quiet_since)` 已过去一个 takeover window，直接激活，其中 `quiet_since` 是最近一次租约失效后续约的时刻，冻结恢复的进程因此不能凭「视图没变」跳过握手；观察到过远端成员的观察位一旦置起就不回落。否则本次调用返回 `Unavailable` 并后台发起握手。前任集合是当前候选集去掉本机加窗口内离开的节点，不按 HRW 裁剪。每个前任经 `ask(KIND_RESIDENT_RELEASE)` 解析：`Released`/`Absent` 清除；`Retained`/`Busy` 退避重试；传输层不可达且已离开视图则等到 `left_at + takeover window`；不可达但仍在视图只能重试。全部清除后再等 `ready_at`（max(进程就绪时刻, `quiet_since`)，租约失效后续约会重置 `quiet_since`）加一个 takeover window，覆盖启动前就已离开、本进程从未见过的前任；等待期间每次醒来都重算锚点，中途发生的租约失效立刻延长等待而不是提前放行。`(视图 epoch, 租约代次)` 都未变才把 key 标为该代次的 `Cleared`；任一维度变化记 `stale`，超窗记 `timeout`，二者都放弃本轮。进行中的握手 key 数以实例上限为界，每条带一个 takeover window 长度的 TTL 并由租约 tick 周期清扫。单个 key 对多个前任的探测经 `buffer_unordered(residents.placement.claim_concurrency)` 限流，任一前任未清除即短路：一次再平衡会让大量 key 同时冷激活，每个 key 又向全部前任扇出，无上限并发直接打爆对端 peer credit，握手集体退化成背压。前任回背压（`AskErr::is_backpressure`）时在同一前任上按指数退避加抖动重试并计 `claim_total{outcome="backpressure"}`，熵源取前任 `NodeId` 低位而不是 `rand`，同一批握手错开的方式可复现；背压既不算清除也不退化为等租约。`AskErr::may_have_executed` 的应答判未清除并放弃本轮，重试换不来更强的结论。

接收 release 的一侧只依赖自己的视图：没有 slot 不等于不是 owner，先按视图复核，仍是 `Local` owner 回 `Retained`，只有视图已不认为自己是 owner 才回 `Absent`；有 slot 时同样先复核视图，仍是 owner 回 `Retained`，否则触发 `Relocated` 停用，`release_timeout` 内完成回 `Released`，否则 `Busy`。

### 12.3.1 fence 的跨节点单调

`ctx.fence()` 的高 32 位是本次激活时刻的 unix 秒，低 32 位是同一秒内的自增序列；同进程内由一个原子高水位保证严格递增，墙钟回拨只让低位继续走。跨节点分两条路径：走 release 握手时，`ResidentReleaseReply` 的四种 outcome 都携带前任当前的 fence 高水位，接管方在激活前 `fetch_max` 吸收它；跳过握手时拿不到前任高水位，改由 takeover window 的 1 秒下限保证接管方的激活秒严格大于前任的激活秒。因此合同成立的前提是集群时钟偏斜小于一个 takeover window，这是 fence 唯一的外部依赖。`ResidentReleaseReply` 从单个 outcome enum 变为 `{outcome, fence}` 是不兼容的 wire 变更，滚动升级必须整批替换 binary。

### 12.3.2 tick

`Resident::TICK_INTERVAL` 非零时 actor loop 里多一条 `Interval` 分支。tick 与 `handle`、shutdown、relocate、idle 在同一个 `biased` `select!` 里竞争，因此 `&mut R` 的独占性对 tick 与 `handle` 同时成立。tick 执行期间继续等待 shutdown 与 relocate；任一信号到达时先取消 tick future，再进入 `deactivate`。等待外部事件的 tick 不能阻止实体让出与进程退出。取消只停止 future 后续执行，已经提交的外部写入仍由业务通过存储 fencing 保护。

空闲判定用循环外维护的绝对截止点，只有真正收到 envelope 才前移；tick 分支绝不碰它。当前回调结束后，已到期的 idle 优先于下一次 tick，持续逾期的 ticker 不会阻止空闲回收。每次进入事件选择前统一检查 `ctx.stop()` 与 `ctx.supersede()`，tick 请求停用后无需再等一个业务调用。tick 的 `Err` 与 panic 只增加 `kxed_resident_tick_error_total` 并写日志，不停用实体；panic 边界同时覆盖回调构造与 future 执行，避免 actor 退出后留下不可达 slot。ticker 用 `MissedTickBehavior::Delay` 并从 `now + interval` 起算，恢复后不连续补跑积压的 tick。

### 12.3.3 调用侧的有界重试

`ResidentRef::call` 与 `call_until` 在 `call_attempt` 之外套一层有界重试。`retry::is_retryable` 只接受 `Unavailable` 与 `Busy`：这两类确定没有进过任何 handler，其余全部终局，`Timeout` 与 `Interrupted` 的 owner 可能已经执行。重试要求把 `R::Call` 原样交回：`R::Call` 不要求 `Clone`，本地 mailbox 的 `try_send` 两个失败变体都原样归还被拒的值，远端路径同理；交不回来的路径就没有第二次尝试。退避是指数增长加半程抖动，实际等待落在基数的 50% 到 100% 之间，熵源是这个 key 自己的放置 digest 而不是 `rand`，同一实体的重试节奏可复现。整个循环受同一个 `call_deadline` 约束：下一次退避会越过 deadline 时立刻返回上一次的错误，绝不为了重试而超时。每次真正发生的重试计 `kxed_resident_call_retried_total`。

入站路径的 `route_after_priming` 做对称的事：`RouteError::Bootstrapping`（本机还不知道自己是不是 owner）不是终局，在 `placement_release_timeout` 内等 `wait_primed` 后重判一次。`validate()` 保证该值严格小于 `call_timeout`，等待因此不会把调用方的 ask 拖成语义更差的 `Timeout`。折成 `NotOwner` 会让调用方在启动窗口里白白耗光重定向预算，而这段窗口每次成员变化后都必然出现一次。notify 走同一条判定，等满仍未就绪时计 `kxed_resident_notify_dropped_total{reason="bootstrapping"}`，与「已知没有可用 owner」的 `unavailable` 分开。

### 12.4 终局错误与 notify

`AskErr` 与 `AckErr` 各提供 `is_never_delivered()`、`is_backpressure()`、`may_have_executed()` 三个互斥且完备的谓词，判据是一个穷尽 match，新增变体在那里编译失败（见 [`FABRIC-TRANSPORT.md`](FABRIC-TRANSPORT.md)）。Resident 接管握手与 Task 远端执行都直接读这三个谓词，不各自抄一份 match。`AskErr::Interrupted` 与 `AckErr::Interrupted` 表示请求已交给传输层、应答到达前 session 或进程关闭；`PeerDead`、`Closed` 仍是发送前拒绝。Resident 把前者映射为终局 `ResidentCallError::Interrupted`（facade result dispatch 映射为 HTTP 502），只对后者重定向。owner 侧 handler 超时编码为 `ResidentCallReply::Timeout`（追加在枚举末尾，不移动既有变体编号），映射为 `ResidentCallError::Timeout` 且不重定向；与容量拒绝的 `Busy` 区分开，因为超时时 handler 可能已经部分执行，`Busy` 语义上仍保证从未执行。该变体是不兼容的 wire 变更，滚动升级必须整批替换。notify 走 `tell_acked`，接收方若按自己视图不是 owner 则以 `hops + 1` 转发恰好一跳，第二跳不命中则丢弃并计入 `kxed_resident_notify_dropped_total{reason}`。

## 13. Fabric 本机路径

Fabric 的本机投递路径创建与 N>1 相同的 local mailbox、ask table、ack table 和 deadline wheel。零配置进程仍在 loopback 绑定 gossip 和 Fabric TCP listener，但本机目标直接进入 local mailbox，不经过 socket。

本机 mailbox 使用容量 4096 的 flume channel，并由全进程 16MiB byte budget 约束 queued payload。byte permit 随 entry 持有到 consumer dequeue 或 drop：

- Tell `try_send`，Full -> Busy，Disconnected -> Closed。
- Ask 先占 corr slot，再入本机 queue；handler 受全进程共享的 1024 permit 限制。
- local worker 用内部 `FuturesUnordered` 持有并发 Ask，Tell 在 Ask 等待 permit 时仍可继续；每个 Ask 不创建独立 Tokio task 或 registry entry。panic 由 future boundary 捕获并返回 `AskErr::Handler("handler panic")`，不杀 local worker。
- 本机 payload 保持 `Bytes`，不经过节点 frame codec 和 socket。Task input 在 admission 时已经完成唯一一次 encode，本机路径不保留 typed payload，也不宣称零 serialization。

这条路径保证 N=1 不是网络化 cluster 的特例模式，而是同一 runtime 的最短执行路径。

## 14. Fabric 成员和 mesh

### 14.1 成员面

成员面使用 chitchat 0.13、`ProtocolVersion::V0` 和 UDP transport。同一执行面升级到其他 protocol version 前，所有进程必须先具备兼容 decoder。每个进程发布：

```text
node_id, generation, gossip_advertise
fabric_addr
capabilities
task_gates
resident_hosting
placement_view
queue_depth
conn_count
```

`placement_view` 是本机 membership 投影的指纹：按 NodeId 排序的 `(id, generation, accepting, task_gates, capabilities, resident_hosting)` 经 blake3 派生，不含 queue depth 与 conn_count。它让对端判断自己与本机是否看到同一个集群，是 Resident 与 Cron 单 owner 放置的一致性依据。

配置：

| 项 | 值 |
|---|---|
| gossip interval | 500ms |
| phi threshold | 8.0 |
| sampling window | 1000 |
| max interval | 5s |
| initial interval | 500ms |
| dead node grace | 3600s |
| marked-for-deletion grace | 15min |

extra liveness predicate 要求 `fabric_addr` 可解析且不是 unspecified 或 multicast。相同 NodeId 只保留最大 generation。成员 view 是 session 创建和销毁的事实来源，TCP EOF 本身不伪造成员存活结论。

配置 `fabric.psk` 时，上面每个 kv 的 value 后附一个绑定 `cluster_id`、`node_id`、generation、gossip 地址与 key 名的 keyed MAC。MAC 缺失或不符时该 kv 按缺失处理；因为 `fabric_addr` 缺失直接丢弃整条 peer，未认证成员既进不了 membership 投影也不计入 `observed_nodes`，并累加 `kxed_fabric_gossip_auth_reject_total`。chitchat 0.13 的 `ChitchatEnvelope` 序列化是 crate 私有的，因此认证落在 kv 层而不是报文层：datagram 本身仍未认证，攻击者可以重放或丢弃报文，只是无法让伪造成员进入投影。

mesh loop 每 100ms 借用 chitchat 自己维护的 `BTreeMap<ChitchatId, NodeState>` watch snapshot，发布 Task queue depth 和 conn_count、清理离开或换代成员，并从已有当前 Session、Task execution capable 且 external gate accepting 的进程中预计算最佳远端 `(queue_depth, NodeId)`；新 Session 安装也立即刷新候选。固定 32-byte lowercase NodeId hex 使 logical NodeId 按数值连续有序，扫描时保留每组最新 valid generation、精确累计完整 live count，但只 retain 最小 32 个 candidate，额外空间为 O(32)。不再另外构造 O(observed nodes) HashMap、Vec 或排序副本。完整 live count 只进入 metric 和容量门禁；有界 candidate 一次生成 `MembershipProjection`，其中本机最多保存 31 个远端 peer，并内联保存预排序 Task execution/Cron scheduling eligible slice，projection 外的本机保存空 remote map。`ArcSwap` 原子发布后，gossip、dial、资格和变化判断读取 lock-free guard；topic、Presence、Task、主动 gossip 和 dial 都只消费该 projection。尚未建立可投递 Session 的成员不进入 Task route 候选。候选由只含原子标量的 seqlock 快照保存，不持有成员或 Session 的强引用；值未变化时不写快照。`least_busy` 以 O(1) 读取远端候选，只与本机原子 queue depth 比较，tuple 顺序保持 NodeId tie-break。只有 NodeId、generation、capability、admission gate 资格、`resident_hosting` 或 `placement_view` 投影改变时才推进 membership epoch；queue depth 独立更新负载快照，conn_count 只用于观测。启动前 3 秒主动 gossip burst，随后按 500ms cadence。seed hostname 持续重解析；seed 只引导加入，不参与 steady-state 路由。

### 14.2 数据面 session

每对活节点最多一条双向 TCP session。较小 NodeId 主动 dial，双方都可 accept；安装时在短 routing write lock 内重新核对当前 generation 和 capability、按 generation 去重并关闭旧 session。连接前交换固定 33 字节 Hello：magic、version、capability mask、NodeId、generation、Task admission gates。当前 Hello version 为 4，frame 层包含结构化 Reject；version 不同在 Hello 阶段 fail closed。只有当前成员 view 中允许的 peer 才能安装 session。

配置 `fabric.psk` 时 Hello 的 magic 换成 `KXEA`，后附 16 字节 CSPRNG nonce，随后交换 16 字节 MAC。MAC 的输入是 `角色 domain 前缀 || 本条 TCP 连接的 (initiator, responder) socket 地址 || 按角色排序的两个 Hello || 按角色排序的两个 nonce`：两端对同一条连接算出同一份 transcript，initiator 与 responder 用不同 domain 前缀，因此一侧的 MAC 不能当作另一侧的应答。responder 先验证对端 MAC 再发送自己的，不持 PSK 的探测方拿不到任何可搬运的 MAC。v4-mapped IPv6 地址在参与 MAC 前归一为 IPv4。dial 与 accept 两侧的鉴权失败都断开连接、累加 `kxed_fabric_auth_reject_total` 并写 warn。

在途 ask 与 ack 的归属键是 `(NodeId, session route token)` 而不是单独的 `NodeId`：只有登记在被关闭那条 session 上的条目被结算成 `Interrupted`，同一 peer 上另一条健康 session 的在途请求不受影响，重复 session 被拒绝时也不会误杀先建立的那条。不是本 session 登记的 Reply、Reject 或 AckBatch 一律丢弃并累加 `kxed_fabric_foreign_settle_total`。

每条 Session 保存成员 accepting 的原子镜像和单调 session route token。成员更新和 Session 安装由同一短 write lock 排序；离开、换 generation 和 accepting=false 先把相关镜像置 false，再发布新 route cache 并从当前 session map 移除旧 Session。I/O 导致当前最佳 Session 关闭时，close hook 只在 NodeId、generation、route token 全部匹配时原子清除对应标量候选，使健康本机立即重新成为可选路径，也不会让同 generation 的旧连接关闭清除重连候选；下一次成员采样再选择其他远端，不在关闭回调中扫描或取得路由锁。reader、writer 或 consumer 非 cancel panic，以及 Session 尚未关闭时意外正常返回，都由 owned monitor 关闭整个 Session 并记录有界 Fabric task failure；route 不会保留永久半断连接，readiness 同步失败。failure 文本只含稳定 task 名、task id 和 peer，不包含 panic message。remote enqueue 不再为每帧读取 membership handle 和 members map，只在当前 session map 上持有一次短锁，随后检查 closed、accepting 镜像和 Hello capability。cache 不持有 `Arc<Session>`；与退休竞态的旧引用只能得到 `Busy`、`PeerDead` 或 queue close，已有 count/byte permit 由 RAII 精确归还。

活节点上限 32。超过后 `kxed_fabric_over_capacity=1`，但只让放置面 fail-closed（`resident_hosts()` 返回 `DegradedReason::OverLimit`，Resident 与 Cron owner 拒绝新的激活与接管）；HTTP/WebSocket/业务 TCP/UDP 与本机 Task 不依赖候选集跨进程一致，因此 `is_accepting()` 不检查节点上限，第 33 个进程上线不会把整个大区一起 503。新 peer 建 session 时的 `sessions.len() >= MAX_NODES - 1` 容量拒绝不变，超限期间新节点连不上，等同于拒绝新节点而不是拖垮已在线的节点。错误日志只在进入超限状态时产生，恢复时记录一次状态变化。allowed projection 固定最多 32 个节点，成员 map 与 session 固定最多 31 个远端，不会因错误规模的成员视图放大业务 fan-out、owner 计算或 registry。`kxed_fabric_peak_live_nodes` 记录本进程见过的活节点数高水位，只增不减，需要 `#[doc(hidden)] reset_peak_live_nodes()` 显式复位；`kxed_fabric_placement_quorum_undersized` 的判据用这个高水位而不是当前 tick 的活节点数，否则对称分区后少数派一侧的 `observed_nodes` 同样缩小，`quorum <= observed_nodes / 2` 在少数派侧反而不成立，告警恰好在最危险的一侧熄灭。

## 15. Fabric frame 和队列

### 15.1 Frame

节点 frame 使用 u32le length-prefix。rest header：

```text
u8   flags and frame type
u8   reserved = 0
u16  kind
u128 id
u128 corr
u16  dest type
u16  dest length
u16  metadata length
bytes destination key
bytes metadata
bytes payload
```

frame type 包含 Tell、Ask、Reply、ReplyTooLarge、CancelAsk、AckBatch、Reject、Credit 和 Departing。Departing 无 payload，只在优雅退出关闭 session 之前发送一次，接收方据此标记对端已离开；abort 与 emergency stop 没有这一帧。Reject 只编码 Busy、Closed、NoRoute 和 TooLarge；PeerDead、Overloaded 和 Timeout 是 sender 本机状态，不上 wire。Node destination 是 16 bytes；User 和 Topic 是变长 key。Ask/Reply/CancelAsk 的 corr 是 correlation id；普通 Tell 的 corr 为 0，只有保留的 `KIND_CONNECTION_EVENT` 和 `KIND_BROADCAST_EVENT` 把它作为 128-bit Event codec tag。CancelAsk 禁止 destination、kind、id 和 payload；任何多余字段都是 protocol error。payload 不得超过 65536 bytes，destination key 独立受 u16 长度约束；wire length 不得超过固定 header、实际 destination key 和 65536-byte payload 之和。

生产路径的 Tell、Ask 和 Reply 是 4 段的 wire frame：固定 header、destination、metadata 和原始 payload。header 与 Node destination 只分配固定小块；User/Topic key、metadata 和 payload 通过移动或 `Bytes` 的 O(1) clone 共享，不 flatten 成新 contiguous buffer；metadata 分段上限 2KiB，只允许附着在 Task 传输 kind 13 到 25 和 `KIND_PLUGIN_SESSION` 上。control frame 保持 contiguous。fan-out 只 clone 分段 frame；向不同 Node 发送同一 payload 时，每个目标只构造小 header/destination。count 与 byte budget 按完整 wire 长度保留。writer 使用固定最多 `32 × 4 = 128` 个栈上 `IoSlice`，跳过空 segment，并在跨 frame、跨 segment partial write 后精确推进；write zero 关闭 session，不分配临时 Vec 或整批 flatten。

reader 只在完整读取 u32le length-prefix 和对应 frame body，并成功 decode 后把 Envelope 放入 inbound queue。EOF 留下半截 prefix、半截 body，或非法 length、flag、control header、destination、id 和边界时关闭该 session；该 Envelope 不调用 handler。先前已完整接纳的 frame 不回滚，进程内 queue 的丢失单位是一条 Envelope。这个中断边界不等同于 mailbox ack，也不提供 crash durability。

### 15.2 Outbound credit 和调度

每个 session 的应用发送 queue 为 256，初始 credit 256，outbound application frame 另受 8MiB byte budget 约束。发送 Tell 或 Ask 前同时保留一条 credit 和实际 encoded frame bytes；任一容量不足立即 Busy，enqueue 失败自动归还两者。byte permit 随 queued frame 移动，在 writer dequeue 或 drop 时释放。远端 consumer 取出普通 Tell 后立即释放 byte permit 和 credit；Remote Ask 按 15.3 延迟释放。累计 32 条或 1ms 后发送 Credit control。接收 credit 用 CAS 合并并要求结果始终 ≤256；重复、溢出或超额 grant 是协议错误并关闭 session，不允许绕过发送窗口。

writer 每轮按以下优先级发送：

1. CancelAsk。
2. due Credit。
3. AckBatch，每帧最多 32 个 id。
4. Reply。
5. Tell/Ask application frame。

CancelAsk 使用独立有界 control queue，不消耗 application credit，并可抢在已经形成但尚未写出的 application batch 之前。due Credit 已由自身累计 32 条释放或自身 1ms deadline 触发，因此作为独立 control batch 立即写入，不占 Reply batch 的 32 帧预算。其余帧从第一帧进入 batch 起计时，在 32 帧、8KiB 或 1ms 中最先到达的条件触发 partial-write-safe vectored I/O。后到的 AckBatch 和 Reply 仍排到已等待 application frame 之前。control 和 Reply 不依赖应用 credit，避免应用拥塞阻断释放容量、取消或 ask 结果。

远端 inbound queue 容量 256，并有每 session 8MiB application payload byte budget。信用失同步导致 count Full 时，reader 从同一个 bounded receiver 淘汰最旧 entry，释放它的 inbound lease、byte permit 和 credit，增加 `kxed_fabric_inbound_drop_total`，再以原 Envelope 所有权接纳当前 frame，连接不断且不复制 payload。被淘汰的 Ask 写结构化 Busy reject；Tell 按 at-most-once 语义丢弃。Ack 只证明生成 Ack 时 entry 已进入 mailbox，不提供免受该异常 overflow policy 淘汰的 durability。byte budget 不足在 admission 前拒绝当前 frame，acked tell 和 ask 写结构化 Busy，普通 tell 丢弃，不通过淘汰旧 entry 绕过 8MiB 上限。permit 随 entry 保留到 consumer dequeue、overflow eviction 或 drop。reader 对 Reply lane 只做非阻塞 admission；1024 个 Reply slot 全满时立即关闭失去读取进展保证的 session，不等待容量，因此其余 control frame 不会被一个 application frame 无限期卡住。

### 15.3 Ask 和 AckBatch

AskTable 容量 1024，键为 corr，保存 deadline 和可选 peer。共享 10ms deadline wheel 使用最小 deadline heap，只弹出已到期 slot，不在每个 tick 扫描整张 Ask/Ack HashMap，也不为每个 slot 建 timer；已完成 slot 留下的 stale heap key 由有界阈值触发重建，heap 不随历史吞吐无界增长。session death 只失败该 peer 的 slot；shutdown 失败全部 slot。caller `PendingAsk` 正常完成时只移除 slot，Drop 或 timeout时向原session尝试enqueue CancelAsk。deadline 是「不早于」而不是「不晚于」：ask/ack 的超时判定由该 10ms deadline wheel 驱动，落在 `[deadline, deadline+10ms)` 内到达的 Reply、Reject 与 AckBatch 仍按成功结算，不因刚好越过 deadline 而被判 Timeout。

每个 session consumer 用内部 `FuturesUnordered` 持有远程 Ask，并由容量 1024 的 remote registry 定位正在等待或执行的 corr；每个 Ask 不创建独立 Tokio task。request/cancel race 通过注册 guard 与 atomic cancellation处理，cancel-before-handler、等待全局handler permit和运行中cancel都会实际drop future。queued entry拆成原Envelope和现有byte permit，不复制payload；等待permit、执行handler和Reply queue admission期间一直持有inbound lease、byte permit和远程`CreditLease`，随后统一释放。normal close与session断线都会drop registry内尚未完成的Ask；reject、panic、close和emergency abort由同一RAII owner恰好释放一次。panic转为固定Handler error，Reply queue容量1024。receive-side admission在handler前执行，Busy、Closed、NoRoute和TooLarge走reject control frame，sender恢复为对应`AskErr`，不编码成业务Handler bytes。

AckTable 容量 1024，键为 `(peer, id)`，因此相同 fan-out id 可以分别等待多个 peer。AckBatch 只在 receive-side admission、exact route 和有界 inbound queue enqueue 都成功后生成；它不表示普通 route consumer 或异步 handler 副作用完成，也不提供 crash durability。Presence control 是特例，其身份、容量和 snapshot 状态在 admission 内接纳，queued route 不重复 apply。decode 保留原 frame 的 `Bytes` id slice，完成阶段使用固定 32 项栈数组把 waiter 移出锁后唤醒，不为每批分配两个 Vec。reject control frame 使 sender 得到对应 `AckErr`，ack queue 可容纳 1024 个 id。

默认业务 tell 不等待 AckBatch。acked 路径用于 fan-out 验证和明确需要 mailbox acceptance 的内部操作。Task handoff 要求目标返回完整 identity 的 admission Ack；Ack 前必须取得 item、精确 byte、ledger 和 execution permit，失败不得形成部分接纳。

## 16. Process capability 组合

三个独立 typed switch 由 facade 私有 assembly 转换成内部 bitset，再交给 `TaskPlugin`、MembershipProjection、Session Hello 和 Transport：

| 组件 | `server.public.enabled` | `tasks.execution.enabled` | `tasks.scheduling.enabled` |
|---|---|---|---|
| 业务 HTTP/WS/TCP/UDP | 控制 | 不影响 | 不影响 |
| Connection ownership | 控制 | 不影响 | 不影响 |
| `TaskPlugin` | 始终 active | execution admission | scheduling admission |
| `EventPlugin` | 始终 active | 始终 active | 始终 active |
| `PresencePlugin` | 始终 active | 始终 active | 始终 active |
| `ResidentPlugin` | 始终 active | `residents.hosting.enabled` 的前置条件 | 不影响 |
| `TransportPlugin` | public + operations 或 operations only | 不影响 | 不影响 |
| `FabricKernel` | 始终 active | 始终 active | 始终 active |

全部默认开启就是普通 backend。execution 与 scheduling 完全独立：execution-only进程运行Normal handler与Map child但不拥有timer/graph；scheduling-only进程拥有At/After/Cron timer与Map/MapReduce coordinator，并把Normal工作路由到execution进程；两项都关闭的进程仍保留typed submission client、TaskId lookup、health、metrics和接收侧拒绝。部署的 `public` 与 `background` 只是相同 binary 的 preset，不进入业务 API、plugin identity 或 internal identity。公开连接关闭时，业务 Router 被替换为空 Router，只 merge framework endpoint；WebSocket/TCP/UDP listener 不 bind。具有公开连接但没有 Task execution 的进程仍能把 result dispatch 或 Task submit 送到资格进程。

`residents.hosting.enabled`（默认 `true`）不在这三个开关之内，但受 `tasks.execution.enabled` 约束：`resident_hosts()` 要求候选节点同时具备 `TASK_EXECUTION`，因此关掉 Task 执行面却仍宣称 `resident_hosting` 的进程永远进不了自己的候选集。声明了至少一个 `#[resident]` 的进程在 `ResidentPlugin::start` 校验这两项同时成立，矛盾时 fail-closed；没有 `#[resident]` 声明的进程直接跳过该校验。

Session Hello 固化对端实际 capability mask。Task execute、result-dispatch、Task handoff 与 Cron Seen kind 只允许 enqueue 到具备对应 bit 且相应 admission gate开放的 Session；tell/tell_acked在不合格目标上同步Busy，ask在AskTable insert前返回`AskErr::Busy`。Capability拒绝不消耗peer credit、不创建ack/ask slot、不触碰远端mailbox。private mailbox policy route保留接收侧竞态防御并统计`kxed_task_remote_reject_total{reason}`。

## 17. 配置和地址

零 cluster 配置时在 `127.0.0.1:7900` 和 `127.0.0.1:7901` 实际监听。成员视图只有 self，不创建 peer session，也不向外部发送 gossip。本机地址从 listener 的 `local_addr` 确认，端口 0 因此能写回实际端口。只设置 `fabric.pod_ip` 不覆盖具体 loopback bind。

多进程部署显式设置 cluster/gossip bind、advertise 和 seeds。地址规则：

- bind 可以是具体地址、wildcard 或端口 0。
- advertise 必须是 peer 可达的具体 unicast 地址。
- wildcard bind 缺显式 advertise 时使用 `fabric.pod_ip` 加同端口。
- IPv6 pod IP 自动加方括号。
- wildcard 或 multicast advertise 启动失败。
- 端口 0 bind 后把实际端口写回 advertise。
- seed 逐项接受 DNS hostname、IPv4 或括号 IPv6 加非零端口；空项、缺失 host/port、裸 IPv6 和端口 0 启动失败，语法校验不查询 DNS。
- `fabric.node_id` 和 `fabric.generation` 必须同时省略或同时显式设置；稳定 NodeId 的 generation 必须为每次重启严格递增的正数，单边设置、空字符串或 0 启动失败。
- `fabric.placement.quorum` 默认 `1`；seeds 非空时必须 `>= 2`，seeds 为空时必须为 `1`，否则启动失败。N 进程部署取 `N/2 + 1`。声明 `fabric.placement.expected_nodes` 时另要求 `quorum * 2 > expected_nodes`。
- `fabric.detector.phi_threshold`（默认 `8.0`，`(0, 64]`）、`fabric.detector.gossip_interval_ms`（默认 `500`，`50..=5000`）与 `fabric.detector.dead_node_grace_secs`（默认 `3600`，`60..=86400`）配置失效检测与 gossip 节奏；采样窗口初值取 gossip 间隔、上界取它的 10 倍，不单独开旋钮。
- `fabric.session.retire_deadline_ms`（默认 `3000`，`100..=60000`）是被替换 session 的强制回收上界，必须小于进程 shutdown deadline。

以上四项与 quorum 一律 fail-closed：越界或解析失败拒绝启动，错误只报字段路径不回显输入；直接构造 `FabricConfig` 的 low-level assembly 由 `boot` 用同一段判据复核。

Config Repository 优先级、typed namespace 和环境变量映射在 [`SPEC.md`](SPEC.md) 和根 [`README.md`](../README.md)。

## 18. Readiness、metrics 和日志

### 18.1 Readiness

`/healthz` 只表示进程存活。`/readyz` 需要：

- PluginManager 已进入 accepting，所有 active plugin 的 ready hook 已成功。
- 每个 plugin 的动态 `PluginHealth` 为 ready，受管 task 没有失败或提前退出。
- TransportPlugin 已完成 capability 所需 listener 启动。
- Fabric 没有进入 shutdown。
- Fabric owned task registry 没有记录非 cancel panic。
- networked Fabric 的 cluster 与 gossip advertise 已就绪。
- 发布 `resident_hosting` 的进程放置面没有连续 degraded 超过 30 秒。

活节点数超过 32 不进入 readiness：它只让 `resident_hosts()` 返回 `OverLimit` degraded，HTTP/WebSocket/业务 TCP/UDP 与本机 Task 不依赖候选集跨进程一致，把它们一起摘掉会让第 33 个进程上线即打掉整个执行面。超限由 `kxed_fabric_over_capacity` 观测。

放置面判定只影响 `is_ready`，不影响 `is_accepting`：把它接进 accepting 会形成「degraded -> 不 accepting -> 候选集更空 -> 更 degraded」的反馈环。30 秒窗口是为了让滚动更新、gossip 收敛和短暂分区制造的秒级抖动不翻转探针，只在「曾经收敛过」之后才生效：冷启动的进程在第一次 degraded 判定为假之前始终视为未收敛，不享受这 30 秒缓冲，避免流量被导向一个从未成立过 quorum、每次调用都必然 `Unavailable` 的新 Pod。不发布 `resident_hosting` 的进程候选集恒为空，degraded 对它没有含义，因此不受影响。判定结果同时以 `kxed_placement_readiness` 输出。

N=1 不等待其他节点出现。业务 handler 的返回错误或已被隔离的 WS/TCP/UDP handler panic 不拉低 readiness，后者增加 `kxed_handler_panic_total`；plugin managed task、listener 与 runtime/Fabric owned task failure 会拉低。`/readyz` 和 `kxed_ready` 调用同一个实时 predicate。

### 18.2 Metrics

核心 endpoint 使用固定 Prometheus text renderer，覆盖：

| 领域 | Series |
|---|---|
| Runtime | `kxed_ready`、`kxed_lifecycle_phase{phase}`、`kxed_plugin_ready{plugin}`、`kxed_plugin_failure_total{plugin}`、`kxed_connections`、`kxed_http_requests_in_flight`、`kxed_http_request_limit`、`kxed_http_request_admission_reject_total{reason}`、`kxed_http_operations_in_flight`、`kxed_http_operations_limit`、`kxed_http_operations_admission_reject_total{reason}`、`kxed_handler_panic_total` |
| Fabric | `kxed_fabric_tell_ok_total{dest}`、`kxed_fabric_tell_busy_total{dest}`、`kxed_fabric_tell_reject_total{reason}`、`kxed_fabric_handshake_reject_total`、`kxed_fabric_auth_reject_total`、`kxed_fabric_gossip_auth_reject_total`、`kxed_fabric_foreign_settle_total`、`kxed_fabric_dial_failed_total`、`kxed_fabric_task_reject_total`、`kxed_fabric_task_failure_total` |
| Ask/ack | `kxed_fabric_ask_ok_total`、`kxed_fabric_ask_timeout_total`、`kxed_fabric_ask_inflight`、`kxed_fabric_ack_inflight`、`kxed_fabric_remote_ask_inflight`、`kxed_fabric_ask_cancel_sent_total`、`kxed_fabric_ask_cancel_received_total`、`kxed_fabric_ask_cancel_unknown_total`、`kxed_fabric_ask_cancel_queue_reject_total`、`kxed_fabric_ask_cancel_tombstone_evicted_total` |
| Mesh | `kxed_fabric_sessions`、`kxed_fabric_live_nodes`、`kxed_fabric_peak_live_nodes`、`kxed_fabric_over_capacity`、`kxed_fabric_credit{peer}`、`kxed_fabric_inbound_drop_total`、`kxed_fabric_placement_quorum_undersized`、`kxed_fabric_user_convergence_fanout_total` |
| Task | `kxed_task_ready_items`、`kxed_task_ready_bytes`、`kxed_task_scheduled_items`、`kxed_task_scheduled_bytes`、`kxed_task_running`、`kxed_task_roots`、`kxed_task_children`、`kxed_task_results_items`、`kxed_task_results_bytes`、`kxed_task_result_reserved_bytes`、`kxed_task_cron_schedules`、`kxed_task_cron_occurrences`、`kxed_task_started_total{mode,trigger}`、`kxed_task_terminal_total{mode,status}`、`kxed_task_reject_total{scope,reason}`、`kxed_task_attempt_total{outcome}`、`kxed_task_settlement_ignored_total{reason}`、`kxed_task_route_total{scope}`、`kxed_task_cancel_total{outcome}`、`kxed_task_result_read_total{outcome}`、`kxed_task_cron_occurrence_total{outcome}`、`kxed_task_cron_migration_total`、`kxed_task_cron_cancel_total{outcome}`、`kxed_task_cron_fence_total{outcome}`、`kxed_task_cron_tombstone_evicted_total{state}`、`kxed_task_remote_execute_total{outcome}`、`kxed_task_duration_seconds` |
| Connection | `kxed_presence_uids`、`kxed_presence_uid_bytes`、`kxed_presence_admission_reject_total`、`kxed_connection_push_reject_total{reason}`、`kxed_connection_admission_reject_total{protocol,reason}`、`kxed_topic_memberships`、`kxed_topic_key_bytes`、`kxed_topic_admission_reject_total{scope}`、`kxed_topic_partial_busy_total`、`kxed_topic_wire_drop_total`、`kxed_connection_wire_drop_total` |
| Event/UDP | `kxed_event_drop_total`、`kxed_event_inflight_bytes`、`kxed_event_admission_reject_total{scope}`、`kxed_event_decode_reject_total`、`kxed_event_panic_total`、`kxed_event_wire_reject_total`、`kxed_event_version_mismatch_total{identity}`、`kxed_udp_drop_total` |
| Resident | `kxed_resident_active`、`kxed_resident_instances_limit`、`kxed_resident_activate_total{outcome}`、`kxed_resident_activate_reject_total{reason}`、`kxed_resident_deactivate_total{reason}`、`kxed_resident_deactivate_forced_total`、`kxed_resident_deactivate_panic_total`、`kxed_resident_call_total{outcome}`、`kxed_resident_call_retried_total`、`kxed_resident_call_from_event_total`、`kxed_resident_mailbox_reject_total{reason}`、`kxed_resident_mailbox_dropped_total`、`kxed_resident_notify_forwarded_total`、`kxed_resident_notify_dropped_total{reason}`、`kxed_resident_superseded_total`、`kxed_resident_redirect_total`、`kxed_resident_release_total{outcome}`、`kxed_resident_tick_total`、`kxed_resident_tick_error_total` |
| Placement | `kxed_placement_epoch`、`kxed_placement_candidates`、`kxed_placement_degraded`、`kxed_placement_degraded_reason{reason}`、`kxed_placement_quorum_agreeing`、`kxed_placement_quorum_required`、`kxed_placement_lease_expired_total`、`kxed_placement_lease_teardown_total`、`kxed_placement_left_at_evicted_total`、`kxed_placement_fence_skew_total`、`kxed_placement_fence_skew_max_seconds`、`kxed_placement_primed`、`kxed_placement_unstable_identity`、`kxed_placement_readiness`、`kxed_placement_claim_total{outcome}` |
| Livecell | `kxed_livecell_locate_total{result}`、`kxed_livecell_forward_total{op,outcome}`、`kxed_livecell_forward_micros_total{op}`、`kxed_livecell_forward_inflight_rejected_total`、`kxed_livecell_forward_rate_rejected_total`、`kxed_livecell_relay_total{target,outcome}`、`kxed_livecell_relay_asset_dropped_total`、`kxed_livecell_remount_total{outcome}`、`kxed_livecell_stream_active`、`kxed_livecell_stream_bytes_total`、`kxed_livecell_stream_rejected_total` |

Livecell 一行只在启用 `livecell` feature 时出现，其余 family 在所有 capability preset 上稳定存在。三个 `kxed_livecell_stream_*` 由 `LivecellForward` 的 stream stage 输出，`livecell.forward.enabled` 关闭时该进程只渲染前八个 family。

`kxed_*` family 全部由固定 renderer 手写产出，不经过 `metrics` registry。facade 在 runtime 组装时安装进程级 Prometheus recorder，应用用 `metrics` re-export 打的点无需额外配置就出现在 `/metrics`。recorder 不带 HTTP listener，只提供渲染 handle；`metrics::set_global_recorder` 进程内只能成功一次，因此 handle 在首次组装时缓存，`APP_SLOT` 顺序运行的后续 App 复用同一个 recorder，应用计数跨 App 连续累积。应用自行安装了 global recorder 时 facade 不抢占，记一条 warn 并把应用埋点留给应用自己的 exporter 渲染。

`/metrics` 的文本顺序是核心 `kxed_*` 文本、应用埋点、custom renderer 输出；custom renderer 始终是最后一段。应用没有埋点时中间一段为空，不产生额外行。

核心 metric family 在所有 capability preset 上稳定存在。`TaskPlugin` 始终安装；execution 或 scheduling admission 关闭时对应 `kxed_task_*` gauge/counter仍以0输出。固定schema避免scrape、recording rule和dashboard因部署preset改变；0不表示某项admission已开启。

标准规则文件 [`deploy/observability/prometheus-rules.yaml`](../deploy/observability/prometheus-rules.yaml) 共二十二条告警：ready=0、成员下降、session 不一致、`kxed_fabric_over_capacity == 1`、静默 session 回收、dial 失败、1 分钟 Busy 比 >0.1、inbound drop、Presence 收敛期扇出、task panic、Livecell 转发失败率、`kxed_fabric_foreign_settle_total` 增长、`kxed_fabric_gossip_auth_reject_total` 大于 0、`kxed_fabric_placement_quorum_undersized == 1`、`kxed_placement_readiness == 0`、`kxed_placement_degraded_reason == 1`（reason 直接进告警标签）、`kxed_placement_primed == 0`、`kxed_placement_fence_skew_total` 增长、Resident 调用重试比 >0.2、接管握手背压比 >0.1、Resident tick 失败比 >0.05 和越过滚动升级窗口仍在增长的 `kxed_event_version_mismatch_total`。每个 target 必须保留唯一 instance；split 必须抓取 public 和 background workload，而不是只抓 public Service。

### 18.3 Logging

runtime 使用 tracing 记录 plugin、phase、成员、session、listener、handler task、queue reject 和 shutdown。每个 lifecycle hook 都带稳定的 `plugin`、`phase` 和 `status` 字段；plugin 错误只记录类型和错误，不读取 typed state 内容。Fabric 每分钟计算 tell delta 的 Busy 比，严格超过 0.1 写 warn；ask table Overloaded、Task admission reject、ignored settlement 和 Cron owner migration 也写结构化 warn。Fabric 日志包含 peer、corr、kind、目标类别和错误，不包含 payload、uid 原值或业务返回 body。框架生成的 WebSocket、TCP 和 UDP handler、writer、framer 与 child-task 事件只包含稳定的 `category`、`status`、`handler`、`protocol` 和 `lifecycle`，不调用 `AppErr::fmt`，也不记录 panic message、payload、body 或 uid 原值。Task handler、mapper或reducer panic的ERROR包含mode、numeric kind、TaskId和完整类型身份，增加对应mode的`kxed_task_terminal_total{mode,status="failed"}`，不记录payload、result或body。

## 19. 退出设计

signal 和 `Running::shutdown()` 进入同一个 PluginManager async 路径。Plugin drain 与 shutdown 共用 12 秒绝对 deadline，manager lifecycle cleanup 完成后 Fabric final shutdown 使用独立 3 秒 deadline。已经运行的 `spawn_blocking` closure 可能越过这 15 秒，因此 blocking operation 必须把自身硬上限纳入进程终止预算：

1. lifecycle 进入 draining：`is_draining()` 立即为真，外部新 HTTP/WS/TCP/UDP 连接与请求随即拒绝，readiness 同步变为 false；但 Fabric `accepting` 保持真直到 `drain_nodes` 全部完成、进入 `shutdown_nodes` 之前才翻假：它同时表达「本机是有效的放置与执行成员」，提前关掉会让 drain 窗口内的 Resident 调用、Event emit 与本机 Task 执行在收尾前就被判失效。每个 plugin 的 health 在各自 drain hook 前被标记 `not_ready_soft`（只影响 readiness，不动 accepting）。activation 关闭尚未启动的 staged task，operational 保持开启。
2. 全部 plugin 按逆拓扑各跑一遍 `begin_drain`，只停止接纳：`ResidentPlugin` 撤销 `resident_hosting`、拒绝新的冷激活与接管握手，已激活实体继续服务。本轮预算是剩余时间的 25% 按 plugin 数均分并被总 deadline 夹住。整轮返回后才执行第一个 `drain`。
3. terminal Transport 先关闭 HTTP request semaphore，再停止 HTTP accept 循环、TCP accept、UDP receive 和 expiry loop，关闭并等待连接、request、handler、writer 以及 Presence/topic cleanup。HTTP accept 循环退出后 listener 立即释放，已建 HTTP 连接进入独立的 connection drain：同一绝对 deadline 内等待 tracker 排空，超时则取消 token 并继续等到取消完成，超时记 `HTTP connection drain exceeded the shutdown deadline`。HTTP permit 随 response body 保留，连接 future 释放时一并归还；WS/TCP writer 的 1 秒 per-connection deadline 与统一绝对 deadline 取更早者，deadline 前 registry、计数和 slot 不提前释放。UDP receive task 先停止 admission 并直接 poll 完所有已接纳 handler，期间 writer 和 sender 保持可用；随后关闭 sender、释放 binding，再在同一绝对 deadline 内排空 writer。Transport drain 是 PluginManager 的内部 completion barrier：同一 deadline 结束 graceful wait 后，Runtime abort 当前及此后创建的 task，并继续 poll 原 JoinHandle 到 cancellation completion；外层 hook timeout 不取消这段 join，完成前不进入 Mailbox dependency drain。
4. facade assembly 启动 Task completion barrier：`TaskPlugin` 关闭 external root gate 和 Cron occurrence admission，并立即从 execution/scheduling eligibility 摘除本进程；已接纳 Map/MapReduce graph 保留 internal child gate，只允许自身 Normal child、retry 和 settlement。Cron owner 在 Mailbox/Fabric 仍 operational 时刷新 Seen，并只向仍 external-accepting 的 peer 做 acknowledged handoff。
5. 在同一个绝对 deadline 内等待 scheduled/ready、running attempt、coordinator、child settlement 和已经开始的一次 reducer。成功后关闭 internal gate；deadline 到达则先关闭 internal gate，再原子 cancel 非 terminal graph、跳过未开始 reduce、丢弃 late result、abort 并 join owned task。每种 exit path 必须精确归还 item 与 byte permit，所有 `kxed_task_*` gauge 归零。
6. `MailboxPlugin` 在自己的 drain hook 里先驱动上一步的 Task barrier，再关闭本机 route admission 并等待已接纳 tell 和 ask handler。随后逐节点逆拓扑执行 `close scope -> drain -> finish tasks`；当前 dependent 的 async task 完成或 abort 后 join，blocking task 在 deadline 后取消排队项并停止观察运行中 closure，然后才触及 dependency。`HandlerSlot` 对 `KIND_PRESENCE_PUT/EVICT/SYNC` 与 `kind_policy` 一致豁免：Mailbox 已 drain 的进程仍然接受并同步应用它们，否则同时退出的对端拿不到最终 Empty snapshot 的 Ack。
7. Event、Presence 和 custom service 按相同 ownership 收口。全部 plugin node drained 后才逆拓扑 shutdown，清空 per-App state，并把 plugin lifecycle 置为 stopped 或 failed。
8. Runtime 停止 operational state 后，FabricKernel 最后关闭 mailbox handler、session、ask/ack、membership、chitchat 和全部 owned task；清理 active runtime，汇总 plugin 与 Fabric error 返回。

Fabric task registry 使用重复 drain，处理 accept/mesh 在观察 shutdown 前注册 child 的竞态。session shutdown abort 并 await reader、consumer、writer 及其 monitor；运行期任一 child 异常退出先关闭 Session 并进入 Fabric health，ask/ack slot 明确完成为 Closed 或 PeerDead。

Presence 的 drain 与 shutdown 各取 `min(lifecycle 剩余预算, 1s)`，持续 Busy 的对端不能吃掉 12 秒全局预算。它先分片清空本机连接 sink，再对 canonical local route 逐项执行 `encode -> apply Evict -> tell`；每 256 项检查同一个绝对 deadline 并让出 executor，不排序 uid，也不累积第二份 Evict payload 列表。单帧被拒绝时最终 Empty snapshot 负责修复，Empty 必须在剩余 deadline 内取得 mailbox Ack。`kind_is_accepted` 与 Mailbox admission 都把 `KIND_PRESENCE_PUT/EVICT/SYNC` 视为状态同步而非新工作：本机 admission 关闭或 Mailbox 已 drain 后仍同步应用到路由表，所以同时退出的对端不会把彼此的 Empty 拒成 Busy。emergency stop 直接清表，不承诺发送 Evict。

Presence 的显式窗口通过私有 `cleanup_deadline` 转成绝对时刻，溢出时取 Tokio duration timer 的远期 deadline。shutdown 用独立的 async mutex 串行持有清理所有权；该锁与 lifecycle 锁等待都使用原 deadline，不重置预算。它不在等待 reconcile JoinHandle 时持有 lifecycle 锁，避免阻止正在完成的 reconcile 退出。等待被取消时，task guard 先 abort 并把 handle 放回 runtime，再释放 shutdown 所有权；下一调用方因此仍能 join。正常完成和超时 abort 后都消费实际 JoinHandle，managed runtime 的任务继续由 PluginManager 拥有。

最终 Empty 的 FuturesUnordered 在单个目标失败后继续驱动其他发送，错误在全部目标尝试结束后统一返回。每个目标仍使用调用方的同一绝对 deadline，Busy 不会延长预算；错误集合只为失败目标分配，不创建额外后台任务。这个等待保证快照发送不会被无关对端的拒绝取消，不把 Ack 提升为路由清扫已经完成的证明。

session 关闭只结算在途 Ack，不清理仍存活 member 的 canonical route。最终 Empty 把 `PeerDead` 和 `Interrupted` 纳入原期限内的重试；相同 generation/revision 的 Empty 可重复接纳，因此 Ack 丢失后的再次发送不会执行新的业务副作用。未取得 Ack 时返回错误并保持 drained 未完成，后续 drain/shutdown 可以重新同步。发送过 Departing 之后关闭的 session 是例外：那个对端已经清空了自己名下的全部路由，它既不在扇出目标里，也不触发重试或错误。

`Running` 在 Tokio runtime 内被 Drop 时同步关闭 admission 并 spawn 同一 async shutdown，App guard 由 manager 持有至结束。cleanup future 被 cancel 或 runtime teardown 时，manager 只执行一次逆拓扑 emergency stop，不递归 spawn。Tokio runtime 外 Drop 先逆序 drop plugin node、abort async task、标记排队 blocking task 取消并清空 state，再由 FabricKernel emergency stop；已经运行的 blocking closure 仍自行完成。该路径不能 await hook 或返回聚合错误。生产入口和测试必须使用 `App::run()` 或显式 `Running::shutdown()`，隐式 Drop 只是 fail-closed safety net。

部署资产统一使用 20 秒 termination grace，比 12 秒 Plugin lifecycle 加 3 秒 Fabric deadline 多 5 秒余量；该窗口不延长或抢占运行中的 blocking closure。Kubernetes readiness 先摘流量，systemd 发送 SIGTERM；强制 kill 不提供内存 Task、timer、coordinator、result、Event 或连接通知保证。

部署回到 N=1 时不切换 runtime 或核心 feature flag。Kubernetes 收敛为一个默认 capability 的 `app` replica 并清空 `fabric.seeds`；EC2 只保留一个默认 `app` 实例、停止其他 peer 并清空 seeds。滚动替换或进程退出仍可能丢失内存 Task、timer、Cron Seen、coordinator和result，持久接纳、重试和幂等由业务durable outbox/ledger承担。

## 20. 安全边界

Fabric TCP 与 chitchat UDP 是明文私网协议，没有 mTLS，握手后的数据帧也没有加密与完整性保护。可选的 `fabric.psk` 只加端点准入：TCP 握手取得连接绑定的双向 MAC 质询，gossip 的每个被解析 kv 带 keyed MAC。连接绑定挡住纯中继（中继方与被中继方看到的 TCP 四元组不同），但挡不住能逐字节保留四元组的透明 MITM。因此下列部署要求在配置 PSK 后同样成立：

- EC2 Security Group 只允许同应用 SG 访问 7900/tcp 和 7901/udp。
- Kubernetes NetworkPolicy 只允许同 namespace、同 app label 的 Pod 进入 mesh 端口。
- public Service、Gateway、Ingress、NGINX 和 Caddy 不暴露 mesh 端口。
- public NGINX、Caddy、Gateway API 和 Ingress 不暴露 `/metrics`；EC2 从 loopback、Kubernetes 从 Pod 网络抓取。
- advertise 使用 Pod IP 或实例私网 IP，不使用 public proxy、ClusterIP VIP 或 wildcard。

codec 严格检查 frame type、reserved bit、length、control header 和 payload 边界。未知或 stale peer 在 Hello 后被拒绝。错误日志不输出 payload。

`/healthz`、`/readyz` 与 `/metrics` 不进 sealed HTTP pipeline，官方 Security、Session、Authentication 与 Authorization transform 对它们不生效；框架改用固定的 4096 bytes 请求体上限与 5 秒超时提供同一类有界保护，因此运维面既不被业务鉴权拦截，也不会被无界请求体拖住。

HTTP 固定 pipeline 由 Security、Session、Auth 和 Authz Plugin 提供 body limit、timeout、CORS、security header、有界 rate limit、session、身份解析、JWT、Argon2 密码校验与 Casbin 授权；应用 hook 只在这些阶段通过后运行。它们不提供 CSRF、OIDC、TLS 终止、secret manager、全局 edge abuse control 或租户数据隔离。业务 TCP、UDP 的身份与加密、入口 TLS 和离线消息由业务协议或部署入口承担。资源上限提供拒绝与可观测性，不等于安全认证。

## 21. 部署示例设计

### 21.1 Docker Compose

[`deploy/compose`](../deploy/compose/README.md) 提供五种可直接运行的 topology：

- `n1`：一个默认 capability 的普通 backend。
- `nginx`：应用加 NGINX，覆盖 HTTP、WebSocket、TCP 和 UDP proxy。
- `caddy`：应用加 stock Caddy，HTTP 和 WebSocket 经 Caddy，业务 TCP、UDP 直连。
- `split`：相同 image 的 `public` 与 `background` preset，业务 API 不出现执行面选择。
- `full-stack`：应用、NGINX、PostgreSQL、Redis 与文件挂载 secret，验证正式 Plugin 依赖。

全部 topology 使用同一个 full-backend image，Fabric 端口不发布到 host，进程 stop grace 为20秒。`app`、`public` 和 `background` 只是配置 preset，不是 public Rust type。

`split` 额外演示两个生产安全特性。`prepare-secrets.sh` 生成一个 32 字节随机 PSK 并渲染成 `secrets/fabric.toml`，两个服务通过 compose secret 挂到 `/run/kxed-config/fabric.toml` 并设 `KXED_CONFIG_DIR`，因此仓库里不出现任何 PSK 明文，`secrets/` 目录整体被 gitignore。两个服务同时设 `KXED__SERVER__MANAGEMENT__BIND=0.0.0.0:9090`，healthcheck 打运维端口，host 侧只把 9090 发布到 `127.0.0.1`。

### 21.2 EC2

同一个 `kxed-full-backend` binary 由 systemd 运行：

- N=1 使用默认 capability、loopback Fabric 和空 seeds，不需要开放 mesh Security Group rule。
- NGINX `http` 代理 HTTP/WS，`stream` 代理业务 TCP/UDP。
- stock Caddy 代理 HTTP/WS；业务 TCP/UDP 直接暴露或经 AWS NLB。
- Fabric/gossip bind 到私网，advertise 为实例私网 IP，seed 指向任一已有 gossip 地址。
- public listener 和 mesh listener 使用不同 Security Group rule。
- 安装前核对 release SHA-256；unit 固定 `LimitNOFILE=65536`、SIGTERM 和20秒stop timeout。
- 五个 distributed preset 设 `KXED_CONFIG_DIR=/etc/kxed/config`，PSK 由运维放在该目录的 TOML 中，env 文件不承载密钥；三个拆分角色 preset 另设 `KXED__SERVER__MANAGEMENT__BIND=127.0.0.1:9090`，运维端口只在 loopback 上。

EC2 的 PSK 采用是 fail-open 的：`kxed.service` 是全部 preset 共用的一份 unit，如果加 `ExecStartPre` 强制检查 `fabric.toml` 存在，seeds 为空、根本不需要 PSK 的两个 N=1 preset 也会起不来。因此资产只声明密钥来源并禁止内联明文，缺失时的检测依赖运行期的 `kxed_fabric_gossip_auth_reject_total` 与对应告警。

NGINX UDP association timeout 为 60 秒并允许持续响应，严格覆盖默认 30 秒 UDP Presence 活动期。应用 upstream 使用 19443/19444，public stream listener 使用 9443/9444，避免同机 bind 冲突。NGINX 和 Caddy 对 public `/metrics` 返回 404，主机 agent 从 `127.0.0.1:8080` 抓取。

应用与 Caddy unit 的文件描述符上限为 65536；NGINX 同时设置 65536 的 worker rlimit 和每 worker 16384 connections。client 与 upstream 各占 fd，proxy 不能在框架每 Runtime 4096 条 WS/TCP 连接上限之前成为隐含瓶颈。

### 21.3 Kubernetes

Kustomize base 提供 namespace、ServiceAccount、headless mesh Service 和 NetworkPolicy。两个 workload overlay：

- `app`：一个使用默认 capability 的 Deployment。
- `split`：相同 image 的 `public` 与 `background` Deployment；public Service 只选择 `public`。

Gateway API 的 `app`、`split` overlay 提供 GatewayClass、Gateway、HTTPRoute、TCPRoute 和 UDPRoute。Ingress 的 `app`、`split` overlay 用 `networking.k8s.io/v1` Ingress 承载 HTTP/WS，业务 TCP/UDP 使用独立 LoadBalancer Service，因为标准 Ingress 不定义 L4 route。公开 HTTP route 只列出 full-backend 业务路径和 health/readiness，不匹配 `/metrics`；Prometheus 通过 Pod discovery 抓取全部执行面。

Pod 通过 downward API 注入 `KXED__FABRIC__POD_IP`，bind 使用 wildcard，运行时推导私网 advertise。readiness 和 liveness 分别使用 `/readyz` 与 `/healthz`。完整清单和控制器前提见 [`deploy/k8s/README.md`](../deploy/k8s/README.md)。

`split` 的两个 Deployment 把 `KXED__FABRIC__PSK` 接到 `secretKeyRef(kxed-fabric/psk)`，并把 `/healthz`、`/readyz`、`/metrics` 搬到 `KXED__SERVER__MANAGEMENT__BIND=0.0.0.0:9090`：三个探针与 `prometheus.io/port` 都指向该端口，NetworkPolicy 只对集群内放行 9090，没有任何 Service、Ingress 或 Route 指向它。`secretKeyRef` 不加 `optional: true`，因此 Secret 名字打错时 Pod 停在 `CreateContainerConfigError` 而不是静默退回无认证的 mesh；代价是 `split` overlay 需要一次前置的 `kubectl create secret`。`app` 与 `rollback` overlay 不引入这个前置条件，`rollback` 是 seeds 为空的单节点紧急路径。

滚动策略受一条静态不变量约束，由 `cargo xtask kustomize-contract` 强制：`2 × quorum > sum(replicas + maxSurge)`，且 `quorum > 1` 时 `sum(replicas) - max(maxUnavailable) >= quorum`。`split` 是 2+2 副本、quorum 3，因此两个 Deployment 都必须用 `maxSurge: 0` 与 `maxUnavailable: 1`：留 `maxSurge: 1` 会让活节点冲到 6，两组不相交的 3 人组可以同时满足 quorum 并各自激活同一实体。代价是滚动期间 public 可服务副本从 2 降到 1；要同时拿回滚动期可用性与故障容忍需要 3+3 副本加 quorum 5。该不变量不计入已收到 SIGTERM 但仍在 gossip 里的 Terminating Pod，那部分尾项由运行期的 `kxed_fabric_placement_quorum_undersized` 兜底。

示例中的 `:local` image 只用于本地容器环境；registry 版本演示固定 `@sha256:` digest。全部 Pod 声明私网 metrics scrape 注解。`split` 回滚示例先应用不包含 public Service/Route 的 `stage-app` overlay，等唯一 `app` Pod ready 后再应用与入口匹配的最终 rollback overlay；`app` 可直接滚动收敛到一个 replica。该流程是示例合同，不构成对实际控制器、云负载均衡器或生产变更窗口的验收。

## 22. 验证设计

### 22.1 功能与质量

根 workspace 必须执行：

```bash
cargo fmt --all -- --check
cargo test --locked -p xtask
cargo xtask code-shape
CARGO_TARGET_DIR=target/all-features cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
CARGO_TARGET_DIR=target/all-features cargo test --locked --workspace --all-targets --all-features
CARGO_TARGET_DIR=target/all-features RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --all-features --no-deps
cargo check --locked -p kxed-example-hello -p kxed-example-full-backend -p kxed-example-custom-tcp-framer -p kxed-example-plugin-lifecycle -p kxed-example-livecell-cluster -p kxed-example-livecell-custom-field -p kxed-example-livecell-foundation
cargo test --locked -p kxed-example-plugin-stack
cargo xtask default-process-smoke
cargo xtask livecell-cluster-smoke
cargo xtask task-cluster-smoke
cargo xtask package
cd plugins/livecell/engine && vp check && vp test && vp run bundle && git diff --exit-code assets/
```

`cargo xtask gate` 是这条序列的单命令入口。它按同一顺序执行 18 步（另含 22.3 节的 `deploy/compose/validate.sh` 与 `tests/deploy/static.sh`），首个失败处停止，逐步打印 `PASS`/`FAIL` 与耗时；`--from <step>` 从失败那一步续跑，`--only <step>` 只跑一步，`--list` 打印全部步骤名。

`cargo xtask code-shape` 扫描整个仓库的源码与可执行配置，并拒绝多余参数。门禁强制每个代码文件最多 350 个物理行、每个连续注释块最多 3 行。超限代码必须按职责拆成有语义的 module，不使用数字分片规避门禁。

测试覆盖 codec malformed input、partial vectored write、credit Busy、control priority、ask/ack deadline/cancel 和 peer failure、handler panic、membership generation、session shutdown race、Presence single-owner LWW/anti-entropy/convergence fallback、HTTP request ConnId、固定 pipeline、官方 Plugin lifecycle、custom TCP framer、route/config 拒绝、协议 payload 上限、UDP 饱和和完整 Runtime shutdown。`PluginHarness` 验证 build、start、ready、drain、逆序 shutdown 和 background work；测试只断言行为，不读取源码文本。

Task contract tests覆盖三种TaskMode与四种Trigger，并确定性控制race point：cancel与最后一个Normal result、cancel与Map最后一个child settlement、cancel与MapReduce reducer commit、deadline与retry backoff、external gate关闭与新root、internal gate关闭与accepted graph最后一个child、shutdown与Cron occurrence、old generation handoff Ack、stale attempt result、duplicate settlement和TTL expiry。每个case断言唯一terminal winner、late result不改status、pending只递减一次，以及全部item/byte/root/child/result permit和`kxed_task_*` gauge归零。API case断言typed TaskId lookup拒绝错误result type、多个waiter得到同一个`Arc<TaskOutcome<_>>` allocation、公开terminal只使用`Lost`、`ResultReadError::ResultExpired`只来自result read、handle Drop不取消、linked token传播取消，以及retry/idempotency冲突合同。Trigger case断言过去At立即、After(0)在encode前拒绝、UTC 5/6/7 field normalization、一个Cron schedule只产生一个`CronHandle`且每个accepted occurrence恰好产生一个独立TaskId。Map只返回固定计数`MapReport`且不调用reducer；all-success返回`Succeeded(report)`，任一child非成功返回`Failed(TaskFailure::Children { report })`且摘要可取得。MapReduce用包含success、failure、cancel、deadline和Lost的ordered bounded outcome stream只调用一次reducer。result store满载时，admission预留必须允许accepted Task terminal而不等待容量，pending reservation不能被TTL eviction，child graph pin必须跨public TTL保留到summary或reduce。execution-only、scheduling-only、全开和全关组合分别验证独立capability。N=1与N>1测试都断言payload只encode一次，timer/queue/handoff只移动或O(1) clone同一`Bytes`；N=1只允许socket/Fabric frame计数为0，仍必须发生admission encode。

进程门禁以空环境和split topology运行full-backend，验证默认端口、全部公开协议、三种TaskMode、四种Trigger、Event、Presence和SIGTERM exit 0；package门禁从全部product crate的实际archive在仓库外编译并运行facade consumer与direct crate/plugin consumer。deployment example的build、render或static QA只验证示例自洽，不计作这些运行行为的PASS。

### 22.2 Release 性能

当前产品门禁由顶层 `benchmark/` 提供：

```bash
cargo build --locked --release -p kxed-bench --bins
./target/release/kxed-gates
KXED_N=10 ./target/release/kxed-orchestrator
./target/release/kxed-resident-orchestrator
```

门槛、机器信息、当前数字和 UNKNOWN 边界只以 [`BENCH.md`](BENCH.md) 为准。debug build 或单对 socket microbenchmark 不能替代 N>=10 真实 OS 进程编排。

### 22.3 部署示例与依赖安全

`deploy/compose/validate.sh` 解析全部 Compose topology；`tests/deploy/static.sh` 渲染全部 Kustomize overlay，运行 YAML、Kubernetes schema、proxy 和 Dockerfile 检查。这些结果只属于 deployment example QA，不参与 framework PASS，也不证明生产环境可用。若在本机执行 Kubernetes server-side dry-run，只允许显式指定现有 `orbstack` context，不能读取或切换其他 context。GitHub workflow、shell、Dockerfile 和根 `Cargo.lock` 分别运行 actionlint、shellcheck、hadolint 和 cargo-audit。依赖审计对 lockfile 中不可达的 `RUSTSEC-2026-0235` 使用受控 ignore，并以 all-features dependency tree 无 active path 为附加门禁；完整解除条件见 [`SECURITY.md`](../SECURITY.md)。

Fabric 传输边界和当前产品门禁见 [`FABRIC-TRANSPORT.md`](FABRIC-TRANSPORT.md)。
