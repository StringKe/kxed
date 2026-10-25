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

框架将契约、执行底座、能力和宿主组合分开。`kxed-core` 定义 Plugin、配置和 handler 合同；Fabric 负责内部传输；capability crate 拥有各自的业务执行语义。facade 在私有 assembly 中反向注入 adapter，避免能力依赖默认宿主。

Livecell runtime、SDUI 与 Fly 是三层独立 crate。`kxed-plugin-livecell` 通过 core 的公开 SPI 接入宿主，不反向依赖 facade 或 Fabric。

完整所有权与 Cargo 依赖方向由 [仓库布局](LAYOUT.md) 维护。直接 package 组合与 facade 消费者使用同一组类型和合同。

## 3. Facade 和 prelude

facade 是便利面。根路径只放 `App`、`AppCtx`、`AppErr`、`Result`、`CallFailure`（trait 与 derive 同名）、入口宏 `main` 与声明宏，其余名字按主题收进模块：`kxed::app`、`kxed::config`、`kxed::http`（含 `sse` 与 `extract`）、`kxed::net`（含 `codec`）、`kxed::identity`、`kxed::error`、`kxed::dispatch`、`kxed::task`（含 `storage`）、`kxed::event`、`kxed::resident`、`kxed::presence`、`kxed::limits`、`kxed::logging`、`kxed::plugin`、`kxed::plugins`，完整导出表见 [SPEC 第 2 节](SPEC.md#2-应用依赖和入口)。

每个公开名字只有一条路径。原来根路径经三个 glob 平铺了约 170 个名字，同一个类型能从根路径和模块路径两处取到，rustdoc 与报错里出现哪条路径不可预测，Plugin、Settings 等只有自定义 assembly 才用的 SPI 也混在其中。按主题分组后找名字只看模块，`TaskPlugin`、`TaskSettings`、`ResidentPlugin` 这类 SPI 移出 facade，需要它们的 assembly 直接依赖 capability crate。宏与同名模块分处宏与类型两个命名空间，`#[kxed::task]` 与 `kxed::task::TaskService` 不冲突；宏展开只经 `#[doc(hidden)] kxed::__private` 引用名字，导出表怎么调整都不影响展开结果。

- `kxed::limits`：`MAX_TCP_PAYLOAD`、`MAX_UDP_PAYLOAD` 与框架其余上限、下限和缺省常量；根命名空间不平铺这些常量。
- `axum`、`bytes`、`serde`、`serde_json`、`tower_http`、`metrics`、`tracing` 的 facade re-export。`kxed::tokio` 是模块：原样再导出 tokio，其中 `main` 与 `test` 换成自动补 `crate = "kxed::tokio"` 的包装，只写 `#[kxed::tokio::main]` 不需要 `tokio` 在作用域。`kxed::prelude::tokio` 仍是 tokio crate 本身。prelude 的 `Serialize`、`Deserialize` 在 trait 命名空间是 serde 的 trait，在 derive 命名空间是 `kxed-macros` 的 derive：serde derive 生成 `extern crate serde`，只依赖 `kxed` 的应用解析不到；derive 又不能改写原类型补 `#[serde(crate)]`，所以 kxed 的 derive 生成字段与 `#[serde(..)]` 属性相同的影子类型，经 serde 的 `remote` derive 生成实现，再为原类型写转发 impl。`Deserialize` 不支持泛型类型，这类类型改用 `kxed::serde::Deserialize` 并显式写 `#[serde(crate = "kxed::serde")]`。
- `kxed::logging`：日志设置，`run()` 默认按它安装，见第 18.3 节。
- `kxed::testing`（feature `testing`）：`PluginHarness`、`TestApp`、它的 `TestClient`、`TestRequest`、`TestResponse` 与 `Submission`、`TestApp` 缺省使用的测试配置 `config()` 与 Unix 上的多进程 `TestCluster`。

公开错误类型统一是 `#[non_exhaustive]`，跨 crate 的 `match` 必须带通配臂；没带属性的公开错误枚举与 struct（名字以 Error 或 Err 结尾）必须列在下面「不加属性」一段，docs-check 按文件逐个核对。带属性的类型按所属列出：

- core：`Reject`、`PushError`、`GuardNameError`、`IdentitySetError`、`IdentityError`、`AuditError`、`GrantsError`、`AccessError`、`PluginHarnessError`、`PluginError`、`ConfigError`、`ReportingError`、`CryptoError`、`SignatureError`、`AppErr`、`ArgError`、`AppKeyError`、`WebhookScheme`、`WebhookConfigError`、`WebhookSecretError`
- facade：`EmitError`、`DispatchError`、`LoggingError` 与 `testing` 的 `TestWsError`
- resident：`ResidentCallError`、`ResidentError`、`ResidentRegistrationError`、`ResidentIdError`、`WireError`、`ResidentSettingsError`
- Task：`TaskSubmitError`、`TaskStatusError`、`ResultReadError`、`TaskControlError`、`QueueControlError`、`MaintenanceError`、`MaintenanceSnapshot`、`TaskLookupError`、`CronScheduleError`、`CronReadError`、`CronTriggerError`、`CronControlError`、`CronLookupError`、`CronReconcileError`、`MapEmitError`、`TaskStoreError`、`TaskKeyError`、`TaskOptionsError`、`TaskRegistryError`、`TaskRegisterError`、`TaskServiceError`、`TriggerError`、`TaskFailure`、`TaskOutputError`、`TaskSettingsError`、`ParseTaskIdError`、`ParseCronScheduleIdError`、`ParseCronOccurrenceIdError` 与 `ParseDeadLetterCursorError`
- Event：`EventJsonError`
- Presence：`PresenceStartError`、`PresenceShutdownError`、`TopicMembersError`、`BroadcastError`
- Fabric 交给 Presence 适配：`UserPushError`
- Security：`SecurityRejectReason`、`RateLimitError`、`RateQuotaError`
- plugin：`ObjectStoreError`、`AuthError`、`PasswordVerifyError`、`TotpError`、`AuthorizationError`、`CsrfError`、`CacheError`、`FeaturesError`、`RedisError`、`SearchError`、`NotifyError`、`RollbackError`、`HttpClientError`、`SessionError`、`ParseSessionKeyError`、`SettingsError`、`SettingsFieldKind`
- Livecell：`DocumentError`、`I18nError`（`kxed-livecell`）、`AssetDirError`、`AddressError`、`MountError`（应用的页面注册与 Fly 路由表返回它）、`LiveError`、`CommandError`、`AttributeNameError`、`RuntimeError`（应用只按 `LIVECELL.md` 列出的变体判断），host adapter 的 `PageCallError` 与 `FlyAccountResourceError`
- SDUI：`RecordError`、`TreeError`、`GlobalSearchError`
- i18n：`I18nError`（`kxed-i18n`）
- Fly：`AccountError`、`StoreError`、`ResourceError`、`TotpKeyError`、`OperatorsError`

`TaskOutcome` 的五个终态、Task 取消的结局 `CancelOutcome` 与 `CronCancelOutcome`、Fabric SPI 的 wire 枚举，以及框架内部合同的错误不加属性：前两类是封闭的业务结局，wire 枚举由 wire golden 锁定。内部合同的错误包括：

- livecell runtime 与 host adapter 之间的 `ProtocolError`（host adapter 穷尽匹配以免漏映射状态码）
- 授权诊断细节 `AccessDiagnosticError`（`kxed-plugin-authz` 读 token scope 失败时按同一形状构造，再交给同一条日志路径）
- Presence 的 `FrameJsonError`、`FrameDeliveryError` 与 `FrameSink` 的 `FrameSendError`
- `#[doc(hidden)]` 的 `EventWireError`、`HandleFailure`、`DispatchRemoteError`
- Task 与 Mesh 的 SPI 错误 `RemoteExecuteError`、`CronHandoffError`、`MeshHandlerError`、`MeshAskError`
- Fabric 内部 crate 的 `CodecError`、`AskError`、`AckError`、`AskHandlerError`、`FabricConfigError` 与 `LocalPushError`（`kxed-fabric`，应用不直接依赖，facade 只在宏私有路径再导出 `AskHandlerError`）

`crates/`、`capabilities/`、`plugins/` 下字段全部公开的 `pub struct *Config` 同样带 `#[non_exhaustive]`，新增配置键不破坏应用代码。配置段类型只经配置加载构造；交给公开构造器的 `SqlTaskStoreConfig`、`RedisTaskStoreConfig`、`StatefulAuthConfig`、`HttpClientConfig` 与 `S3Config` 用 `Default` 加 `with_<字段>` 构造。刻意不加属性的类型按文件路径连同理由登记在 docs-check 的 `non_exhaustive.rs` 的 `CONFIG_EXEMPT`。

`kxed::prelude` 只导出写 handler、Task、Resident 与监听服务时常用的名字，名单见 [SPEC 第 2 节](SPEC.md#2-应用依赖和入口)；扩展 trait 以 `as _` 匿名引入，只带方法、不占用户命名空间。名单收窄是有意的：prelude 名字一多就会与应用自己的类型撞名，冷门名字从对应主题模块引入不增加成本。`AppCtxAccess` 也以 `as _` 引入，`Ws`、`TaskCtx`、`ResidentCtx` 等全部上下文因此直接写 `ctx.state`、`ctx.require_state`、`ctx.config`；它是对 `AsRef<AppCtx>` 的 blanket impl 而不是 `Deref<Target = AppCtx>`，因为 `TaskCtx` 与 `ResidentCtx` 里的 `AppCtx` 不带请求，`Deref` 会让 `ctx.identity()` 在 Task 里编译通过却静默返回 `None`。它明确不导出 `NodeId`、`Dest`、`Envelope`、`tell`、`ask` 或 steal API，`prelude_no_internal` trybuild 用例锁住这一点。`kxed::Result` 也不进入 prelude，避免覆盖标准 Result。

`kxed::plugin` 与 `kxed::plugins::*` 分别 re-export `kxed-core` contract 和官方 `kxed-plugin-*` 类型，不创建新类型。应用可以改用原 package path；Cargo package 门禁同时编译并运行 facade consumer 与 direct plugin consumer，禁止把依赖拓扑当成产品限制。

`RuntimeConfig` 是 crate 内部类型，内部 `FabricSettings` 和全部字段都不公开。应用只写 `App::new().config(ConfigLoader)` 换配置来源，依赖配置的业务值用 `App::provide_with(|config| ..)` 注入：`main` 不再先加载一遍配置，预检与 start 读到同一份 Repository，也不需要把 `run()` 之前的配置错误另行交回预检。生产地址、advertise、seed、cluster identity 和 process capabilities 从统一 Config Repository 读取，应用无法取得 NodeId、generation 或 Fabric handle。不存在 public 节点职责 enum。

### 3.1 Router

`Router` 持有一个 axum Router、一组 WebSocket route 和启动错误：

- `route`、`get`、`post` 直接映射 axum routing。
- `from_axum` 与 `into_axum` 允许完整接入已有 Router。
- `map_axum` 支持任意 `axum::Router -> axum::Router` 变换。
- `layer` 在顶层、组与单条路由上同一语义：先记下，到范围封口时（组的闭包返回、顶层在运行时组装）再以 `route_layer` 套上，所以与书写位置无关。axum 的 `layer` 只包住调用时已登记的路由，直接暴露它会让写早了的鉴权中间件静默漏掉后来的路由。
- `group(prefix, |router| ..)` 是一组路由共用前缀与中间件的原生写法：子路由带完整路径进路由表，`routes` 命令逐条列出；`nest_axum` 保留给现成的 axum Router，只登记一行 mount。
- `merge_axum`、`nest_axum` 和 `fallback` 保留 axum 组合能力。
- `ws` 保存路径和 typed handler，在启动时挂到共享或独立 listener。

`/healthz`、`/readyz` 和 `/metrics` 的全部 method 与 method fallback 都是保留路由。直接通过 kxed Router 注册时记录启动错误；opaque axum Router 在公开连接开启或关闭时都先与占满全部 method 和 fallback 的一次性 guard graph 合并校验，随后才组装实际 operations 与业务 graph。route、merge、nest 或 fallback 的任何 exact-path 占用都由 axum collision 变成 `AppErr`。失败先逆序清理 plugin，再关闭 Fabric 和已绑定资源，最后释放全局 App slot。

### 3.2 App 单实例

进程内使用 Tokio owned mutex（`APP_SLOT`）保证同时只有一个 active App。框架没有进程级的 runtime、Event 或 Resident 全局槽：Task、Event、Resident 与 push 都从调用方 `AppCtx` 的 `AppState` 取各自的 service，dispatch 从同一 `AppState` 的 runtime 视图选路，runtime 不在运行态时返回 503 `dispatch_unavailable`。关闭由各 service 自己的准入闸门保证，同一进程可以有多个 `EventService` 与 `ResidentService`。HTTP `AppCtx` 从 request extension 取得，`ResidentCtx`、`Ws`、`Tcp`、`Udp` 与 `TaskCtx` 经 `app()` 给出同一进程的 `AppCtx`。

`App::start()` 返回实际绑定地址，支持端口 0 测试。`App::run()` 是 `supervise -> wait` 的便利入口：`supervise` 在 boot 前注册 SIGINT/SIGTERM，`Supervised::wait` 等待停机信号或终局失败后执行停机。

### 3.3 Plugin 组合内核

`App::plugin(value)` 注册一个静态链接的应用 plugin，`App::plugins(registry)` 追加一个可复用 collection。Plugin 不是动态库、源码扫描、CLI package 或 inventory 自动发现项；它是同一个 binary 内由 Rust concrete type 标识的生命周期模块。运维命令是 inventory 声明（第 4.4 节），带 `#[command(owners = [P])]` 的命令按 `P` 是否注册过滤，plugin 本身仍不靠 inventory 发现。一个 App 内每个 concrete type 只能注册一次，需要多个实例时由应用定义不同 newtype。

<!-- 不编译：trait 签名摘要，五个 async hook 的默认实现省略 -->
```rust,ignore
pub trait Plugin: Send + 'static {
    fn declare(&self, declaration: &mut PluginDeclaration) {}
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult { Ok(()) }
    fn start(&mut self, ctx: PluginRun) -> impl Future<Output = PluginResult> + Send;
    fn ready(&mut self, ctx: PluginRun) -> impl Future<Output = PluginResult> + Send;
    fn begin_drain(&mut self, ctx: PluginStop) -> impl Future<Output = PluginResult> + Send;
    fn drain(&mut self, ctx: PluginStop) -> impl Future<Output = PluginResult> + Send;
    fn shutdown(&mut self, ctx: PluginStop) -> impl Future<Output = PluginResult> + Send;
}
```

7 个 lifecycle hook 共用 3 种上下文（另有只读配置的 `process_local_surfaces`、`check_config`，类型级的 `check_type_config` 与组合 plugin 列出内含 plugin 的 `embedded_plugins`）：注册期 `declare`、同步 `build`、`start` 与 `ready` 共用 `PluginRun`、三个停止阶段共用 `PluginStop`。五个 async hook 有空的 `Ok(())` 默认实现，实现方写 `async fn`。trait 用 RPITIT 而不是装箱 future，manager 需要的 `dyn` 擦除由 `kxed-core` 内部的 `ErasedPlugin` 承担，不进入公开 API。`PluginRun` 按阶段决定可用操作：`provide` 只在 start，`seal_http_pipeline` 只在 ready，错误阶段返回 `PluginError::WrongPhase`，因此不需要为每个阶段各开一种类型。停止阶段超时先取消 `stop_token()`，给 min(250ms, 预算 10%) 宽限后丢弃 future，被丢弃的阶段经 `shutdown` 的 `PluginStop::abandoned()` 报告；cleanup hook 可能重跑，必须幂等，资源靠 `Drop` 兜底。

`declare` 一次性收集依赖、顺序、能力与 cleanup completion barrier（`completion_barrier`）：通过 `require::<P>()` 声明 concrete 依赖，通过 `require_capability::<C>()` 与 `provide_capability::<C>()` 声明 typed Plugin capability dependency，通过 `after::<P>()` 声明可选顺序。强依赖不存在、capability 缺 provider 或有重复 provider都会阻止启动；顺序约束只在目标已注册时形成边。registry 用 `TypeId` 和完整 `type_name` 生成不可伪造的 `PluginId`。Manager 在执行任何 hook 前做稳定拓扑排序，并拒绝 duplicate、missing dependency 和包含完整路径的 dependency cycle。进程执行能力只控制私有 assembly 内已注册能力的 admission 与 Transport，不进入 PluginManager、custom Plugin 或应用 API。

`PluginManager` 和 `PluginRegistry` 是 `kxed-core` 正式 public SPI。替代 assembly 用 `PluginRegistry::extend` 合并 collection，用 `PluginManager::provide` 在 build 前注入 host-owned typed state，再通过 `register_all/boot/shutdown` 取得同一 lifecycle。自定义 HTTP host 以 `PublicHttpGraphs::new` 提供 Router，在 host Plugin 的 ready 阶段 seal pipeline，随后通过 `SealedHttpPipeline::apply` 与 `into_parts` 取得最终 HTTP/WebSocket graph；request 热路径不再访问 manager。

`PluginBuild` 只做同步配置校验和 state 声明。start 阶段的 `PluginRun` 获取异步资源，并可通过 `provide<T>()` 发布 per-App typed state。其他 plugin 和 handler 只拿到 `Arc<T>`；相同 state type 由两个 plugin 提供会阻止启动。Start/Ready context 由 manager 发放 phase lease，hook 返回、失败、panic 或 cancel 时原子失效；保存或 clone context 不能在 phase 外 provide 或 spawn。

`PluginRun::spawn` 在 start 与 ready 里登记长期 service task；future 在全图 service activation 前不被 poll。manager 打开 Services 后对每个 future 做一次受控 poll：

| 首次受控 poll 结果 | 行为 |
|---|---|
| Pending | 表示 armed，暂停到 Active |
| 正常退出、panic 或 `Err` | 直接 rollback |
| 全部 armed 且 health recheck 成功 | 依次发布 Active 和 admission |

Runtime 与 Transport supervisor 在首次 poll 先检查现有 owned-task failure/exit，再进入 50ms monitor sleep，因此启动期已经发生的失败不会用一个盲 Pending 穿过屏障；首次检查后发生的异步故障按实时 health 关闭 admission。

`PluginRun::tasks()` 返回可保存的 `PluginTasks` scope，供 active service 动态登记有限 work task；work 只在 global activation Active 且 health 通过时接纳，接纳后进入 owned registry 并参与 drain，其他阶段明确拒绝。每个 plugin 同时最多拥有 1024 个 managed task，name 最多 256 bytes。lifecycle `spawn` 与 `PluginTasks::spawn` 要求协作式 async future，每次 poll 有界且不执行 blocking I/O；每个 future 对应一个 Tokio task 和一个 owned `JoinHandle`，不额外创建 monitor task。work 正常完成不降 readiness，panic 或 infrastructure `Err` 会失败。scope 在本 plugin drain 前关闭并拒绝晚到 task。

async task 共享 `PluginStopToken`、实时 health 和 shutdown deadline；task 返回、startup report、owner JoinError 和 health 中每条保留消息都先在 UTF-8 边界截断至 1024 bytes。`TaskState.completed`、finish 期间的 owner JoinError 和最终 task error list 分别使用同一 64 条上限；组合最终 list 时先为 timeout 保留一槽，再按 completed、owner 顺序填充。finish deadline 到期时 manager abort 全部剩余 async handle 并继续 join，取消产生的 JoinError 不重复记为 task failure。`PluginHealth` 在 history 满后仍用独立 `AtomicU64` 饱和累计全部 task failure，因此 retained diagnostics 有界而总失败数不丢失。

service 完成首次受控 poll 后，等待 Active 的 select 优先读取 activation，再检查 stop。两者同时就绪且 activation 已经 Active 时，继续运行原 service future，由其关闭队列并排空已接纳工作；未提交 Active 的 rollback 仍可由 stop 结束等待。此顺序防止 ready 返回后立即 shutdown，把已经可接纳工作的 consumer 当成 staged task 丢弃。

`PluginTasks::spawn_blocking` 把短时同步 operation 提交到 process-scoped worker pool。pool 使用容量 1024 的 `sync_channel`，worker 数是 `available_parallelism` 并限制在 1..=32；提交使用 `try_send`，global queue 或所属 plugin 的 1024 项 managed task 配额满时同步失败。每个 entry 保存取消标记、完成 observation 和 result channel，不占 Tokio blocking pool。worker 执行前检查取消标记；panic 在 worker boundary 转成 `TaskFailed` 并更新 health，消息只含 `panicked` 与源码位置，不含 panic 原文。

已经开始的 `FnOnce` 不可抢占，operation 自身的约束见 [SPEC 3.1](SPEC.md#31-plugin-系统)。manager 在共享 deadline 前等待 observation；deadline 到达后标记仍排队的 operation 取消，丢弃运行中 operation 的 observation，记录 timeout 并继续 cleanup。运行中的 closure 可以越过 App 和 Fabric shutdown，捕获的 owned value 保留到 closure 返回；process worker 是其最终 owner。这个例外不改变 async future 必须 abort 并 join 的合同。

应用 plugin state 只属于当前 App。handler、`Ws`、Task 与 Resident 上下文以及 `Running` 用 `state::<T>()`（返回 `Option`）或 `require_state::<T>()` 读取，Plugin 上下文只有 `require_state::<T>()`；shutdown 完成后 state map 被清空；没有 process-global state registry。默认 App 的 Plugin context 不暴露 Fabric、NodeId、tell、ask、steal 或选主；直接依赖 `kxed-fabric` 构建替代 runtime 是允许的独立 package 用法，不改变默认 handler API。

生命周期固定为：

```text
register -> resolve graph -> build -> start -> ready -> activate services -> admit
                       failure -> reverse begin_drain -> reverse quiesce+finish -> shutdown -> failed
active -> draining (request admission false) -> reverse begin_drain -> reverse quiesce+finish -> accepting false -> shutdown -> stopped
```

两个闸门分开：draining 一翻转，facade 就停止接纳新的外部请求；`PluginReadiness::accepting` 表示本机仍是有效的放置与执行成员，要等全部 drain hook 结束才关闭，期间已接纳的工作照常收尾。

`begin_drain` 与 `drain` 是两轮独立的逆拓扑遍历，整轮 `begin_drain` 返回之后才执行第一个 `drain`。`begin_drain` 的语义是「停止接纳，但已接纳的工作继续」：只关闭本 plugin 的入口，不等待、不释放资源。单轮 drain 把「停止接纳」和「收尾」绑在一起，一个 plugin 还在服务已接纳工作时它的下游可能已经关掉入口；两轮把这两件事分开。

`begin_drain` 的本轮总预算是剩余时间的 25%，按本轮 plugin 数均分成单体上限并被总 deadline 夹住，卡死的 `begin_drain` 吃不掉 `drain` 的窗口；失败进入该 plugin 的 health 并汇总到退出错误，不跳过其余 hook。

内建实现有三个：Transport 关闭 HTTP request semaphore 与新连接准入，`TaskPlugin` 让 supervisor 不再把随后的 dispatcher 停止判为故障，`ResidentPlugin` 拒绝新的冷激活与接管握手但保留 `resident_hosting` 到自己的 `drain`。等待在途 HTTP 请求是收尾，放在 Transport 的 `drain`。

build、start 和 ready 按依赖拓扑正序执行。全部 ready 成功后 manager 先打开 Services，等待所有 service 首次受控 poll 并再次检查全局 health，最后才打开 Active 和 admission。

退出时先进入 draining、关闭外部请求准入，再对每个节点按逆拓扑执行 `close task scope -> drain hook -> finish task observation`；dependent 的 async task 完成或 abort 后 join，blocking task 则等待到共享 deadline、取消排队项并停止观察已经运行的 closure，随后才进入 dependency 的 drain。全部节点完成 drain 后再按逆拓扑 shutdown 释放 manager 持有的 state；运行中 blocking closure 捕获的 owned value 可以延长自身资源寿命。没有依赖边的节点保持注册顺序。

start、ready 或 service startup barrier 失败时，当前 plugin 和所有已启动 plugin 都进入同一路 rollback；一个 hook 失败不阻止其他 plugin 释放资源，最终错误保留 primary failure 和全部 cleanup failure。

shutdown 幂等，各停止阶段的 `PluginStop::deadline/remaining` 来自同一个 manager deadline，不能按 plugin 或 task 串行叠加超时。`PluginStop` 另外暴露 `total_budget()`（等于 `shutdown_timeout`）与 `slice(fraction, floor)`（`total_budget() * fraction`，不小于 `floor`，不超过 `remaining()`，`fraction` 为负、`NaN` 或过大时按 `floor` 与 `remaining()` 夹住）。需要「主体收尾加一段兜底 grace」的 cleanup 从这里派生子预算：`ResidentPlugin` 的停用屏障用 `call_timeout + deactivate_timeout + slice(0.1, 250ms)`，`PresencePlugin` 的 drain 与 shutdown 各取 `min(remaining(), 1s)`。下游不再写死常量，`shutdown_timeout` 调小时子预算随之缩小。

即使 deadline 已耗尽，bounded hook 也先创建并 biased poll 一次；同步 cleanup 可以完成，返回 Pending 才被取消并形成 timeout error，所以不会因前序 hook 耗尽时间而完全跳过其余 hook body。

shutdown 和 rollback 共用 `cleanup_deadline`：可表示的窗口使用 `Instant::checked_add`，溢出时取 Tokio duration timer 的远期 deadline。两条路径不会在 begin_shutdown 后因时间加法 panic 而跳过实际 cleanup。context 的总预算保留原值，剩余预算按实际 deadline 计算；slice 使用与当前标准库 mul_f32 一致的 f64 计算精度和 fallible Duration 转换，浮点舍入溢出时回退到整数总预算，再被 remaining 夹住，不放大实际退出窗口。

TaskGroup 等待 cleanup 时继续持有完整的 `OwnedTask`，等待集合只借用 handle。cleanup future 被取消后，请求 abort，并把尚未完成的 handle 放回已关闭的 registry；恢复 shutdown 时仍能等待真实结束。关闭后的 scope 不接纳新任务。

activation、admission 和 operational 是三个独立状态。activation 先控制 staged service 首次执行，通过 startup barrier 后再允许 dynamic work；admission 组合 lifecycle、health、listener、Fabric 和成员上限，控制所有新入站与 peer eligibility；operational 只在资源实际 shutdown 时关闭，使已接纳工作和 drain hook 可以继续调用尚未退出的 dependency。动态 health failure 关闭 admission，但不伪造 lifecycle stop，也不取消其他健康 service；进入 drain 之后的 failure 只记入 health，admission 留到 drain 全部结束再由 manager 关闭。

`App::new()` 绑定 facade 私有默认 assembly。它始终注册 `PresencePlugin`、`EventPlugin`、`ResidentPlugin`、唯一的 `TaskPlugin`、`RuntimeViewPlugin`、`MailboxPlugin` 和 `TransportPlugin`；`routes`、`ws`、`cron` 和 bind API 是这些实例的配置表面，不创建旁路；`#[event]`、`#[on]` 由 `EventPlugin` 从 inventory 统一校验，不经 builder 注册。typed config 只开关公开 listener、Task execution 与 Cron scheduling admission，不改变 plugin identity。独立 assembly 可直接注册同一个 `kxed_task::TaskPlugin`，plugin contract 不以 facade 为前提。

Fabric 不在默认集合内。`FabricKernel` 在任何 plugin hook 之前 boot，只把 crate-private `FabricState` 提供给 built-in plugin；它没有 `PluginId`、health row 或 graph node。正常 shutdown、startup rollback、Tokio 内 Drop 和 runtime 外 emergency Drop 都由 `RuntimeOwner` 保证 `PluginManager -> FabricKernel` 的释放顺序。

### 3.4 HTTP request pipeline

`kxed-core` 内部的 HTTP pipeline registry 让 plugin 经 `PluginRun::http_transform` 在 start/ready 阶段提交一次性 Router transform。stage 顺序固定为：

```text
ErrorPages -> Security -> Session -> Authentication -> Authorization -> ApplicationHooks
```

前五个 stage 是 singleton，第二个 provider 直接形成启动错误。`ApplicationHooks` 允许多个 plugin，但同一 plugin 只能注册一次。registration 保存 graph rank，seal 时按 stage 与 rank 排序，逆序应用 transform，随后构建主 HTTP Router 和可选独立 WebSocket Router。逆序让前面的 stage 和被依赖的 plugin 成为外层；axum 的 layer 只包裹已存在的路由，因此 ApplicationHooks 之间的 middleware 覆盖只由依赖边保证，没有依赖边时不作保证。Transport ready 后 registry 永久 sealed；request 热路径只经过生成的 Axum/Tower graph，不查 plugin registry，不取得 pipeline mutex。

框架最外层 request guard 分配短期 request id，创建 `RequestContext`，并在 response、error 或 cancellation 时释放连接计数。这一层是手写的 tower `Layer` 与 `Service`，不用 `axum::middleware::from_fn`：准入、guard 与 context 在 `call` 内同步完成，下游 `call` 与每次 poll 都在请求操作者作用域和 panic 边界内执行，handler future 取消时也在该作用域内析构；每个请求只为下游 future 装箱一次，不再克隆并装箱下游 service。

request id 在栈上拼成 `<node_id 前 8 位 hex>-<generation 低 32 位 08x>-<序号 016x>` 后一次性分配，跨副本唯一；入站 `x-request-id` 合法（1..=128 字节，字符集 `[A-Za-z0-9._:/+=@-]`）时原样沿用，W3C version 00 的 `traceparent` 写进 `http.request` span 的 `trace_id` 与 `parent_id`。

`RequestContext` 内部是一个 `Arc`，共享 started time、可选 deadline、CancellationToken、AppState 与 `OnceLock<IdentitySet>`。`IdentitySet` 按 guard 保存本次请求的身份并记录 primary guard，同一请求可以同时带多套用户体系的身份。Identity guard、subject、tenant、scheme 和 metadata 有固定数量与字节限制；clone 复用 Arc allocation。`AppCtx` 与官方 HTTP plugin 从 request extension 取得同一个 context，不使用当前进程的 global runtime slot。

官方 plugin 都实现 `kxed-core` contract，并同时通过独立 `kxed-plugin-*` package 和 facade feature 公开；两种路径都显式使用 `App::plugin(...)`：

| Plugin | 底层 library | graph/state 设计 |
|---|---|---|
| `SecurityPlugin` | tower-http、tower-governor | 在显式注册它的每个进程执行 lifecycle；transform 只作用 public HTTP/WebSocket graph；启动期编译 body、分档与全局 rate limit、CSRF、CORS、WebSocket Origin、header 与 bounded rate key policy；转发来源头经 `kxed_core::forwarded_client` 解析，总量最多 2048 bytes；`security.rate_limit.backend` 选择进程内或 Redis 计数 |
| `SessionPlugin` | Tower Sessions、SeaORM、SHA-256 | `new()` 按 `session.backend` 的 `memory`、`redis`、`database`（缺省 `memory`）选 `MemorySessionStore`、`RedisSessionStore` 或在 `SeaOrmPlugin` 的连接上建的 `SqlSessionStore`，选中的后端缺依赖时预检与启动报同一条错误；`new()` 对 `RedisPlugin` 与 `SeaOrmPlugin` 只有 `after` 排序边，注册它们不改变选择。数据库 store 按 `database.url` 判定作用域，内存 SQLite 为进程内。`sql(store)` 用应用建好的 `SqlSessionStore`，`backend` 用自定义 store；组合 plugin 内嵌的数据库 store 是 crate 内入口，不对应用公开。`SessionRecords` 把 cookie id 算成 SHA-256 摘要 `SessionKey` 再交给 backend，存储里没有 cookie 原值 |
| `AuthPlugin` | SHA-256、SeaORM、Tower Sessions、jsonwebtoken、Argon2 | token 与 session 共用可撤销记录；SQL 账户锁约束签发和撤销；JWT 可选；password work 有界，过期清理归 PluginManager 所有 |
| `AuthorizationPlugin` | 按 guard 的 principal 与 object 索引 | 需要 `AuthCapability`；启动期把 domain RBAC 编译成不可变索引，裁决只查身份持有的 principal 在请求路径各级前缀上的条目；按解码后的路径裁决，deny override、default deny 和 uppercase request action |
| `CachePlugin` | Moka、Fred | 发布 `Cache` 句柄，后端由 `cache.backend` 选择。进程内后端是 Moka，byte/entry 双维 weigher，`Arc<str>` key 与 `Arc<[u8]>` value；受管任务每 300ms 执行 pending maintenance，避免写日志满时 insert 丢失唤醒后挂起；shutdown invalidate 后在剩余 deadline 内执行 pending cleanup。Redis 后端经 `RedisPlugin` 连接池读写，key 为 `kxed:cache:<prefix>:<gen>:<key>`，值带 9 字节头（标记字节加 TTL 绝对期限）；`invalidate_all` 执行 INCR generation，其他进程在 `generation_refresh_interval` 内可见，不 SCAN、不用 hash tag；rollback 与 shutdown 不删除共享数据 |
| `RedisPlugin` | Fred | 8192-byte URL 与 typed parser、bounded command buffer、pool、startup/command/health timeout、reconnect；health task 归 PluginManager 所有；`redis.url` 为空时不连接、不提供 `RedisPool` |
| `TemplatesPlugin` | MiniJinja | 从 `templates.dir` 用 `path_loader` 加载模板，`.html`、`.htm` 与 `.xml`（含 `.j2`、`.jinja`、`.jinja2` 后缀）自动转义，转义与响应 `Content-Type` 由同一个按模板名的判定决定，转义回调在 `with_env` 之后设置；`autoreload` 下文件变化重建 `Environment`，渲染持锁串行 |
| `SeaOrmPlugin` | SeaORM | 8192-byte URL、pool timeout 与 lifecycle；关闭 request-acquire ping，周期 probe 负责 readiness，shutdown close connection |

Security、Auth 和 Authorization transform 同时覆盖 HTTP 与 WebSocket upgrade route。Security 的 layer 由内到外是 body limit、分档限流、全局限流、客户端地址（`forwarded_headers` 时）或转发头计数、413 计数、CSRF、CORS、WebSocket Origin、响应头与 sensitive header 标记：被 CSRF 或 Origin 拒绝的请求不消耗限流 token，403、413 与 429 都带安全响应头。设计取舍如下：

- 来源 key 由 `trusted_proxy.policy` 决定：
  - `unset`（默认）或 `peer` 时取连接对端 IP（host 注入的 `ConnectInfo`）。
  - 计数：进程内全局限流把来源 hash 到 `rate_key_buckets` 个 bucket，分档限流用 `keyed_counter`（governor），handler 内 `RateLimiter` 用 `plugins/security/src/rate_limiter/process.rs` 自存理论到达时刻的表（governor 不提供只读查询与按 key 删除，`peek`、`clear` 依赖这两项），两者都按 64 位 hash 计数，每张表最多 65536 个 key，满表回收规则相同；分档限流的主表满后新来源按 IPv6 /48 或 IPv4 /24 进同额度的溢出表，让持有一个 /48 的来源填满主表后只共用一份网段额度，溢出表也满或 key 来自 `with_rate_limit_key`（没有网段可聚合）时 fail closed，handler 内 `RateLimiter` 的 key 是任意字符串，满表直接 fail closed。
  - `forwarded_headers` 由 `kxed_core::forwarded_client_through` 从 `X-Forwarded-For` 右侧跳过 `trusted_proxy.cidrs` 内的地址，取第一个不可信地址，没有时取 `Forwarded` 的 `for=`，再没有才取 `X-Real-IP`（它只有一项，无法跳过可信代理，排在最后才不会盖过代理写的头）；左侧各项客户端可以伪造，所以不从左往右找。`cidrs` 为空时退化为单层（`forwarded_client`）；非空时先要求连接对端在 `cidrs` 内，否则转发头可能由直连客户端写入，按连接对端计。限流层之外的 `client_ip::attach` 解析一次，结论写进请求扩展 `ClientIp`，全局与分档限流读这个扩展，Livecell 准入、Fly 登录来源、WebSocket 来源配额与 handler 也只读它，同一请求不会得出两个来源，也不重复解析转发头。SSE、流式 gRPC 的来源配额在 host 的准入层判定，那时 Security 还没运行；准入层读 Security 发布到 `AppState` 的生效配置，按同一组 `cidrs` 与同一个 `forwarded_client_through` 还原一次，结论与 `ClientIp` 相同（`crates/kxed/src/protocol/http/client_source.rs`，维护 stage 的放行入口共用它）。
  - 取到的地址经 `kxed_core::source_prefix` 归一（IPv4 单个地址、IPv6 /64、IPv4-mapped 按 IPv4），Security 限流与 Livecell 转发准入共用它；Fly 不依赖 `kxed-core`，按同一口径自带实现。取不到来源时 fail closed 返回 503，不回落到连接对端。
  - 默认值 `unset` 与 `peer` 行为相同，区别只在部署是否表态：业务端口绑在回环之外时，Transport 在启动检查里要求注册了 SecurityPlugin 的进程显式选 `peer` 或 `forwarded_headers`。原因是两种错配都静默：代理后选 `peer` 会让全部请求共用代理 IP 一个 key，直连选 `forwarded_headers` 会让客户端伪造来源；`unset` 下带转发头的请求计入 `kxed_security_forwarded_header_ignore_total`，运维能看到入口其实是代理。
- 分档限流：`security.rate_limit.routes` 按最长路径前缀叠加在全局限流之上，与全局共用来源 key。进程内后端在进程内计数，N 个副本时部署上限是 N 倍，启动时已在集群中而 `fabric.allow_process_local` 没有列出 `rate_limit` 时 start 失败；Redis 后端全集群共用一个计数。
- CSRF：无状态判定，不发 token。浏览器发起的跨站写请求一定带 `Sec-Fetch-Site` 或 `Origin`，GET、HEAD、OPTIONS、TRACE 以外的方法据此判同源或 allowlist。两者都不带时只放行不带 `Cookie` 的请求：会话 cookie 名由各 plugin 决定，按名单判定会漏，而带 cookie 的非浏览器客户端可以补发同源 `Origin`；代价是不发 `Origin` 的旧浏览器提交同源表单会被拒绝。token 依赖服务端状态，所以放在 SessionPlugin：token 存在 session 里，登录轮换 session 时随匿名数据一起作废，由路由按需校验，见 [Session README](../plugins/session/README.md#csrf-token)。
- WebSocket Origin：浏览器的 WebSocket 握手不走 CORS 预检，`CorsLayer` 只决定响应头，挡不住跨来源 upgrade，所以 `cors.enforce_websocket_origin` 默认开启，缺 `Origin` 也拒绝。同源判定比较 `Origin` 的 host 与端口和 `Host`，不比较 scheme，入口终止 TLS 后仍算同源；`allow_origins = ["*"]` 只放宽 CORS 响应头，不放宽这两道门禁。
- body 上限同时装成 axum `DefaultBodyLimit`，在核心 `server.http.max_body_bytes` 的内层，生效值取两者较小者；核心上限在准入层按字节计数，直接读 `Body` 流的 handler 也受约束。handler 执行期限不在 Security，由核心 `server.http.handler_timeout` 负责。

Auth 将服务端认证记录与 cookie 数据分离，防止并发 session 写回恢复登出身份；机制见 [认证合同](AUTH.md)。内置授权协议是 domain RBAC。Fly 原生账户表单与 Livecell 协议另有自己的 CSRF token，不依赖 SessionPlugin 的同步器令牌；框架不实现 OIDC。CORS 预检的应答规则见 [kxed-plugin-security](../plugins/security/README.md#http-graph)。

### 3.5 Config Repository

`ConfigLoader` 使用 `config-rs` 叠加 source，使用 `dotenvy` 解析 dotenv，使用 `secrecy` 承载 secret。优先级从低到高是 builder defaults、普通 TOML tree、environment TOML tree、`.env`、`.env.<environment>`、process `KXED__*`、builder overrides。默认 `root=.`、`config_dir=config`、`environment=local`；显式 builder 设置覆盖 selector 环境变量。TOML 文件的相对目录和 stem 组成 namespace。

`ConfigRepository` 构造后不可变。`ConfigSection::defaults()` 只为该 typed section 补默认值，不重排全局 source；`section<T>()` 的 warm path 通过 `RwLock` read guard 取得缓存的 `Arc<T>`，cold path 在 write guard 下只解析和验证一次。Plugin build/start/ready/drain/shutdown、`AppCtx` 与 `Running` 都读取同一个 Repository。错误只保留 sanitised source message，不 Debug secret value。

`server.public.enabled`、`tasks.execution.enabled` 和 `tasks.scheduling.enabled` 由 facade 私有 assembly 的完整 typed schema 转换为 internal capability bitset，并交给 Transport、Task runtime 和 Fabric。execution 与 scheduling 相互独立；前者拥有 Normal handler 和 Map child worker，后者拥有 Cron 扫描与 Map/MapReduce coordinator。持久 Normal 的 At/After 按数据库到期时间由 execution 实例领取，显式内存模式的 timer 才由 scheduling 维护。

`tasks.*` 的 storage、concurrency、ready、scheduled、results、idempotency、cron、map 字段组与 admission_timeout、control_timeout、remote_execute_timeout 配置由 `TaskPlugin` 的单一 schema owner 完整解析；Fabric config reader 只拥有 `fabric` namespace，不读取 framework Plugin 开关。这个 bitset 不进入 PluginManager，不是业务身份、custom Plugin API 或部署枚举。listener、pool、cookie、JWT、policy 和其他已注册 official plugin namespace 都通过同一个 Repository 解析，unknown field 在启动前 fail closed。

没有 schema 的 namespace 默认让启动失败：`App::start()` 在任何 plugin 启动之前用 `ConfigRepository::unclaimed_namespaces()` 枚举顶层 key 里没有 `ConfigSection` 的 namespace，返回 `ConfigError::UnclaimedNamespaces`。这条检查针对第一段拼错（例如 `KXED__SERVR__HTTP__BIND` 落进未知的 `servr` namespace、进程静默回退到默认值）；已知 namespace 内部的 unknown field 由 section 自己 fail closed。

认领规则只有一条：编入 binary 的 `#[derive(ConfigSection)]` 都认领自己的 namespace。早先认领要看「框架读过、应用在 `run()` 之前读过、owner plugin 已注册」三种来源，应用为了让预检认领自己的 section，不得不在 `main` 里先加载一遍配置；配了某 plugin 的 section 却没注册它也报错，报错又分两种文案。改成按编译期登记认领后，结论与运行时读没读过无关，预检不启动 plugin 也得出同一结论，拼错的 namespace 仍然 fail closed。代价是 plugin 没注册时它的配置段被接受却不生效，换来的是 `main` 只有一条路径。应用自己的 section（没有 owner）在预检与 start 里总是读取校验，必填项缺失在启动前报出；规则与键见 [配置参考的 section 的归属](CONFIGURATION.md#section-的归属)。

`config.strict = false` 时退回逐个写一条 `target: "kxed::config"` 的 warn。显式选择的 environment 缺目录与文件时以 `ConfigError::MissingEnvironment` 失败，不再当作「没有覆盖层」。旧 flat environment name 直接报 legacy error，避免双配置源。

### 3.6 进程内状态的降级信号

`App::start()` 在 Fabric boot 之后、默认 assembly install 之前，向 plugin state 注入 framework-owned `ProcessTopology`。它是只升不降的 latch：启动时取 `FabricHandle::is_in_cluster()`，之后 facade 跟随 membership epoch，一旦在成员投影里观察到远端成员就翻为 clustered，对端离开也不回落。只看 `fabric.seeds` 不够：seeds 为空的进程可以被别的进程当 seed 加入，负载均衡把同一客户端打到两边时，进程内 session 会变成空会话，进程内 cache 的失效到不了对端，启动快照却仍报告 N=1。官方 plugin 据此判断自己的进程内 store 在当前部署下是不是降级语义，判据是可读状态而不是只写一条日志。

`CachePlugin` provide `CacheScope`，`SessionPlugin` provide `SessionStoreScope`，两者持有同一份 `ProcessTopology`，`clustered()` 与 `is_degraded()` 每次读取都反映 latch 的当前值。`locality()` 按 start 时实际选中的后端决定而不是靠类型名字符串猜：进程内后端与内存 SQLite 是 `ProcessLocal`，Redis 与共享数据库是 `Shared`，`SessionPlugin::backend()` 的自定义后端是 `CallerDefined` 且框架不做判定。后端选择放进配置（`backend`）而不是构造器，是为了让同一份代码在单进程开发时用缺省的进程内实现、部署时只改配置就换成共享后端，不需要按环境改代码。缺省不随注册的 plugin 变化：注册了 `RedisPlugin` 并不说明 session、cache 与限流都该放进它，要共享就显式写 `redis` 或 `database`，缺依赖时预检与启动失败，不静默落回进程内。

判据分两个时刻。start 时 `ProcessTopology` 已 clustered、locality 是 `ProcessLocal` 且 `fabric.allow_process_local` 没有列出对应名字时，plugin start 失败：此时还来得及让部署改配置。运行期才 clustered 的进程只写一次 warn，`is_degraded()` 变为真，gauge `kxed_cache_degraded` / `kxed_session_store_degraded` 置 1，不摘 readiness：集群刚组成时全部进程会同时翻转，摘 readiness 会让全部副本一起下线。

两条出路的后果不同：换成全集群可读的 store 之后语义在任意进程上一致；在 `fabric.allow_process_local` 里列名只表示显式承认这是有意为之，行为不变，cache 的命中率仍按进程数摊薄、一个进程上的失效到不了其他进程，session 仍在请求落到另一个进程时返回空会话、并在进程重启时丢光该进程持有的会话。承认让集群中照常启动，并关掉 warn、gauge 与 `is_degraded()`，不提供补偿。

承认只有一个键，由 Fabric 的配置段拥有（`kxed_fabric::allowed_process_local` 解析，`ProcessTopology::allows_process_local(name)` 读取）。各 plugin 不再各带一个承认键：部署清单里 N>1 的承认是同一类决定，散在五个 namespace 里时漏一个就让某个 plugin 单独启动失败，合在 Fabric 段后清单只写一行 `KXED__FABRIC__ALLOW_PROCESS_LOCAL`，未知名字在解析时就失败。

同一套判据还用于限流计数（名字 `rate_limit`，gauge `kxed_security_rate_limit_process_local_clustered` 在集群中恒为 1）、Task 存储（名字 `task_storage`；`TaskStoreScope`：相对路径或内存 SQLite 判分裂，集群中 build 阶段拒绝启动，运行期 `kxed_task_storage_degraded`；显式内存模式经 Fabric 路由，不判分裂）、Search 的 memory 引擎（名字 `search`）、认证存储（名字 `auth`，由 `AuthStore::is_process_local()` 判定，没有 gauge）、对象存储的进程内存实现（名字 `object_store`，由 `ObjectStoreClient::is_process_local()` 判定，没有 gauge）与 Livecell 上传（`UploadLocality`，`kxed_livecell_upload_store_degraded`，没有承认名，只能改用共享存储）。Task 存储分裂或故障不摘 readiness，否则与 Task 无关的 HTTP 与 WebSocket 会在全部副本上一起下线；完整对照见 [`SPEC.md` 第 3.2 节](SPEC.md#32-官方插件和请求-pipeline)。

## 4. 宏和 registration

所有类型 registration 使用 `inventory`，不生成文件，不扫描源码目录。

### 4.1 `#[task]`

`#[task]` 写在 `impl NormalTask for T`、`impl MapTask for T` 或 `impl MapReduceTask for T` 上：mode 取自 trait 名，output 与 error 取自 `run`、`map` 或 `reduce` 返回的 `Result`，Map 的 child 取自 `type Child`。输入 struct 自己写 serde derive。写在 impl 上而不是 struct 上，是因为 struct 上的写法要在属性里把 output、error、mode 再写一遍，与 `run` 的签名重复，两处不一致时报错又落在展开后的代码上；impl 上的签名是唯一来源，与 `#[resident]` 写在 `impl Resident` 上同一种形状。属性参数只剩调度与身份：`name`、`aliases`、`max_input`、`max_result`、`dead_letter`、`priority`、`queue`、`retry`，取值与缺省见 [SPEC 第 7.1 节](SPEC.md#71-封闭类型和声明)；写 `mode`、`output`、`error`、`child` 时编译期报错并说明它们取自 impl。未知参数、重复参数和不适用于当前 mode 的参数都在编译期拒绝，参数解析在 `crates/macros/src/expand/task/args.rs`。

`max_input` 与 `max_result` 省略时取协议上限，声明只用来收紧：缺省取一个较小的值会让业务在载荷略大时才第一次撞上限制，而协议上限本来就要守住。Cron expression 不是 attribute 参数：带字段 Task 无法由静态 declaration 构造实例，调用方把具体实例和计划交给 `App::cron` 或 `schedule_cron`。

宏只生成 `TaskSpec` 与 registration bridge，不伪造业务 handler，也不生成提交方法；提交统一走上下文上的 `AppCtxTasks`。用户按 mode 实现唯一公开执行 trait：Normal 实现 `NormalTask::run(self, &TaskCtx)`，Map 实现 `MapTask::map(self, &MapCtx<Child>)`，MapReduce 实现 `MapReduceTask::{map(&mut self, ...), reduce(self, &ReduceCtx<..>)}`。上下文按引用传入，handler 不能把它移进别的 task，跨能力调用直接在 `ctx` 上写。这些 trait 就是 handler ABI，不再引入同名 inherent handler 约定。trait 方法返回 `impl Future + Send`，业务直接写 `async fn`，Send 在 impl 处由编译器检查，框架在 registry 内部统一装箱。MapReduce 的 `map` 取 `&mut self`，因为 seal 后的 root 值就是 mapper 完成态检查点；`reduce` 是最后一个阶段，消费 root。

宏：

- 通过 `proc-macro-crate` 解析 Cargo.toml 中 facade 或 direct package 的实际依赖名；依赖 rename 不改变展开语义，展开只经 `__private` 引用名字。
- 生成静态名字、`TaskMode`、bounded registration bridge；实际 encode/decode 和 handler、mapper、reducer bridge仍由 `kxed-task` 的唯一 registry 生成。
- 提交 `TaskRegistration` 到进程级 `Tasks` declaration set，其中的 `source` 是 `module_path::类型名`，只用于重名的报错。安装时先注册全部 Normal，再注册 Map 和 MapReduce，因而不依赖链接顺序。

wire 与存储按声明的 `name` 派生的 64 位键（`kxed_core::key_of`）区分声明，宏不接受 `kind`。原来的 16 位 kind 有生日碰撞（同一 binary 约 300 个声明时约 50%），碰撞时要人为指定数字，数字又与名字解耦；64 位键在实际规模下不再碰撞，键冲突仍在启动时 fail closed。Task 存储的 kind 列按位存这个 u64，Redis 存十进制文本。重名、别名冲突、Cron declaration 冲突或键冲突都在 `App::start()` 返回错误并释放 App slot，不 panic，错误写出两处声明的 `module_path::名字` 与改法。

名字缺省取类型名、不含 crate 与 module 路径，规则见 [SPEC 第 7.12 节](SPEC.md#712-跨进程名字与改名)。早先缺省值带 crate 名，`src/bin/*.rs` 的 crate 名与包名不同，教程只能劝用户给已上线的 Task 写显式名字；五种声明还各用一个参数名（`identity`、`namespace`、`message`）和两种缺省口径。统一成 `name` 加类型名之后一个概念一种写法，代价是不同 crate 的同名类型会撞名，撞名在启动前失败并给出改法；框架自己的声明用 `kxed.` 前缀，不与应用撞名。宏另从声明 token 计算 wire 形状指纹登记到 `kxed_core::wire_shapes()`，只用于诊断，见 [Fabric transport 的 wire 形状表](FABRIC-TRANSPORT.md#wire-形状表)。

宏不能创建第四种 mode 或第五种 trigger family member，也不能把 `CronSchedule` 塞入一次性 `InstanceTrigger`。Map 和 MapReduce 的 mapper 通过 `MapCtx::emit_child` 或 `MapCtx::emit_children` 接纳 Normal child；Map 没有 reducer bridge，MapReduce 恰好有一个 ordered streaming reducer bridge。facade 与 direct package consumer 调用相同 registration cache 和 `TaskService`。

### 4.2 `#[event]` 和 `#[on]`

`#[event]` 为 struct 补充 serde，生成 `Event::NAME`（取 `#[event(name = "..")]`）和 CBOR 到 JSON 的 codec registration，发布走 facade 的 `AppCtxEvent::emit` builder。`NAME` 同时是跨进程投递的声明名与 WebSocket 信封的 `kind`：早先两者是两个参数，改 Event 类型名时要同时固定两个名字，漏一个就在 WebSocket 或跨进程一侧静默改名；合成一个后改名只有一处。`EventPlugin` 在 build 期发现两个 Event 的 `NAME` 相同即拒绝启动。`#[on(EventType)]` 接受一个 Event type path，签名与编译期报错见 [SPEC 第 7.9 节](SPEC.md#79-event)。宏按名字生成 bounded subscriber 调用桥，bridge 返回 `Handled`、`Failed` 或 `DecodeRejected` 的结构化内部 outcome：`Err` 记为 `Failed`，普通订阅只计数；durable 订阅的错误类型必须实现 `CallFailure`，宏把 `class()` 带进 `Failed`，`Settled` 直接进死信，其余按退避重试。

缺省的 `#[on(E)]` 生成 `delivery: OnDelivery::Once`，只接收 emit 所在进程的本地派发；`#[on(E, every_process)]` 在每个活进程各执行一次。缺省取「执行一次」是因为多数业务订阅想要的就是一次：早先缺省是每进程一次，订阅里发邮件、写库在 N=1 时正确，扩到 N 个进程后变成 N 次，在里面提交 Task 又要到运行期才返回 500，属于部署后才暴露的陷阱。`EventRoute::once_only()` 为真（某事件没有 `every_process` 订阅）时 emit 不发跨进程帧。once 不用接收端 HRW 选进程，成员变化期间那样会出现 0 次或 2 次执行，也不经 Resident 路由，那样会引入 quorum 依赖。

`#[on(E, durable)]` 带 `OnDelivery::Durable`。durable 订阅者不进 fanout 队列，也不经 `KIND_EVENT`：`ctx.emit(event)` 为每个 durable 订阅者接纳一条名为 `kxed.event.durable` 的持久 NormalTask（facade 私有 assembly 的 `assembly/durable_event`），记录里存事件编码与订阅者的名字，执行进程按名字找到 handler 调用 `invoke_durable`。至少一次投递靠的是 Task 存储已有的租约、重试与死信，而不是给 Event 另做一套持久日志；代价是每个订阅者一条存储记录，适合审计、记账这类必须执行的订阅，不适合高频通知。

幂等键取 blake3(event_id + handler)；event_id 平时随机生成，发布方写 `.key(k)` 时由 key 按事件名分域派生，所以同一 key 重发命中已接纳的记录，订阅者经 `TaskCtx::delivery_key()` 读到这个投递键作下游幂等键；`.within(&txn)` 在调用方事务里接纳全部投递：除每个 durable 订阅者一条记录外，再写一条订阅者名为保留值 `after commit` 的记录，提交后由领取它的进程调用 `EventService::emit_beside_durable` 派发缺省与 `every_process` 订阅者，回滚则谁都不执行。规则因此只有一条：不带 `.within` 立即派发，带 `.within` 全部订阅者在提交后执行，与 Laravel 的 after-commit 派发一致；代价是这一派发多一次 Task 领取的延迟，崩溃重领时其余订阅者可能执行两次。复用投递记录而不另开一种 Task，是因为它天然有租约、重试、死信与按 key 去重，wire 形状也不变。

发布只有 `ctx.emit(event)` 一个入口，按订阅者种类投递，键与事务是链式选项，不再为每种组合或订阅者种类各开一个方法；给已上线的事件新增 durable 订阅者时发布写法不用改，发布结果的变化列在 [Event 教程](guide/07-events.md#durable-订阅)。`Emit` 本身实现 `Future` 而不只是 `IntoFuture`，`let _ = ctx.emit(e);` 才会触发 clippy 的 `let_underscore_future`；从未 poll 就丢弃时再写一条 warn，覆盖不跑 clippy 的应用。

订阅者的名字与 `aliases` 在 binary 内必须唯一，因为它们是持久记录认领 handler 的依据；宏另登记一条 `DurableOnName`，让补 `name`、改名前写下的记录都能接回，规则见 [SPEC 第 7.12 节](SPEC.md#712-跨进程名字与改名)。找不到订阅者的记录按投递的退避重试，滚动升级期另一个版本的进程还可能认领它；次数用完才进死信，补上别名后用 `requeue_dead` 接回。

`every_process` 订阅的 subscriber bridge 完整 future 在 Tokio task-local Event handler scope 中 poll；`durable` 订阅只执行一次，在 `Application` 来源下执行，不进这个 scope；缺省订阅沿用 emit 方的来源，随投递一起排队，所以 `every_process` 订阅里 emit 触发的缺省订阅仍在 scope 内，其余在 `Application` 下执行。`TaskService::submit` 在读取 Runtime、编码 payload 或选择节点前检查该 scope；命中时，`AppCtxTasks` 的提交方法也经同一入口同步返回 `TaskSubmitError::ForbiddenOrigin`。这样只拦住会按进程数放大的提交，outbox 写法的 durable 订阅者仍可派生 Task，同时不在正常 Task 热路径分配额外 payload。facade 的 `ctx.emit` 在同一 scope 内首次 poll 即返回 `ForbiddenOrigin`，不看事件有没有 durable 订阅者：若按订阅者判定，别的模块新增一个 durable 订阅者就会让原本正常的发布在运行时变成 500。

同一 Event 的客户端编码与服务端 emit 共享类型，但生命周期分开：

- server-side subscriber、跨节点 Event topic、inventory 和 builder 校验都以 `NAME` 为键。
- 客户端 `ClientFrame::Event` 携带 `NAME` 稳定派生的 128-bit codec id，WebSocket typed send 据此选择注册 codec；启动拒绝派生不一致或 codec collision。
- WebSocket JSON envelope 只输出 `kind`（即 `NAME`）和 `body`，不暴露 Rust module path。
- TCP/UDP typed send 使用 Event 的 CBOR body。
- `emit` 只触发 server-side subscriber。

### 4.3 `#[dispatch]`

`#[dispatch]` 只接受没有 receiver 的 async free function，参数 pattern 必须是 identifier。参数 tuple、成功值和错误必须支持 serde；返回类型是 `Result<T, E>`，错误需要 `From<DispatchError>`。首参必须是上下文 `ctx: &AppCtx`（参数名任意，函数体不读时写 `_`，类型路径末段必须是 `AppCtx`，不接受类型别名）。生成的公开函数只把首参改成 `&impl AsRef<AppCtx>`，其余参数与返回类型与声明一致，因此不能取成 fn 指针，也不能写 turbofish：调用方传入自己的上下文用于选路与 deadline，函数体内的首参是执行进程的上下文。

首参不进 wire；缺首参、首参不是非 mut 引用或末段不是 `AppCtx` 时编译失败，规则与报错原文见 [`SPEC.md` 第 7.8 节](SPEC.md#78-result-dispatch)。`DispatchError` 的每个变体按 `FailureClass` 分类，映射表见 [`SPEC.md` 第 5.1 节](SPEC.md#51-http)。attribute 参数只有可选的 `name = ".."`。

参数与返回值按 CBOR 编码、保留字段名，滚动升级期加字段写 `#[serde(default)]` 即可新旧互通；自描述编码让形状兼容由 serde 判定，不需要人工维护版本号。改类型后接收侧解不开参数，在 handler 之前拒绝而不是按新形状错解，这一拒绝是 `Settled` 的 500 `dispatch_decode_failed`，不自动改投；只有执行进程不认识这个名字时才按未执行回落本机或改投。理由与完整结局表见 [SPEC 第 7.10 节](SPEC.md#710-载荷编码与兼容)。函数上的文档、弃用与 lint 属性保留在公开入口上。

全部 dispatch 函数共用一个 wire kind `DISPATCH_KIND`（`KIND_RESERVED + 1`），帧头带 8 字节 little-endian 键，键由函数的 `name` 派生。接收侧按键查注册表，键冲突在 `App::start()` fail closed，补救是给其中一个函数写显式 `name`。`REQUEST_ENVELOPE_OVERHEAD` 首项是 u64 varint 的 10 字节。

宏保留一个本机实现并提交 `DispatchRegistration`。调用时先比较资格节点 queue depth，再把参数编码成 CBOR payload。目标是远程时，payload 与调用方操作者装进 postcard 请求信封，通过 Fabric ask 发送；目标是本机时不构造信封，只按信封的完整长度判定帧上限，在调用方操作者的作用域内直接调用本机实现。本机路径何时经编码往返、何时只按精确编码长度判定上限，条件见 [SPEC 第 7.8 节](SPEC.md#78-result-dispatch)；两种做法的编码、帧上限、解码失败与操作者结局都不随选路变化。本机省掉的是信封编解码、操作者 wire 校验、registry 查表和按帧执行的两次装箱。

信封的操作者是固定字段，信封解不开或名字对不上时在 handler 之前拒绝并按原因计入 `kxed_dispatch_schema_mismatch_total{reason}`。调用方期限与接收侧截断都读 `dispatch.timeout`。所有宏拒绝未知 attribute 参数，不静默忽略拼写错误。

### 4.4 `#[derive(Command)]` 与命令层

应用 binary 自带运维命令，入口仍只有 `App::run()`：`#[kxed::main]` 记下 argv，`run()` 判断是启动服务还是执行一条命令，部署、镜像与教程不需要第二个 binary 或第二种 main。取舍如下：

- 命令声明是 `kxed-core` 里的纯静态数据（路径、说明、`ArgSpec`、owner、解析与执行函数指针），`#[derive(Command)]` 生成它并经 inventory 登记，形状与 `#[task] impl NormalTask` 对齐。core 不依赖 clap，capability 与 plugin 只依赖 core 就能贡献命令。
- 解析用 clap 的 builder API，只放在 facade：命令树要等 App 组装完才知道哪些 plugin 已注册，derive 写法表达不了这种运行时树；clap_derive 的展开还要求应用自己依赖 clap。
- 命令分离线与启动两档。`config check`、`routes` 这类只读声明与配置的命令不启动 plugin，镜像构建期也能跑；要读写共享存储的命令沿用命令进程改写执行面后启动全部 plugin，与服务进程用同一份配置和同一组 plugin，结果与服务进程看到的一致。
- 不在 `Plugin` trait 上加命令 SPI：`plugins_with` 构造的实例要到启动后才存在，而 `--help` 与分发都发生在启动之前。按类型的 `#[command(owners = [P])]` 与 section 认领用同一份注册清单过滤。`routes` 要列出 plugin 合入的路由，路由路径常来自构造参数，所以那里用实例方法 `Plugin::routes`，`plugins_with` 的实例离线列不出来。
- `stat --remote` 读 management 上的 JSON `/stat`，不解析 `/metrics`：Prometheus 文本没有现成的解析依赖，JSON 端点直接给出结构化快照，还能带上各 plugin 的段落。`--cluster` 经 Fabric 内部 ask（`KIND_NODE_STAT`）收集成员快照，业务仍看不到 `NodeId`。
- 退出码沿用 sysexits（64、69、70、78），配置错误在 serve 与 `config check` 下同为 78，部署脚本可以按退出码区分配置错误、依赖不可用与程序错误。
- 命令的结果是 `Output`，不是「文本加退出码」：一句话的结果也用 `Record`，`--json` 下才有稳定的键；部分成功用 `Output::failed`，成功的条目照常输出，退出码为 1。`Command::run` 的签名因此保持 `Result<Output, AppErr>` 一种。
- 取值范围写在声明里（`#[arg(range = 1..=256)]`），由解析拒绝：范围外的值不必等全部 plugin 启动、连上存储之后才报错，范围也自动进帮助文本。
- 框架与官方 plugin 的帮助、提示和错误统一用英文，与日志和错误文本同一种语言；clap 自带的 `Usage:`、`Options:` 也是英文，混排比单一语言更难读。应用命令的帮助取自它自己的 rustdoc，语言由应用决定。
- `config show` 的脱敏以登记为主、按键名兜底：登记漏掉一个键的后果是凭据进了终端和 CI 日志，多遮一个键只是少看一个值。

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

`TaskPlugin` 不消费任何 Fabric framework state；Fabric 接线由 facade 私有 assembly 以 `FabricTaskAdapter` 与 `FabricCronPlacement` 反向注入（`crates/kxed/src/assembly/default.rs`）。`TaskPlugin` 是唯一 Task capability provider，始终注册；`tasks.execution.enabled` 和 `tasks.scheduling.enabled` 独立控制 execution 与 scheduling admission。`RuntimeViewPlugin` 强依赖 Presence 与 Event；对 `TaskPlugin` 只用 `after` 排序，`TaskService` 缺席时仍构建 Runtime，只是不发布 `queue_depth`。

`MailboxPlugin` 强依赖 `RuntimeViewPlugin`（`ctx.require_state::<RuntimeViewState>()` 在 start 内必须可用），并用 `PluginManager::register_all_after` 对全部 custom plugin 建立不依赖注册下标的显式 `after` 边，动态排在其后；`TransportPlugin` 强依赖 `MailboxPlugin` 并作为唯一 terminal plugin；custom plugin 不能依赖这两个 private 节点。listener 在 start 只 bind，ready 才启动 gated accept。

退出时 Transport completion barrier 先收口公开协议，随后 `MailboxPlugin` 在自己的 drain hook 里先驱动 Task completion barrier、再关闭业务 route admission；这样 accepted graph 可以完成 child、settlement 和 Seen handoff，又不会重新开放 external root。顺序由 Mailbox 主动驱动而不是靠注册顺序表达：逆拓扑要求 Mailbox 排在 `TaskPlugin` 之后 start，而 drain 走同一拓扑序的逆序，单靠注册顺序只能得到相反的结果。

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

HTTP 使用框架自有的 accept 循环：`hyper::server::conn::http1::Builder` 逐条连接 `serve_connection(..).with_upgrades()`，连接 future 登记在 Runtime 的 `TaskTracker` 上，watch 信号触发 per-connection `graceful_shutdown`。共享 WS route 通过 `WebSocketUpgrade` 挂到主 Router；配置 `server.websocket.bind` 或 `App::ws_bind` 时使用第二个 listener，只挂 WS route。

可选的 TLS 与 HTTP/2 都在这条 accept 循环里接入，不改变准入与 drain：

- TLS（feature `tls` 或 `tls-ring`）：证书在 Transport start 绑定监听的同一阶段加载（`crates/kxed/src/assembly/transport/bind.rs`），之后后台任务按 `reload_interval` 比较两个文件的内容，变化且有效时原子替换 rustls 的证书解析器，只影响新连接。握手放在连接 task 内，占用已准入的连接槽，超时计入 `kxed_tls_handshake_failure_total`。两个 provider feature 同开时显式选 aws-lc-rs，不依赖进程默认 provider。业务 TCP 的明文与 TLS 读写半边在 `crates/kxed/src/protocol/tls/tcp_io.rs`，握手成功后才构建用户 decoder。
- HTTP/2（feature `http2`）：TLS 下按 ALPN 选 h2，明文 `h2c` 只认 prior knowledge 前言（`crates/kxed/src/protocol/http/negotiate.rs`）。hyper 为每个 stream 另行 spawn 的 future 经自定义 executor 登记进同一个 HTTP connection tracker 并监听连接取消，drain 截止时与 HTTP/1 在途请求一起取消；在途 stream 归零持续 `idle_timeout` 后发 GOAWAY。独立 WebSocket 端口、management 端口与探针预留连接保持 HTTP/1。
- 流式 gRPC（`crates/kxed/src/protocol/http/grpc_stream.rs`）：`Content-Type` 以 `application/grpc` 开头的请求用 `server.http.grpc.max_message_bytes` 代替 `max_body_bytes`。`streaming` 打开时请求体包一层按 5 字节帧头逐条计数的 body，单条消息超限回 `grpc-status: 8`，body 总期限与 handler 期限放到上限，只留空闲期限：长流本来就要持续数小时，按请求累计计时只会把它切断。停机时在 `http_window` 减 min(切片/4, 250ms) 处以 `grpc-status: 1` 收尾，留出写 trailers 的时间，而不是等切片到期后被取消、记成退出错误。
- SSE（`crates/kxed/src/protocol/http/sse.rs`）：`kxed::http::sse::Sse` 监听 `HttpDrainSignal`，drain 开始时发 `event: kxed.drain` 与 `retry` 后正常结束，客户端据 `retry` 重连到别的进程；`from_topic` 订阅 topic，进程内缓冲 64 条，满时丢新帧并计数，不阻塞 topic 广播；请求带身份时发出事件前每秒至多经 `IdentityRevalidation` 以 `Initiator::Server` 复查一次、不续期闲置期限，失效时发 `event: kxed.unauthorized` 后结束。
- 公网暴露检查（`crates/kxed/src/assembly/transport/exposure/`）在绑定前执行：公开连接进程的 HTTP 或 WebSocket bind 不是回环时，要求已注册 SecurityPlugin（或 `server.http.allow_without_security`）并配置了 management bind；注册了 SecurityPlugin 的进程还要求 `security.trusted_proxy.policy` 不是 `unset`；没设 `KXED_ENV` 时不能读到缺省环境的 overlay。

静态挂载在 pipeline 之前并入应用 graph，所以经过同一组 Security 与 Auth 层；响应压缩在 pipeline 之外、请求准入计数之内，只包业务 graph，运维端点与独立 WebSocket 端口不经过它。

HTTP、WebSocket、业务 TCP 的 accept 与业务 UDP 的 receive 共用一条 listener 错误规则：连接被拒、中止或重置只属于那一个对端，立即重试；其他错误（典型是 EMFILE、ENFILE、ENOBUFS）计入 `kxed_listener_error_total{protocol}`（`http`、`tcp`、`udp`，WebSocket 经 HTTP server accept，计入 `http`），记一条 error 日志后退避 1 秒再试，listener 不退出，readiness 不因此失败。UDP 退避期间只暂停接收，已派发的 handler 继续执行。

主 HTTP graph、health/metrics graph 和独立 WS graph 的最外层都安装 request tracking middleware。每个 request 从统一 allocator 获得短期 `ConnId`，进入时增加 `conn_count`，response、error 或 future cancel 的 Drop 时减少。middleware 把绑定当前 Runtime 的 request extension 交给 `AppCtx` extractor，避免进程内下一次 App 生命周期覆盖全局 weak pointer 后发生串线。WebSocket upgrade request 只在 HTTP response 阶段计数，升级后的长连接由 `ConnInner` 单独计数。

Runtime 另持有只服务业务 HTTP 和 WebSocket upgrade 的 semaphore，默认 4096，配置上限 65536，不与 WS/TCP connection slot、UDP handler 或 Task concurrency 共享。最外层 middleware 在进入 plugin pipeline 前 `try_acquire_owned`；Busy 或 Closed 直接生成固定 503。owned permit 移进 `HttpRequestGuard`，guard 再移进最终 `HttpRequestBody`，因此 handler future 完成后仍覆盖 streaming body 的每次 poll，直到 body 正常完成、client cancel、server abort 或 response drop。handler 内部的等待（Task 提交等队列、SeaORM 等连接池、Resident 调用退避）都占着这个 permit，依赖变慢时 permit 被占满，新请求在最外层直接 503，不在内部形成无界排队。

handler 从准入到返回响应头受 `server.http.handler_timeout`（默认 30s）约束。handler future 外包一层 `HandlerDeadline`：每次 poll 返回 Pending 后检查期限，等待请求体的时间由 `HandlerClock` 累计并从期限里扣除，请求体的慢读由 body 时限负责，两者不重复计时。到期时返回 504 并带 `connection: close`，不再读取残留请求体；`DeadlineSetCookie` 让 Session 这类 layer 在 handler 内部登记已经生效的 `Set-Cookie`（例如登录轮换出的新 session ID），504 照样把它下发，客户端不会拿着已被撤销的旧 ID。504 表示 handler 可能已经执行。期限只到响应头为止，SSE、streaming body 与 upgrade 之后的连接不受它约束。

`/healthz`、`/readyz` 和 `/metrics` 使用独立固定 64-slot operations semaphore，并持有 operations permit 到 response body drop。业务满载不会遮蔽运维 series，运维请求自身也不能无界累积。两条路径都不 spawn per-request task；每条连接的 future 是它上面全部 request future、response body 与 permit 的唯一 owner，连接 future 由 Runtime 的 HTTP connection tracker 拥有。shutdown 先关闭业务 semaphore，再让 accept 循环退出并释放 listener，随后在统一 deadline 内等待 tracker 排空；deadline 到达时取消 token，连接 future 在当前 await 点被 drop，socket、handler、streaming body 与 permit 同时释放，并继续等到 tracker 真正为空。operations semaphore 在这之后关闭，所以 readiness false 不会提前切断运维请求。

所有框架 WebSocket upgrade 路径在 `on_upgrade` 前同时设置 `max_message_size=65536` 和 `max_frame_size=65536`，不继承 Axum 的 64MiB message 与 16MiB frame 默认值。fragmented input 由 message limit 约束重组总量；frame 或 message 超限产生 receive error，并复用 termination 路径关闭连接。

WebSocket upgrade 后：

1. 分离 sink 和 stream。
2. 创建 `ConnInner`，分配 `ConnId`、one-bit termination signal 和同时受 256 queued items、1MiB queued 加 writer-in-flight retained bytes 约束的 outbound channel；portable WebSocket Event 的 connection permit 覆盖 CBOR body 与 JSON cache；CBOR 带字段名，body 比按位置编码的格式大，按字节计费的预算随之更早用满。Runtime 64MiB process budget 对同一 portable Event 的共享 body 加 cache 只取得一份 lease，fan-out clone 不重复深计费。
3. 单一 owner task 同时 poll handler、writer、connection termination 和 Runtime shutdown。
4. writer future 把 portable `ClientFrame` 或本机 `LocalWebSocketText` 转成 text/binary wire frame。
5. 任一结束原因请求 termination；writer 关闭 receiver admission，在 1 秒内 drain 已接纳 frame 后发送 WebSocket close；成功或 timeout drop writer 后，owner guard 才执行一次 cleanup。

termination 使用共享 atomic bit 作为 direct、Presence 和 topic sender 的无锁 admission gate，并用 watch notification 唤醒 owner 和 writer；它不向 bounded data channel 插入 control frame。因此 queue 满时 close 仍成功，信号后开始的发送同步返回 Closed。handler return、显式 close、peer EOF、WebSocket receive error、writer exit、shutdown、owner panic 和 owner abort 都汇入同一入口。普通 owner 给 writer 固定 1 秒完成 FIFO drain 和物理 close，timeout 直接 drop writer；Runtime shutdown 的全局 deadline 可以更早 abort owner，不产生 monitor task。cleanup 使用独立 once bit，并延后到 writer 完成或 drop，保证 uid unbind、topic leave、Runtime map removal、连接计数和 slot 归还恰好执行一次；draining owner 因而仍由 registry 和 `kxed_connection_registry_entries` 反映。

tungstenite 只在读 socket 时排队并写出 Pong 与 close 回复，写侧不会代为应答。因此 socket 的读侧由 owner 驱动的读泵持有，而不是 `Ws::recv`：`Ws::with_read_pump` 返回句柄和读泵 future，owner 在同一 task 内与 handler 一起轮询它（不另建 task），handler 结束读泵随之 drop。读泵持续读 socket，Ping、Pong 就地吞掉，数据帧经容量为 1 的 channel 交给 `recv`；先取得 channel 名额再读下一帧，handler 不取时读泵停在名额上，入站内存上限仍是一条 64KiB message，背压经 TCP 窗口传回对端。

close 和对端离开按 `recv` 原有的映射放进 channel 后读泵继续读到流结束，让 close 回复写出；接收错误把 Err 交给 `recv` 后读泵结束；`Ws` 已被丢弃时读泵照常读并丢弃数据帧。读泵结束不终止连接，预读的帧和离开信号仍由 `recv` 取走并触发 termination，只推送的 handler 由 writer 的下一次写失败结束。`Ws::recv` 同时观察 channel 和 runtime shutdown。

对端离开的判定包括 RST、FIN 与读侧的 `TimedOut`（keepalive 或 `TCP_USER_TIMEOUT` 断开）、`HostUnreachable`、`NetworkUnreachable`、`NetworkDown`、`NotConnected`，业务 TCP 的 `Tcp::recv` 使用同一集合，两者都返回 `None` 而不是 500。

HTTP（含 WebSocket upgrade）与业务 TCP listener 在 accept 时开启 TCP keepalive：空闲 30 秒后探测，连续 3 次间隔 10 秒无应答由内核断开。断电或断网的客户端不发 FIN，只收不发的 handler 也没有写失败可观察，没有探活时这条连接会永久占用连接槽；探活断开后 `recv` 返回 `None`，termination 照常回收。

keepalive 只在发送队列为空时探测，有未确认出站数据的连接由另外两层兜底：

| 机制 | 平台 | 行为 |
|---|---|---|
| `TCP_USER_TIMEOUT` | Linux 与 Android，在 accept 时设置为 60 秒 | 出站数据 60 秒未确认由内核断开 |
| 写上限 | 所有平台的 WebSocket writer 与业务 TCP writer | 每次写（WebSocket 发送一帧，TCP 写一批并 flush 或 shutdown）加 60 秒上限，超时即结束 writer 并终止连接，停止读取的在线客户端也按这条被断开 |

没有 `TCP_USER_TIMEOUT` 的平台（包括 macOS）上，已进入内核发送缓冲区而之后没有新写的数据，只能等内核重传超时放弃，通常是数分钟级。

WebSocket writer 按固定节奏 `min(15s, server.websocket.read_idle_timeout / 4)` 写 Ping，有出站流量时也不停；读泵在 `read_idle_timeout`（默认 60s）内没有收到任何入站帧（含 Pong）时以 `ReadPumpExit::IdleTimeout` 结束，连接随之终止并计入 `kxed_connection_read_timeout_total{protocol="websocket",reason="read_idle"}`。只有读泵在等待 socket 时计时，handler 不取预读帧而让读泵停在名额上的时间不算。静默消失的 WebSocket 对端因此最迟在读空闲期限到期时被发现，不依赖 keepalive 或内核重传；Ping 同时是未确认出站数据，Linux 上 `TCP_USER_TIMEOUT` 可能更早断开。固定节奏而不是只在空闲时发 Ping 的原因是 Pong 是读空闲计时唯一可靠的入站信号，读泵停在预读名额上时也看不到 FIN 与 close，只推送的 handler 只能靠 Ping 写失败发现对端离开。

读期限到期后同一次读再等 min(`READ_DEADLINE_RECHECK`（100ms）, 期限的十分之一) 才判空闲，业务 TCP 的首帧与读空闲期限相同：Linux 上被 stop 信号停住的进程 SIGCONT 后首次 `epoll_wait` 返回 EINTR，tokio driver 这一轮不派发就绪事件就处理过期计时器，不复查会把冻结期间已到达内核的帧判成空闲。复查只给等待中到期的读：业务 TCP 的首帧期限是从第一次 `recv` 起算的固定时刻，读到残帧后再读时期限可能已过，这时只 poll 一次、不再复查，否则对端每隔不到一个复查窗口送 1 字节就能让首帧期限无限顺延。

业务 TCP 的空闲检查只读 socket 待取错误、不写数据，静默消失仍由 keepalive 在约 60 秒内断开。仍在线、正常读取但长期不说话的客户端不受影响，应用层空闲判定由业务协议决定。

以上时限只对直连成立：经 L4 或 HTTP 反向代理接入时，keepalive、`TCP_USER_TIMEOUT` 与写上限只覆盖代理到应用这一跳，Ping 一进入代理所在主机的内核即被确认。客户端一跳的断开由代理决定：本仓库的 NGINX stream 与 Envoy Gateway 在客户端一侧开同参数的 keepalive，空闲连接约 60 秒断开；有未确认出站数据时取决于代理主机的 `net.ipv4.tcp_retries2`（默认约 15 分钟，见 [deploy](../deploy/README.md#内核参数)）。代理还有自己的空闲上限（NGINX stream `proxy_timeout 3600s`，Envoy `tcp_proxy` 默认 1 小时），超过的在线空闲连接由代理切断，需要更长空闲的业务协议自带心跳。

binary frame 直接取得 Axum 持有的 `Bytes`，text frame 直接移动 Axum 持有的 `Utf8Bytes`，两者都不为公开 frame 再复制 payload。typed Event JSON 结构固定为 `kind` 加 `body`。当前 WebSocket 的 direct send 已知唯一 wire，直接从原始 `&Event` 做一次 bounded JSON serialization 和 UTF-8 validation，入队语义明确的本机 `LocalWebSocketText(Utf8Bytes)`，不生成 CBOR body。topic fan-out 若同时需要 binary、remote 或 WebSocket wire，则生成一次 CBOR body，并在仍持有原始 Event 时预填共享 JSON cache；远程收到的 CBOR body 因原值已不可用，只在首个 WebSocket sink 校验时 decode 一次。

portable `ClientFrame` 的共享 state 以一个 `OnceLock<Result<Bytes, FrameJsonError>>` 缓存 JSON bytes 或 render error，再以第二个共享 cache 保存已验证的 `Utf8Bytes` 或 validation error；direct `LocalWebSocketText` 不携带 codec、CBOR body 或 cache。为保持 Presence 层不依赖 Axum，第二个 cache 为每个实际走 WebSocket 的 portable frame 分配一次 type-erased metadata box；它不复制 JSON payload，N 个 sink 不再分配或扫描 payload。

Presence 的 `FrameJsonError` 与 Event 的 `EventJsonError` 一样分开表示 `MissingCodec`、`Decode`、`Encode` 和 `TooLarge`；bounded writer 用独立 overflow 状态区分容量失败和 serde 失败。escaping 后超过 65536 bytes 和无效 UTF-8 都在任一 queue admission 前同步失败，其他 codec 错误不会被误判成超限，也不会触发 Presence owner eviction。topic fan-out 按 Binary/WebSocket wire 类型各校验一次，不按连接重复 render；N 个 writer 读取同一 validated cache，成功路径只做 `Utf8Bytes` 的 O(1) clone。

`AppCtx` 使用 `FromRequestParts`，不消费 body，因此必须排在 axum body extractor 之前。

## 7. 业务 TCP 实现

TCP listener 每个 accept 先按全局 `server.connections.max` 与按来源 `server.connections.max_per_source`（IPv4 按地址、IPv6 按 /64，`exempt_sources` 豁免）做 connection admission，再创建一个 Runtime-owned connection task 和 `ConnInner`；handler 与 writer 是该 task 内并发的 future，不创建额外 per-frame task。连接任务运行在 `connection.serve` span 内，request id 与 HTTP 同格式。`Tcp::recv` 等待入站数据时按 `server.tcp.first_frame_timeout`（首帧）与 `server.tcp.read_idle_timeout`（之后每帧）计时，handler 自己处理数据的时间不算；到期关闭连接，`recv` 返回 `None`，计入 `kxed_connection_read_timeout_total{protocol="tcp"}`。每个 `App::tcp(name, TcpService)` 是一个独立 listener，名字决定配置键 `server.tcp.listeners.<name>.bind`；没有注册的名字不绑定。具名监听取代单一的 `on_tcp`：一个进程常要同时提供游戏协议与管理协议这类分帧不同的端口，单一 handler 只能在 handler 内按端口分支，配置也无法逐个覆盖地址。默认 codec：

```text
u32le payload_length
payload_length bytes
```

read buffer 可以跨多次 socket read 拼 frame，也可以保留一次 read 中的剩余 frame。长度大于 65536 返回 InvalidData；EOF 结束连接。默认 writer 把 4-byte header 和原始 `Bytes` 保持为两个 segment，不复制 payload；一个固定 batch 最多 32 帧和 64 个栈上 `IoSlice`，write zero 终止连接，partial write 按跨 header、payload 和 frame 的 offset 精确推进。空 payload 仍发送完整 4-byte header。

`TcpService::with_codec(factory)` 接受任意 tokio-util `Decoder + Encoder<Bytes>`，自己定义 framer trait 只会让应用重写生态里已有的 `LengthDelimitedCodec`、`LinesCodec`。`TcpService::with_max_frame_len` 限制不完整 wire buffer 与编码输出。工厂由全部连接共享，编解码状态属于连接：accept 后先过 connection admission，再调用工厂两次（过载被拒的连接不执行用户代码），读写各持一个实例，读侧实例由这条连接的 `Tcp` 独占，因此 newline 这类定界协议能记住已扫描前缀，partial read 不会让每次 decode 从缓冲区开头重扫。

每轮先调用 `decode`，`Ok(None)` 才继续读取，`Ok(Some)` 返回一帧。codec error、decoded payload 超限、wire buffer 达到上限、socket read error 或 EOF 半帧先请求 termination，再向 handler 返回错误；owner select 随即 drop handler，业务不能捕获错误后继续使用该连接。

自定义 writer 对每条 outbound payload 调用 `encode`，复用单个连续 `BytesMut`，并把结果完整写入 socket；它不经过默认 length-prefix segmented fast path。自定义 codec 不能突破 65536 bytes decoded payload 上限。`examples/custom-tcp-framer` 提供 newline-delimited codec 和 partial/multiple-frame 回归。

outbound 的 count permit 随 queue entry 持有到 dequeue；connection byte permit 按该 entry 保留的全部 payload representation 计费，并随 frame 跨 dequeue 移入 writer。portable Event 的 process lease 由共享 frame state 在首次 admission 时非阻塞取得，覆盖唯一 CBOR body 与已缓存 JSON；N 路 Presence/topic fan-out 只 clone `Bytes`、cache 和 lease，不取得 N 份 process permit。lease 与 connection permit 都持有到对应 socket write 成功或 frame drop；瞬时 process Busy 不缓存为 frame 的确定性失败，permit 释放后重试可重新 admission。默认 batch 只移动原始 `Bytes` 和 permit，不复制 payload；整个最多 32 帧的 batch 在 vectored write 完成前仍计入 1MiB connection 与 64MiB process budget。

64MiB process budget 只有 1MiB connection 上限的 64 倍：没有公平份额时，64 条读速刚好避开队首帧年龄驱逐（高于约 1MiB/120s ≈ 8.7KiB/s）的连接就能各自排满 1MiB，让全进程 `try_send` 持续 Busy。因此 process 余量低于保留区 16MiB（总量 1/4）时，已保留不少于公平份额 256KiB（connection 上限 1/4，可容纳 4 个 64KiB 帧）的连接不再入队。判断只看入队前的保留量，积压少的连接即使单帧较大（WebSocket JSON 最坏膨胀到数百 KiB）也至少能入队一帧。重连接最多把余量压到 16MiB，保留区按 256KiB 计仍够 64 条轻连接同时各达公平份额。

公平份额只限制瞬时占用，持续占用由慢读驱逐回收：writer 每次取帧时若队列非空且保留量不低于 256KiB，开始计时，持续 120 秒即驱逐；取帧时队列已空或保留量回落即重新计时，读得跟上生产的连接不会被误判。驱逐时接收端 close 后同步 `try_recv` 丢弃剩余帧，permit 与共享 lease 立即归还，writer 之后向对端写 close 最长仍可花掉写期限，但不再占预算。轻连接数量本身由 connection slot 上限约束，不属于出站预算的职责。

`Ws::send_text_wait` 不受公平份额限制，它已有 1 秒等待上限。它对 connection budget 排队等待，对 process budget 只 `try_acquire` 整帧，拿不到就等下一次释放：Tokio semaphore 的排队 acquire 会把陆续释放的许可先划给队首等待者，计数归零期间其他连接的 `try_send` 全部 Busy，等待者就排到了同步发送前面。每次释放 process budget 只唤醒一个等待者，过载时唤醒次数不随等待者数量放大；被唤醒的一方可能仍放不下而别的等待者放得下，所以等待者另每 100ms 复查一次。

termination 不进入 queue；writer 观察信号后关闭 receiver admission，在 1 秒 deadline 内写已接纳 frame 并 shutdown write half，timeout drop write half。

handler 从不读完的输入还躺在 socket 接收缓冲里时直接关闭会让内核回 RST，对端可能在读到已写出的尾帧前就把它丢弃。因此 `Tcp` 持有的 read half 包了一层，handler 返回或被 owner 停止时随 `Tcp` 一起 drop，经 oneshot 交回 owner；writer 以 `Ok` 完成 shutdown 后，owner 把它与 writer 交回的 write half 重新合成 `TcpStream`，交给与 HTTP 共用的 lingering close：至多 1 秒、1 MiB 读掉在途数据，读到 FIN 或出错即关闭。收尾 task 占进程级 256 个名额之一（用尽时直接关闭，计入 `kxed_http_linger_skip_total`），落在 `http_lingers` tracker、响应 `http_connection_cancel`，与升级后的 WebSocket 收尾一样在停机返回前被取消并等到结束。handler 把 `Tcp` 移进自己 spawn 的 task 时 read half 不在 owner 手里，不做 lingering close：该 task 里的 `recv` 随连接终止返回 `None`，`Tcp` 被 drop 后 socket 关闭。writer 失败或 drain 超时时 socket 状态未知，这两种情况按原样关闭。

TCP `send(event)` 只发送 Event 的 CBOR body，不附带 Event 名字；业务协议若需要 kind，应把 kind 放进自己的 payload。`send_bytes` 原样发送。所有框架控制的 TCP/WS 连接出站在进入 channel 前检查 65536 bytes 上限。

## 8. 业务 UDP 实现

每个 `App::udp(name, UdpService)` 使用一个 socket、一个容量 256 的 outbound writer queue 和一个 receive loop。入站数据报与它的回复面合成一个 `Udp` 值交给 handler，回复经同一个监听发出，Presence 绑定按（监听，来源）区分。receive buffer 在 listener 生命周期内分配一次并重复使用；每个成功接纳的数据报只把实际长度复制到一块独立 `Bytes`，因为下一次 `recv_from` 会覆盖共享 buffer。

receive loop 内部用容量 256 的 `FuturesUnordered` 直接持有 handler future。饱和时丢弃当前数据报并增加 `kxed_udp_drop_total{reason="handler_capacity"}`，在途数量由 `kxed_udp_handler_in_flight` 报告；进程停止接纳与超过 65507 bytes 的数据报分别计入 `reason="not_accepting"` 与 `reason="too_large"`；正常退出先停止 receive，再 drain 已接纳 handler，不为每个数据报创建 execution task 和 monitor task。receive loop 是 Runtime owned task，cancel 或 emergency stop 会 drop 全部未完成 handler。

`reply` 和 `reply_bytes(bytes)` 的目标固定是当前数据报的来源，`bind(uid)` 也只绑定这个来源，API 不接受任意目标地址。UDP 来源可以伪造，攻击者伪造受害者地址发小包、诱使服务端回大包就是反射放大，因此回复按来源是否 bind 区分预算：

| 条件 | 行为 | 指标 |
|---|---|---|
| 来源未 bind，同一数据报触发的回复累计字节不超过入站数据报的 3 倍 | 正常发送 | 无 |
| 来源未 bind，超出 3 倍 | 返回 `Reject::TooLarge` | `kxed_udp_reply_reject_total{reason="amplification"}` |
| 来源已 bind | 视为业务已认证，不再受这个预算约束 | 无 |

`reply` 与 `reply_bytes` 都先检查 payload 不超过 65507 bytes，再 `try_send` 到 outbound queue。Runtime 通过 `ArcSwapOption` 发布 datagram sender；direct reply 和 Presence sink 每次只取得 O(1) `Arc` snapshot，不锁全局 sender mutex。

shutdown 在清理 binding 前原子 swap 为 `None`，之后的新发送同步返回 Closed；已取得的 snapshot 只允许已进入并发边界的调用完成有界 admission。direct path 和每个 Presence 地址各有 1MiB budget，且共同保留 Runtime 64MiB process permit；permit 随 queued datagram 跨 dequeue 持有到 `send_to` 完成或 drop。typed UDP push 使用同一上限；65508 bytes 同步返回 TooLarge。socket send 失败只记录稳定的 writer、protocol、lifecycle、category 和 status，不记录来源地址或 payload。

UDP Presence 以 source `SocketAddr` 为本机映射键，最多 `server.udp.max_bindings`（默认 4096）个 binding。没有 `App::udp` 注册时不绑定 UDP socket。registry 使用 64 个独立 hash shard；数据报热路径只锁定一个 shard 更新 `last_seen`。bind 在任何 Presence 或 per-address budget 分配前完成全局原子容量 admission，新地址容量不足返回 Busy；同一地址 rebind 复用容量并以新 `ConnId` 替换旧映射。安装的 `FrameSink` 直接引用共享 datagram sender，不创建每地址中间 channel、writer 或 child task，per-address byte budget 仍隔离单一地址。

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

Runtime 的业务 WS/TCP admission 是容量为 `server.connections.max`（默认 4096）的 semaphore，外加按来源的配额：IPv4 按单个地址、IPv6 按 /64 计数，上限 `server.connections.max_per_source`（未配置时取 `min(256, connections.max)`），`exempt_sources` 里的网段不计。按 /64 计数是因为一台主机通常独占一个 /64，按完整地址计会被随机后缀绕过。WS route 在返回 upgrade response 前取得 owned permit；TCP accept loop 在 split socket、创建 queue/ConnInner 和 spawn 前取得 permit。

| 条件 | WS | TCP |
|---|---|---|
| 全局 Busy | 固定返回 503 | 关闭刚 accept 的 socket |
| 按来源超额 | 返回 429 | 关闭刚 accept 的 socket |

permit 移入 connection owner task，writer drain 期间继续占用；完成或 1 秒 timeout drop 后，cleanup 从 connection registry 和计数移除，owner 在返回 permit 前发布 atomic completion hint，返回的 permit 留在 `JoinHandle` output，registry 回收 finished handle 时释放。因此 `kxed_connection_registry_entries`、connection registry、slot 和 owned task 对 draining owner 保持一致。

slot 首次不足时只有 hint 非零才锁 registry；锁内再次检查 hint，回收 finished handle 后重试一次。hint 早于 `JoinHandle::is_finished` 的竞态不会清除 hint，下一次 admission 继续尝试回收；并发等待者在首个回收者清零 hint 后不重复扫描。没有完成提示的稳定满载 Busy 路径不锁 registry，也不执行最多 4096 项扫描。task registry 达到 4096 项时仍先 reap 已完成 handle 并重新判断，连续短连接不会耗尽历史项。

normal shutdown take 并 join 全部 handle，emergency drop abort handle。handler、shutdown watch 和 writer 是单一 owner task 内的 future，不存在 per-connection writer 或 monitor task。

Runtime 用 `AtomicU64` 维护 active count，覆盖 HTTP request guard、WebSocket、TCP 和活动 UDP mapping。连接 ownership map 的 insert/remove 与对应 atomic add/sub 在同一短临界区内线性化；指标发布用独立 gate 合并并发变化，并补发发布期间出现的最终值。HTTP request 热路径不取得计数 mutex，也不进入 uid/topic map。

### 9.2 Single-owner LWW Presence

Fabric PresenceTable 的 canonical route 和 owner index 分别使用 64 个 hash shard，每个 shard 是独立 `RwLock`，逻辑模型是：

```text
Uid -> { canonical NodeId, latest sequence, snapshot revision marker }
```

LWW 在整个 uid 上比较：新 sequence 更大时覆盖，sequence 相等时较小 NodeId 覆盖。PresencePut 和 PresenceEvict 使用保留 kind 经内部 topic 广播；Evict 必须匹配当前 canonical node 且 sequence 不小于当前值。旧 owner 的 Evict 即使 sequence 更大，也不能删除新 owner。

sequence 是混合逻辑时钟：高 48 位取本次变更时刻的墙钟毫秒，低 16 位在同一毫秒内本地递增。每次 apply Put、Evict、Sync 以及每次 bind 之前，本地时钟先 `fetch_max` 吸收已观测到的远端 sequence。因此「另一进程的新 bind 抢占旧 canonical owner」只要求新节点已经观测到当前 canonical owner 的 route，不依赖跨主机 NTP，也不依赖进程启动时刻的先后。

吸收只进不退，所以远端值必须有上界：领先本机墙钟超过 24 小时的 sequence 或 revision 在 envelope 校验时以 `NoRoute` 拒绝，不进入本地时钟，否则一帧 u64::MAX 会让全集群此后分到同一个 sequence。

抢占不关闭旧 owner 的连接，所以抢占者的 route 随其离开或死亡被删除后，旧 owner 上的连接会变成本机在线、全局无 route 的孤儿；接纳远端 Put 或 snapshot Entry 后，若 canonical route 已指向远端而本机该 uid 仍有活连接，就把 uid 记入被顶替集合；reconcile 每 250ms 在清掉死节点 route 之后只复查这个集合，为其中仍有活连接而全局没有 canonical route 的 uid 用新 sequence 重新 Put，仍被远端持有的 uid 留待下一轮，其余移出。集合以单进程 route 上限 `presence.max_owner_routes`（默认 8192）为界，溢出时下一轮退回扫描全部本机活连接一次。Evict 的 sequence 已被本地时钟吸收，这个 Put 不会被刚删除的 route 压过；它与晚到的抢占者 Put 之间仍按 LWW 决出唯一 owner。

owner index 保存 `NodeId -> Set<Uid>`，key 仍是共享 `Bytes` 的 O(1) clone。route insert、owner move 和 remove 在对应 uid shard 锁内同步维护索引；跨 owner move 从不同时持有两个 owner shard。权威 snapshot 的 End、Empty、owner_entries 和成员死亡清理只遍历该 owner 的候选 uid，并在 canonical shard 重新校验 route、sequence 和 revision，因此一轮全成员同步的清理总量是 O(total uid)，不是 O(peer × total uid)。

Uid 是不透明 bytes，最大 65408 bytes。bind 在取得 mutation lock 前先校验长度；锁内线性化 sequence、单 uid ConnMap/Presence 更新、对应 control encode 和 topic tell 入队。接收端按 owner 丢弃不大于已见 revision 的 Put/Evict，入队顺序因此必须等于 sequence 顺序；Fabric 每个 session 的应用出站是单 FIFO 队列，接收端按 session 顺序 apply，topic tell 只做非阻塞入队，不在锁内等待信用或网络。snapshot 只在锁内分配 revision，O(total uid) 的分片读取和 `Bytes` O(1) key clone 在锁外进行，协议不要求排序；revision 之前的 mutation 已完成，之后的 mutation 取得更大 sequence，因此接收端不会把并发新 route 当成缺失项删除。这个 uid 上限保证 Put、Evict 和 Sync control payload 都不超过 Fabric payload 上限。

PresenceTable 对新 canonical route 同时执行 262144 条 route 和 64MiB uid bytes admission。slot 与 byte permit 存在 route state 中，owner move 不重复取得，删除 route 自动归还。Put、Evict 和 Sync 只接受 claimed `NodeId + generation` 与接收它的实际 Session identity 完全一致的 control frame；单 owner snapshot 的 count 上限为接收端的 `presence.max_owner_routes`（默认 8192），集群内必须一致。

远端 Presence control 在 reader 的 exact-route admission 内 apply，并把 queued frame 标记为已应用；Sync Entry 的容量失败会使 pending snapshot 失效，End 只有在完整 count 和 LWW apply 成功后才进入 queue 并生成 opt-in Ack，不完整或过期的 End 返回 `NoRoute` 并等待下一轮反熵。这里不用 Busy：同一 revision 的 End 重发必然再被拒，Busy 会让 owner 按拥塞做 500ms 帧级重试。

接收端丢弃不完整快照时只返回 `NoRoute` 并计入一次 `kxed_presence_resync_request_total`，不向任何对端重发本机快照，也不提升全局 recovery revision：缺的是 owner -> 本机方向，owner 在 End 收到 `NoRoute` 后不重试该帧，记一次失败，并在下一个 tick 重发整份快照修复。

身份不符、sequence 领先接收端墙钟超过 24 小时与解码失败同样以 `NoRoute` 拒收，而 Ack 的 wire reason 只有四种；为了不让它们混进 `incomplete`，Begin 也以 opt-in Ack 发送。同一轮的 End 与 Begin 通过同样的校验，owner 侧按收到 `NoRoute` 的帧区分失败原因：

| 条件 | 指标 |
|---|---|
| Begin 收到 `NoRoute` | `kxed_presence_sync_failure_total` 记为 `reason="no_route"` |
| Begin 已接纳后 End 收到 `NoRoute` | `kxed_presence_sync_failure_total{reason="incomplete"}` |

本机 `ConnMap` 在对应 shard 内保留 `Uid -> Arc<[ConnEntry]>`，同一 owner 的多条连接全部保留。connection rebind 在持有该连接 uid lock 时先提交新 uid 的 ConnMap 和 canonical Put；任一长度、关闭或容量 admission 失败时旧 uid 原样保留，成功后才替换 current uid 并移除旧映射，同 uid 重复 bind 不重建 COW snapshot。

Put/Evict 的 Fabric publish 与 sequence 分配在同一次 mutation lock 内；publish 失败仍返回本机提交成功，避免 API 返回失败却留下实际已绑定状态：topic tell 返回 Ok 但部分对端没有入队时，`tell_topic_missed` 给出这些对端，只把它们标记为待快照；整体被拒时提升 recovery revision，全部对端待快照。

另一进程的更新 bind 只抢占 canonical route，不迁移或关闭旧 owner 的本机 fd。开启单登录时，本机同 uid 的旧连接只在新 bind 的 canonical Put 提交后才被摘下并关闭，Put 被容量 admission 拒绝时旧连接保持在线。unbind 最后一条本机连接时，仅当 canonical route 仍指向本机才发布 Evict；成员离开时，`evict_node` 也只删除仍指向该进程的 canonical route；generation 替换时每条 route 记录写入它的 owner generation，驱逐只删除旧 generation 的条目，新一代在驱逐之前已被接纳的 Put 保留。

`Dest::User` 已知 route 只投递 canonical owner。本地 owner 调用启动期一次性安装的 `OnceLock` local push hook；hook 只持 Presence Weak，不需要 shutdown 清除，热路径不取得 mutex，也不 clone callback Arc。远程 owner 写一条 session frame；不会同时写其他进程，也不运行额外探测，只入队、不等 ack。

route 为空表示可能处于 bind -> Presence Put 的传播窗口。`FabricHandle::push_user` 从当前 membership 的允许节点快照构造一次收敛扇出：先尝试本机 hook，再向全部候选（至多 31 个远程进程）发送 acked tell，最多等 1 秒。本机 hook 的 NoRoute 只证明本机没有连接，从候选结果中移除。结局按「任一候选接纳即 `Ok`」收敛：全部候选回 NoRoute 为 `Rejected(NoRoute)`；有 Busy、Closed、PeerDead、acked 在途额度（16）已满或有成员却没有可投递候选为 `Rejected(Busy)`；有超时或断连而没有成功为 `Unconfirmed`。旧合同是「任一候选失败即返回错误」，那时帧可能已经由另一候选送达 owner，调用方据错误重试就会重复推送，与 `NotExecuted` 语义矛盾；现在可能送达的情况显式落在 `Unconfirmed`，facade 映射成 `PushError::Unconfirmed`（`Indeterminate`，504），确定没送达的才是 `Rejected`。

收敛扇出有两道限流。同一 uid 每 1 秒窗口至多扇出 4 次（`FANOUT_BURST`），超出的推送被抑制。一次 acked 扇出在候选非空且全部回 NoRoute 时，按 uid 记录否定确认时间，表上限 4096 个 uid；窗口内被抑制的推送有确认记录时返回 NoRoute，没有时返回 Busy。本机 PresenceTable 收到该 uid 的 put 或快照合并（`sync_owner_entry`）时清除确认记录。未 ack 的 `tell(Dest::User)` 用同一套收敛与抑制规则，任一候选接纳即 `Ok`，全部失败才按 Busy、TooLarge、Encode、Closed、PeerDead、NoRoute 的优先级返回错误。接收端非 owner 的拒绝只增加 `kxed_connection_push_reject_total`，日志不含 uid 或 payload。

调用方 deadline 有界，Ack 只确认远端 exact route 的同步 adapter 接纳，不确认客户端读取或异步业务副作用完成。

Presence reconcile task 记录每个 peer generation 的同步状态。新 peer、新 generation、对该 peer 的明确 mutation send failure 或 5 秒周期触发权威快照；普通成功 Put/Evict 不发全量。每个 owner 只快照当前指向自己的 canonical route，帧采用 Begin/Entry/End、generation、revision 和 entry count，Begin 通过 AckBatch 确认接收端接纳了本轮身份与 revision，End 通过 AckBatch 确认 exact snapshot route 已完整接纳。同一逻辑快照按 Entry 流式编码，每个 frame 只编码一次，再用 `Bytes` O(1) clone 并发投递至最多 31 个 due peer；一个 frame 的 Busy 等待是各 peer 等待时间的最大值，不按 peer 串行累加，也不缓存整份快照。

接收端在 Begin 校验实际 Session identity 和成员 generation，Entry 检查该 snapshot 的有界 pending state，并以无锁 O(1) 读取该 owner 的当前 generation，不扫描 membership；End 再校验实时 generation 与完整 count。只有完整的 snapshot 才删除仍指向该 owner 的缺失旧 route，且只删除 sequence 不大于 snapshot revision、本轮与更新一轮 snapshot 都未确认的 route；清扫与下一轮 Entry 并发时，旧 revision 的清扫不删除已被新 snapshot 确认的 route。revision 之后的并发 Put/Evict 不作废本轮 snapshot：接收端为远端 owner 在 revision 之后的 Evict 保留按 uid keyed hash 的 tombstone，挡住锁外读取、晚于 Evict 到达的旧 Entry；下一轮 Begin 丢弃不高于其 revision 的 tombstone。每个 owner 最多保留 8192 条 tombstone，溢出后 revision 不高于溢出点的 snapshot 以 `NoRoute` 结束，由 owner 下一轮重发。

本轮期间某 peer 漏投 mutation 时，发送端只把该 peer 的本轮视为非权威并在下一个 tick 重发；recovery revision 变化时对全部 peer 如此。一个 session 断开或 credit 耗尽的 peer 因此不会让健康 peer 每个 tick 重收整份快照，普通并发 mutation 也不触发全量。

End 与 Empty 在 Ack 前只按 owner 登记一次待清扫 revision（同一 owner 只保留最新一条），实际删除由 Presence reconcile task 每 256 条一批推进并在批次之间让出 executor，因此 Fabric session reader 不会在自己的循环里同步扫描全表。慢而未死的对端每帧都在 500ms 重试上限内接纳时，一轮快照可以持续很久；发送期间 reconcile 仍按 250ms tick 穿插清扫、死节点状态清理和孤儿 route 重发，这些维护不等整轮结束。失败保留有限重试并由下一周期继续修复。

### 9.3 Topic

业务 topic membership 只存在于各连接 owner 的本机 map。每连接上限 256（`TOPICS_PER_CONNECTION_CAPACITY`），Runtime 总 membership 上限为 `server.connections.max` 乘 16（`TOPIC_MEMBERSHIPS_PER_CONNECTION`），默认 4096 条连接时是 65536；超出返回 `Reject::Busy`，计入 `kxed_topic_admission_reject_total`。canonical topic key 原始字节合计上限 16MiB；重复 join 在 admission 前由连接 map 命中，不消耗 permit。

新 membership 先检查连接容量，再取得 process membership permit；新 topic 还必须取得 key byte permit，之后才分配 `Arc<str>` 并进入 shard。已有 topic 直接 clone shard 中的 canonical `Arc<str>`，连接 joined map 和 shard key 共享字符串 allocation；`Bytes::from_owner` 让 TopicState 的 canonical `TopicId` 复用同一 allocation。

snapshot 同时 O(1) clone connection map 和 `TopicId`，因此 warm broadcast 不复制 topic bytes；remote-only broadcast 因没有 canonical local state 而复制一次 destination。TopicState 独立记录 membership count，因此 Closed sink 可以从发送 snapshot 清理，但 key permit 只在最后一个 membership leave 时归还。leave 和 cleanup 不依赖全表扫描。

registry 使用 64 个 hash shard，每个 topic 的 `ConnId -> TopicSink` map 由 copy-on-write `Arc<HashMap<...>>` 持有。broadcast 在 shard lock 内只 O(1) clone snapshot，不在取得 snapshot 时预扫描或清理 sink；join、leave 或锁外 enqueue 实际发现 Closed 后才用 `Arc::make_mut` 更新。所有 validation、serialization、budget reservation 和 enqueue 都在锁外；随后对每个活远程进程发送一条 `Dest::Topic` frame，远程 AppMailbox 再 fan-out 到本机连接。

server-side Event 也使用 Fabric topic 路由，但本进程 subscriber 已由 emit 显式投递，因此 Fabric local fan-out 对 `KIND_EVENT`、`KIND_BROADCAST` 和 `KIND_BROADCAST_EVENT` 跳过，避免重复。客户端 typed Event 的 CBOR body 原样占 Fabric payload，128-bit codec id 放在 Tell header 的 corr/tag 槽；不把 codec wrapper 算进 65536-byte payload。

远程 AppMailbox 把错误 destination、非 UTF-8 topic 和 `KIND_BROADCAST` frame decode 失败归类为 `NoRoute`，并保留 fan-out 返回的 Busy、TooLarge、Closed 或其他 Reject。任一 Reject 都恰好增加一次 `kxed_topic_partial_busy_total`，并记录只含 kind、Reject、`category=delivery`、`status=rejected` 的稳定 warn；不渲染 payload、uid 或 topic。源进程已在业务 API 中显式执行本机 fan-out，而上述 Fabric skip 阻止相同 broadcast 回到本机 mailbox，所以该本机结果不会重复统计。

## 10. Task 实现

默认 assembly 按 `tasks.storage` 初始化所选持久存储，支持 SQLite、PostgreSQL、MySQL、TiDB、Redis 和 Valkey，也可接受 `App::task_store` 注入的存储。连接初始化、健康检查、任务执行与自建连接关闭均归 TaskPlugin lifecycle 管理。三种 Task mode 的 Now、At、After 及 Cron occurrence 由 `durable` 模块领取持久记录；NormalTask 和图内子任务复用本机 worker、retry 和 route adapter。图协调器领取前预留内存，保存 mapper 完成态并按 ordinal 读取子结果，等待 child 时释放执行槽。公开查询与取消以数据库确认值为准，Cron 原子接纳 Task、保存 occurrence 并推进游标。持久 envelope、租约及恢复协议见 [Task 存储协议](../capabilities/task/STORAGE.md)。

下面的进程内 queue、ledger、owner 控制及 Seen handoff 描述执行缓存和显式内存服务。未安装 TaskStore 的独立 TaskPlugin 或 TaskService 使用该内存服务；其 Lost、result retention 与 timer 停机规则不替代持久存储的公开状态。

`kxed-task::validate_registry()` 首次访问 inventory 时拒绝 reserved kind、重复的 kind 或名字、非法 mode、非法或重复 Cron declaration，并缓存 `kind -> TaskRegistration` 和名字索引；重名报错给出两处声明的位置与 `#[task(name = "..")]` 的改法。所有 public constructor 与 facade 共用该 fallible cache；remote decode 热路径只做 O(1) lookup。`TaskPlugin` 管理 ready/scheduled queue、runner、Cron owner、root coordinator、result ledger 和双 admission gate，通过 `TaskRouteAdapter` 接入 host 的执行路由。

TaskPlugin 在 start 登记 managed scheduler supervisor。它在首次 poll 检查 scheduler，之后每 50ms 复查 scheduler 与存储 dispatcher；非预期退出关闭 Task admission，并由 TaskGroup 记录 health failure。TaskService 显式关闭后，supervisor 保留到 plugin stop token 到达，不把已请求的关闭报成运行故障。scheduler 的 join 始终由 TaskService 完成。

scheduler 的外层 future 在 spawn 前持有 SchedulerExit，并在首次受控 poll 时安装一个 result janitor。退出 guard 在 admission 写锁内关闭 external gate、标记 stopping、关闭 Cron，再关闭及取消 remote task registry；退出不是由 `shutdown_for` 发起时额外标记 owner failed 并把队列与 running 中的 entry 就地结算为 `Lost`，最后发布 done 和完成通知。正常返回、unwind 和未首次 poll 就取消都经过此路径。TaskService 收到通知后按 owner failed 标志判定 `OwnerUnavailable`，不依赖 `JoinError` 的具体形状，随后仍 join 原 handle、join janitor，并在退出窗口与 `tasks.control_timeout` 中较晚的一个之前完成 remote task tracker 的 join；join 超时作为 `Timeout` 返回，不吞。

进程仍存活而 scheduler 已故障时，退出 guard 把 ready、scheduled、retry、running，以及一个已经离开 scheduled 队列、还没进 ready 的 promotion 在飞 entry，全部结算成 `Lost`。ready 额度耗尽时 promotion 会一直等 byte permit，这一段窗口里 entry 不在任何队列中，必须单独登记才能扫到。业务 handler future 在此之前随 scheduler 栈析构，不重放。`outcome()` 因此拿到稳定终态，`cancel()` 返回 `TooLate { status: Lost }`。

已经发布的结果保持可读到各自 TTL；janitor 接管这段 TTL，继续回收 result item/byte permit、幂等 retention、entry 索引与 Cron occurrence 槽位，`shutdown_for` 与 `ServiceInner::drop` 负责停止它。这条保证只覆盖进程存活且服务未 shutdown 的窗口：`shutdown_for` 在 scheduler 没能在退出窗口内 join 时走 `force_cleanup`，一并过期全部结果，因为服务此后不再对任何调用方可读。

显式内存服务不恢复进程崩溃：coordinator 进程本身 crash 时，没有其他进程替它提交 `Lost`。默认持久服务根据存储租约恢复执行：接管一个已经开始却没有结算的 Normal attempt（owner 崩溃或租约丢失，包括存储持续变慢导致本地租期耗尽）时，重跑记为新的 attempt，在 `max_attempts` 之外最多再接管 2 次，超出后直接落 `Lost`，每次执行都让进程崩溃的任务因此不会被无限重领。

正常停机先等本机 handler 停下：handler 已返回的 attempt 在 `control_timeout` 内提交终态；被打断的 attempt 把记录写回未开始再释放租约，下一个 owner 以同一 attempt 重跑，不消耗次数。

`TaskPlugin::start` 把 `PluginRun::activation()` 绑定到 TaskService，并把同一份 AppState 注入运行时。绑定后 root、带 `.at` 或 `.after` 的提交、Cron schedule 与入站远端执行都要求全图 Active，rollback 阶段不会留下已接纳但无人收尾的业务。未绑定 activation 的 standalone TaskService 视为已激活，direct assembly 用 `TaskService::bind_activation` 自行接入。每个执行阶段构造不含 request scope 的 AppCtx；远端 handler 使用接收进程的 AppState，mapper 与 reducer 使用 coordinator 的 AppState。

审计操作者在 admission 时冻结进 Task：`ctx.submit(task)` 在 `.await` 时读取一次提交方的 `current_actor()`，内存模式随 `EncodedRoot` 进入 work item，持久模式写进 `TaskAdmission.actor`；Cron occurrence 固定为 `Actor::cron()`，graph child 与 reducer 继承 root。registry 的四个执行点（Normal handler、Map mapper、MapReduce mapper、reducer）是唯一的 `within_actor` 包装点，本机、远端、持久领取与 graph child 都经过这里，handler 的同步前缀也在作用域内。`tokio::spawn` 不继承 task-local，因此后台循环各自建立作用域：持久 dispatcher 与内存 scheduler 为 `scheduler`，result janitor 为 `janitor`。存储层不读 `current_actor()`，因为领取与批量提交运行在 spawn 出的 task 中；它只使用 `TaskAdmission.actor` 与 `cancel`、`cancel_cron` 的显式参数。linked token 触发的取消用接纳时冻结的操作者，而不是 token 被取消时的作用域。

`TaskService::drain_for` 关闭 external gate，并等待已接纳工作。默认 assembly 的 `MailboxPlugin` 声明 `CleanupBarrier::Drain`，在关闭业务路由和进入 custom plugin drain 前，先等待 Task，再无条件执行 `shutdown_for`，完成 handler 取消与 join。drain 超时仍报告错误，但不跳过清理。独立 assembly 的 TaskPlugin 在自己的 Drain barrier 执行同一收尾流程，依赖服务必须保留到该流程结束。

Cron handoff、scheduler join 与 janitor join 使用剩余退出预算；远端 tracker 的 join 使用退出窗口与 `tasks.control_timeout` 中较晚的一个。零预算也执行 abort 和 join，manager 不在 deadline 到达时丢弃清理 hook；远端 tracker 仍未清空时返回 `Timeout`。Mailbox 随后在剩余预算内等待入站 handler，不因使用 completion barrier 而无界等待。

### 10.1 Admission、TaskId 和 Bytes ownership

`Submit` builder 的链式设置只记录选项，`.await` 时才校验 declaration、`InstanceTrigger` 和冻结后的提交选项，再对 input 做恰好一次 bounded encode；`T: TaskSpec` 约束写在 `submit` 方法上而不是 `Future` 实现上，漏写 `#[task]` 时报错落在 `submit` 调用处，rustc 不会附带「remove the .await」这类误导建议。`Submit` 与 `Emit` 一样本身实现 `Future`，首次 poll 才构造内部 future，`let _ = ctx.submit(t);` 因此触发 clippy 的 `let_underscore_future`，从未 poll 就丢弃时再写一条带 Task 名的 warn。

选项包含 execution deadline、`RetryPolicy`、bounded idempotency key 和显式 cancellation linkage；已经 cancelled 的 linked token 在 encode 与 TaskId 分配前同步拒绝。

成功的 encoded payload 是一个 `Bytes` allocation；runtime 按 `Bytes::len()` 的精确值同时预留 queue item/byte、root/coordinator、idempotency ledger、result item 和 declaration 声明的最大 result bytes ownership，全部成功后才生成 `TaskId` 并提交 entry。任何失败不留下 id、timer、ledger、allocation 或 permit。scheduled 到期、ready dequeue、local handoff、remote frame、retry 和 child dispatch 只移动或 O(1) clone 这个 allocation。

准入用同一个绝对 deadline 覆盖幂等等待及全部容量预留。私有 deadline guard 在每次 poll 前先检查时钟，timer 只负责唤醒 Pending；不能由 `timeout_at` 先 poll 配额 future，使过期等待者抢到刚释放的容量。root、Cron template、child 与远端执行在发布前再次检查期限，超时退出由 RAII 归还已取得的 item、byte 和幂等 reservation。scheduled 转入 ready 时也使用该 guard，并保留取消优先及原有 execution deadline 结果。

TaskSettings 在 scheduler 创建前检查全部 duration 的非零与平台时钟范围，无法表示的 deadline 以字段级配置错误返回。准入和退出窗口通过私有 `deadline_after` 生成绝对时刻：通常路径只做 checked_add，溢出时复用 Tokio duration timer 的未来 deadline。这样显式超大退出窗口仍会关闭准入并等待 owned task，不会在开始清理前 panic；不增加自定义时间上限，也不改变 facade 已有的公开上限。

一次性 root 的 `TaskId` 使用随机 UUID v4，保持 16 字节 opaque wire identity，业务不解析其中字段。Map child identity 从 root 与稳定 child key 派生；attempt 是独立的 execution generation。`KIND_TASK_EXECUTE` 携带 TaskId、attempt、声明名字、`VERSION`（固定为 1）与审计操作者，持久执行另携带租约。`KIND_TASK_SETTLE` 用作有界、best-effort 的存储变更提示，触发领取或结果重查，不传送结果或提交终态。内存 timer 交接未实现，`KIND_TASK_ROOT_ADMIT`、`KIND_TASK_CHILD_ADMIT`、`KIND_TASK_TIMER_HANDOFF` 是保留 kind。跨进程 status、result 与 cancel 已实现，见 10.2。进程内 ledger 只接受当前 generation/current attempt 的第一次 terminal settlement；stale attempt、duplicate settlement 和旧 coordinator result只增加 `kxed_task_settlement_ignore_total{reason}`，不递减 pending、不覆盖 result、不触发 reducer。

`TaskService::lookup_task::<R>(id).await -> Result<TaskHandle<R>, TaskLookupError>` 是唯一的 Task lookup 实现，它与上下文上的 `ctx.lookup_task::<R>(id)` 都收 `TaskId` 或它的文本，文本先解析（非法时 400 `task_invalid_id`）。ledger 同时校验声明名字、result 类型与记录里的 schema 标识；不匹配返回 `TypeMismatch` 或 `SchemaMismatch`，HTTP 上与不存在同为 404，不存在或 retention 已清理返回 `NotFound`，成员未给出结论返回 `OwnerUnavailable`，不能按调用方指定的任意类型 decode bytes。

非 coordinator 进程的 `lookup_task` 经 `TaskControlAdapter` SPI 扇出一次 Status，命中的成员写进 `TaskOwnerTag`，之后 `status`/`result`/`cancel` 只打这一个目标。`kxed-task` 不认识 `NodeId`，facade 的 `FabricTaskControlAdapter` 负责 tag 与 `NodeId` 互转、`buffer_unordered` 并发上限与整次扇出共用的一个 `control_timeout`（到期仍未发出的成员记 `NotDelivered`），以及把 `AskError` 按 `is_never_delivered` 或 `is_backpressure` 归 `NotDelivered`、其余归 `Indeterminate`。两者都只映射为 `OwnerUnavailable`，绝不推断 outcome。

result 的等待发生在 owner 侧：非终态时挂在 entry 的变更通知上，等满调用方随请求下发的预算（`control_timeout` 的 0.75，下限 50ms 只在仍短于调用方期限时生效，且不超过 owner 本机 `control_timeout`）才回 `Pending`，因此 `Pending` 一定早于调用方的 ask 期限到达；long poll 期间占用 owner 侧一个入站 ask handler permit，它与其他 Task 控制面 ask 同属一个类别，每 session 至多 16 个，follower 的并发 result 等待因此不会占满 `KIND_TASK_EXECUTE` 可用的额度；调用方 drop 请求时 owner 侧只释放一个 `Arc<Entry>` 与一个 `Notified`。

owner 的 result retention 到期会同时清掉台账记录，因此没读过结果的远端 handle 报 `NotFound`，已经读到终态的远端 handle 缓存并共享同一个 `Arc`，不会反悔；`ResultExpired` 只有仍持有 handle 的 owner 进程能观测到。Cron schedule 由 `TaskService::lookup_cron::<R>(id).await` 查询，它与上下文上的 `ctx.lookup_cron::<R>(id)` 都收 `CronScheduleId` 或它的文本，文本先解析（非法时 400 `task_invalid_id`）；occurrence window 只返回有界数量的 typed `CronOccurrence<R> { occurrence_id, task_id, handle }`。

N=1 和 N>1 使用相同 encode、queue entry、ledger 与 decode bridge。local adapter 只跳过 socket 与 Fabric frame，不跳过 admission encode，也不保留 typed payload。queue、timer、handoff 和 writer 中的 payload 都引用同一 allocation；跨进程 frame 在 Fabric writer 加密时才拷贝一次进 session 的连续缓冲，此前不 flatten 或深复制。

### 10.2 Handle、状态、result TTL 和 cancel

`TaskHandle<R>` 是可 clone 的 coordinator reference，提供 `id()`、`status()`、`cancel()`、`output().await` 和 `outcome().await`。Drop 不取消；调用方只有显式 `cancel()` 或提交时 `.cancellation(token)` 链接的 `CancellationToken` 才传播取消。Map/MapReduce child 始终链接 root cancellation，不能 detached。`outcome()` 固定返回 `Result<Arc<TaskOutcome<R>>, ResultReadError>`，多个 waiter 只 O(1) clone 同一个 `Arc`。`output()` 建在 `outcome()` 之上，成功时取出输出，其余结局收成 `TaskOutputError`，handler 里一个 `?` 就转成对应状态码：多数调用方只关心成功值，原来五个分支的 `match` 在每个提交点重复。状态图只包含：

```text
Scheduled, Queued, Running, Mapping, WaitingChildren, Reducing,
Succeeded, Failed, Cancelled, DeadlineExceeded, Lost, Dead
```

`TaskStatus` 的 `Serialize` 与 `Display` 都是 snake_case，可以直接放进 JSON 响应。

terminal state 由 graph 的单一 compare-and-set 提交，随后 publish 一个 bounded encoded outcome。`TaskOutcome<R>` 恰好是 `Succeeded(R)`、`Failed(TaskFailure)`、`Cancelled`、`DeadlineExceeded` 或 `Lost`。`cancel()` 在非 terminal graph 上先关闭 child/retry admission，再传播 cancellation，并与 handler result、最后一个 child settlement、reducer result、deadline 和 shutdown争夺同一个 terminal CAS；只有 winner 能发布状态和 outcome。loser 作为 late result 丢弃并精确释放自己的 ownership。重复 cancel 返回稳定结果，terminal 后返回 `TooLate`；coordinator 暂时不可达返回 `TaskControlError::OwnerUnavailable` 而不提交 status。`TaskStatus::Lost` 只由本进程 coordinator 在观察到容量租约丢失或 graph 不可恢复时提交；显式内存服务不根据其他 coordinator 的成员状态推断终态，coordinator 进程 crash 后没有其他进程为其提交 `Lost`。

result reservation 从 admission 持有到 terminal cleanup，不进入普通 TTL eviction；TTL 只在 terminal publish 后开始。outcome encode 后 reservation 缩减为实际 encoded bytes，多余 permit 立即归还，因此 completion 不等待 result capacity，也不会在持有 execution permit 时与 result store 互相等待。超过声明上限时使用预留 failure envelope 发布 `TaskFailure::ResultTooLarge`。Map/MapReduce child outcome 另由 graph pin 保留到 Map summary 或 reducer 消费完成，public TTL 不能提前 eviction 最后一个 child result。

terminal status 与 encoded outcome 由 result item、精确 byte budget 和 `tasks.results.ttl` 共同保留。handle clone 和 result read 都不延长 TTL；expiry 原子删除 ledger entry并精确归还 permit，已经返回给调用方的 `Arc` 继续由调用方拥有。owner 本地读取到期后返回 `ResultReadError::ResultExpired`，跨进程读的是 owner 台账，记录已随 retention 移除，返回 `NotFound`；两者都不是 status、outcome、TaskFailure 或 cancel error。coordinator 进程 crash 后，进程内 ledger 一起丢失，其他进程不为它恢复或发布终态。

持久存储把逻辑过期与物理删除分开。`TaskStore::inspect` 返回 `Inspection::{Found, Expired, Absent}`：终态记录过了 `expires` 读成 `Expired`，status 与 lookup 返回 `Expired`、result 返回 `ResultExpired`，HTTP 都是 410；`get` 只对可见记录返回 `Some`。`prune(limit, grace)` 只删除 `expires + grace` 已到的终态记录，持久 dispatcher 传 `grace = result_ttl`，终态记录物理留存最长约 2×result_ttl。这段宽限期让墙钟前跳或 prune 与刚成功的读请求交错时仍能区分「过期」与「从未存在」，404 只留给从未存在、已回收或类型不符。过期记录的幂等键被重用时，接纳只把键改指新记录，不提前删除原记录。Redis 后端的 `:expires` 分数始终是 `expires`，prune 只取不晚于 `now - grace` 的条目，已结束 Cron 计划的物理删除同样推迟一个 grace；协议见 [`capabilities/task/REDIS.md`](../capabilities/task/REDIS.md)。

### 10.3 Deadline、retry 和幂等

root admission 冻结一个绝对 execution deadline。At、After 与 Cron 的等待只受 schedule horizon 约束；occurrence 到期进入 ready admission 后，deadline 覆盖排队、mapping、child、全部 attempt、settlement 和 reduce。到期关闭 graph admission、传播 cancellation并以 `DeadlineExceeded` 争夺 terminal CAS，不给每个阶段重置完整 timeout。

`RetryPolicy` 来自声明的 `retry` 或提交点的 `.retry(..)`，同时限制 `max_attempts`、backoff 与单 attempt deadline，且不能越过 root deadline。TaskId 与 child key 跨 retry 稳定，attempt 每次加一。什么都不写等于 `RetryPolicy::none()`，不重试，不属于任何一档；选了重试时策略只有两档：普通档（`fixed`、`exponential`）只重试确定没运行的失败，`.idempotent()` 档（即 `at_least_once`）再重试结果未知的失败。一次 attempt 的失败由一个函数归成 `FailureClass`：路由拒绝、停机、未送达与输入解码失败是 `NotExecuted`；远端结果未知、attempt 超时与 panic 是 `Indeterminate`；结果编解码失败是 `Settled`；业务错误取它自己的 `class()`，没有实现 `CallFailure` 的错误按 `Indeterminate`。是否重试只看 `class.can_retry(policy.is_idempotent())`，与 `CallRetry`、durable 订阅同一个判定，判定表见 [术语表的失败分类](GLOSSARY.md#失败分类)。

失败分类只有一个 `class()`：每个错误只回答一次能否重试，`CallRetry`、durable 订阅与 Task 对同一个错误得到同一结论；代价是确定性的 500 在幂等档下会多重试几次，直到次数用尽。提交点也不再强制幂等档带幂等键：重试发生在同一条记录内，不会产生第二个 Task，handler 用 `TaskCtx::delivery_key()` 对外部副作用去重。这样普通档下亲和目标拒绝与停机自动重试，而结果未知的远端执行不会被静默重跑。retry 表示 Normal handler 可能执行多次；mapper 和 reducer failure 本身不隐式重放，Normal child 复用同一 policy。

`TaskCtx` 的方法与幂等 key 的 scope、冲突规则见 [SPEC 7.4](SPEC.md#74-deadlineretry-和幂等)。`delivery_key()` 不返回 `Option`：提交带了键就是它，否则由 TaskId 派生，同一条记录的每次 attempt 拿到同一个值。

内存 ledger 的作用域是提交进程加 result TTL，不跨进程去重，因此 N>1 下同一个 key 在两个进程上分别提交会各自创建一个 Task。它也不为数据库、HTTP 或其他外部副作用提供 exactly-once。默认持久服务在共享存储中完成接纳和任务去重；SQL 存储下 `ctx.submit(task).within(&txn)` 把接纳写进调用方的 sea-orm 事务，接纳与业务写入同成同败（实现是 `SqlTaskStore::admit_within`，记录在调用方事务提交后才对领取可见）。写入前比较一次调用方连接与 store 的库身份，而不是只看被拒语句的错误码：表名不带库限定，另一个库里残留同名 Task 表时插入照样成功，记录却落在没有进程领取的库里；代价是每次 `.within` 多一条查询，SQLite 上接纳因此先读后写，业务事务要以 IMMEDIATE 开始（`BeginWrite::begin_write`）。业务外部副作用仍需要 ledger 或条件写。

一次性 root 可以把 absolute deadline 或 relative execution timeout 冻结为 absolute deadline。Cron schedule 只接受 relative timeout，并拒绝 absolute deadline 与进程内 linked cancellation；每个 occurrence 在 ready admission 时生成自己的 deadline。`TaskCtx::origin()` 返回 `TaskOrigin::Instance` 或 `TaskOrigin::Cron`，不暴露 coordinator、NodeId 或 Fabric route。

### 10.4 Normal、Map 和 MapReduce

Normal runner 从 ready queue 取得 entry 后减少 ready item/byte gauge，并把同一 payload allocation及其全局byte lease移入running entry，decode一个input，直接poll handler future，不创建per-Task Tokio task。ready item permit在dequeue时释放，payload byte permit持续覆盖running阶段。completion guard在success、business failure、panic、cancel、deadline、abort和drop上精确释放running、payload和attempt permit；成功result只编码一次并转交coordinator ledger。

Normal worker 与 graph stage 的执行选择优先处理已经成立的 cancellation，业务 future 同时就绪也不能继续执行。Normal、mapper、child、reducer 与入站远端执行共享 deadline poll guard，在每次业务 poll 前拒绝已经过期的执行；Tokio timeout 只负责在业务 pending 时提供 timer 唤醒，不能单独承担这个准入条件。入站远端的绝对执行 deadline 在登记 task 前计算，首次 poll 延迟不延长预算。过期仍沿用原有 deadline、attempt timeout 或远端 Aborted 结果，不修改 wire。

取消与 deadline 只控制后续 poll。已经进入且不让出的同步代码不能被 Tokio 抢占，已经提交的外部写入也不自动回滚。

Map mapper 通过 `MapCtx::emit_child` 或批量的 `MapCtx::emit_children` 产生 Normal child，完成后调用 `seal`；批量接纳让持久模式每块只付一次存储提交，合同见 [`SPEC.md` 第 7.3 节](SPEC.md#73-normalmap-和-mapreduce)。框架限制每 root/process 的 child 数量和载荷字节，`tasks.map.per_root_in_flight` 限制每个 root 的并发执行数，result 容量与 reorder window 约束结果保留。每个 accepted child 最终产生一个 settlement。全部 child terminal 后生成固定大小 `MapReport { accepted, succeeded, failed, cancelled, deadline_exceeded, lost, attempts }`，五个 terminal 计数之和等于 accepted。全部 child 成功时 root 发布 `Succeeded(report)`；任一 child 非成功时发布 `Failed(TaskFailure::Children { report })`，报告仍可由调用方取得。报告不含 child list、key、result 或 error。Map 没有 reducer；mapper failure、root cancel、root deadline 或 root Lost 产生各自 root outcome。

MapReduce 复用相同 mapper、Normal child、route、retry 和 ledger。mapper sealed 且全部 accepted child terminal 后，coordinator 恰好进入一次 `Reducing`，即使 child outcome 混合成功、业务失败、取消、deadline exceeded 或 Lost 也不跳过。reducer 读取按 child ordinal 排序的 bounded async stream `MapChildOutcome<R> { child_key, attempts, outcome: Arc<TaskOutcome<R>> }`；stream 每次只 pin 和 decode 一个受预算保护的 outcome，不会把全部 output 再收集成 `Vec`。消费后的前缀释放 graph pin，reducer output 执行一次 bounded encode。root cancel、root deadline、root Lost、shutdown、mapper failure或未 seal 跳过 reducer；最后一个 child settlement 与 cancel 并发时，只有 terminal/state CAS winner 可以开始或提交 reducer，late settlement不能把 `Cancelled`、`DeadlineExceeded` 或 `Lost` 改回成功。

### 10.5 Trigger、Cron occurrence 和 routing

trigger family 恰好是 `Now`、`At`、`After`、`Cron`，public API 用 `InstanceTrigger::{Now, At, After}` 和独立 `CronSchedule` 表达不同 cardinality。`ctx.submit(task)`、带 `.at(when)` 与带 `.after(delay)` 的提交各创建一个 Task instance并返回`TaskHandle<R>`；`schedule_cron` 创建一个 schedule并返回`CronHandle<R>`。Now进入external ready admission；过去或等于当前时刻的At等价于Now，`After(Duration::ZERO)`在encode与TaskId分配前以`InvalidTrigger`同步拒绝。其他At/After进入有界scheduled timer，超horizon或容量同步拒绝。timer到期前先取得ready ownership，再移动同一`Bytes` allocation并释放scheduled ownership；ready满时保留timer entry并由permit notification唤醒，不轮询。

`CronSchedule::parse`接受5、6或7 field expression：5 field前置seconds `0`并追加year `*`，day-of-week按crontab编号换算（规则见SPEC 7.5），6 field追加year `*`，7 field原样规范化。6与7 field的day-of-week只收`SUN`-`SAT`名称：数字在crontab里1是周一、在6/7 field cron里1是周日，同一串数字随字段数换义是静默陷阱，因此直接以`CronSyntax`拒绝。`normalized()`给出的引擎编号7 field形式由`CronSchedule::parse_normalized`读回，持久模板与跨进程admission也按这套编号读取，已落库计划的含义不变。

表达式默认按UTC解释；首个token写`CRON_TZ=<IANA名>`时按该时区的本地墙钟解释，名称不区分大小写、规范化为tzdb规范名并计入schedule id，未知名称和`TZ=`写法拒绝。时区数据用`jiff`随binary打包的tzdb，同一binary的所有进程算出相同的occurrence，不读各机器的系统zoneinfo。夏令时语义：拨快跳过的本地时刻当天不触发；拨回重复的本地时刻只在较早的一次触发，因此间隔短于一小时的计划在重复的那一小时里没有occurrence，需要连续间隔时用UTC。occurrence仍按UTC毫秒存储与派生id，内存与持久两条路径共用`CompiledCron::after`。持久模板对带时区的计划写format 5，不支持时区的旧版本读到时按损坏拒绝。

一次`schedule_cron`产生一个opaque `CronScheduleId`，最多1024个active schedule。`CronHandle<R>`本身没有Task result；每个UTC scheduled instant产生至多一个`CronOccurrenceId { schedule_id, scheduled_unix_ms, sequence: 0 }`，accepted occurrence恰好创建一个独立TaskId和typed handle。schedule cancel只阻止future occurrence，不取消已accepted Task。每条schedule在scheduling eligible set上独立使用HRW选择owner。owner loop在单一owned task中poll timer、membership、Seen transfer和bounded occurrence admission，不创建per-occurrence task。

HRW 只有在每个可能成为 owner 的进程都持有该 schedule 的 record 时才有意义。因此 `schedule_cron` 在返回前用 `KIND_TASK_CRON_ADMIT` 向全部具备 scheduling 资格的成员各发一次模板 ask，与取消、probe 同一条扇出、并发上限 8，停摆成员的 `control_timeout` 等待按并发重叠，不按成员数串行累加；整轮共用一个 `control_timeout`，停摆成员超过 8 个时后一波只拿剩余预算，到期仍未发出的成员不再发送并计入 unreachable，一轮的墙钟上限因此是一个期限而不是按波次累加；owner 另外每 30 秒轮转重宣告自己拥有的 schedule，让晚加入的进程在一轮内收敛。`CronScheduleId` 由 `(声明名字, VERSION, 规范化表达式, payload, options)` 内容派生，接收侧按同一组字段重新派生并按自己的注册表 fail-closed 校验声明，因此重复宣告幂等，名字、`VERSION` 或字节上限不匹配时拒绝落地。`App::cron` 的计划只取声明上的优先级，不再接受提交选项：Cron 唯一允许的优先级本来就是声明值，其余选项在 Cron 上要么无意义要么被拒绝。本进程没有 scheduling 资格且没有任何成员接纳该模板时，`schedule_cron` 撤销本地 record 并返回 `CronScheduleError::NoScheduler`。

schedule id 可以在取消后重建时复用，handle 取消与发布失败回滚因此同时校验记录身份，不能撤销占据相同 id 的另一条记录。重建后的记录若命中仍保留的 occurrence TaskId，只推进该记录的时间游标；旧 occurrence 的容量和历史继续归原记录持有，重复接纳取得的槽位立即归还。

取消走 `CronPlacement::cancel_schedule`，facade 实现扇出给全部 scheduling 资格成员（不含本机），并发上限 8。它不按 HRW 收窄到单个 owner，也不受 `placement_agreement` 约束：每一份副本都要停，quorum 不成立时更需要广播出去。一轮的结果是 `CronRound { replies, unreachable }`，`unreachable == 0` 且每条 reply 都能解码才算 settle。第三方 `CronPlacement` 不实现它时默认空轮次，`N=1` 行为不变。`LocalCronControl::cancel` 在 `CronRuntime` 一把锁内完成读代次、停本地 record、写 pending tombstone，再用实际取消掉的代次扇出一轮并 settle；一轮没收齐返回 `CronControlError::Unavailable`，主循环随 30 秒重宣告周期重跑 pending 取消。「已取消」只以取消决定为来源：本机 admission 永久失败或 fence dropped 的 record 不参与对端的取消判定，单机失败不会放大成全集群取消。

每条 record 带 incarnation，随 `CronAdmitRequest`、seen handoff 与取消帧一起上线，前两者是尾字段，旧进程发来的帧补零解码成第 0 代非探针。`CronAdmitReply` 新增 `Present(g)`、`Cancelled(g)` 与 `Unknown` 三个判别，索引 0/1/2 保留给既有的 `Accepted`/`AlreadyPresent`/`Rejected`。`schedule_cron` 的发布最多 3 轮：对端持有更高代次就采纳它，对端已取消这一代就跳到取消之后重发，轮次耗尽返回 `AdmissionTimeout`。跨代 seen handoff 一律 `Stale`，否则上一代的 seen window 与 cursor 会盖掉新一代的调度进度。取消帧走 `KIND_TASK_CRON_CANCEL`，严格 `decode_bounded`，没有需要补零兼容的旧帧。兼容只有单向：新进程能解旧帧，旧进程会把 `probe = true` 当成真实 admit 落地，因此携带 incarnation 与 probe 的 Cron wire 与之前的 binary 不能同集群运行，滚动升级必须整批替换，与 Resident release fence 的口径相同。

tombstone 是每进程有界的 LRU，容量与 `tasks.cron.schedules` 相同，`Pending`（本机发起、还没收齐）与 `Passive`（已确认）两态，逐出按最近命中排序、先逐 `Passive`，计入 `kxed_task_cron_tombstone_evict_total{state}`；更高代次落地只清 `Passive` tombstone，`Pending` 保留原代次继续重试。取消轮次计入 `kxed_task_cron_cancel_total{outcome}`，调用方直接发起的轮次记 `settled`/`unavailable`，后台重试轮次记 `retry_settled`/`retry_unavailable`。

resume fence 由主循环 1 秒心跳驱动，检测排在本轮触发之前。一拍心跳到期后又过了 `tasks.cron.resume_fence` 仍没被处理（阈值为一个心跳加 `resume_fence`）时全部 active record 置 suspect，`due()` 对 suspect 返回 `None`，它们既不进入到期扫描也不进入主循环 timer；suspect record 也不参与重宣告，本机认知还没重新确认时重宣告等于替集群做主。

重新确认走 `CronPlacement::probe_schedule`，帧是 `probe = true` 的只读 admit，轮次结构与取消相同（默认实现把 `announce_schedule` 的回话包成 `unreachable == 0`），接收侧只回报自己知道的代次，不落地任何状态。每一拍心跳只要还有 suspect 就再推一批 `cron_transfer_limit` 条，直到清空；fence、重宣告与取消重试各自单槽在飞，上一轮未完成就跳过本拍。

结果分四类计入 `kxed_task_cron_fence_total{outcome}`，按以下顺序判定：

| 顺序 | 条件 | outcome | 行为 |
|---|---|---|---|
| 1 | 任一对端不可达或回话解码失败 | `unresolved` | 保持 suspect 等下一拍 |
| 2 | 有对端确认这一代或更高代次已取消 | `cancelled` | 本机就地落地取消 |
| 3 | 没有取消结论但有对端回 `Rejected` | `unresolved` | 拒绝方在声明校验处返回，没查自己的 tombstone，与不可达等价 |
| 4 | 对端持有更高代次 | `adopted` | 本机换代；代次只增不减 |
| 5 | 其余情况：对端确认还在、全部回 `Unknown`，或 replies 为空且 `unreachable == 0` 即没有可问的对端 | `confirmed` | 确认 |

全部 `Unknown` 表示每个对端都查过 tombstone 且没有这一代的取消，常见于对端在本机冻结期间重启；此时停掉本机这份会让 schedule 在全集群消失，因此确认并由重宣告补回。fence 从不自行停掉 record，只落地对端给出的取消结论；tombstone 被逐出后已取消的代次可能借此复活，属于 SPEC 的 L2 丢失条件，由 `kxed_task_cron_tombstone_evict_total` 观测。

每条 schedule 的 Seen window 固定最多 8 项，pending transfer 和每轮 scan 各最多 32 项，同时 accepted occurrence 最多 1024 项。owner 迁移使用单调 revision 和 acknowledged handoff；旧 target 的 late Ack 不能删除新 snapshot。capacity 满时 cursor 不越过未接纳的 occurrence，不静默丢掉这次触发；容量恢复后按 Latest 触发不晚于当前时刻的最后一个，被合并的更早 occurrence 计一次 `skipped`。归属判定返回 `Unavailable` 时主循环以 250ms 退避等待而不是热自旋，occurrence 槽位改用非阻塞获取，一个满载的 occurrence 预算不会冻住整个 cron 循环。

crash、wall-clock 变化和 owner 收敛仍可能重复或丢失 occurrence：接管发生时若接任者 cursor 落后于已触发位置，至多重复最后一个 occurrence，更早的积压合并跳过；默认 occurrence idempotency key 由 schedule identity 与 occurrence id 组成，但 ledger 是进程内内存态，跨进程接管时不去重，需要跨进程幂等的副作用必须由业务用同一个 occurrence id 做 durable 条件写。

只断 session 的 scheduler 被静默排除后，它名下的 schedule 由接任者从自己按 Foreign 推进过的 cursor 起触发：被隔离进程失去 agreement（至少早于排除生效 12 秒）后既不触发也不推进，从那时到排除生效之间的 occurrence 被跳过，不会重复；接管侧不需要 Resident 那样的前任等待，occurrence 是时间点事件，没有需要隔离的实例状态。

提交点的 `.affinity(TaskAffinity)` 声明放置亲和。`FabricTaskAdapter::route(Some(affinity))` 使用 Resident 的 `placement::key_digest(namespace, key)` 和 `resident_hosts()` 做 HRW；赢家在本机时返回 `Local`，在远端时返回 `Affine`。亲和发送只向该目标，传输层拒绝时最多重试 3 轮并从共同剩余预算分配退避；每次退避后按当前视图重算 HRW，视图没变目标就不变，失联目标已移出视图时改投新赢家，新赢家是本机则返回 `LocalOwner` 在同一 attempt 内本机执行，放置面暂时算不出判据时留在原目标。重试耗尽或远端 admission 拒绝均按 `AffinityUnavailable` 处理，不回落本机。目标停机与不可达只说明执行面在变化：持久任务据此把同一 attempt 放回存储交给其他进程，同一 attempt 至多交还 8 次，之后不可达按 `NotExecuted`、被打断按 `Indeterminate` 交给 `RetryPolicy`；容量或声明不符的拒绝可能长期存在，直接按 `NotExecuted` 交给 `RetryPolicy` 收敛。

放置面 degraded 或候选集为空时无法判定亲和目标：本机有 execution 资格则返回 `Local`，否则返回 `Remote` 并按负载选择执行者。亲和是 best-effort 提示；Task SQL 租约保护任务执行记录，不替代 Resident 的实体串行化与外部写入 fence。

`TaskAffinity::new` 与 `Deserialize` 使用相同边界：namespace 为非空 ASCII，key 为非空 UTF-8，两者分别不超过 256 字节。错误不包含 key 内容。

执行请求的最后四个字段是 affinity、审计操作者 `Option<Actor>`、attempt 的绝对期限 `Option<u64>`（unix 毫秒）与 trace context `Option<[u8; 25]>`。操作者按 `Option<(type, Option<id>)>` 编码，解码经 `Actor::new` 或 `Actor::anonymous` 重新校验，不合法时整帧失败。接收端的执行预算取 context deadline 与 attempt 期限中较早的一个，两者都没有时才用 `remote_execute_timeout`。显式内存请求沿用 `decode_optional_tail`，缺少尾字段的旧帧补零后解码为 `None`，操作者为 `None` 时接收端按 `Actor::system()` 执行。

持久请求采用禁止注册的 kind `0` 与协议版本 `4` 作为前缀，后接执行请求和完整租约，不允许缺失、截断或忽略租约；接收端仍解码版本 `1`（没有操作者与 attempt 期限，按 `system` 执行）、版本 `2`（没有 attempt 期限）与版本 `3`（没有 trace），其他版本拒绝。持久记录同样带 trace：SQL 表 `kxed_task_records` 的可空列 `trace_parent`（PostgreSQL 为 `BYTEA`，其余为 `BINARY(25)`），Redis 记录的 `trace` 字段（十六进制），执行端的 `task.run` span 以它为父节点并关联本次领取的 `task.claim` span，执行范围的字段 `task`、`task_id`、`attempt` 在其子 span `task.attempt` 上。只认识旧版本的接收端对新版本帧返回解码错误，源端按结果未知处理并交给 `RetryPolicy`，因此滚动升级期间新 coordinator 投给旧进程的持久亲和执行不会成功，旧 coordinator 投给新进程的帧照常执行。

声明期扣除 `REQUEST_ENVELOPE_OVERHEAD`，覆盖完整执行信封的最大长度，其中 `ACTOR_ENVELOPE_OVERHEAD` 为最长操作者预留 293 字节（Option 标记 1、type 长度前缀 1 加 32 字节、id Option 标记 1、id 长度前缀 2 加 256 字节），attempt 期限另占 11 字节。

默认持久模式由具备执行资格的实例领取 SQL 记录，普通 Normal root 与 Map child 在领取实例运行，不再按负载转发。图根由具备调度资格的实例领取。显式内存模式与亲和请求使用 `FabricTaskAdapter`，从 accepting、`work_intake` 为真、connected、generation/capability 匹配的快照选路；负载由 `RuntimeViewPlugin` 每 100ms 采样并经 gossip 发布。

默认持久模式的幂等、状态与结果由同一 namespace 的共享数据库协调。显式内存模式的 ledger 只属于接纳进程，同一个幂等 key 在两个进程提交会分别执行，进程退出会丢失该 ledger。远端 admission 在执行前完整预留 ready byte、result byte 与 running 槽，拒绝不保留容量。

`KIND_TASK_EXECUTE` 携带完整声明与执行上下文，包括审计操作者；远端 handler 在帧携带的操作者作用域内运行，不继承接收侧 ask handler 的作用域。接收侧校验注册声明、输入和结果容量，失败时在执行前返回 `Rejected`。ready/result 共用本机预算，入站远端 running 槽独立，默认上限与 `tasks.concurrency` 相同；同时执行本机与入站远端工作的总并发上限是两者之和。handler 由 runtime 持有，ask 被丢弃会触发协作取消；配额保留到 handler 被清理。普通路由在确定未执行时可回落合格本机，亲和目标拒绝不回落；结果未知归入 `Indeterminate` 交给 `RetryPolicy`。adapter 返回的 `Dispatched` 结局（`Execution`、`Panic`、`Indeterminate`、`Unreachable`、`Interrupted`、`Rejected`、`NoExecutor`）在 worker 里按 handler 是否可能已运行映射：`Unreachable` 与 `Rejected` 为 `NotExecuted`，`Interrupted` 与 `Indeterminate` 为 `Indeterminate`。输入形状由接收侧解码本身判定：解不开时回 `InputUnreadable`，按 `NotExecuted` 交给 `RetryPolicy`；Hello 交换的 wire 形状表只做诊断，不预先拒收（[SPEC 第 7.10 节](SPEC.md#710-载荷编码与兼容)）。

转发执行的检查点不由执行进程直接写存储：持有租约的是 coordinator，它的 `ExecutionLease` 保存本地信封与写序号，之后的重试、交还与停机写回都以本地信封为准，执行进程绕开它写进去的进度会被下一次写回覆盖。因此执行进程经 `KIND_TASK_PROGRESS` 把编码好的进度发回帧的来源进程，coordinator 按 (TaskId, attempt) 找到转发期间登记的检查点句柄，走与本机 handler 相同的写入路径；应答返回或 attempt 被放弃时撤销登记，迟到的进度得到 `NotFound`，执行端报 `LeaseLost`。推迟是同步调用，只标记不写存储，所以随 `Snoozed` 应答带回，由 coordinator 按本机推迟收尾。持久模式的初始进度从执行端核对租约时读到的快照取，不占执行帧；显式内存模式没有共享存储，进度只能随帧带过去。

持久远端 handler 还受 SQL 租约观察器保护。首次 poll 前校验同一存储中的租约、声明、输入与 attempt，后续只读观察租约和检查点，不替协调端续租。截止时间使用数据库剩余租期并扣除完整查询耗时。观察失败、attempt 改变或租约失效时停止 future；SIGSTOP 恢复后先检查截止时间。取消与提前释放仍有轮询传播窗口，外部副作用须幂等。

Fabric 的 Task 负载采样同时包含本机队列与执行项、远端 running 槽占用。`kxed_task_running_items` 也包含远端槽占用；仅承担远端执行的进程不会以零负载参与后续选路。远端计数读取既有 semaphore 的可用容量，不新增每次请求的全局锁。

### 10.6 双 admission gate、drain 和恢复

Task runtime 分别维护 external root gate 和 internal child gate。shutdown 先关闭 external gate 与 Cron occurrence admission。本进程的执行资格随 Fabric gossip kv `work_intake=false` 在 `begin_shutdown` 时摘除：对端不再把新执行投给它，亲和 Task 从剔除它之后的 HRW 重新取 owner，owner 落到调用方自己时在本机执行；已经发出的陈旧请求被 mailbox 或 remote admission 以 `Closed` 拒收，coordinator 把它当作未执行改投。drain 因此只需等已接纳的执行归零，不会被持续流入的新执行拖到期限。持久模式同时停止领取记录，等待在飞存储操作与已开始的执行；未提交终态的任务、timer、Cron 和图保留供接管。业务 future 与 owned task 清理完成后，TaskPlugin 才关闭自建 SQL 连接。

显式内存模式允许已接纳 Map/MapReduce root 通过 internal gate 继续提交自己的 Normal child、retry 和 settlement，不能创建新 root。drain 等待队列、running attempt、coordinator、child settlement 与 reducer，共用 PluginManager 的绝对 deadline。

drain 成功或期限到达后关闭 internal gate，取消并等待本机 owned future，归还所有 item 与 byte permit。显式内存模式把未完成图结算为取消，内存 timer、Cron Seen、coordinator 和 result 随进程消失。持久模式不因停机覆盖数据库任务终态；故障接管可重复业务执行，但旧租约不能提交状态，业务副作用仍需要幂等。

`TaskService::shutdown_for` 在等待 scheduler 前，原子关闭远端任务登记并请求取消已登记任务。远端执行的 spawn 与登记使用同一关闭锁；退出前已开始等待容量的请求也不能在关闭后启动 handler。退出随后等待 `TaskTracker` 确认 handler future 已析构，ready/result/running 配额才算释放。完成任务不由 tracker 缓存结果。此等待要求业务 future 的每次 poll 有界，Tokio abort 不能抢占同步阻塞代码。

## 11. Result dispatch 和 Event

### 11.1 Result dispatch

eligible set 由启用 `tasks.execution.enabled` 且 execution gate 仍 accepting 的进程构成，远端还必须具有当前 generation 的可用 Session。Runtime 拥有 dispatch 在途计数和固定容量的发送方预占表。选路和预占在同一个短锁内完成：本机比较 Task 采样深度加实时 dispatch 在途数，远端比较发布深度与该发送方未完成调用数的较大值，避免把已进入 gossip 的同一调用重复相加。相同估计负载优先本机，其余按 NodeId 排序。本机可用且估计负载为 0 时，本机的排序键已是最小值，直接选本机，不构造远端负载快照，也不锁预占表；只有本机可用时同样不锁预占表。预占随调用完成、错误、超时或 future drop 释放。

本机 typed 调用在选路时计入 dispatch 在途负载，远端调用在接收侧 handler 创建时计入。每 100ms 发布的 `queue_depth` 包含 Task 深度和本机 dispatch 在途数。该负载用于估计放置，不代替 handler 准入额度，也不提供全局一致的调度视图。route selection 后建立统一 deadline；本机直接调用本机实现，远端把剩余预算交给 Fabric Ask。

本机 DispatchRoute 用 poll guard 在每次执行业务 future 前检查绝对 deadline。已经到期时直接返回既有 timeout，不因为业务 future 立即就绪而执行它。外层 Tokio timeout 只负责 pending 期间的 timer 唤醒。该边界不抢占单次同步 poll，也不撤回此前已经提交的副作用。

参数按0个、1个或tuple编码，首参上下文不进 tuple。调用方的统一 deadline 与接收侧的执行上限都取 `dispatch.timeout`（默认 5s），各进程须配置一致。框架产生的 dispatch 错误一律带 `dispatch_*` code（对照表见 [`SPEC.md` 第 5.1 节](SPEC.md#51-http)），业务 `AppErr` 不带 code 或自带 code，两者由此区分。远端handler成功执行后通过Fabric Reply的`ok=true`分支返回CBOR 编码的 `DispatchReply<T, E>`，其中`Ok(T)`与`BusinessErr(E)`是互斥tag；调用侧恢复原`Result<T, E>`。Fabric Reply的`ok=false`只表示解码失败、未注册、panic等基础设施错误，不能承载业务`E`。超大Reply使用专用ReplyTooLarge control结果，不构造非法frame。应答已到达但解不开时函数已经执行，本机与远端都返回502 `dispatch_reply_undecodable`。超时表示调用方停止等待，不证明函数未执行。result dispatch不创建TaskId，不进入Task retry、result TTL或graph settlement。

### 11.2 Event

每个 `EventOn` registration 创建独立容量 256、payload budget 1MiB 的 mpsc queue 和单 consumer task；全部 subscriber 共享 64MiB process payload budget。每个唯一 payload 只取得一个 process permit 并放入共享 lease，fan-out 只 clone `Bytes` 和 lease；每个已接纳 delivery 再持有 subscriber permit 到 handler 完成。因此同一 payload 的 N 路 fan-out 不被误算成 N 份物理 allocation，不同 Event 的慢 consumer 也不能累计到 16GiB 理论队列。subscriber registry 按 Event 名字的 hash 分为 64 个 shard，每个 Event 的 sender 在启动后冻结为 `Arc<[EventSubscriber]>`；emit 在 shard lock 内只做一次 Arc snapshot，全部 admission、`try_send` 和 drop metric 在锁外执行，Closed 时再短暂锁回并重建该 Event 的 slice。Fabric 不再持有 legacy dynamic topic subscriber map。注册表和 Fabric Event topic 都使用 Event 的 `NAME`：两个 Event 同名在启动时报重复，给其中一个写 `name = ".."` 即可，规则见 [SPEC 第 7.12 节](SPEC.md#712-跨进程名字与改名)。

跨进程那一份字节套名字信封：`EventFrameHead { magic, name }` 用 postcard 编码，payload 以 tail 形式附在头后不再套长度前缀，接收方按头长切片零拷贝取回，校验通过、确定有本机 subscriber 后才复制一次：切片共享整块 Fabric 读缓冲（8KiB 起，随大帧增长），排队期间按 payload 长度计费会低估实际保留的内存。5 字节 varint magic 常量前缀让接收侧把没有信封的裸 payload 一眼判成坏帧而不是错解。

信封不带版本号。payload 是 CBOR，保留字段名，兼容由订阅者解码时的 serde 规则判定：加了 `#[serde(default)]` 字段的新旧进程互通，改了类型的帧在订阅者处解不开，按下文 `DecodeRejected` 丢弃并计入 `kxed_event_decode_reject_total`。丢弃而不回错是有意取舍：Event 是 fire-and-forget，发送方没有应答通道能承接拒绝，把错误回传给本机 mailbox 只会污染日志而救不回那一帧。帧解不开或名字与 topic 不同名是坏帧，同样丢弃不回错，只计入 `kxed_event_wire_reject_total` 并由 Event 写 warn：回错只会让 Fabric 再 warn 一次并计入 `kxed_fabric_inbound_drop_total`，把坏帧误归因为 mailbox 容量淘汰。

坏帧 warn 与下文 subscriber 的 decode reject warn 都随远端流量逐帧放大，按名字与拒绝类别限频：同一名字的同一类拒绝每 30 秒至多一条，其余只计数，下一条 warn 的 `suppressed` 带出被压下的条数；限频窗口只为本机注册的名字预建，远端帧里未注册的名字共用一组窗口，窗口数不随对端增长。

本机 fanout 不经信封：`emit` 把原始 payload 直接交给本进程 subscriber。信封占同一个帧预算，因此单 Event 有效 payload 上限收窄为 `MAX_PAYLOAD - EVENT_FRAME_OVERHEAD - name.len()`（`EVENT_FRAME_OVERHEAD` 为 8），超限按帧长算术在本机 fanout 之前就返回 `TooLarge`；Fabric 没有可投递 peer 时不构造跨进程帧，结果与 metrics 同空扇出的 topic tell。

subscriber item/byte 或 process byte admission 满时丢弃相应投递并增加 event drop；固定 `scope=process_bytes|subscriber_bytes|subscriber_items` counter 区分原因，`kxed_event_in_flight_bytes` 读取 process permit 用量。Closed subscriber 被移除。consumer 在原 task 内把 payload 直接移入 bridge，并显式把两级 permit 保留到 handler 完成，不创建 per-event task 或 payload copy。

`DecodeRejected` 不调用 handler，增加无 label 的 `kxed_event_decode_reject_total` 并写包含稳定分类和 Event 名字、但不含 payload 的 warn，按上文同一规则限频。每次 bridge 调用有 unwind boundary，panic 增加 `kxed_event_panic_total`；decode reject 或 panic 后 consumer 都继续处理下一条 Event。`every_process` 订阅的 handler future 在 task-local scope 中直接 poll，因此从它里面提交 Task 返回 `ForbiddenOrigin`，报错给出改法：去掉 `every_process`，或改用 `durable`。handler task 由 Runtime 持有并在 shutdown join。

handler 没有取消信号：EventPlugin drain 从总窗口切出 10%（至少 100 ms，不超过剩余时间的一半）的收尾时间，到期后不再启动排队的 handler，drop 在途调用，未执行的排队投递计入 event drop，并记 `event handler drain slice elapsed`，挂住的 `#[on]` 不会让 Presence 最终快照与后续 shutdown 失去预算。Event 不做 replay、retry 或持久化。

Event 的发送顺序为 body 预算预检、service 准入检查、按帧长算术判定 `TooLarge`、本机 fanout、Fabric tell。帧长算术覆盖 magic、名字与 payload 的总长度，发生在第一次本机 enqueue 前；body budget 的饱和减法不能证明空 payload 的信封一定在帧上限内。完整 frame 只在 Fabric 有可投递 peer 时于 tell 内构造一次，此时唯一可能的编码失败 `TooLarge` 已被帧长算术排除。本机已接纳时跨进程失败仍返回 `Ok` 的部分接纳规则见 [`capabilities/event/README.md`](../capabilities/event/README.md)。

Event capability 与 facade 的有界 writer（信封用 postcard，业务载荷用 CBOR）都只把超出上限映射为 `TooLarge`，其余编码错误映射为本机专用的 `Encode`。不复用 `NoRoute`：那会让 HTTP handler 以 `?` 传出后变成 404，客户端以为目标不存在，运维也看不到原因；`Encode` 是调用方类型缺陷，HTTP 映射为 500，Event 路径另写一条带名字的 warn。普通 body、带前缀 body 和 UDP 的不同尺寸预算保持原样，错误分类不改变编码次数，也不把失败的半成品交给投递路径。

facade 的 Fabric accepting closure 读取 PluginReadiness，全图 Active 提交前 Event 因此拒绝接纳。直接组装 EventPlugin 时，`EventPlugin::start` 把 kxed-core 发放的 `PluginActivation` 绑定进 EventService；`is_accepting()` 在 plugin 自身 open、health failure 与 Fabric accepting 之外还要求该 activation 处于 Active，只有全部 plugin ready、health 复检通过且 manager 提交全图 Active 之后才为真。direct assembly 因此不依赖 facade 的启动屏障，同样在启动提交前拒绝 emit 与 accept：service startup 失败或 rollback 之前不会有已入队的 Event 被 subscriber 提前执行。未绑定 activation 的 standalone `EventService::new` 视为一直 active。

## 12. Resident 放置与接管

### 12.1 候选集与 quorum

`FabricHandle::resident_hosts()` 从 membership 投影计算放置候选集：`accepting`、具备 `EXTERNAL_ROOT` gate、具备 Task execution capability 且 `resident_hosting` 的成员加本机，去掉被静默排除的成员，按 NodeId 升序，不依赖本机 TCP session。它同时给出 `PlacementAgreement { view, agreeing, quorum }`：`view` 是本机投影指纹，`quorum` 来自 `fabric.placement.quorum`。`agreeing < quorum`、候选集为空、活节点超过 32、或 quorum 持续不是活节点数的多数派都返回 degraded 及其原因（`Quorum`、`Empty`、`OverLimit`、`QuorumUndersized`）。`fabric.placement.quorum` 在 `FabricSettings` 解析时 fail-closed：seeds 非空要求 `>= 2`，seeds 为空只接受 `1`；另外声明了 `fabric.placement.expected_nodes` 时要求 `quorum * 2 > expected_nodes`，把「配错 quorum 会选出两个 owner」从部署 manifest 下沉到框架启动校验。

没有声明规模时配置层比不了实际规模，复核落在 mesh tick：告警看活节点数高水位，fail-closed 看当前 `observed_nodes` 并带 `QUORUM_UNDERSIZED_GRACE`（30 秒），两种口径的判据与取舍见 [Fabric 传输](FABRIC-TRANSPORT.md#fabricplacementquorum-的传输面含义)。

`agreeing` 不读 gossip 里的 `placement_view` kv 副本：那份副本只在值变化时才推进版本，稳态下可以停留在任意久之前的一次视图变化，两个进程能各自用一份陈旧副本同时凑满 quorum、在不同候选集上算出不同 owner。

`agreeing` 改为读每个 mesh tick（100ms）由 `publish_placement_view` 经 `KIND_PLACEMENT_VIEW` 直接 tell 给每个成员的本机指纹，payload 是 24 字节：指纹、发送方单调时钟戳、发送方最近一次从接收方收到的时钟戳（按 generation 保存，0 表示还没有）。接收方记录 `(digest, 回显戳对应的本机时刻)`：对端采样这份指纹一定晚于它收到这枚戳，探针在发送队列、内核缓冲、重传或接收端积压里耽搁多久，都只会让记录时刻偏早，按接收时刻记账则会把晚到的旧指纹当成新鲜；代价是新连接要多一个往返才开始计入。

`agrees(peer, view)` 要求记录的 digest 与本机当前指纹相等且记录时刻未超过 3 秒 TTL 才计入 `agreeing`，成员离开投影时对应记录随之清除；静默报告与静默 session 回收仍按到达时刻判断 TCP 面是否还活着。

这条探针跳过应用 mailbox，不进入 handler 路由。它仍走 session 的应用发送队列，但独占 256 条信用里的最后 1 条（`PROBE_CREDIT_RESERVE`），其他应用帧最多用 255 条；24 字节的探针帧也不计入发送端与接收端的 8MiB application byte budget，接收端只对 metadata 为空且 payload 恰为 24 字节的探针免计。否则占满 255 条应用信用的 tell 与长 ask（ask 最多 240 条），或占满字节预算的大帧，会让探针连续 Busy 或被丢弃，3 秒后双方 agreement 不计入，15 秒后 session 被当作沉默拆掉。

候选集只读 gossip membership 时，只断 session 的进程会一直留在多数派的候选集里，名下约 `1/N` 的 key 在分区期间不可用。静默排除补上这一点：每个进程把连续 15 秒（`PLACEMENT_PROBE_SILENCE`，与静默 session 回收同一阈值）收不到探针的成员发布成 gossip kv `placement_silent`，被至少 `quorum` 个当前成员（含本机）同时报告的成员按角色退出候选集：hosting 成员退出 Resident 候选集，scheduling 成员退出显式内存 Cron 候选集。单个进程的报告改变不了任何候选集：quorum 是多数派，只有多数派一致失联的成员才会被排除，quorum 为 1 时不做排除。

计票逐层剥离：每层取被报告最多且达到 quorum 的一批，按角色排除其中声明该角色的成员，丢掉这一批的报告后重算。被隔离进程报告所有人，报告的撤销又有滞回，一次性计票时两者叠加会把能互相通信的成员推过门槛、排空候选集；先剥掉被报告最多的隔离进程，它的票就不再参与。各角色在会排空本角色的层单独停止：统一的一个停止点要么让唯一 scheduler 的隔离连带阻止 Resident 排除，要么在对称报告图覆盖全部 hosting 成员时排空 Resident 候选集。三方互相报告的对称报告图只用 gossip 数据分辨不出被隔离者，一个都不排除，只让被隔离成员名下的 key 等到滞回结束。

排除集进入指纹（被排除者按不 hosting、不具备 `TASK_SCHEDULING` 计算），排除集不同的进程互不计入 agreement，因此排除和其他候选集变化一样只在 agreement 成立的一侧生效。撤销报告要求探针以不超过 1 秒的间隔连续到达一个 TTL，避免零星穿透的探针让成员在候选集里反复进出；本机 mesh tick 自身停顿超过一个 TTL 时重新计时，SIGSTOP 恢复的进程不会把所有对端报告成静默。被排除的成员仍在 gossip 里，接管门控把它当作前任，与离开 gossip 的前任一样等过离开保持期（12.3 节）才按 `lease_wait` 放行。

探针时钟戳、3 秒 TTL 与 mesh tick 停顿检测都用单调钟，整机挂起期间不计时，恢复后最多一个 TTL 内本机仍按挂起前的探针成立 agreement；Resident 归属不因此恢复，租约另有墙钟截止，见 [`RESIDENT.md` 第 3.3 节](RESIDENT.md#33-归属失效信号)。

候选集要求 Task execution capability，所以托管 Resident 与 Task 执行面的组合在启动前判定，而不是让进程宣称 `resident_hosting` 却永远进不了自己的候选集，约束见 [推导默认值与键间约束](CONFIGURATION.md#推导默认值与键间约束)。

同一份候选集上的 HRW 结果对所有非 degraded 进程一致：`agreeing >= quorum` 时，本机指纹在过去 3 秒内被至少 `quorum` 个成员（含本机）直接确认过，而候选集是投影的纯函数，指纹相等意味着投影逐字段相等；这条一致性受 3 秒 TTL 与网络延迟约束，不是瞬时线性化。显式内存 Cron 的 owner 判定（`FabricCronPlacement::ownership`）与 Seen handoff 同样在 agreement 不成立时返回 `Unavailable`，候选集去掉静默排除的 scheduler，且与 agreement 取自同一份 membership 快照；持久 Cron 由共享存储协调。

### 12.2 视图、租约与 admit

`kxed-resident` 的 watch loop 是 `subscribe_membership()` 的唯一消费者：每次 epoch 变化或 `lease_renew_interval` 重算一份 `PlacementView`（候选集、epoch、degraded、`since`、窗口内离开的节点），先发布视图再刷新租约，degraded 时不刷新并把重算间隔缩短到 `min(lease_renew_interval, 25ms)`。租约一旦失效（`primed` 且 lease 过期），watch loop 在下一轮 tick 立即先对全部 slot 发 `Relocated` 并等 `active == 0` 才允许续约，回收判定排在 degraded 早退之前，不等视图恢复非 degraded，多数情况下这一轮的视图仍是 degraded；每次失效只回收一轮（`kxed_placement_lease_teardown_total`）：失效期间别的进程可能已接管，残留 actor 的内存状态不能再当 owner 使用。

每个激活 slot 记住 `verified_epoch`：命中时 `locate_existing()` 只做租约校验与视图指针读取，未命中且非 degraded 才重算 HRW 并回写。视图发布后 watch loop 每轮最多检查 256 个 slot，用代际标记跨 tick 连续轮转直到覆盖本轮视图下的全部激活实体，覆盖性不依赖表的迭代序；未跑完期间 tick 间隔缩短到 `min(lease_renew_interval, 25ms)`。`SweepPlan` 在轮次开始时一次性拍下全部 `(shard, key)` 快照，按放置 digest 排序（O(n log n)），之后每次采样只从游标继续走 `limit` 条，因此跑完一轮是 O(n log n)；没有它每次采样都要从第 0 个分片重扫全表，一轮的代价是 O(n²)。快照是这条路径的内存上界，最多 `residents.capacity.instances` 个 key，只在该轮期间存在。

正确性只由 `locate_new`/`locate_existing` 与 `route()` 提交点的 `still_owner` 保证：判定某个 key 归属其他节点时主动让出本机残留 slot，sweep 只做主动回收。

`route()` 把「本机是否 owner」与「不是的话谁是」放在同一次视图快照里判定；`ResidentRef::call` 与入站 `KIND_RESIDENT_CALL` 走同一个 `route()`。进程首次成功刷新租约前为 bootstrapping，调用方在截止时间内等待而不是终局失败。

入站 Resident call 与 notify 在业务解码和 route 之前检查本机声明的 call 字节上限。call 超限使用既有 `TooLarge` 应答；notify 超限使用既有 codec drop 指标，不冷激活、不入邮箱、不转发。调用方的声明或编码检查不能替代 owner 的容量边界。

`route()` 是唯一冷激活入口，框架不保存实体清单，因此没有「获得归属即自动 activate」的因果链；`ResidentService::subscribe_placement()` 发布视图 epoch 变化，`ResidentRef::is_owned_local()` 是不触发冷激活的纯归属查询，两者组合让业务在自己维护的清单上驱动重建，见 `docs/RESIDENT.md` 5.4 节。`ResidentCtx::ownership()` 提供归属失效信号（`OwnershipToken`），供业务的自驱读循环与 `deactivate` 之外的外部 IO 竞争，见 `docs/RESIDENT.md` 3.3 节；`fence()` 只保护外部存储 CAS，不覆盖这一层。

冷激活在分片锁内提交 slot 前再次检查 closed、冷激活准入、视图 epoch 与租约代次。slot 提交完成并释放分片锁后才 spawn actor。actor 的 cleanup guard 在 spawn 前构造，覆盖尚未被 poll 就取消的路径；正常结束、panic、取消或 runtime 销毁都撤销归属，并按 fence 移除本次 slot、归还容量。最后一个 ResidentService 被 Drop 时同步关闭准入并广播归属撤销与 Shutdown，避免 actor 保留的 table 让 inbox 永远保持打开。同步 Drop 不等待 async deactivate。

`ResidentPlugin` 声明 `CleanupBarrier::Shutdown`，drain 在有界预算内等待在册实体归零并为强制取消预留一段窗口；预算耗尽时同步 abort 全部 actor 并在预留窗口内 join，返回包含剩余实体数与 join 结果的 cleanup error；实体在预算内全部停用、但 drain 期间有 `deactivate` 超过 `deactivate_timeout` 被取消或 panic 时，同样返回 cleanup error 并写明个数。actor 停用时先关闭 inbox 并交回排队中、handler 从未见过的 Call，再调用 `deactivate`。shutdown hook 再做一次 abort 加有界 join，返回时残留 actor 的 future 已经析构而不是被进程退出丢弃。

### 12.3 接管门控

`Absent -> Claiming` 只在 `route()` 判定本机是 owner 且没有 slot 时发生。takeover window 是 `max(lease_duration + claim_grace, 1s)`，是 `Cleared` 的有效期；1 秒下限来自 fence 的秒基数分辨率，见下文。

离开保持期是不握手下界（`PLACEMENT_PROBE_TTL + lease_renew_interval + 1s`）加 `lease_duration`，默认 7.5 秒，从本机第一次在非 degraded 视图里确认前任不在候选集的时刻（`left_at`）起算：这份视图的 quorum 与前任的 quorum 相交，交集成员此后只推送不含前任的指纹，前任最迟一个不握手下界后失去 agreement，最后一次续约的租约再存活一个 `lease_duration`。多数派各自判离有先后，先判离的进程在 degraded 期间看到的离开不作数，前任此时仍可能凭后判离者的探针续约；`left_at` 在本机下一次得到非 degraded 视图时才落定。

接管跨度是 takeover window 与离开保持期中较大者。`fabric.seeds` 为空且运行期从未观察到远端成员，或 `max(view.since, ready_at, quiet_since)` 已过去一个接管跨度，直接激活，其中 `quiet_since` 是最近一次开始持有租约（首次续约或失效后恢复）的时刻，本进程确认视图之前离开的前任与冻结期间发生的接管因此都不会被「视图没变」掩盖；观察到过远端成员的观察位一旦置起就不回落。否则本次调用返回 `Unavailable` 并后台发起握手。

前任集合是当前候选集去掉本机，加离开保持期内确认离开或尚未确认离开的节点与被静默排除的成员，不按 HRW 裁剪。每个前任经 `ask(KIND_RESIDENT_RELEASE)` 解析：

| 应答或状态 | 处理 |
|---|---|
| `Released`/`Absent` | 清除 |
| `Retained`/`Busy` | 按指数退避加半程抖动重试，基数上限是 `min(接管跨度 / 4, 1s)`（合法配置下即 1 秒）；会越过最后探测时刻（截止减 `release_timeout`，再按同一熵源提前退避上限的 50% 到 100%）的退避改在那一刻醒来，截止前留一次探测，同批 key 的这次探测也各自错开 |
| 传输层不可达且离开已确认 | 等到 `left_at` 加离开保持期 |
| 不可达但仍在视图或离开尚未确认 | 只能重试 |

全部清除后再等 `ready_at`（max(进程就绪时刻, `quiet_since`)）加一个接管跨度，覆盖启动前就已离开、本进程从未见过的前任；等待期间每次醒来都重算锚点，中途发生的租约失效立刻延长等待而不是提前放行。`(视图 epoch, 租约代次)` 都未变才把 key 标为该代次的 `Cleared`；任一维度变化记 `stale`，超过一个接管跨度记 `timeout`，二者都放弃本轮。

进行中的握手 key 数以实例上限为界，每条带一个接管跨度长度的 TTL 并由租约 tick 周期清扫。单个 key 对多个前任的探测经 `buffer_unordered(residents.placement.claim_concurrency)` 限流，任一前任未清除即短路：一次再平衡会让大量 key 同时冷激活，每个 key 又向全部前任扇出，无上限并发直接打爆对端 peer credit，握手集体退化成背压。

前任回背压（`AskError::is_backpressure`）时在同一前任上按同一套退避重试并计 `claim_total{outcome="backpressure"}`。抖动的熵源是 key 的放置 digest、前任 `NodeId` 与本轮握手序号（`claim_begin` 发放的 round）而不是 `rand`，同一次再平衡唤醒的、指向同一前任的一批 key 各自错开，节奏不可复现；不可达但仍在视图的前任不进 handler，固定 120ms 重试。背压既不算清除也不退化为等租约。`AskError::may_have_executed` 的应答判未清除并放弃本轮，重试换不来更强的结论。

接收 release 的一侧只依赖自己的视图：没有 slot 不等于不是 owner，先按视图复核，仍是 `Local` owner 回 `Retained`，只有视图已不认为自己是 owner 才回 `Absent`；有 slot 时同样先复核视图，仍是 owner 回 `Retained`，否则触发 `Relocated` 停用，`release_timeout` 内完成回 `Released`，否则 `Busy`。发起方的 ask 以 `call_timeout` 与剩余接管跨度中较小者为截止，`validate()` 要求 `release_timeout` 严格小于这两者；只有剩余接管跨度大于 `release_timeout` 时这个 `Busy` 才先于 ask 超时到达并退避重试，否则 ask 先超时，判未清除并放弃本轮。最后探测时刻在截止减 `release_timeout` 之前，最后一次探测仍收得到 `Busy`。

### 12.3.1 fence 的跨节点单调

`ctx.fence()` 的高 32 位是本次激活时刻的 unix 秒，低 32 位是同一秒内的自增序列；同进程内由一个原子高水位保证严格递增，墙钟回拨只让低位继续走。跨节点分两条路径：走 release 握手时，`ResidentReleaseReply` 的四种 outcome 都携带前任当前的 fence 高水位，接管方在激活前 `fetch_max` 吸收它；跳过握手时拿不到前任高水位，`lease_wait` 与视图稳定两条路径改由等待中至少一个 fence 秒保证接管方的激活秒严格大于前任的激活秒；单进程部署不等待，同一秒内崩溃重启后的首批写入可能被 CAS 拒绝，见 RESIDENT.md 第 3.2 节。因此合同成立的前提是集群时钟偏斜小于一个 takeover window，这是 fence 唯一的外部依赖。`ResidentReleaseReply` 从单个 outcome enum 变为 `{outcome, fence}` 是不兼容的 wire 变更，滚动升级必须整批替换 binary。

### 12.3.2 tick

`Resident::TICK_INTERVAL` 非零时 actor loop 里多一条 `Interval` 分支。tick 与 `handle`、shutdown、relocate、idle 在同一个 `biased` `select!` 里竞争，因此 `&mut R` 的独占性对 tick 与 `handle` 同时成立。tick 执行期间继续等待 shutdown、relocate 与 `OwnershipToken::lost()`（租约按时钟到期即醒）；任一信号到达时先取消 tick future，再进入 `deactivate`。等待外部事件的 tick 不能阻止实体让出与进程退出。取消只停止 future 后续执行，已经提交的外部写入仍由业务通过存储 fencing 保护。

空闲判定用循环外维护的绝对截止点，只有真正收到 envelope 才前移；tick 分支绝不碰它。当前回调结束后，已到期的 idle 优先于下一次 tick，持续逾期的 ticker 不会阻止空闲回收。每次进入事件选择前统一检查 `ctx.stop()` 与 `ctx.supersede()`，tick 请求停用后无需再等一个业务调用。tick 的 `Err` 与 panic 只增加 `kxed_resident_tick_error_total` 并写日志，不停用实体；panic 边界同时覆盖回调构造与 future 执行，避免 actor 退出后留下不可达 slot。ticker 用 `MissedTickBehavior::Delay` 并从 `now + interval` 起算，恢复后不连续补跑积压的 tick。

### 12.3.3 调用侧的有界重试

`ResidentRef::call` 与 `call_until` 在 `call_attempt` 之外套一层有界重试。内部的 `retry::retried_by_framework` 只接受 `Unavailable` 与 `Busy`，比 `class() == NotExecuted` 的集合（另含 `Superseded`、`Closed` 与 `NotRegistered`）窄：`Superseded` 要业务决定是否重读状态，`Closed` 是本进程在停机，`NotRegistered` 是 owner 的 binary 还不认识这个 Resident 名或消息名，HRW 下原地重发仍打到同一个旧 owner，重试都没有意义。`Unavailable` 与 `Busy` 确定没有进过任何 handler，其余全部终局，`Timeout` 与 `Interrupted` 的 owner 可能已经执行。重试要求把 `R::Call` 原样交回：`R::Call` 不要求 `Clone`，本地 mailbox 的 `try_send` 两个失败变体都原样归还被拒的值，远端路径同理；交不回来的路径就没有第二次尝试。退避是指数增长加半程抖动，实际等待落在基数的 50% 到 100% 之间，熵源是这个 key 的放置 digest 加进程内逐次调用的序号而不是 `rand`，同一 key 的并发调用方各自错开，重试节奏不可复现。整个循环受同一个 `call_deadline` 约束：下一次退避会越过 deadline 时立刻返回上一次的错误，绝不为了重试而超时。每次真正发生的重试计 `kxed_resident_call_retry_total`。

入站路径的 `route_after_priming` 做对称的事：`RouteError::Bootstrapping`（本机还不知道自己是不是 owner）不是终局，在 `placement_release_timeout` 内等 `wait_primed` 后重判一次。`validate()` 保证该值严格小于 `call_timeout`，等待因此不会把调用方的 ask 拖成语义更差的 `Timeout`。折成 `NotOwner` 会让调用方在启动窗口里空耗退避与尝试次数（视图未变时 `NotOwner` 按 `Unavailable` 退避，不重定向），而这段窗口每次成员变化后都必然出现一次。notify 走同一条判定，等满仍未就绪时计 `kxed_resident_notify_drop_total{reason="bootstrapping"}`，与「已知没有可用 owner」的 `unavailable` 分开。

### 12.4 终局错误与 notify

`AskError` 与 `AckError` 各提供 `is_never_delivered()`、`is_backpressure()`、`may_have_executed()` 三个互斥且完备的谓词，判据是一个穷尽 match，新增变体在那里编译失败（见 [`FABRIC-TRANSPORT.md`](FABRIC-TRANSPORT.md)）。Resident 接管握手与 Task 远端执行都直接读这三个谓词，不各自抄一份 match。

Resident 对调用错误的映射：

| 错误 | 含义 | Resident 处理 |
|---|---|---|
| `AskError::Interrupted`、`AckError::Interrupted` | 请求已交给传输层、应答到达前 session 或进程关闭 | 映射为终局 `ResidentCallError::Interrupted`（facade result dispatch 映射为 HTTP 502） |
| `PeerDead`、`Closed` | 仍是发送前拒绝 | 选路之后视图 epoch 已变时重定向，视图未变时按 `Unavailable` 退避重试，不消耗重定向预算 |

owner 侧 handler 超时编码为 `ResidentCallReply::Timeout`（追加在枚举末尾，不移动既有变体编号），映射为 `ResidentCallError::Timeout` 且不重定向；与容量拒绝的 `Busy` 区分开，因为超时时 handler 可能已经部分执行，`Busy` 语义上仍保证从未执行。该变体是不兼容的 wire 变更，滚动升级必须整批替换。

handler 执行后 reply 或业务错误超限、编码失败，或调用方解不开应答，编码为同样追加在末尾的 `ResidentCallReply::ReplyUndeliverable`，映射为 `ResidentCallError::ReplyUndeliverable`；`TooLarge`/`Codec` 只保留给 handler 未执行的拒绝，避免调用方把已执行的调用当成被拒后重发。

notify 走 `tell_acked`，接收方若按自己视图不是 owner 则以 `hops + 1` 转发恰好一跳，第二跳不命中则丢弃并计入 `kxed_resident_notify_drop_total{reason}`。

### 12.5 取舍：gossip 成员、HRW 放置与 quorum，不用共识日志

Resident 与显式内存 Cron 的单 owner 放置由三层组成：chitchat gossip 提供成员关系（第 14.1 节），HRW 在候选集上现算归属（第 12.1 节），`fabric.placement.quorum` 个成员在 3 秒内确认同一份视图指纹才放置（第 12.1 节、RESIDENT.md 第 5.2 节）。框架没有 Raft 或选主，也没有复制的归属日志：归属不被存储、复制或 gossip，每个进程从同一份候选集算出同一个 owner（RESIDENT.md 开头），`kxed::prelude` 不导出成员与选主概念（SPEC.md 第 1 节）。

| 方面 | 本机制的行为 | 依据 |
|---|---|---|
| 可用性与分区 | 选择一致性优先于可用性。未达 quorum 的一侧 degraded：拒绝新的冷激活与接管、不刷新租约，已激活实体对新调用返回 `Unavailable`；租约失效后全部实体以 `Relocated` 停用。多数派一侧继续放置。2 进程 quorum 为 2，没有容错。间接连通分区（A-B、B-C 通，A-C 不通）不触发 degraded：membership 经 gossip 转发保持一致，两端各凭中间成员的探针满足 agreement，互报静默的两端各只有一票、达不到 quorum 不被排除；只有两端之间的调用在分区期间不可用，信号是 `kxed_fabric_placement_silent_peers` | RESIDENT.md 第 5.2、7 节 |
| 归属变更 | 没有日志与领导者任期。成员变化后各进程重算 HRW，加入一个节点只迁移约 `1/N` 的 key。新 owner 先过接管门控：向前任发 release 握手，或等离开保持期（默认 7.5 秒）与接管跨度，才冷激活 | 12.3 节、RESIDENT.md 第 5.1、6 节 |
| 单 owner 的保证 | 多层叠加：quorum 指纹一致、租约（`lease_duration`，另记墙钟截止以覆盖整机挂起）、静默排除、接管门控、`OwnershipToken`。最后一道防线是 `ctx.fence()` 加业务存储的 compare-and-set：fence 高 32 位是激活时刻的 unix 秒，跨节点单调，旧 owner 晚到的写入被存储拒绝 | 12.3.1 节、RESIDENT.md 第 3.2、3.3 节 |
| 配置错误 | quorum 不是活节点数的多数派时，对称分区两侧可以同时成立 agreement 并各自激活同一实体。启动期校验 `seeds` 非空时 quorum（缺省由 `expected_nodes / 2 + 1` 推出）`>= 2`，显式 quorum 与 `expected_nodes` 同时给出时 `quorum * 2 > expected_nodes`，只给显式 quorum 不声明规模则靠运行期的 `kxed_fabric_placement_quorum_undersized` 与 30 秒 grace 后的 `quorum_undersized` degraded | 12.1 节、RESIDENT.md 第 7 节 |

代价：

- 分区时多数派之外的进程不可用：少数派上的 Resident 与显式内存 Cron 在分区期间拒绝调用，没有降级为读旧值或本地继续执行的路径。静默排除让多数派在少数派 gossip 仍可达时也能接管，但被隔离进程名下的 key 在排除与离开保持期结束之前返回 `Unavailable` 或 `Timeout`。
- 一致性是有界时间内的，不是线性化：同一份候选集的一致性受 3 秒探针 TTL 与网络延迟约束（12.1 节）。
- 单 owner 依赖时钟：fence 的跨节点单调在跳过 release 握手的路径上要求集群时钟偏斜小于一个 takeover window（默认 4 秒，下限 1 秒），需要 NTP 或等价同步；虚拟机整体暂停场景的验证状态为 `UNKNOWN`（RESIDENT.md 第 3.3 节，登记见 [已知问题](KNOWN-ISSUES.md#vm-suspend-resident-lease)）。
- 持久事实在外部存储：框架不搬运内存状态，新 owner 一律经 `Resident::activate` 从业务存储重建；防止旧 owner 晚到写入的 CAS 由业务存储与业务代码提供，框架只发放 fence（RESIDENT.md 开头与第 3.2 节）。持久 Cron 同样由共享存储协调（12.1 节）。
- 规模上限：活节点超过 32 时放置面 fail-closed（`OverLimit`），HTTP、WebSocket 与本机 Task 不受影响（14.2 节）。
- 重启后同一秒内再次激活：进程内 fence 高水位不从存储预读，单进程同一墙钟秒内崩溃重启可能被 CAS 拒绝，至多一秒的写入受影响（12.3.1 节）。

## 13. Fabric 本机路径

Fabric 的本机投递路径创建与 N>1 相同的 local mailbox、ask table、ack table 和 deadline wheel。零配置进程仍在 loopback 绑定 gossip 和 Fabric TCP listener，但本机目标直接进入 local mailbox，不经过 socket。

本机 mailbox 使用容量 4096 的 flume channel，并由全进程 16MiB byte budget 约束 payload。Tell 的 byte permit 持有到 consumer dequeue 或 drop；Ask 持有到 handler 完成或取消：

- Tell `try_send`，Full -> Busy，Disconnected -> Closed。
- Ask 先占 corr slot，再入本机 queue；handler 受全进程共享的 1024 permit 限制。调用方超时或 drop 时 slot 被移除，与远端 CancelAsk 对称：尚未开始的 handler 不再执行，正在执行的业务 future 被 drop，permit 与 byte budget 随即归还。
- local worker 用 `FuturesUnordered` 并发等待 Ask 准入额度，Tell 在 Ask 等待时仍可继续。拿到额度后才创建独立 Tokio task 执行业务 future，使同一 mailbox 的计算可以利用多个 runtime 线程。TaskTracker 拥有这些执行任务，取消 token 在关闭时使它们停止，关闭流程等待 consumer 和执行任务都结束。handler panic 转为 `AskError::Handler("handler panic")`，不会杀死 local worker。Tell 的 route 在本机 worker 与远端 session consumer 中经同一个 panic 边界执行：panic 只丢弃该帧并增加 `kxed_fabric_inbound_drop_total`，本机 worker 与远端 session 都继续服务后续消息。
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
placement_silent
queue_depth
conn_count
```

`placement_view` 是本机 membership 投影的指纹：按 NodeId 排序的 `(id, generation, accepting, task_gates, capabilities, resident_hosting)` 经 blake3 派生，不含 queue depth 与 conn_count；被静默排除的成员按不 hosting、不具备 `TASK_SCHEDULING` 计入。它让对端判断自己与本机是否看到同一个集群，是 Resident 与显式内存 Cron 单 owner 放置的一致性依据。`placement_silent` 是本机连续 15 秒收不到放置探针的成员列表，供第 12.1 节的静默排除计数。

配置：

| 项 | 值 |
|---|---|
| gossip interval | `fabric.detector.gossip_interval`，默认 `500ms` |
| phi threshold | `fabric.detector.phi_threshold`，默认 8.0 |
| sampling window | 1000 |
| max interval | gossip interval 的 10 倍，默认 5s |
| initial interval | 等于 gossip interval，默认 500ms |
| dead node grace | `fabric.detector.dead_node_grace`，默认 `1h` |
| marked-for-deletion grace | 15min |

三个配置键的取值范围见 [配置参考](CONFIGURATION.md)，max 与 initial interval 由 gossip interval 派生，不单独配置。

extra liveness predicate 要求 `fabric_addr` 可解析且不是 unspecified 或 multicast。相同 NodeId 只保留最大 generation。成员 view 是 session 创建和销毁的事实来源，TCP EOF 本身不伪造成员存活结论。

Fabric 包装 chitchat 的 UDP transport，每个 datagram 经 AES-256-GCM 封装并按发送方 salt 做 1024 位滑动窗口去重，kv 本身不带 MAC。cluster_tag 不同的报文静默丢弃，cluster_tag 相同而 key_id 不同的报文累加 `kxed_fabric_gossip_auth_reject_total`。报文格式、派生与表上限见 [`FABRIC-TRANSPORT.md`](FABRIC-TRANSPORT.md#安全与可观测性)。

mesh loop 每 100ms 借用 chitchat 自己维护的 `BTreeMap<ChitchatId, NodeState>` watch snapshot，发布包含 Task 与 dispatch 负载的 queue_depth 和 conn_count，并清理离开或换代成员。固定 32-byte lowercase NodeId hex 使 logical NodeId 按数值连续有序，扫描时保留每组最新 valid generation、精确累计完整 live count，但只 retain 最小 32 个 candidate，额外空间为 O(32)。不再另外构造 O(observed nodes) HashMap、Vec 或排序副本。

完整 live count 只进入 metric 和容量门禁；有界 candidate 一次生成 `MembershipProjection`，其中本机最多保存 31 个远端 peer，并内联保存预排序 Task execution/Cron scheduling eligible slice，projection 外的本机保存空 remote map。`ArcSwap` 原子发布后，gossip、dial、资格和变化判断读取 lock-free guard；topic、Presence、Task、主动 gossip 和 dial 都只消费该 projection。Task 与 dispatch 选路在调用时从该 projection 与 Session 表构造 `TaskLoadSnapshot`（第 11 节），尚未建立可投递 Session 的成员不进入快照。

只有 NodeId、generation、capability、admission gate 资格、`resident_hosting`、`placement_view` 或 `placement_silent` 投影改变，以及本机静默报告改变时才推进 membership epoch；queue depth 独立更新负载快照，conn_count 只用于观测。

启动前 3 秒主动 gossip burst，随后按 500ms cadence。本机 membership 投影里没有任何对端时，seed hostname 按 `fabric.detector.gossip_interval` 重解析，每个 seed 每轮只向解析结果中轮换选出的一个非本机地址发 Syn；投影里出现对端后降为每 60 秒一轮，只解析 hostname seed，并排除成员视图里已有的 gossip 地址，用于合并分区。IP seed 交给 chitchat 自己的 gossip 轮次；hostname seed 不交给 chitchat，否则 boot 会在绑定 UDP 前同步等一次系统 DNS，chitchat 的 DNS 刷新 task 也不受 Fabric shutdown 管理。seed 只引导加入，不参与 steady-state 路由。

### 14.2 数据面 session

每对活节点最多一条双向 TCP session。较小 NodeId 主动 dial，双方都可 accept；安装时在短 routing write lock 内重新核对当前 generation 和 capability、按 generation 去重并关闭旧 session。

连接先交换 5 字节明文 preamble（`KXEN` 加 version），再做 `Noise_NNpsk0_25519_AESGCM_SHA256` 握手，之后的 Hello、接纳确认与全部帧都走 AES-256-GCM record 层，细节见 [`FABRIC-TRANSPORT.md`](FABRIC-TRANSPORT.md#安全与可观测性)。Hello 的 28 字节定长部分是 capability mask、NodeId、generation、Task admission gates，其后是 u16 条目数加至多 4096 条 `(id, shape)` 的 wire 形状表。当前 Hello version 见 `kxed_fabric::HELLO_VERSION`，wire 字节由 `crates/fabric/src/tests/wire_golden/mod.rs` 钉成 golden 并把 blake3 指纹绑定在版本号上。形状表的比对规则见 [`FABRIC-TRANSPORT.md`](FABRIC-TRANSPORT.md#wire-形状表)。Hello 之后双方各回 1 字节接纳确认（发起方先答），frame 层包含结构化 Reject，放置探针是带时钟回显的 24 字节 payload。版本不同的 gossip datagram 与 preamble 都被拒，fail closed，两侧写 warn 并累加 `kxed_fabric_hello_version_mismatch_total`，因此跨越这类变更的滚动升级必须整批替换 binary。

接纳确认与安装 session 用同一组条件：对端在当前成员 view 中且 generation 与 capability 一致、本机尚未开始停机、没有同一对端未关闭的同代或更新代 session、session 数未满；入站握手成功而条件不成立时回拒绝确认、断开连接并累加 `kxed_fabric_accept_peer_reject_total`，发起方回拒绝确认时入站侧同样计入这个计数而不计 `kxed_fabric_accept_handshake_failure_total`，两侧日志都只到 debug，因为 gossip 收敛前对端的每次重拨都会走到这里。

dial 失败按 (NodeId, generation, capability) 逐 peer 指数退避：首次失败下一个 mesh tick 重拨，之后从 200ms 翻倍到 5 秒封顶，session 安装、换代或 capability 变化时清零；接纳被拒的失败不翻倍，至多等一个 mesh tick（100ms）重拨；对端已宣告 Departing 的同一代不再重拨。版本不同与密钥不一致的 warn 出站侧按 peer 在首次和原因变化时写出，入站侧按原因全进程共用窗口，均每 30 秒至多一条，其余降为 debug 并计入下一条的 `suppressed`。安装 session 时只在对端尚未宣告 Departing 时清除旧的离开记录，判断与离开记账在同一把锁内，握手期读到的 Departing 不会被安装抹掉。

responder 解不开 Noise 第一条消息时断开连接、累加 `kxed_fabric_auth_reject_total` 并写 warn，除 preamble 外不写出任何字节。密钥不绑定 TCP 地址，节点间路径可以经过 DNAT/SNAT。

在途 ask 与 ack 按 `(NodeId, session route token)` 归属，`Interrupted` 只结算被关闭那条 session 上的条目，伪造结算的处理见 [Fabric 传输](FABRIC-TRANSPORT.md#投递结局的三分类)。

每条 Session 保存成员 accepting 的原子镜像和单调 session route token。成员更新和 Session 安装由同一短 write lock 排序；离开、换 generation 和 accepting=false 先把相关镜像置 false，再发布新 `MembershipProjection` 并从当前 session map 移除旧 Session。I/O 关闭的 Session 立即因 `is_closed` 退出 Task 负载快照与投递目标，健康本机随即重新成为可选路径；关闭路径不扫描成员，也不取得路由锁，下一次 mesh tick 把已关闭的 Session 移出 session map。

reader、writer 或 consumer 非 cancel panic，以及 Session 尚未关闭时意外正常返回，都由 owned monitor 关闭整个 Session 并记录有界 Fabric task failure；route 不会保留永久半断连接，readiness 同步失败，同一次记录经 `FabricHandle::task_failure` 通知宿主进入终局停机（见 18.1 节）。failure 文本只含稳定 task 名、task id 和 peer，不包含 panic message。

remote enqueue 不再为每帧读取 membership handle 和 members map，只在当前 session map 上持有一次短锁，随后检查 closed、accepting 镜像和 Hello capability。负载快照不持有 `Arc<Session>`；与退休竞态的旧引用只能得到 `Busy`、`PeerDead` 或 queue close，已有 count/byte permit 由 RAII 精确归还。

活节点上限 32。超过后 `kxed_fabric_over_capacity=1`，但只让放置面 fail-closed（`resident_hosts()` 返回 `DegradedReason::OverLimit`，Resident 与显式内存 Cron owner 拒绝新的激活与接管）；HTTP/WebSocket/业务 TCP/UDP 与本机 Task 不依赖候选集跨进程一致，因此 `is_accepting()` 不检查节点上限，第 33 个进程上线不会把整个大区一起 503。新 peer 建 session 时的 `sessions.len() >= MAX_NODES - 1` 容量拒绝不变，超限期间新节点连不上，等同于拒绝新节点而不是拖垮已在线的节点。错误日志只在进入超限状态时产生，恢复时记录一次状态变化。

allowed projection 固定最多 32 个节点，成员 map 与 session 固定最多 31 个远端，不会因错误规模的成员视图放大业务 fan-out、owner 计算或 registry。

`kxed_fabric_peak_live_nodes` 记录本进程见过的活节点数高水位，对端优雅退出（Departing）时下降，crash 缩容后由 `Running::reset_fabric_peak_live_nodes()` 复位；`kxed_fabric_placement_quorum_undersized` 的判据用这个高水位而不是当前 tick 的活节点数，否则对称分区后少数派一侧的 `observed_nodes` 同样缩小，`quorum <= observed_nodes / 2` 在少数派侧反而不成立，告警恰好在最危险的一侧熄灭。

## 15. Fabric frame 和队列

### 15.1 Frame

节点 frame 使用 u32le length-prefix，之后是 42 字节定长 header：

```text
u8   flags：bit 0-2 frame type，bit 3 FLAG_WANT_ACK，bit 4 FLAG_HAS_TRACE
u8   reserved = 0
u16  kind
u128 id
u128 corr
u16  dest type
u16  dest length
u16  metadata length
[25] trace context，只在 FLAG_HAS_TRACE 置位时出现：16 字节 trace id、8 字节 span id、1 字节 flags
bytes destination key
bytes metadata
bytes payload
```

`FLAG_HAS_TRACE` 只允许出现在 Tell 与 Ask 上，出现在其他类型上解码为 `BadFlags`，trace 不足 25 字节为 `Truncated`；帧剩余长度上限 `MAX_FRAME_REST` 因此多 25 字节。Fabric 不解释 trace 内容（`TRACE_LEN = 25`），W3C 与 OTel 类型的转换在 facade；`FabricHandle::traced(trace)` 返回的 `Traced` 让 `tell`、`ask`、`push_user` 等同名方法带上它，接收端从 `Envelope::trace` 读出。trace 放在定长 header 之后而不是 metadata 里，因为 metadata 只允许出现在 Task 与 plugin session 的 kind 上，而 trace 要覆盖 Event、Resident 与 Task 三类帧。

frame type 包含 Tell、Ask、Reply、ReplyTooLarge、CancelAsk、AckBatch、Reject、Credit 和 Departing。Departing 无 payload，只在优雅退出关闭 session 之前发送一次，接收方据此标记对端已离开；abort 与 emergency stop 没有这一帧。

Reject 只编码 Busy、Closed、NoRoute 和 TooLarge；PeerDead、Encode、Overloaded 和 Timeout 是本机状态，不上 wire。接收侧 admission 若返回 PeerDead 或 Encode，reject frame 按 Closed 发送，表示 handler 未执行；Fabric 自身不产生 Encode，`AskError`/`AckError` 从 `Reject::Encode` 转换时同样得到 Closed，本机与跨节点结果一致。

Node destination 是 16 bytes；User 和 Topic 是变长 key。Ask/Reply/CancelAsk 的 corr 是 correlation id；普通 Tell 的 corr 为 0，只有保留的 `KIND_CONNECTION_EVENT` 和 `KIND_BROADCAST_EVENT` 把它作为 128-bit Event codec tag。CancelAsk 禁止 destination、kind、id 和 payload；任何多余字段都是 protocol error。payload 不得超过 65536 bytes，destination key 独立受 u16 长度约束；metadata 段最多 2048 bytes；wire length 不得超过固定 header、实际 destination key、实际 metadata 和 65536-byte payload 之和。

生产路径的 Tell、Ask 和 Reply 是 4 段的 wire frame：固定 header、destination、metadata 和原始 payload。header 与 Node destination 只分配固定小块；User/Topic key、metadata 和 payload 通过移动或 `Bytes` 的 O(1) clone 共享，不 flatten 成新 contiguous buffer；metadata 分段上限 2KiB，只允许附着在 Task 传输 kind 13 到 25 和 `KIND_PLUGIN_SESSION` 上。control frame 保持 contiguous。fan-out 只 clone 分段 frame；向不同 Node 发送同一 payload 时，每个目标只构造小 header/destination。count 与 byte budget 按完整 wire 长度保留。writer 使用固定最多 `32 × 4 = 128` 个栈上 `IoSlice`，跳过空 segment，并在跨 frame、跨 segment partial write 后精确推进；write zero 关闭 session，不分配临时 Vec 或整批 flatten。

reader 只在完整读取 u32le length-prefix 和对应 frame body，并成功 decode 后把 Envelope 放入 inbound queue。EOF 留下半截 prefix、半截 body，或非法 length、flag、control header、destination、id 和边界时关闭该 session；该 Envelope 不调用 handler。先前已完整接纳的 frame 不回滚，进程内 queue 的丢失单位是一条 Envelope。这个中断边界不等同于 mailbox ack，也不提供 crash durability。

### 15.2 Outbound credit 和调度

每个 session 的应用发送 queue 为 256，初始 credit 256，outbound application frame 另受 8MiB byte budget 约束。发送 Tell 或 Ask 前同时保留一条 credit 和实际 encoded frame bytes；任一容量不足立即 Busy，enqueue 失败自动归还两者。byte permit 随 queued frame 移动，在 writer dequeue 或 drop 时释放。远端 consumer 取出普通 Tell 后立即释放 byte permit 和 credit；Remote Ask 与被拒绝的请求按 15.3 延迟到 Reply 或 Reject 写出时释放 credit。累计 32 条或 1ms 后发送 Credit control。接收 credit 用 CAS 合并并要求结果始终 ≤256；重复、溢出或超额 grant 是协议错误并关闭 session，不允许绕过发送窗口。

writer 每轮按以下优先级发送：

1. CancelAsk。
2. due Credit。
3. AckBatch，每帧最多 32 个 id。
4. Reply。
5. Tell/Ask application frame。

CancelAsk 使用独立有界 control queue，不消耗 application credit，并可抢在已经形成但尚未写出的 application batch 之前。due Credit 已由自身累计 32 条释放或自身 1ms deadline 触发，因此作为独立 control batch 立即写入，不占 Reply batch 的 32 帧预算。

普通 batch 收集当前就绪帧，达到 32 帧或 64KiB 即写出：整批拷贝进连续缓冲，按 record 上限切开加密，一次 `write_all`。未满的纯 Tell batch 让出 runtime 调度后再收集就绪帧；只有帧数增加才继续合批，没有新增就写出，因此让出次数受帧数上限约束，不等待合批定时器。Ask、Reply 和 control 不进行这种合批让出。字节门槛在追加完整帧后检查，单帧不为凑批而拆分；读取缓冲初始为 8KiB，按需增长。

Ask 不越过 application FIFO，也不绕过信用和字节容量；同一轮就绪的 AckBatch 和 Reply 排在 application frame 之前。control 和 Reply 不依赖应用 credit，避免应用拥塞阻断释放容量、取消或 ask 结果。

远端 inbound queue 容量 256，并有每 session 8MiB application payload byte budget。permit 随 entry 保留到 consumer dequeue、overflow eviction 或 drop。

| 条件 | 行为 | 指标 |
|---|---|---|
| 信用失同步导致 count Full | reader 从同一个 bounded receiver 淘汰最旧 entry，释放它的 inbound lease、byte permit 和 credit，再以原 Envelope 所有权接纳当前 frame，连接不断且不复制 payload；被淘汰的 Ask 写结构化 Busy reject，Tell 按 at-most-once 语义丢弃 | `kxed_fabric_inbound_drop_total` |
| byte budget 不足 | 在 admission 前拒绝当前 frame，acked tell 和 ask 写结构化 Busy，普通 tell 丢弃，不通过淘汰旧 entry 绕过 8MiB 上限 | 无 |
| session 关闭，对端先发 Departing 再断开 | 对端已按序写完排队的帧，剩余 Tell 照常同步路由（至多 256 条） | 无 |
| session 关闭的其余原因 | Tell、全部排队 Ask 和尚未取得执行额度的 Ask 都不再执行 | 各计一次 `kxed_fabric_inbound_drop_total{reason="session_closed"}` |

Ack 只证明生成 Ack 时 entry 已进入 mailbox，不提供免受该异常 overflow policy 淘汰的 durability。session 关闭时 consumer 取尽 inbound queue 再退出。

reader 对 Reply lane 只做非阻塞 admission。排队的 Reply 与 Reject 持有原请求的 credit，Reply slot 数因此等于信用窗口 256，守信用的对端不会占满；slot 耗尽只可能是对端越过信用窗口发送，reader 立即关闭该 session，不等待容量，因此其余 control frame 不会被一个 application frame 无限期卡住。

### 15.3 Ask 和 AckBatch

AskTable 容量 1024，键为 corr，保存 deadline 和可选 peer。表按 corr 分成 16 个分片，每个分片一把锁和一个 deadline heap，容量由在途 gauge 原子预占，分片不改变 1024 的全表上限与每 peer 256 的份额（见 [`FABRIC-TRANSPORT.md`](FABRIC-TRANSPORT.md)）。共享 10ms deadline wheel 使用最小 deadline heap，只弹出已到期 slot，不在每个 tick 扫描整张 Ask/Ack HashMap，也不为每个 slot 建 timer；已完成 slot 留下的 stale heap key 由有界阈值触发重建，heap 不随历史吞吐无界增长。session death 只失败该 peer 的 slot；shutdown 失败全部 slot。caller `PendingAsk` 正常完成时只移除 slot，Drop 或 timeout时向原session尝试enqueue CancelAsk。deadline 是「不早于」而不是「不晚于」：ask/ack 的超时判定由该 10ms deadline wheel 驱动，落在 `[deadline, deadline+10ms)` 内到达的 Reply、Reject 与 AckBatch 仍按成功结算，不因刚好越过 deadline 而被判 Timeout。

每个 session consumer 用 `FuturesUnordered` 等待远程 Ask 准入，容量 1024 的 remote registry 定位正在等待或执行的 corr。取得每 session 的 24 个 handler permit 之一和全进程的 1024 个 permit 之一后，才把业务 future 交给独立 Tokio task；等待额度时不创建执行任务。

这 24 个 permit 前面还有按类别的一层：`KIND_TASK_EXECUTE`、`KIND_RESIDENT_CALL`、其余 Task 传输 ask（含控制面 long poll）与其余业务 ask 各有一条 FIFO，先取本类别至多 16 个的额度，再取共用的 24 个。慢 handler 只让同类别后到的 ask 排队，其余类别至少还有 8 个 permit 且不排在它后面；两类同时挂满时第三类仍要等共用额度。Resident 另在 owner 侧限同一实体的远端在途 call（见 RESIDENT.md 第 3 节）。

控制面 ask（目前只有 `KIND_RESIDENT_RELEASE`）不进这条队列：它在 reader 或 consumer 收到时直接 `try_acquire` 每 session 4 个的独立 permit 与全进程 permit 之一，都取到即执行，任一取不到回 `Reject::Busy`，额度已关闭（session 或 Fabric 停止接纳 ask）回 `Reject::Closed`。

Session 的 TaskTracker 和取消 token 负责执行所有权，关闭先停止 consumer，再等待 handler future 析构。Tokio 不能抢占同步 poll，业务每次 poll 仍须有界。

request/cancel race 通过注册 guard 与 atomic cancellation 处理，cancel-before-handler、等待全局 handler permit 和运行中 cancel 都会 drop future。queued entry 拆成原 Envelope 和现有 byte permit，不复制 payload；等待 permit、执行 handler 和 Reply queue admission 期间一直持有 inbound lease、byte permit 和远程 `CreditLease`；handler 结束后前两者释放，`CreditLease` 随 Reply 或 Reject 进入 Reply queue，writer 取走该帧时才归还。若在入队时归还，对端调用方超时或取消后会用归还的信用继续发 Ask，链路成为瓶颈时排队的 Reply 超出信用窗口，最终占满 Reply slot。

normal close 与 session 断线都会取消尚未完成的 Ask；reject、panic、close 和 emergency abort 由同一 RAII owner 恰好释放一次。handler panic 转为固定 Handler error；执行包装本身的 panic 进入 Fabric health failure。

Reply queue 容量 256，与信用窗口相同；每个 slot 在 handler 运行前按最大 Reply 帧（`MAX_REPLY_FRAME`，67630 字节）预留字节，因此每 session 排队 Reply 的字节上界约 16.5MiB。handler 返回的 payload 可能是请求读缓冲的零拷贝切片，这块缓冲随 Reply 保留到 writer 取走，同样受 256 个 slot 约束。receive-side admission 在 handler 前执行，Busy、Closed、NoRoute 和 TooLarge 走 reject control frame，sender 恢复为对应 `AskError`，不编码成业务 Handler bytes。

AckTable 容量 1024，键为 `(peer, id)`，因此相同 fan-out id 可以分别等待多个 peer。caller 的 `PendingAck` 未结算就被 Drop 时立即移除本 session 登记的 slot，取消的 `tell_acked` 不会占住槽位到 deadline。AckBatch 只在 receive-side admission、exact route 和有界 inbound queue enqueue 都成功后生成；它不表示普通 route consumer 或异步 handler 副作用完成，也不提供 crash durability：对端优雅退出时已 Ack 的排队 Tell 仍会路由，其余原因关闭 session 时它们按 `session_closed` 计入丢弃。Presence control 是特例，其身份、容量和 snapshot 状态在 admission 内接纳，queued route 不重复 apply。decode 保留原 frame 的 `Bytes` id slice，完成阶段逐个 id 锁其所在分片移出 slot，存入固定 32 项栈数组，全部移出后再唤醒 waiter，不为每批分配两个 Vec。reject control frame 使 sender 得到对应 `AckError`，其中 Busy 还原为 `AckError::PeerBusy`，与本机额度耗尽的 `AckError::Busy` 区分；ack queue 可容纳 1024 个 id。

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

全部默认开启就是普通 backend。execution 负责领取并运行持久 Normal 与 Map child，包括到期的 At/After；scheduling 负责扫描持久 Cron 与领取 Map/MapReduce root。显式内存模式由 scheduling 维护 At/After timer，并把 Normal 工作路由到 execution 进程。两项都关闭的进程仍可接纳持久任务与计划，保留 typed submission client、TaskId lookup、health、metrics 和接收侧拒绝。

部署的 `public` 与 `background` 只是相同 binary 的 preset，不进入业务 API、plugin identity 或 internal identity。公开连接关闭时，业务 Router 被替换为空 Router，只 merge framework endpoint；WebSocket/TCP/UDP listener 不 bind。具有公开连接但没有 Task execution 的进程仍能提交持久任务，或将 result dispatch 送到资格进程。

`residents.hosting.enabled` 不在这三个开关之内，但受 Task 执行面约束：`resident_hosts()` 要求候选节点同时具备 `TASK_EXECUTION`，因此关掉 Task 执行面却仍宣称 `resident_hosting` 的进程永远进不了自己的候选集。这个矛盾在启动前判定而不是留到放置期表现为恒 degraded，判定规则见 [推导默认值与键间约束](CONFIGURATION.md#推导默认值与键间约束)。

Session Hello 固化对端实际 capability mask。Task execute、result-dispatch、Task handoff 与 Cron Seen kind 只允许 enqueue 到具备对应 bit 且相应 admission gate开放的 Session；tell/tell_acked在不合格目标上同步Busy，ask在AskTable insert前返回`AskError::Busy`。Capability拒绝不消耗peer credit、不创建ack/ask slot、不触碰远端mailbox。private mailbox policy route保留接收侧竞态防御并统计`kxed_task_remote_reject_total{reason}`。

## 17. 配置和地址

零 cluster 配置时在 `127.0.0.1` 上监听内核分配的端口，同机多个单进程应用互不争用；配置了 `fabric.seeds` 才缺省取 `127.0.0.1:7900` 与 `127.0.0.1:7901`。成员视图只有 self，不创建 peer session，也不向外部发送 gossip。本机地址从 listener 的 `local_addr` 确认，端口 0 因此能写回实际端口。只设置 `fabric.pod_ip` 不覆盖具体 loopback bind。

多进程部署显式设置 cluster/gossip bind、advertise 和 seeds。地址规则：

- bind 可以是具体地址、wildcard 或端口 0。
- advertise 必须是 peer 可达的具体 unicast 地址。
- wildcard bind 缺显式 advertise 时使用 `fabric.pod_ip` 加同端口。
- IPv6 pod IP 自动加方括号。
- wildcard 或 multicast advertise 启动失败。
- 端口 0 bind 后把实际端口写回 advertise。
- seed 逐项接受 DNS hostname、IPv4 或括号 IPv6 加非零端口；空项、缺失 host/port、裸 IPv6 和端口 0 启动失败，语法校验不查询 DNS。
- `fabric.node_id` 和 `fabric.generation` 必须同时省略或同时显式设置；稳定 NodeId 的 generation 必须为每次重启严格递增的正数，单边设置、空字符串或 0 启动失败。
- `fabric.gossip.bind` 缺省取 cluster bind 的同一 IP、端口加 1；cluster 端口为 0 时推出 0，为 65535 时必须显式给出。
- `fabric.placement.quorum` 缺省按 `fabric.placement.expected_nodes` 推出：seeds 为空取 `1`，seeds 非空取 `expected_nodes / 2 + 1`，两项都缺时启动失败。显式 quorum 仍有效：seeds 非空时必须 `>= 2`，为空时必须为 `1`；同时声明 `expected_nodes` 时要求 `quorum * 2 > expected_nodes` 且不超过它。部署因此只声明规模，扩缩容改副本数与 `expected_nodes` 两处。
- `fabric.psk` 之外可选的 `fabric.psk_accept` 是只用于接收的第二把钥。握手时 responder 按 keyring 逐钥试解第一条 Noise 消息，record 层用握手成功的那把钥派生的 split；gossip 按 key_id 选钥。发送一律用 `fabric.psk`，所以轮换按三阶段滚动完成，见 [`FABRIC-TRANSPORT.md`](FABRIC-TRANSPORT.md#密钥轮换)。
- `fabric.detector.phi_threshold`（默认 `8.0`，`(0, 64]`）、`fabric.detector.gossip_interval`（默认 `500ms`，`50ms`..=`5s`）与 `fabric.detector.dead_node_grace`（默认 `1h`，`1m`..=`24h`）配置失效检测与 gossip 节奏；采样窗口初值取 gossip 间隔、上界取它的 10 倍，不单独开旋钮。
- `fabric.session.retire_timeout`（默认 `3s`，`100ms`..=`60s`）是被替换 session 运行期 drain 的强制回收上界；shutdown 直接 abort 退休 session 的清理 task 并按 Fabric shutdown deadline 回收，不受它约束。

以上四项与 quorum 的越界处理见 [Fabric 传输](FABRIC-TRANSPORT.md#失效检测与-session-生命周期的配置)。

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
- `fabric.is_resident_hosting()` 为真的进程，接管门控（`kxed_placement_takeover_settled`）至少放行过一次；未放行时原因行是 `resident takeover pending`。放行后锁存，租约恢复不再摘 readiness；单进程（seeds 为空且没见过远端成员）与不承载 Resident 的进程恒满足。这一条让 `/readyz` 200 之后的第一次冷激活不再返回 `Unavailable`，代价是冷启动或新进程加入时 readiness 晚一个接管跨度（默认 7.5 秒）。不提供关闭它的开关：承载 Resident 的进程没有需要提前接流量的场景。

活节点数超过 32 不进入 readiness：它只让 `resident_hosts()` 返回 `OverLimit` degraded，HTTP/WebSocket/业务 TCP/UDP 与本机 Task 不依赖候选集跨进程一致，把它们一起摘掉会让第 33 个进程上线即打掉整个执行面。超限由 `kxed_fabric_over_capacity` 观测。

放置面判定只影响 `is_ready`，不影响 `is_accepting`：把它接进 accepting 会形成「degraded -> 不 accepting -> 候选集更空 -> 更 degraded」的反馈环。30 秒窗口是为了让滚动更新、gossip 收敛和短暂分区制造的秒级抖动不翻转探针；degraded 取决于 probe TTL 等随时间变化的事实，没有可订阅的变化事件，所以由 runtime 后台任务每 500ms 采样，窗口不随探针抓取频率漂移。窗口只在「曾经收敛过」之后才生效：冷启动的进程在第一次 degraded 判定为假之前始终视为未收敛，不享受这 30 秒缓冲，避免流量被导向一个从未成立过 quorum、每次调用都必然 `Unavailable` 的新 Pod。不发布 `resident_hosting` 的进程候选集恒为空，degraded 对它没有含义，因此不受影响。判定结果同时以 `kxed_placement_readiness` 输出。

N=1 不等待其他节点出现。业务 handler 的返回错误或已被隔离的 HTTP/WS/TCP/UDP handler panic 不拉低 readiness，后者增加 `kxed_handler_panic_total`；HTTP handler 与它所在 pipeline 的 panic 返回 500，响应头发出之后的流式响应体 panic 只能以错误结束 body 并断开该连接。plugin managed task、listener 与 runtime/Fabric owned task failure 会拉低。`/readyz` 和 `kxed_ready` 调用同一个实时 predicate。readiness 只让流量绕开，不能自行恢复的失败必须结束进程：Fabric 在记录 task failure 的同时置位一个 `watch` 信号（`FabricHandle::task_failure`），覆盖 service 在停机前退出、owned task 或 Session task panic 与本机 Ask 执行器失败；`Running::terminal_failure` 把它与 plugin 的 `PluginHealth::fail` 合并，`Supervised::wait` 与 `App::run` 据此走完整停机并以 `plugin failed terminally` 错误非零退出，否则 `/healthz` 仍为 ok 而 `/readyz` 永久 503。

### 18.2 Metrics

核心 endpoint 使用固定 Prometheus text renderer，覆盖：

| 领域 | Series |
|---|---|
| Runtime | `kxed_ready`、`kxed_lifecycle_phase{phase}`、`kxed_plugin_ready{name}`、`kxed_plugin_failure_total{name}`、`kxed_connection_registry_entries`、`kxed_http_request_in_flight`、`kxed_http_request_limit`、`kxed_http_request_admission_reject_total{reason}`、`kxed_http_responses_total{class}`、`kxed_http_request_abandon_total{reason}`、`kxed_http_operation_in_flight`、`kxed_http_operation_limit`、`kxed_http_operation_admission_reject_total{reason}`、`kxed_handler_panic_total`、`kxed_handler_slow_polls_total{surface}`、`kxed_log_line_drop_total`（只在 `kxed::logging` 安装了日志时导出）、`kxed_error_report_drop_total`（只在注册了 `ErrorReporter` 时导出）、`kxed_build_info{kxed_version,app_version,hello_version,revision,panic_strategy}`（`panic_strategy` 为 `abort` 或 `unwind`）、`kxed_http_sse_drop_total`、`kxed_http_grpc_stream_drain_cancel_total`、`kxed_http_request_duration_seconds{method,route,class}`（histogram）、`kxed_http_handler_timeout_total`、`kxed_connection_limit`、`kxed_connection_in_flight`、`kxed_connection_admission_reject_total{protocol,reason}`（reason 含 `source_busy`）、`kxed_connection_read_timeout_total{protocol,reason}`、`kxed_dispatch_schema_mismatch_total{reason}` |
| Fabric | `kxed_fabric_tell_ok_total{target}`、`kxed_fabric_tell_busy_total{target}`、`kxed_fabric_tell_reject_total{reason}`、`kxed_fabric_handshake_reject_total`、`kxed_fabric_auth_reject_total`、`kxed_fabric_gossip_auth_reject_total`、`kxed_fabric_foreign_settle_total`、`kxed_fabric_dial_failure_total`、`kxed_fabric_accept_handshake_failure_total`、`kxed_fabric_accept_peer_reject_total`、`kxed_fabric_hello_version_mismatch_total`、`kxed_fabric_cluster_consistent_mismatch_total`、`kxed_fabric_session_close_total{reason}`、`kxed_fabric_silent_session_reap_total`、`kxed_fabric_accept_error_total`、`kxed_fabric_task_reject_total`、`kxed_fabric_task_failure_total`、`kxed_fabric_wire_shape_mismatch_peers`、`kxed_fabric_psk_accept_total{key}`、`kxed_fabric_gossip_accept_total{key}`、`kxed_fabric_psk_accept_configured`、`kxed_fabric_seed_resolve_failure_total` |
| Ask/ack | `kxed_fabric_ask_ok_total`、`kxed_fabric_ask_timeout_total`、`kxed_fabric_ask_in_flight`、`kxed_fabric_ack_in_flight`、`kxed_fabric_ask_table_full_total`、`kxed_fabric_ack_table_full_total`、`kxed_fabric_ask_peer_quota_full_total`、`kxed_fabric_ack_peer_quota_full_total`、`kxed_fabric_ask_reject_total{reason}`、`kxed_fabric_remote_ask_in_flight`、`kxed_fabric_ask_cancel_send_total`、`kxed_fabric_ask_cancel_receive_total`、`kxed_fabric_ask_cancel_unknown_total`、`kxed_fabric_ask_cancel_queue_reject_total`、`kxed_fabric_ask_cancel_tombstone_evict_total` |
| Mesh | `kxed_fabric_sessions`、`kxed_fabric_live_nodes`、`kxed_fabric_peak_live_nodes`、`kxed_fabric_over_capacity`、`kxed_fabric_credit{peer}`、`kxed_fabric_inbound_drop_total{reason}`、`kxed_fabric_placement_quorum_undersized`、`kxed_fabric_placement_silent_peers`、`kxed_fabric_placement_excluded_peers`、`kxed_fabric_mesh_tick_stall_total`、`kxed_fabric_user_convergence_fanout_total`、`kxed_fabric_user_convergence_suppression_total`、`kxed_fabric_user_convergence_acked_full_total` |
| Task | `kxed_task_ready_items`、`kxed_task_ready_bytes`、`kxed_task_scheduled_items`、`kxed_task_scheduled_bytes`、`kxed_task_running_items`、`kxed_task_roots`、`kxed_task_children`、`kxed_task_results_items`、`kxed_task_results_bytes`、`kxed_task_result_reserved_bytes`、`kxed_task_cron_schedules`、`kxed_task_cron_occurrences`、`kxed_task_start_total{mode,trigger}`、`kxed_task_terminal_total{mode,state}`、`kxed_task_reject_total{scope,reason}`、`kxed_task_attempt_total{outcome}`、`kxed_task_panic_total{phase}`、`kxed_task_storage_error_total{operation}`、`kxed_task_storage_operation_total{operation}`、`kxed_task_storage_operation_seconds_total{operation}`、`kxed_task_settlement_ignore_total{reason}`、`kxed_task_route_total{scope}`、`kxed_task_cancel_total{outcome}`、`kxed_task_result_read_total{outcome}`、`kxed_task_control_reject_total{reason}`、`kxed_task_cron_occurrence_total{outcome}`、`kxed_task_cron_migration_total`、`kxed_task_cron_cancel_total{outcome}`、`kxed_task_cron_fence_total{outcome}`、`kxed_task_cron_tombstone_evict_total{state}`、`kxed_task_cron_corrupt_total`、`kxed_task_cron_reconcile_retire_total`、`kxed_task_cron_reconcile_failure_total`、`kxed_task_remote_execute_total{outcome}`、`kxed_task_handoff_total{outcome}`、`kxed_task_cron_seen_transfer_total{outcome}`、`kxed_task_cron_placement_unavailable_total`、`kxed_task_duration_seconds{mode,state,name}`（histogram）、`kxed_task_queue_wait_seconds{queue,name}`（histogram）、`kxed_task_storage_degraded`、`kxed_task_unexplained_records_total{outcome}`、`kxed_task_storage_clock_jump_total{direction}`、`kxed_task_storage_clock_offset_seconds`、`kxed_task_unregistered_name_records`、`kxed_task_remote_reject_total{reason}`、`kxed_task_graph_phase_seconds_total{phase}`、`kxed_task_graph_phase_observations_total{phase}` |
| Connection | `kxed_presence_uids`、`kxed_presence_uid_bytes`、`kxed_presence_admission_reject_total`、`kxed_presence_sync_failure_total{reason}`、`kxed_presence_sync_complete_total`、`kxed_presence_sync_failing_peers`、`kxed_presence_resync_request_total`、`kxed_presence_delivery_miss_total`、`kxed_presence_sequence_ahead_reject_total`、`kxed_presence_clock_rebase_total`、`kxed_presence_peer_decode_reject_total{operation}`、`kxed_connection_push_reject_total{reason}`、`kxed_connection_admission_reject_total{protocol,reason}`、`kxed_topic_memberships`、`kxed_topic_key_bytes`、`kxed_topic_admission_reject_total{scope}`、`kxed_topic_partial_busy_total`、`kxed_topic_wire_drop_total`、`kxed_topic_subscription_drop_total`、`kxed_topic_outbound_filter_panic_total`、`kxed_connection_wire_drop_total` |
| Event/UDP | `kxed_event_drop_total{name}`、`kxed_event_in_flight_bytes`、`kxed_event_admission_reject_total{scope}`、`kxed_event_decode_reject_total`、`kxed_event_panic_total`、`kxed_event_wire_reject_total`、`kxed_event_handler_total{name}`、`kxed_event_handler_seconds_total{name}`、`kxed_event_handler_in_flight{name}`、`kxed_event_durable_skip_total{name}`、`kxed_event_durable_handler_missing_records`、`kxed_udp_drop_total{reason}`、`kxed_udp_handler_in_flight`、`kxed_udp_bindings`、`kxed_udp_binding_limit`、`kxed_udp_binding_admission_reject_total{reason}`（reason 为 `capacity`、`closed`、`too_large`）、`kxed_udp_reply_reject_total{reason="amplification"}`、`kxed_protocol_busy_total{protocol}`、`kxed_protocol_error_total{protocol}`、`kxed_connection_stall_evict_total`、`kxed_connection_write_timeout_total{protocol,phase}`、`kxed_listener_error_total{protocol}`、`kxed_http_linger_connections`、`kxed_http_linger_skip_total` |
| Resident | `kxed_resident_instances`、`kxed_resident_instance_limit`、`kxed_resident_mailbox_depth`、`kxed_resident_mailbox_bytes`、`kxed_resident_activate_total{outcome}`、`kxed_resident_activate_reject_total{reason}`、`kxed_resident_deactivate_total{reason}`、`kxed_resident_deactivate_force_total`、`kxed_resident_deactivate_panic_total`、`kxed_resident_call_total{outcome}`、`kxed_resident_handle_total{source,outcome}`、`kxed_resident_call_retry_total`、`kxed_resident_call_from_event_total`、`kxed_resident_mailbox_reject_total{reason}`、`kxed_resident_mailbox_drop_total`、`kxed_resident_notify_forward_total`、`kxed_resident_notify_drop_total{reason}`、`kxed_resident_supersede_total`、`kxed_resident_redirect_total`、`kxed_resident_release_total{outcome}`、`kxed_resident_call_abandon_total`、`kxed_resident_tick_total`、`kxed_resident_tick_error_total`、`kxed_resident_tick_in_flight`、`kxed_resident_tick_seconds_total`、`kxed_resident_activate_in_flight`、`kxed_resident_activate_seconds_total`、`kxed_resident_handle_in_flight{source}`、`kxed_resident_handle_seconds_total{source}`、`kxed_resident_deactivate_in_flight`、`kxed_resident_deactivate_seconds_total` |
| Placement | `kxed_placement_epoch`、`kxed_placement_candidates`、`kxed_placement_degraded`、`kxed_placement_degraded_reason{reason}`、`kxed_placement_quorum_agreeing_members`、`kxed_placement_quorum_size`、`kxed_placement_lease_expire_total`、`kxed_placement_lease_teardown_total`、`kxed_placement_left_at_evict_total`、`kxed_placement_fence_skew_total`、`kxed_placement_fence_skew_max_seconds`、`kxed_placement_primed`、`kxed_placement_takeover_settled`、`kxed_placement_unstable_identity`、`kxed_placement_readiness`、`kxed_placement_claim_total{outcome}` |
| Livecell | `kxed_livecell_locate_total{outcome}`、`kxed_livecell_forward_total{operation,outcome}`、`kxed_livecell_forward_seconds_total{operation}`、`kxed_livecell_forward_owner_total{operation,outcome}`、`kxed_livecell_forward_owner_seconds_total{operation}`、`kxed_livecell_forward_in_flight_reject_total`、`kxed_livecell_forward_rate_reject_total`、`kxed_livecell_relay_total{target,outcome}`、`kxed_livecell_relay_asset_drop_total`、`kxed_livecell_push_drop_total{reason}`、`kxed_livecell_remount_total{outcome}`、`kxed_livecell_pages`、`kxed_livecell_sessions`、`kxed_livecell_replay_bytes{name}`、`kxed_livecell_mount_capacity_reject_total`、`kxed_livecell_retiring_components`、`kxed_livecell_command_busy_reject_total`、`kxed_livecell_session_push_lag_total`、`kxed_livecell_async_load_drop_total`、`kxed_livecell_retiring_overflow_total`、`kxed_livecell_drop_timeout_total`、`kxed_livecell_command_timeout_total`、`kxed_livecell_command_lock_timeout_total`、`kxed_livecell_mount_timeout_total`、`kxed_livecell_navigation_unavailable_total`、`kxed_livecell_upload_in_flight_bytes`、`kxed_livecell_upload_budget_reject_total`、`kxed_livecell_upload_handler_total{outcome}`、`kxed_livecell_upload_handler_seconds_total`、`kxed_livecell_upload_store_degraded`、`kxed_livecell_upload_discard_total{outcome}`、`kxed_livecell_upload_cleanup_fallback_total`、`kxed_livecell_streams`、`kxed_livecell_stream_bytes_total`、`kxed_livecell_stream_reject_total`、`kxed_livecell_i18n_miss_total{locale}` |
| Security | `kxed_security_reject_total{reason}`、`kxed_security_rate_limit_process_local_clustered`、`kxed_security_forwarded_header_ignore_total` |
| Session | `kxed_session_evict_total`、`kxed_session_anonymous_evict_total`、`kxed_session_record_reject_total{operation}`、`kxed_session_backend_error_total{operation}`（含超过 `session.backend_timeout` 的调用）、`kxed_session_sweep_failure_total`、`kxed_session_store_degraded` |
| Cache | `kxed_cache_degraded`、`kxed_cache_value_format_unknown_total` |
| Object store | `kxed_object_store_mirror_failure_total{disk}`（`disk` 是配了 `mirror_to` 的具名 disk，镜像写在调用内重试用尽仍失败时每次调用计 1，`fail` 与 `warn` 都计） |
| I18n | `kxed_i18n_miss_total{locale}`、`kxed_i18n_format_error_total{locale}` |
| TLS | `kxed_tls_certificate_expiry_timestamp_seconds`、`kxed_tls_reload_total{outcome}`、`kxed_tls_handshake_failure_total{protocol}` |
| Auth | `kxed_auth_decisions_total{guard,outcome}`、`kxed_auth_unavailable_total{reason}`、`kxed_auth_store_timeout_total{guard,source}`（`source` 为 `request` 或 `background`）、`kxed_auth_store_pool_exhaustion_total`（业务池取不到连接、探测连接复查成功）、`kxed_auth_renew_failure_total`、`kxed_auth_login_limit_saturation_total{limit}`（`limit` 为 `account` 或 `two_factor`，`with_accounts()` 账户表登录撞上账户维度额度、两步登录第二步或 TOTP 确认撞上 `TWO_FACTOR_QUOTA` 时每个请求计 1）、`kxed_auth_observer_drop_total`（认证事件队列已满而丢弃的事件） |
| Authz | `kxed_authz_decisions_total{guard,outcome}` |
| Fly 账户 | `kxed_fly_login_limit_saturation_total{limit}`（`limit` 为 `account` 或 `two_factor`，`SeaOrmAccountService` 在账户维度登录额度或两步验证额度满额时每次请求计 1） |
| Database | `kxed_database_pool_exhaustion_total`、`kxed_database_release_close_total{reason}`、`kxed_database_query_duration_seconds{operation,outcome}`（histogram，`operation` 为 `select`、`insert`、`update`、`delete`、`other`）、`kxed_database_pool_connections{state}`（`state` 为 `in_use` 或 `idle`）、`kxed_database_pool_connection_limit` |
| Search | `kxed_search_stale_keys_total{index}`、`kxed_search_sync_lag_seconds{index}`、`kxed_search_sync_pending_rows{index}`、`kxed_search_sync_operations_total{index,outcome}`、`kxed_search_sync_batches_total`、`kxed_search_sync_rebuild_abandon_total{index}`、`kxed_search_sync_relay_last_success_timestamp_seconds`、`kxed_search_sync_relay_round_failure_total`、`kxed_search_sync_status_last_success_timestamp_seconds`、`kxed_search_sync_status_failure_total`、`kxed_search_dead_letters_total{index}`、`kxed_search_import_rows_total{index}` |
| Notify | `kxed_notify_deliveries_total{channel,outcome}`、`kxed_notify_dead_letters_total{channel}`、`kxed_notify_outbox_pending_rows{channel}`、`kxed_notify_outbox_oldest_age_seconds{channel}`、`kxed_notify_relay_round_failure_total`、`kxed_notify_relay_last_success_timestamp_seconds` |

Livecell 一行只在启用 `livecell` feature 时出现，其余 family 在所有 capability preset 上稳定存在。接公开连接且 `livecell.forward.enabled` 不是 `false` 的进程（含 N=1 下的 `auto`）都持有 `LivecellForward`，输出全部 forward family 与由其 stream stage 产出的 `kxed_livecell_streams` 与两个 `kxed_livecell_stream_*`；只有 `livecell.forward.enabled = false` 或进程不接公开连接时走 `idle_metrics`，不输出这三个 family。三个 `*_seconds_total` 单位为秒（6 位小数）。

`kxed_livecell_pages`、`kxed_livecell_sessions`、`kxed_livecell_replay_bytes{name="retired|remount"}`、`kxed_livecell_mount_capacity_reject_total` 以及待释放组件、命令排队拒绝、上传字节预算、上传 handler 与删除回调结局这八个 family 来自 `LivecellRuntime::metrics_snapshot()`，`outcome` 分别取 `ok|failed|invalid` 与 `ok|failed`，合同见 [`LIVECELL.md`](LIVECELL.md)；每 page 的已处理 outcome 队列在 page 锁内，采集不逐页等锁，因此不在其中。`max_pages` 满载拒绝 mount 时同时写一条 `kxed::livecell` warn 日志。

`kxed_livecell_forward_total` 与 `kxed_livecell_forward_seconds_total` 只记接入节点视角，每次转发恰好一次，大响应的每个分块另记 `operation="fetch"`；owner 处理同一次转发记进 `kxed_livecell_forward_owner_*`，两侧不相加。outcome 按 owner 实际回的信号归类：owner 给出的 4xx/5xx 是业务结论，记 `ok`；`missing`、`draining`、`busy` 与传输失败才是转发失败。

`kxed_livecell_relay_total` 的 `target="retire"` 是重挂后的 page 作废广播，非持有节点未命中记 `skipped`；`target="notify"` 是按收件人的会话通知扇出，接收节点没有该收件人的会话时同样记 `skipped`；topic 与 all 上的 `skipped` 是晚于新帧完成、被放弃的旧帧。`kxed_livecell_push_drop_total{reason}` 计整条丢弃的推送：`budget`、`encode`、`tell` 由 owner 推送泵记，`channel` 由接入节点回推通道在排队满、超出字节上限或分块组装冲突时记。

Security、Session、Cache、Auth 与 Authz 五行分别在启用 facade `security`、任一 session feature（`session`、`session-redis`、`auth-session`）、`cache`、`auth` 与 `authz` feature 时出现；TLS 一行只在编入 `tls` 或 `tls-ring` 时出现。三个分裂 gauge 只取 0 或 1，plugin 未注册时为 0。

plugin 在 start 时把计数句柄（`SecurityMetrics`、`SessionMetrics`、`AuthMetrics`、`AuthorizationMetrics`）发布到 `AppState`，固定 renderer 按类型读取；plugin 未注册时 Security 与 Session 以全零输出，Auth 与 Authz 只输出 `# TYPE` 行，因为没有可枚举的 guard。

`reason` 取 `body_limit|rate_limit|forwarded_header|websocket_origin|csrf|rate_backend|host`，`operation` 取 `write|load`，Auth 的 `outcome` 取 `authenticated|anonymous|unauthorized|conflict|bad_request|unavailable`，Auth unavailable 的 `reason` 取 `UnavailableCause` 闭集（见 [AUTH.md](AUTH.md)），Authz 的 `outcome` 取 `allow|deny|unauthorized|bad_request|unavailable`；各标签的含义见对应 plugin README。

持久图另输出 `kxed_task_graph_phase_seconds_total{phase}` 与 `kxed_task_graph_phase_observations_total{phase}`，阶段固定为 `prepare|map|children|reduce|settle`。计时包含对应阶段的容量等待和存储往返，Map 汇总归入 `reduce`。这些是各次执行结束时累加的墙钟时间，不是 CPU 时间；多个图重叠执行时不能与整批耗时直接相加比较。

`kxed_*` family 全部由固定 renderer 手写产出，不经过 `metrics` registry，每个 family 都带 `# HELP` 与 `# TYPE`。facade 在 runtime 组装时安装进程级 Prometheus recorder，应用用 `metrics` re-export 打的点无需额外配置就出现在 `/metrics`。recorder 不带 HTTP listener，只提供渲染 handle；`metrics::set_global_recorder` 进程内只能成功一次，因此 handle 在首次组装时缓存，`APP_SLOT` 顺序运行的后续 App 复用同一个 recorder，应用计数跨 App 连续累积。histogram 样本在 upkeep 前只追加到无锁缓冲，每个 App 的 runtime 因此持有一个 5 秒周期的 upkeep 任务并随停机退出，无人抓取 `/metrics` 时缓冲也不会无界增长。应用自行安装了 global recorder 时 facade 不抢占，记一条 warn 并把应用埋点留给应用自己的 exporter 渲染。

`/metrics` 的文本顺序是核心 `kxed_*` 文本、应用埋点、custom renderer 输出；custom renderer 始终是最后一段。应用没有埋点时中间一段为空，不产生额外行。

核心 metric family 在所有 capability preset 上稳定存在。`TaskPlugin` 始终安装；execution 或 scheduling admission 关闭时对应 `kxed_task_*` gauge/counter仍以0输出。固定schema避免scrape、recording rule和dashboard因部署preset改变；0不表示某项admission已开启。

标准规则文件 [`deploy/observability/prometheus-rules.yaml`](../deploy/observability/prometheus-rules.yaml) 覆盖下列故障面：

- `up{job="kxed"} == 0`、`absent(up{job="kxed"})`、永远成立的 `Watchdog` 心跳（Alertmanager 路由到外部 dead-man's-switch）、ready=0。
- Task 存储错误持续、成功调用平均耗时持续超过 0.5s（约 `tasks.control_timeout` 默认值的一半）的 Task 存储变慢。
- 成员下降、session 不一致、`kxed_fabric_over_capacity == 1`、静默 session 回收、dial 失败、seed 解析失败、1 分钟 Busy 比 >0.1、inbound drop。
- Presence 收敛期扇出、task panic、Livecell 转发失败率、`kxed_fabric_foreign_settle_total` 增长。
- `kxed_fabric_gossip_auth_reject_total` 与 `kxed_fabric_auth_reject_total` 各自增长。
- `kxed_fabric_placement_quorum_undersized == 1`、`kxed_fabric_placement_silent_peers > 0`、`kxed_placement_readiness == 0`、`kxed_placement_degraded_reason == 1`（reason 直接进告警标签）、`kxed_placement_primed == 0`、`kxed_placement_fence_skew_total` 增长。
- Resident 调用重试比 >0.2、接管握手背压比 >0.1、Resident tick 失败比 >0.05。
- 越过滚动升级窗口仍在增长的 `kxed_event_decode_reject_total`（订阅者解不开对端载荷）、持续 15 分钟的 `kxed_session_evict_total` 增长和 `kxed_session_record_reject_total` 增长。

另三份规则文件 `prometheus-overload.yaml`、`prometheus-service.yaml`（group `kxed-service`）与 `prometheus-delivery.yaml`（group `kxed-delivery`）必须一起加载，分别覆盖过载与依赖存储故障、服务质量与进程内数据、投递缺失；四个文件的告警数与完整覆盖面见 [`deploy/observability/README.md`](../deploy/observability/README.md)。每个 target 必须保留唯一 instance；split 必须抓取 public 和 background workload，而不是只抓 public Service。

### 18.3 Logging

框架只经 `tracing` 发出事件。没有 subscriber 时下面所有 warn 与 error 都被丢弃，告警手册和故障判据依赖的日志随之消失，所以 `run()` 与 `supervise()` 启动服务前按下表安装进程日志；进程已有全局 subscriber 时沿用它。执行命令的进程另装一份同步写 stderr 的 subscriber（缺省 `warn`，`-v` 提到 info），stdout 留给命令结果，`--json` 才能整体交给管道。`start()` 不安装，测试与嵌入场景自行决定。`App::logging(Logging)` 换用指定设置，这时已有全局 subscriber 让启动失败，而不是静默丢掉设置；`App::without_logging()` 不安装。`kxed::logging::init()` 是同一份默认设置的独立入口，供不经 `run()` 的程序使用：

| 条件 | 行为 |
|---|---|
| `RUST_LOG` 未设置或为空 | 过滤取 `info` |
| `KXED_LOG_FORMAT` 未设置或为空 | `text`；取 `json` 时输出 JSON 行 |
| `RUST_LOG` 不合法、`KXED_LOG_FORMAT` 不是 `text` 或 `json`、变量不是 UTF-8、全局 subscriber 已安装 | `init` 分别返回 `LoggingError::InvalidFilter`、`InvalidFormat`、`NonUnicodeEnvironment`、`AlreadyInstalled`，不静默回退 |
| 写入 | 非阻塞写 stdout，缓冲 8192 行，满了丢行；返回的 `LogGuard` 必须活到 main 结束，`line_drop_total()` 与 `drop_counter()` 给出丢行数，同一计数由 `/metrics` 的 `kxed_log_line_drop_total` 导出 |

需要固定参数时用 `Logging` builder（`Logging::new()` 或 `from_env()`，再设 `filter`、`format`、`buffered_lines`，写文件时设 `file` 与 `max_files`，`otel` 构建另有 `telemetry(&ConfigRepository)`）；需要再加一层（Sentry、自写计数层）时用 `Logging::layer` 追加，需要完全不同的 subscriber 时调用 `without_logging()` 自行安装。`run()` 与 `supervise()` 为服务进程默认安装的日志用 App 的 loader 读取 `telemetry` 段，`App::config(loader)` 换了配置来源时 OTLP 跟着换；不经 App 的 `kxed::logging::init()` 按 `ConfigLoader::new()` 读取，见 [配置参考的 OpenTelemetry 一段](CONFIGURATION.md#可选-feature-的配置)。安装时 stdout 输出与追加的 Layer 都挂在 `Registry` 上，每层各带一份同样指令的 `EnvFilter`；`otel` 分支在同一组 Layer 后再接 OTel 导出层，导出层有自己的过滤器，因此不用全局过滤器。

写入器选有界、满了就丢弃的非阻塞实现是有意的：默认的 `tracing_subscriber::fmt()` 在调用线程上同步 write(2)，stdout、journald 或容器日志驱动落在慢盘上时会占住 tokio worker，拖慢 Fabric 心跳与 `/readyz`；8192 行而不是 `tracing-appender` 默认的 128000 行，是为了慢盘下不长期占内存。积压的行只在 `LogGuard` drop 时有界地等写入线程写出（通道满时 100ms 内发不出关停消息即放弃），第二个停机信号的强制退出（`std::process::exit`）与 SIGKILL 都不运行析构，未刷出的日志随进程丢失，停机卡住时以 `/metrics` 与停机耗时为准，见 [SPEC 第 13 节](SPEC.md#13-生命周期)。

runtime 使用 tracing 记录 plugin、phase、成员、session、listener、handler task、queue reject 和 shutdown。每个 lifecycle hook 都带稳定的 `plugin`、`phase` 和 `status` 字段；plugin 错误只记录类型和错误，不读取 typed state 内容。Fabric 每分钟计算 tell delta 的 Busy 比，严格超过 0.1 写 warn。ask 表与 ack 表满时的 Overloaded 只计入 `kxed_fabric_ask_table_full_total` 与 `kxed_fabric_ack_table_full_total`，不逐条写日志；ack 表满的 `tell_acked` 同时按 Busy 计入 tell 计数。

Task admission reject、ignored settlement 和 Cron owner migration 只计入 `kxed_task_reject_total`、`kxed_task_settlement_ignore_total` 与 `kxed_task_cron_migration_total`，不逐条写日志：背压下它们随流量放大；持久领取后本机准入失败另写 warn，每 30 秒至多一条。Task 存储后端错误写 warn 并带驱动原文，每 30 秒至多一条，其余降为 debug 并计入下一条的 `suppressed`；损坏记录写 error 并带 `task_id`。

Fabric 日志包含 peer、corr、kind、目标类别和错误，不包含 payload、uid 原值或业务返回 body。框架生成的 WebSocket、TCP 和 UDP handler、writer、framer 与 child-task 事件只包含稳定的 `category`、`status`、`handler`、`protocol` 和 `lifecycle`，TCP 与 WebSocket 协议错误另带连接的 `request_id`，不调用 `AppErr::fmt`，也不记录 panic message、payload、body 或 uid 原值。

Task handler、mapper 或 reducer panic 的 ERROR 包含 mode、numeric kind、TaskId 和完整类型身份，增加对应 mode 的 `kxed_task_terminal_total{mode,state="failed"}`，不记录 payload、result 或 body。

## 19. 退出设计

signal 和 `Running::shutdown()` 进入同一个 PluginManager async 路径。Plugin drain 与 shutdown 共用一个绝对 deadline，manager lifecycle cleanup 完成后 Fabric final shutdown 另用一段独立 deadline，Fabric 收尾因此不会被卡住的 plugin 吃掉预算。已经运行的 `PluginTasks::spawn_blocking` closure 无法抢占，可能越过这两段 deadline，因此 blocking operation 必须把自身硬上限纳入进程终止预算；`tokio::task::spawn_blocking` 与 `tokio::fs` 的工作在 `App::run()` 返回后由 runtime 析构等待，`#[kxed::main]` 只再有界等待一段就放弃阻塞线程。各段时长与部署窗口余量见 [`SPEC.md`](SPEC.md#13-生命周期) 第 13 节。停机按以下阶段执行：

1. lifecycle 进入 draining：`is_draining()` 立即为真，外部新 HTTP/WS/TCP/UDP 连接与请求随即拒绝，readiness 同步变为 false；但 Fabric `accepting` 保持真直到 `drain_nodes` 全部完成、进入 `shutdown_nodes` 之前才翻假：它同时表达「本机是有效的放置与执行成员」，提前关掉会让 drain 窗口内的 Resident 调用、Event emit 与本机 Task 执行在收尾前就被判失效。执行资格与 `accepting` 分开：同一时刻 Fabric `work_intake` 关闭并经 gossip 发布，对端把本机移出 dispatch 与 Task 负载快照和亲和 HRW 输入，Resident 放置候选不变（见 [`FABRIC-TRANSPORT.md`](FABRIC-TRANSPORT.md) 的 gossip KV 表）；gossip 送达前的陈旧选路被 facade mailbox 以 `Closed` 在 handler 前拒收，dispatch 调用方改投剩余候选或回落本机，Task adapter 剔除该目标重算亲和 owner。shutdown 开始时全部已启动 plugin 的 health 一起被标记 `not_ready_soft`（只影响 readiness，不动 accepting 与 work 准入）；drain 期间 hook 失败或 health `fail` 同样不动 accepting，只记入 health 与退出错误。activation 关闭尚未启动的 staged task，operational 保持开启。
2. 全部 plugin 按逆拓扑各跑一遍 `begin_drain`，只停止接纳：Transport 关闭 HTTP request semaphore，已建连接保持可写；`ResidentPlugin` 拒绝新的冷激活与接管握手，保留 `resident_hosting`，已激活实体继续服务，`resident_hosting` 到 Resident 自己的 `drain` 才撤销。本轮预算是剩余时间的 25% 按 plugin 数均分并被总 deadline 夹住。整轮返回后才执行第一个 `drain`。
3. terminal Transport 从总窗口切出 HTTP drain 切片（10%，至少 100 ms，不超过剩余时间），先在切片内等在途 HTTP 请求交回 permit，再停止 HTTP accept 循环、TCP accept、UDP receive 和 expiry loop，关闭并等待连接、request、handler、writer 以及 Presence/topic cleanup。各协议的收尾：

   | 条件 | 行为 | 指标或日志 |
   |---|---|---|
   | HTTP accept 循环退出 | listener 立即释放，已建 HTTP 连接进入独立的 connection drain：只在同一切片内等待 tracker 排空 | - |
   | HTTP connection drain 切片到期 | 取消 token 并在全局绝对 deadline 内等到取消完成；仍在执行的 `ctx.after_response` 任务一同取消，与连接分开计数，计数为 0 的一项不写 | `HTTP connection drain slice elapsed; cancelled N open connection(s) and M after_response task(s)` |
   | HTTP 取消收敛也越过全局 deadline | 同时 abort 其余 Runtime task | `HTTP connection drain exceeded the shutdown deadline` |
   | HTTP permit | 随 response body 保留，连接 future 释放时一并归还 | - |
   | WS/TCP writer | 1 秒 per-connection deadline 与统一绝对 deadline 取更早者，deadline 前 registry、计数和 slot 不提前释放 | - |
   | UDP receive task | 先停止 admission 并直接 poll 已接纳 handler，期间 writer 和 sender 保持可用 | - |
   | UDP handler 等待到 HTTP 切片到期 | handler 没有取消信号，等待同样止于 HTTP 切片：abort receive task，未完成的 handler future 随之 drop；随后关闭 sender、释放 binding，再在同一绝对 deadline 内排空 writer | `UDP handler drain slice elapsed; cancelled in-flight datagram handlers` |

   - HTTP 等待用切片而不是全局 deadline：hyper 的 graceful shutdown 要等在途响应体写完，SSE 或 long-poll 可以一直不结束，等到全局 deadline 会让随后的 Task barrier 与 Resident `deactivate` 预算归零。
   - Transport drain 是 PluginManager 的内部 completion barrier：同一 deadline 结束 graceful wait 后，Runtime abort 当前及此后创建的 task，并继续 poll 原 JoinHandle 到 cancellation completion；外层 hook timeout 不取消这段 join，完成前不进入 Mailbox dependency drain。
4. facade assembly 启动 Task completion barrier：`TaskPlugin` 关闭 external root gate 和 Cron occurrence admission；本进程的 Task 执行资格已在第 1 步随 `work_intake` 摘除，Task runtime 从 drain 开始对新的远端执行回 `Closed`，只等本机已接纳的执行。持久 dispatcher 停止领取与扫描，等待已经开始的存储操作；已接纳 graph 在窗口内仍可提交自身 child、retry 和 settlement。只有显式内存 Cron 需要在 Mailbox/Fabric 仍 operational 时交接 Seen window。
5. 在同一个绝对 deadline 内等待本机 running attempt、coordinator 与 settlement。完成或期限到达后关闭 internal gate，取消并 join owned task，归还 item 与 byte permit。持久任务保留未完成记录、timer、图状态与 Cron 游标，不因停机提交业务取消。显式内存模式将未完成图结算为取消，跳过未开始的 reduce 并丢弃 late result。
6. Mailbox 的 Drain completion barrier 等待 Task，期限到达后取消并 join 剩余 handler，再关闭本机 route admission，在剩余预算减去为 Resident 预留的四分之一窗口（至少 1 秒）内等待已接纳 tell 和 ask，到期写 warn 不再等待。Resident kind 26/27/28 不随之关闭，这段等待也不计它们的在途调用：已激活实体服务到 Resident 自己的 drain，接管方的 release 询问在交接期间照常得到回答，在途调用由 Resident drain 排空。第 7 步逆拓扑 shutdown 最先执行的是 Mailbox，它关闭 `HandlerSlot`，此后到达的 release 不再被回答，在 admission 回 `Closed`（已接纳的 ask 照常执行），所以 Resident drain 在实体全部停用后还要等每个 Resident 候选对端的放置视图摘掉本机，再停留一段答复接任者的握手，上限与超限行为见 [`RESIDENT.md` 第 6 节](RESIDENT.md#6-接管门控)。

   Task 清理先于 custom plugin 的 managed service 停止。随后逐节点逆拓扑执行 `close scope -> drain -> finish tasks`；async task 完成或 abort 后 join，blocking task 到期后取消排队项并停止观察运行中 closure。`HandlerSlot` 继续接受 `KIND_PRESENCE_PUT/EVICT/SYNC`，使并行退出的进程能够确认最终 Presence 快照。
7. Event、Presence 和 custom service 按相同 ownership 收口。全部 plugin node drained 后才逆拓扑 shutdown，清空 per-App state，并把 plugin lifecycle 置为 stopped 或 failed。
8. Runtime 停止 operational state 后，FabricKernel 最后关闭 session、ask/ack、membership、chitchat 和全部 owned task；mailbox handler 已在第 7 步 Mailbox shutdown 时关闭，其间除 Presence 控制帧外的入站帧在 admission 回 `Closed`；清理 active runtime，汇总 plugin 与 Fabric error 返回。

停机路径上的每个等待点都有上界。约束分三类：「HTTP 切片」是 Transport 从总窗口切出的 10%（至少 100 ms）；「自有切片」是该步骤按 `ctx.slice` 取的一段或为后续步骤预留的一段；「全局剩余」只受 12 秒绝对 deadline 约束，这类等待要么只运行收到停机信号即退出的框架代码，要么排在 Resident drain 之后。到期动作里的 join 都发生在 abort 或取消之后，future 在下一次 poll 析构；同步阻塞线程的代码不在此保证内，按上文 blocking operation 的规则处理。

| 顺序 | 等待点 | 约束 | 到期动作 |
| --- | --- | --- | --- |
| begin_drain | 每个 plugin 的 `begin_drain` hook | 自有切片：剩余时间的 25% 按 plugin 数均分 | drop hook future，记 lifecycle timeout |
| Transport | 在途 HTTP 请求交回 permit | HTTP 切片 | 进入连接收口 |
| Transport | accept 循环、HTTP server、expiry 等 runtime task join | 全局剩余，收到停机信号即退出 | abort 全部未 drain 的 task 后 join |
| Transport | 已接纳 UDP handler | HTTP 切片 | abort receive task，记 `UDP handler drain slice elapsed` |
| Transport | 已建 HTTP 连接（SSE、long-poll） | HTTP 切片；取消后的收敛用全局剩余 | 取消连接，记 `HTTP connection drain slice elapsed`；收敛越过 deadline 记 `exceeded the shutdown deadline` 并 abort 其余 task |
| Transport | UDP writer | 全局剩余，只做 socket 写 | abort 后 join |
| Transport | TCP、WebSocket 连接 task | handler 随停机信号 drop；writer 1 秒 per-connection deadline；join 用全局剩余 | abort 后 join |
| Mailbox | Task barrier `drain_for` | 自有切片：剩余减去 `max(总窗口 25%, 1s)` 的预留 | 进入 `shutdown_for` |
| Mailbox | Task `shutdown_for`（handoff、durable 领取、scheduler、janitor） | 自有切片：剩余减去半份预留；abort 后的 join 最长 `control_timeout` | abort scheduler 与 handler 后 join |
| Mailbox | 本机 route 的在途 tell/ask | 自有切片：剩余减去与 Task barrier 同一份 `max(总窗口 25%, 1s)` 的预留；远端 `#[dispatch]` handler 在接收侧另受本机 `dispatch.timeout`（默认 5 秒）上限，不依赖调用方的 CancelAsk，到期回调用方 504 | 记 warn `mailbox inbound drain timed out`，不再等待，继续后续 drain |
| custom plugin | `drain` hook 与 managed task | 全局剩余；声明了 `PluginTasks::reserve_after_drain` 的 plugin 等 managed task 时减去预留（不超过剩余的一半），Livecell 的在途命令据此为自己的 shutdown 与其后 plugin 留出 `max(总窗口 50%, 1s)`；官方 plugin 的 managed task 在等待间隙响应 stop，auth 清理同时放弃进行中的存储调用，Livecell 过期清扫在进行中的 `drop_component` 上同样响应 stop，未完成的组件回到待释放队列由 shutdown 收尾 | drop hook future；abort task 后 join，记 `tasks exceeded` |
| Task | `TaskPlugin::drain` 再次 `drain_for` 与 `shutdown_for` | 全局剩余，barrier 已排空时立即返回 | 同 Mailbox 行 |
| Resident | 在册实体 `deactivate` | `min(call_timeout + deactivate_timeout + 10%≥250ms, 剩余 − 10%≥250ms)` | abort actor 后在预留内 join，返回 cleanup error；`deactivate` 超时被取消或 panic 时也返回 cleanup error |
| Event | 在途 `#[on]` handler | 自有切片：10%，至少 100 ms | drop handler，记 `event handler drain slice elapsed` |
| Presence | drain 与 shutdown 的 Evict 与最终 Empty | `min(剩余, 1s)` | 对端仍在拒收时返回错误，保持 drained 未完成；到期时既没应答也没宣告离开的对端放弃并写 warn |
| shutdown | Resident abort 后 join | `max(剩余, 250ms)` | 返回 cleanup error |
| shutdown | Task `shutdown_for`；自建存储关闭 | `shutdown_for` 用全局剩余；Redis 存储关闭用自有切片 10%（至少 250 ms），任一 client 重连中时直接 abort；SQL 存储关池用自有切片 10%（至少 250 ms）与 `connect_timeout` 加 250 ms 中较长者，不超过剩余；默认约 5.25 s | abort driver 后 join；Redis 存储的 QUIT 没完成按关闭完成处理，只有 driver panic 返回 `TaskStoreError::Unavailable` |
| shutdown | `RedisPlugin` quit 与 router join | 自有切片 10%（至少 250 ms）；任一 client 重连中时不发 quit 直接 abort；黑洞下在途命令堵住 QUIT 时用满切片 | abort 后 join，按停机完成处理，只报 task 失败或 panic |
| shutdown | SeaORM 连接池 close | 自有切片 10%（至少 250 ms）与 `database.release_ping_timeout` 加 250 ms 中较长者，不超过剩余；默认约 5.25 s | 记 `database close timed out` |
| shutdown | cache pending task | 自有切片 10%（至少 250 ms） | 返回 `cache shutdown timed out` |
| shutdown | Livecell 页面 `drop_component` | 自有切片 25%（至少 500 ms）；每次调用另受 `drop_timeout` 约束 | 超时计入 `drop_timeout_total`；窗口结束跳过剩余 page、取消重挂后延后摘除旧页的任务，分别计数告警 |
| shutdown | 其余 hook | 全局剩余 | drop hook future |
| Fabric | final shutdown | 独立 3 秒 deadline | abort owned task |

`crates/kxed/tests/residents/shutdown_budget_matrix/mod.rs` 让流式 HTTP 响应、UDP handler、TCP handler、Task 与 `#[on]` handler 逐个挂住并同时挂住，验证 Resident 仍以 `Shutdown` 停用、停机在窗口内返回且没有步骤越过全局 deadline。

Fabric task registry 使用重复 drain，处理 accept/mesh 在观察 shutdown 前注册 child 的竞态。session shutdown abort 并 await reader、consumer、writer 及其 monitor；运行期任一 child 异常退出先关闭 Session 并进入 Fabric health，登记在该 session 上的在途 ask/ack slot 明确完成为 `Interrupted`。`Interrupted` 属于 `may_have_executed()`：帧已交给传输层，对端 handler 可能已经执行，framework 不自动重发，调用方只能按业务幂等性决定是否重试；`Closed` 与 `PeerDead` 只用于发送前拒绝，重发不会重复执行。

Presence 的 drain 与 shutdown 各取 `min(lifecycle 剩余预算, 1s)`，持续 Busy 的对端不能吃掉 12 秒全局预算。它先分片清空本机连接 sink，再对 canonical local route 逐项执行 `encode -> apply Evict -> tell`；每 256 项检查同一个绝对 deadline 并让出 executor，不排序 uid，也不累积第二份 Evict payload 列表。单帧被拒绝时最终 Empty snapshot 负责修复，Empty 必须在剩余 deadline 内取得 mailbox Ack。快照帧与最终 Empty 被拒后的重试间隔从 2ms 起逐次翻倍，实际等待落在该档的 50% 到 100% 之间，并截到剩余期限（快照帧是单帧 500ms 重试上限，Empty 是这里的 shutdown deadline），同一批被拒的发送不会按固定节奏同刻重试。`kind_is_accepted` 与 Mailbox admission 都把 `KIND_PRESENCE_PUT/EVICT/SYNC` 视为状态同步而非新工作：本机 admission 关闭或 Mailbox 已 drain 后仍同步应用到路由表，所以同时退出的对端不会把彼此的 Empty 拒成 Busy。emergency stop 直接清表，不承诺发送 Evict。

Presence 的显式窗口通过私有 `cleanup_deadline` 转成绝对时刻，溢出时取 Tokio duration timer 的远期 deadline。shutdown 用独立的 async mutex 串行持有清理所有权；该锁与 lifecycle 锁等待都使用原 deadline，不重置预算。它不在等待 reconcile JoinHandle 时持有 lifecycle 锁，避免阻止正在完成的 reconcile 退出。等待被取消时，task guard 先 abort 并把 handle 放回 runtime，再释放 shutdown 所有权；下一调用方因此仍能 join。正常完成和超时 abort 后都消费实际 JoinHandle，managed runtime 的任务继续由 PluginManager 拥有。

最终 Empty 的 FuturesUnordered 在单个目标失败后继续驱动其他发送，错误在全部目标尝试结束后统一返回。每个目标仍使用调用方的同一绝对 deadline，Busy 不会延长预算；错误集合只为失败目标分配，不创建额外后台任务。这个等待保证快照发送不会被无关对端的拒绝取消，不把 Ack 提升为路由清扫已经完成的证明。

session 关闭只结算在途 Ack，不清理仍存活 member 的 canonical route。最终 Empty 把 `Busy`、`Overloaded`、`PeerDead`、`Interrupted`、`Timeout` 以及本机 Fabric 仍在运行时的 `Closed` 纳入原期限内的重试，节奏是上述从 2ms 起的指数退避加抖动；这些失败后发现对端已宣告 Departing、已被 membership 移出或已换代时不再重试，该目标视为完成，因为对端已清空或从空表重建、不持有本机旧路由。

同时停机的对端先关入站、再写 Departing，它回的 `Closed` 因此随后由 Departing 结束重试；本机 Fabric 已关闭时得到的 `Closed` 直接返回错误。相同 generation/revision 的 Empty 可重复接纳，因此 Ack 丢失后的再次发送不会执行新的业务副作用。到期仍未取得 Ack 时按整个窗口里得到过的失败处理：回过一次 `Busy` 或 `Overloaded` 就说明对端活着却没接纳，返回错误并保持 drained 未完成，后续 drain/shutdown 可以重新同步，只看最后一次会把末次恰好等到期限的活对端当成崩溃；`Closed` 不算应答，本机 session 随崩溃对端断开时也回 `Closed`，对端自己退出回的 `Closed` 之后跟着 Departing；整个窗口没回过 `Busy` 或 `Overloaded` 说明连 session、Ack 或活着的拒收都没有，对端多半已被 SIGKILL 或断电、只是 membership 还没判死，放弃这个目标并写 warn、返回 `Ok`，不让一次崩溃把后续停机变成失败；drained 仍保持未完成，断线后恢复的对端在下一次 drain/shutdown 里收到补发，PresencePlugin 的 drain 与 shutdown 因此各给它一个窗口。放弃不留下脏路由：崩溃的对端没有状态，仍活着的对端在 membership 移出本进程时执行同一份 `evict_node`。

发送过 Departing 之后关闭的 session 是例外：那个对端已经清空了自己名下的全部路由，它既不在扇出目标里，也不触发重试或错误。已接纳某对端当前 generation 最终 Empty 的节点同样把它排除：Empty 只在该代 runtime 不可逆关闭后发出，这条记录按 `(node, generation)` 保存，membership 移出或换代时作废。单核整批退出时，后退出者可能在读到先退出者的 Departing 之前因自己写失败关掉 session，Empty 记录让它不再把 1 秒窗口耗在已退出的对端上。

`Running` 在 Tokio runtime 内被 Drop 时同步关闭 admission 并 spawn 同一 async shutdown，App guard 由 manager 持有至结束。cleanup future 被 cancel 或 runtime teardown 时，manager 只执行一次逆拓扑 emergency stop，不递归 spawn。Tokio runtime 外 Drop 先逆序 drop plugin node、abort async task、标记排队 blocking task 取消并清空 state，再由 FabricKernel emergency stop；已经运行的 blocking closure 仍自行完成。该路径不能 await hook 或返回聚合错误。生产入口和测试必须使用 `App::run()` 或显式 `Running::shutdown()`，隐式 Drop 只是 fail-closed safety net。

部署资产统一给进程 20 秒退出窗口，它与内部期限之和的余量见 [SPEC 第 13 节](SPEC.md#13-生命周期)；该窗口不延长或抢占运行中的 blocking closure。Kubernetes 的 endpoint 摘除与 SIGTERM 并行发生，所以 workload 先执行 5 秒 `preStop` sleep 等摘除传播到 kube-proxy 与入口，宽限期为 25 秒；systemd 直接发送 SIGTERM；强制 kill 不提供内存 Task、timer、coordinator、result、Event 或连接通知保证。

部署回到 N=1 的做法见 [SPEC 第 15 节](SPEC.md#15-安全和部署示例)。Event 和连接通知仍不持久保存，Task 外部副作用仍须幂等。

## 20. 安全边界

Fabric TCP 经 PSK Noise 握手后走 AES-256-GCM record 层，chitchat UDP 的每个 datagram 经 AES-256-GCM 封装并去重，两者都有机密性与完整性。端点不全在回环时必须配置 `fabric.psk`。组 PSK 让任一成员都能冒充其他成员，每次 accept 都要做一次 X25519，因此下列部署要求仍然成立：

- EC2 Security Group 只允许同应用 SG 访问 7900/tcp 和 7901/udp。
- Kubernetes NetworkPolicy 只允许同 namespace、同 app label 的 Pod 进入 mesh 端口。
- public Service、Gateway、Ingress、NGINX 和 Caddy 不暴露 mesh 端口。
- public NGINX、Caddy、Gateway API 和 Ingress 不暴露 `/metrics`；EC2 从 loopback、Kubernetes 从 Pod 网络抓取。
- advertise 使用 Pod IP 或实例私网 IP，不使用 public proxy、ClusterIP VIP 或 wildcard。

codec 严格检查 frame type、reserved bit、length、control header 和 payload 边界。未知或 stale peer 在 Hello 后被拒绝。错误日志不输出 payload。

`/healthz`、`/readyz` 与 `/metrics` 绕过 sealed HTTP pipeline，改用固定的请求体上限与超时，合同见 [SPEC 3.2](SPEC.md#32-官方插件和请求-pipeline)。

HTTP 固定 pipeline 由 Security、Session、Auth 和 Authz Plugin 提供 body limit、CORS、无状态 CSRF、WebSocket Origin 校验、security header、按路径分档的有界 rate limit、cookie session 与同步器令牌 CSRF、可撤销认证记录、JWT、Argon2 密码校验与 domain RBAC 授权；handler 期限由核心 `server.http.handler_timeout` 提供，进程内 TLS 由 transport feature `tls` 或 `tls-ring` 提供，不在 pipeline 内。应用 hook 只在这些阶段通过后运行。pipeline 不提供 OIDC、secret manager、集群级 edge abuse control 或租户数据隔离。默认 assembly 不带 SecurityPlugin，公开连接进程的 HTTP 或 WebSocket 绑定到 loopback 之外时，没有注册它（且未设 `server.http.allow_without_security`）、没有配置独立运维端口、或注册了它而 `security.trusted_proxy.policy` 仍为 `unset`，任一成立都启动失败，检查表与错误原文见 [`SECURITY.md`](../SECURITY.md#http-与-websocket-默认防线)。Fabric 加密的边界见 [`FABRIC-TRANSPORT.md`](FABRIC-TRANSPORT.md#边界)。业务 TCP、UDP 的身份与加密、入口 TLS 和离线消息由业务协议或部署入口承担。资源上限提供拒绝与可观测性，不等于安全认证。

## 21. 部署示例设计

### 21.1 Docker Compose

[`deploy/compose`](../deploy/compose/README.md) 提供五种可直接运行的 topology：

- `n1`：一个默认 capability 的普通 backend。
- `nginx`：应用加 NGINX，覆盖 HTTP、WebSocket、TCP 和 UDP proxy。
- `caddy`：应用加 stock Caddy，HTTP 和 WebSocket 经 Caddy，业务 TCP、UDP 直连。
- `split`：相同 image 的 `public` 与 `background` preset，业务 API 不出现执行面选择。
- `full-stack`：应用、NGINX、PostgreSQL、Redis 与文件挂载 secret，验证正式 Plugin 依赖。

全部 topology 使用同一个 full-backend image，Fabric 端口不发布到 host，进程 stop grace 为20秒。`app`、`public` 和 `background` 只是配置 preset，不是 public Rust type。

`split` 额外演示两个生产安全特性。`prepare-secrets.sh` 生成一个 32 字节随机 PSK 并渲染成 `secrets/fabric.toml`，两个服务通过 compose secret 挂到 image 配置目录的 production overlay `/etc/kxed/environments/production/fabric.toml`，因此仓库里不出现任何 PSK 明文，`secrets/` 目录整体被 gitignore。两个服务同时设 `KXED__SERVER__MANAGEMENT__BIND=0.0.0.0:9090`，healthcheck 打运维端口，host 侧只把 9090 发布到 `127.0.0.1`。

### 21.2 EC2

同一个 `kxed-example-full-backend` binary 由 systemd 运行：

- N=1 使用默认 capability、loopback Fabric 和空 seeds，不需要开放 mesh Security Group rule。
- NGINX `http` 代理 HTTP/WS，`stream` 代理业务 TCP/UDP。
- stock Caddy 代理 HTTP/WS；业务 TCP/UDP 直接暴露或经 AWS NLB。
- Fabric/gossip bind 到私网，advertise 为实例私网 IP，seed 指向任一已有 gossip 地址。
- public listener 和 mesh listener 使用不同 Security Group rule。
- 安装前核对 release SHA-256；unit 固定 `LimitNOFILE=65536`、SIGTERM 和20秒stop timeout。
- 五个 distributed preset 设 `KXED_CONFIG_DIR=/etc/kxed/config`，该目录顶层是与 image 相同的基础配置，PSK、Task 存储与签名密钥由运维放在 `environments/production/` overlay 的 TOML 中按字段叠加，env 文件不承载密钥；三个拆分角色 preset 另设 `KXED__SERVER__MANAGEMENT__BIND=127.0.0.1:9090`，运维端口只在 loopback 上。

EC2 的 PSK 采用是 fail-open 的：`kxed.service` 是全部 preset 共用的一份 unit，如果加 `ExecStartPre` 强制检查 `fabric.toml` 存在，seeds 为空、根本不需要 PSK 的两个 N=1 preset 也会起不来。因此资产只声明密钥来源并禁止内联明文。部分进程缺失时，持 PSK 的 seed 把缺失进程的 Syn 计入 `kxed_fabric_gossip_auth_reject_total` 并触发对应告警；全部进程都缺失时 mesh 整体以无认证方式运行，这个指标不增长，只能由投放流程确认文件存在。

NGINX UDP association timeout 为 60 秒并允许持续响应，严格覆盖默认 30 秒 UDP Presence 活动期。应用 upstream 使用 19443/19444，public stream listener 使用 9443/9444，避免同机 bind 冲突。NGINX 和 Caddy 对 public `/metrics` 返回 404，主机 agent 从 `127.0.0.1:8080` 抓取。

应用与 Caddy unit 的文件描述符上限为 65536；NGINX 同时设置 65536 的 worker rlimit 和每 worker 16384 connections。client 与 upstream 各占 fd，proxy 不能在框架每 Runtime 的 WS/TCP 连接上限（`server.connections.max`，默认 4096）之前成为隐含瓶颈。经代理接入、来源按连接对端计（业务 TCP，或 Security 没有还原客户端地址）时全部连接的来源都是代理地址，代理网段要写进 `server.connections.exempt_sources`，按客户端的连接数上限改由代理执行（NGINX 的 `limit_conn`、ingress-nginx 的 `limit-connections`），不调大 `max_per_source`：调大后单个客户端经代理可以占满整个 Runtime 的连接配额。

### 21.3 Kubernetes

Kustomize base 提供 namespace、ServiceAccount、headless mesh Service，以及入站与出站两条 NetworkPolicy。两个 workload overlay：

- `app`：一个使用默认 capability 的 Deployment。
- `split`：相同 image 的 `public` 与 `background` Deployment；public Service 只选择 `public`。

Gateway API 的 `app`、`split` overlay 提供 GatewayClass、Gateway、HTTPRoute、TCPRoute 和 UDPRoute。Ingress 的 `app`、`split` overlay 用 `networking.k8s.io/v1` Ingress 承载 HTTP/WS，业务 TCP/UDP 使用独立 LoadBalancer Service，因为标准 Ingress 不定义 L4 route。公开 HTTP route 只列出 full-backend 业务路径和 health/readiness，不匹配 `/metrics`；有副作用的业务路径与 WebSocket uid 绑定由应用内 JWT 认证把关，路由层不做访问控制；Prometheus 通过 Pod discovery 抓取全部执行面。

Pod 通过 downward API 注入 `KXED__FABRIC__POD_IP`，bind 使用 wildcard，运行时推导私网 advertise。readiness 和 liveness 分别使用 `/readyz` 与 `/healthz`。完整清单和控制器前提见 [`deploy/k8s/README.md`](../deploy/k8s/README.md)。

`split` 的两个 Deployment 把 `KXED__FABRIC__PSK` 接到 `secretKeyRef(kxed-fabric/psk)`，并把 `/healthz`、`/readyz`、`/metrics` 搬到 `KXED__SERVER__MANAGEMENT__BIND=0.0.0.0:9090`：三个探针与 `prometheus.io/port` 都指向该端口，NetworkPolicy 只对带 `kxed.io/metrics-scraper=true` 标签的 namespace 放行 9090，没有任何 Service、Ingress 或 Route 指向它。background 关闭公开连接后 8080 只剩运维 endpoint，与 9090 共用运维并发槽，因此只绑 loopback，避免绕过 9090 的来源限制。`secretKeyRef` 不加 `optional: true`，因此 Secret 名字打错时 Pod 停在 `CreateContainerConfigError` 而不是静默退回无认证的 mesh；代价是 `split` overlay 需要一次前置的 `kubectl create secret`。`app` 与 `rollback` overlay 不引入这个前置条件，`rollback` 是 seeds 为空的单节点紧急路径。

滚动策略受一条静态不变量约束，由 `cargo xtask kustomize-contract` 强制：`2 × quorum > sum(replicas + maxSurge)`，且 `quorum > 1` 时 `sum(replicas) - sum(maxUnavailable) >= quorum`；一次 apply 让 overlay 内全部 Deployment 并发滚动，所以下限按 `maxUnavailable` 之和计算。`split` 是 2+2 副本、quorum 3：public 用 `maxUnavailable: 0` 与 `maxSurge: 1`，background 用 `maxUnavailable: 1` 与 `maxSurge: 0`，非 Terminating 节点保持在 3 到 5 之间。两侧都 surge 会让活节点冲到 6，两组不相交的 3 人组可以同时满足 quorum 并各自激活同一实体；两侧都先缩会跌到 2，低于 quorum。该不变量不计入已收到 SIGTERM 但仍在 gossip 里的 Terminating Pod，那部分尾项由运行期的 `kxed_fabric_placement_quorum_undersized` 兜底。

示例中的 `:local` image 只用于本地容器环境；registry 版本演示固定 `@sha256:` digest。全部 Pod 声明私网 metrics scrape 注解。`split` 回滚示例先应用不包含 public Service/Route 的 `stage-app` overlay，等唯一 `app` Pod ready 后再应用与入口匹配的最终 rollback overlay；`app` 可直接滚动收敛到一个 replica，但 `maxSurge: 0` 使旧 Pod 先全部终止，新 Pod ready 前 Service 没有 endpoint，需要停服窗口或先摘除外部流量。该流程是示例合同，不构成对实际控制器、云负载均衡器或生产变更窗口的验收。

## 22. 验证设计

验证从公开边界观察状态与副作用，不通过源码文本推断功能存在。不同层的测试承担不同故障模型：

| 层 | 证明目标 | 关键反例 |
| --- | --- | --- |
| Codec 与状态机 | 协议 round-trip、有界接纳、唯一状态转换 | 畸形输入、部分写入、重复和陈旧结果 |
| Plugin harness | 依赖、激活屏障、readiness、资源归属与逆序退出 | 启动失败、panic、超时与晚到 work |
| Task 与 SQL adapter | 接纳、取消、终态、租约、恢复与容量释放 | cancel/result 竞争、旧租约写入、mapper/reducer 中断 |
| Livecell 与 Fly | 权威页面状态、授权、表单提交和事件去重 | 伪造 ID、跨租户、失效选择、重复动作与重挂 |
| 真实进程 | N=1/N>1 使用相同公开 API，故障后继续服务 | SIGSTOP、SIGCONT、SIGKILL、SIGTERM 与重启 |
| 仓库外 consumer | 发布包可独立使用，facade 与直接组合均可运行 | 缺失依赖、仅工作区可用的路径或私有 API |
| Release benchmark | 固定负载下的吞吐、延迟、资源与扩展收益 | 只计发送成功、内存与持久化混测、隐藏失败样本 |
| 部署验证 | 镜像、代理、manifest、协议与退出配置一致 | 静态渲染通过但真实连接或退出失败 |

测试归属见 [LAYOUT](LAYOUT.md#10-测试所有权)。本地门禁顺序与诊断操作只在 [贡献指南](../CONTRIBUTING.md#本地门禁) 维护。资源上限与生命周期预算见 [LIMITS](LIMITS.md)，性能阈值见 [BENCH](BENCH.md)，故障场景判据见 [RELIABILITY](RELIABILITY.md)，某次运行结果见 [验收记录](verification/README.md)。静态检查与真实进程证据分别判定。
