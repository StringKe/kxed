# 设计与取舍

[运行模型](README.md) · [插件](#33-plugin-组合内核) · [常驻对象](#12-resident-放置与接管) · [指标](#18-readinessmetrics-和日志) · [进程退出](#19-退出设计)

## 1. 设计目标

一次 HTTP 请求可能写入任务、触发事件，再通知在线用户。它们共享上下文、配置和停机顺序。单实例用本地调用，多实例才需要发现成员、转发消息。

共享运行时也意味着共享资源。每类工作分别限制排队数量、消息大小和等待时间，具体数值见[容量限制](../reference/LIMITS.md)。

## 2. Workspace 和依赖方向

应用通过 `kxed` 取得默认实现。运行时通过接口接入集群传输，业务代码无需知道节点标识。Livecell 的页面和组件由宿主接入应用生命周期。各包的职责见[仓库布局](../maintainers/LAYOUT.md)。

## 3. Facade 和 prelude

`kxed::prelude` 只导出常用宏、类型和扩展 trait。其他类型按主题组织，减少不同模块之间的名字冲突。完整路径见[公开导出](../reference/SPEC.md#公开名字与-prelude)。

- 应用不用单独依赖基础库。facade 提供自己的 `kxed::http`，并重导出 `bytes`、`serde`、`serde_json`、`metrics` 与 `tracing`。`kxed::tokio` 的 `main` 与 `test` 宏自带 `crate = "kxed::tokio"`，因此也不用依赖 `tokio`。
- 派生宏不要求应用依赖 serde 或 garde。上游 serde 派生宏硬编码 `extern crate serde`，所以 `kxed-macros` 生成一个同字段的结构，再用 `remote` 转发。`kxed::prelude::Validate` 展开到 `#core::__garde::Validate`，没标注的字段默认跳过，不用手写 `#[garde(skip)]`。
- 过程宏展开后只引用 `kxed::__private`，公开模块调整位置时不受影响。`TaskPlugin`、`ResidentPlugin` 等装配用的 SPI 留在各自的能力包里。
- 各种上下文不实现到 `AppCtx` 的 `Deref`，`AppCtxAccess` 基于 `AsRef<AppCtx>` 实现。`TaskCtx` 与 `ResidentCtx` 没有请求上下文，如果能直接调用 `ctx.identity()`，只会拿到 `None` 而没有任何提示。
- 配置从 `App::new().config(ConfigLoader)` 传入，依赖用 `App::provide_with(|config| ..)` 构造，`main` 不用预读配置。`config check` 与正式启动按同一套不可变的 `ConfigRepository` 判断。

公开错误类型统一是 `#[non_exhaustive]`，跨 crate 的 `match` 必须带通配臂。没带属性的公开错误枚举与 struct（名字以 Error 或 Err 结尾）必须列在下面「不加属性」一段，docs-check 按文件逐个核对。带属性的类型按所属列出：

- core（请求、身份与插件）：`Reject`、`PushError`、`GuardNameError`、`IdentitySetError`、`IdentityError`、`AuditError`、`AuthzError`、`DenyReason`、`PluginHarnessError`、`PluginError`、`AppErr`、`ArgError`、`ErrorSurface`、`BodyLimitError`、`MultipartError`、`WsError`、`RawPathError`、`ExtensionError`
- core（配置、密码学与 Webhook）：`ConfigError`、`ReportingError`、`CryptoError`、`BlindIndexKeyError`、`SignatureError`、`AppKeyError`、`TableNameError`、`WebhookScheme`、`WebhookConfigError`、`WebhookSecretError`、`EventEmitError`
- duration：`Error`
- utils：`EncodingError`、`CompressionError`、`CipherError`、`TimeError`、`IdError`、`MoneyError`、`UrlError`、`CidrError`
- facade 与 web-site：`EmitError`、`DispatchError`、`LoggingError`、`SitemapError`、`HeadTagError`、`TcpClientError`、`UdpRpcError` 与 `testing` 的 `TestWsError`
- resident：`ResidentCallError`、`ResidentError`、`ResidentRegistrationError`、`ResidentIdError`、`WireError`、`ResidentSettingsError`
- Task（提交与控制）：`TaskSubmitError`、`TaskStatusError`、`ResultReadError`、`TaskControlError`、`QueueControlError`、`MaintenanceError`、`MaintenanceSnapshot`、`TaskLookupError`、`CronScheduleError`、`CronReadError`、`CronTriggerError`、`CronControlError`、`CronLookupError`、`CronReconcileError`
- Task（注册与存储）：`MapEmitError`、`TaskStoreError`、`TaskKeyError`、`TaskOptionsError`、`TaskRegistryError`、`TaskRegisterError`、`TaskServiceError`、`TriggerError`、`TaskFailure`、`TaskOutputError`、`TaskSettingsError`
- Task（ID 与游标解析）：`ParseTaskIdError`、`ParseCronScheduleIdError`、`ParseCronOccurrenceIdError` 与 `ParseDeadLetterCursorError`
- Event：`EventJsonError`、`RuntimeEmitError`
- Presence：`PresenceStartError`、`PresenceShutdownError`、`TopicMembersError`、`BroadcastError`
- Fabric 交给 Presence 适配：`UserPushError`
- Security：`SecurityRejectReason`、`RateLimitError`、`RateQuotaError`
- plugin（存储、认证与外呼）：`SiteMountError`、`DnsError`、`CloudFrontError`、`CloudFrontErrorKind`、`DnsVerdict`、`AwsSigV4Error`、`ObjectStoreError`、`TusError`、`AuditPipelineError`、`AuditTablesError`、`AuthError`、`AuthTablesError`、`AuthzTablesError`、`OAuthError`、`OAuthProviderError`、`OtpError`、`PasskeyConfigError`、`PasskeyStoreError`、`PasswordVerifyError`、`TotpError`、`CsrfError`、`CacheError`、`IdempotencyConflict`
- plugin（设备与投递） `DeliveryError`、`DeliveryTablesError`、`DeviceLeaseError`、`DomainEventError`、`DrawError`、`LedgerError`、`LedgerTablesError`、`BatchFlushError`、`BatchIngestError`、`DeviceError`、`JsonRpcClientError`、`JsonRpcProtocolErrorKind`、`MailError`、`MeshError`、`MeshScopeError`、`NshError`、`NshPlatform`、`NshTablesError`、`WebSsrError`
- plugin（查询与报表） `RangeBound`、`ReliablePushTablesError`、`RestrictedMcpAuthError`、`RestrictedMcpIdentity`、`RestrictedMcpRequest`、`RollupError`、`SpreadsheetError`、`TiFlashOutcome`、`UnmarkedSourceWriteError`、`WebhookOutboxError`、`WebhookTablesError`、`WebhookTransportError`、`InboundWebhookError`
- plugin（开关、检索与会话）：`FeaturesError`、`IpError`、`RedisError`、`SlotLeaseError`、`SearchError`、`NotifyError`、`WebPushError`、`FcmError`、`SmsError`、`SmsDeliveryStatus`、`SmsReportOutcome`、`RollbackError`、`TimedTransactionError`、`HttpClientError`、`SessionError`、`ParseSessionKeyError`、`SettingsError`、`SettingsFieldKind`、`SettingsTablesError`、`StateMachineError`、`StoreError`、`ConsensusError`、`FlowError`
- Livecell：`DocumentError`、`I18nError`（`kxed-livecell`）、`AssetDirError`、`AddressError`、`MountError`（应用的页面注册与 Fly 路由表返回它）、`LiveError`、`CommandError`、`RuntimeError`（应用只按 `LIVECELL.md` 列出的变体判断），`AccountLifecycleEvent`，`SubmitRejection`、`SubmitRejectionKind`，`SseWriteError`，统一渲染钩子类型（`RenderHookSlot`、`HookScope`、`HookLayoutKind`、`HookResourcePageKind`、`HookAccountPageKind`、`HookPayload`、`DocumentHook`、`ShellHook`、`PageHook`、`ResourceHook`、`TableHook`、`FormHook`、`DashboardHook`、`AccountHook`、`OverlayHook`），host adapter 的 `PageCallError` 与 `FlyAccountResourceError`
- SDUI：`RecordError`、`TreeError`、`GlobalSearchError`、`FilterValueError`、`FilterValueErrorKind`、`FieldHookError`
- i18n：`I18nError`、`MessageSourceProblem`（`kxed-i18n`），客户端文案发布的 `MessageReleaseError`
- Fly：`AccountError`、`AccountTablesError`、`ApiTokenError`、`StoreError`、`ResourceError`、`SheetError`、`TimezoneError`

以下类型不加属性。`TaskOutcome` 的五个终态与 Task 取消的结局 `CancelOutcome`、`CronCancelOutcome` 不会再增加取值。Fabric SPI 的 wire 枚举由 wire golden 锁定。框架内部合同与固定协议体的错误也不加，包括：

- livecell runtime 与 host adapter 之间的 `ProtocolError`（host adapter 穷尽匹配以免漏映射状态码）
- Presence 的 `FrameJsonError`、`FrameDeliveryError` 与 `FrameSink` 的 `FrameSendError`
- `#[doc(hidden)]` 的 `EventWireError`、`HandleFailure`、`DispatchRemoteError`
- Task 与 Mesh 的 SPI 错误 `RemoteExecuteError`、`CronHandoffError`、`MeshHandlerError`、`MeshAskError`
- Fabric 模块（`kxed-runtime`）内部的 `CodecError`、`AskError`、`AckError`、`AskHandlerError`、`FabricConfigError` 与 `LocalPushError`（应用不直接依赖，facade 只在宏私有路径再导出 `AskHandlerError`）
- 电子表格逐行导入回执数据载体 `ImportRowError`（业务回调需字面量构造）与 JSON-RPC 2.0 固定 `{code, message, data}` 协议错误体 `JsonRpcError`
- 持久事件投递内部任务错误 `DurableDeliveryError`、Outbox HTTP 投递错误结构 `HttpDeliveryError` 与集群传输协议握手版本不匹配错误 `VersionMismatchError`
- `kxed-view-core` 响应式运行时内部错误 `RuntimeError`（封闭的 6 变体运行时约束错误，与 `kxed-livecell` 带 `#[non_exhaustive]` 的 `RuntimeError` 区分）
- RFC 9110 单段 Range 解析错误 `RangeError`（封闭的 2 变体协议语义错误：`InvalidSyntax` 与 `Unsatisfiable`，静态文件与对象存储下载路径穷尽匹配区分 200 与 416）

字段全部公开的 `pub struct *Config` 也必须带 `#[non_exhaustive]`，通过配置加载或 `Default` 加 `with_*` 构造。这样新增配置键不会让下游编译失败。例外是 `app_access_policies` 的入参 `AppAccessPolicyConfig`：它不从配置加载，调用方用字面量逐项写明放行范围，新增字段时下游编译失败，以便重新确认授权。

### 3.1 Router

底层的 `kxed::http::CoreRouter` 立即执行 `layer`，只包裹调用前已注册的路由，顺序写反就会漏掉后面的路由。
`kxed::http::Router` 先记下 `layer`，等分组闭包返回或顶层路由表完成时，再按 `route_layer` 包裹该范围的全部 HTTP 路由。因此 `layer` 写在哪一行都一样。
- `group(prefix, |r| ..)` 把完整路径逐条写进路由表，`./app routes` 能全部列出。`nest_http` 只记录挂载点。
- `/healthz`、`/readyz` 与 `/metrics` 是保留路径。显式注册或经 `merge_http` 占用它们时，启动返回错误而不会 panic，已启动的插件按逆序清理。

### 3.2 App 单实例

集成测试常在同一进程内连续启停多个 `App`。如果用进程级全局变量保存服务句柄，后一个测试会用到前一个测试的服务。

进程级的只有 `APP_SLOT` 互斥锁，它让同一时刻至多运行一个生产 `App`。Task、Event、Resident、push 与 dispatch 的服务实例都放在当前 `AppCtx` 持有的 `AppState` 里，停机时一起释放。

### 3.3 Plugin 组合内核

如果停机时逐个插件一次关完，上游还在处理请求，下游的连接池可能已经关闭。
因此停机按依赖的逆序走三轮：`begin_drain` 停止接收新工作，`drain` 等在途工作结束，`shutdown` 释放连接。启动用 `build`、`start` 和 `ready` 三个阶段。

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

```mermaid
flowchart LR
    register["register"] --> resolve["resolve graph"] --> build["build"] --> start["start"] --> ready["ready"] --> activate["activate"] --> admit["admit"]
    failure["failure"] --> fail_begin["reverse begin_drain"] --> fail_finish["reverse drain"] --> fail_shutdown["shutdown"] --> failed["failed"]
    active["active"] --> draining["draining"] --> stop_begin["reverse begin_drain"] --> stop_finish["reverse drain"] --> not_accepting["accepting false"] --> stop_shutdown["shutdown"] --> stopped["stopped"]
```

- `declare` 收集 `require`、`require_capability`、`provide_capability` 与软顺序 `after`。`PluginRun` 只在 `start` 允许 `provide`，只在 `ready` 允许 `seal_http_pipeline`。钩子返回后，这个上下文就不能再用来登记。
- 全部 `ready` 通过后，框架对 `PluginRun::spawn` 登记的每个常驻协程 `poll` 一次。有协程提前返回、返回 `Err` 或 panic 时，启动中止并逆序回滚。全部返回 `Pending` 后，才进入 `Active` 并接收外部请求。
- 每个插件经 `PluginTasks` 至多同时持有 1024 个受管任务。`spawn_blocking` 使用全进程共用的线程池，有 1..=32 个线程，队列长 1024。停机到期时取消排队项，不再等待正在运行的闭包，进程可以照常退出。
- `begin_drain` 整轮占剩余预算的 25%，按插件数均分。插件用 `PluginStop::slice(fraction, floor)` 切出自己的子预算。总期限已经用完时，每个清理钩子仍会先被 `poll` 一次，能同步完成的释放不会漏掉。
- 运行状态分成三个标志。`activation` 表示全部插件已启动，`admission` 表示插件准入仍打开，`operational` 表示运行时还能执行调用。排空期间三者都保持打开，新的外部请求另由排空标志拒绝。

### 3.4 HTTP request pipeline

如果安全、会话、认证、授权和业务中间件按插件注册的先后叠加，换一下注册顺序，未认证的请求就可能进入业务，或者限流扣错次数。

因此顺序由固定的阶段决定，与注册先后无关。Transport 在 `ready` 时从内到外套好全部中间件并封存（seal），之后不能再登记。处理请求时直接调用套好的服务，不用再加锁查登记表。

```mermaid
flowchart LR
    error_pages["ErrorPages"] --> security["Security"] --> session["Session"] --> authentication["Authentication"] --> authorization["Authorization"] --> hooks["ApplicationHooks"]
```

图中没有画出 `RequestScope`。它在 `Security` 内侧、`Session` 外侧，供写后读主库这类按请求记录状态的中间件使用。

全部阶段之外还有一层请求准入。它沿用或生成 `x-request-id`，提取 W3C `traceparent`，再注入 `RequestContext`。`RequestContext` 内部用 `Arc` 共享，存放各 guard 的 `IdentitySet`、截止时间与取消令牌。下游的日志字段和 panic 捕获都由这一层统一处理。

| Plugin | 底层依赖 | 流水线与状态设计摘要 |
|---|---|---|
| `SecurityPlugin` | 原生中间件、governor | HTTP 与 WS 升级走同一组检查，顺序见表后说明。`trusted_proxy.policy` 默认 `unset`，公网监听必须显式选 `peer` 或 `forwarded_headers`（见 [SECURITY](../../SECURITY.md#http-与-websocket-默认防线)） |
| `SessionPlugin` | Tower Sessions、SeaORM、SHA-256、AES-256-GCM | `new()` 按 `session.backend` 的 `memory`、`redis`、`database`、`cookie`（缺省 `memory`）选 `MemorySessionStore`、`RedisSessionStore`、`SqlSessionStore` 或 AEAD 加密 Cookie 会话。服务端存储只存会话 ID 的 SHA-256 摘要 |
| `AuthPlugin` | SHA-256、SeaORM、jsonwebtoken、Argon2 | 认证记录存在服务端，可以撤销，与会话数据分开。并发请求写回旧会话时，不会恢复已登出的身份。可选 JWT，Argon2 校验有并发上限 |
| `CedarAuthorizer` | Cedar | 判断主体、动作和资源是否匹配策略，列表过滤和单条操作共用规则，见[授权设计](AUTHZ-CEDAR.md) |
| `CachePlugin` | Moka、Fred | 内存后端用 Moka，同时限制字节数与条数，每 300ms 维护一次。Redis 后端的键带代次，格式为 `kxed:cache:<prefix>:<gen>:<key>`。`invalidate_all` 只递增代次，不扫描全库 |
| `RedisPlugin` | Fred | URL 上限 8192B，空 URL 不建池。命令缓冲有上限，并定期探测连接是否健康 |
| `TemplatesPlugin` | MiniJinja | 按扩展名决定 HTML/XML 是否自动转义，以及响应的 `Content-Type`。开发时按文件指纹重新加载模板 |
| `SeaOrmPlugin` | SeaORM | URL 上限 8192B。取连接时不 ping，由后台定期探测并更新就绪状态。停机时优雅关池 |

`SecurityPlugin` 先判断 WS Origin、CORS 与无状态 CSRF，被拒的请求不扣限流令牌。通过后还原可信代理 IP，再执行分档限流与请求体限制。

### 3.5 Config Repository

如果只承认运行时注册了的插件的配置段，那么按条件注册插件时，`config check` 与正式启动对「未知字段」的判断会不一致。

因此配置段在编译期认领。编入当前二进制的每个 `#[derive(ConfigSection)]` 都认领自己的顶层命名空间。`config.strict = true`（默认）时，没有类型认领的顶层段会触发 `ConfigError::UnclaimedNamespaces` 并拒绝启动，环境变量前缀写错也能在这里发现（详见 [配置参考](../reference/CONFIGURATION.md#section-的归属)）。

### 3.6 进程内状态的降级信号

内存缓存、内存会话或本地 SQLite 在单机上够用，扩到多副本后各进程的数据就不一致了。但进程在运行期才加入集群时，如果因此让 `/readyz` 失败，全部实例会同时退出流量。

框架用 `ProcessTopology` 记录进程是否与其他进程并行运行，记下后不会退回单机。以下情况都算：

- 配置了 `fabric.seeds`，或 `fabric.discovery.mode` 不是默认的 `none`。
- 设置了 `server.multi_process`，或把角色拆成 `web` 与 `worker`。
- 运行期经 gossip 发现了其他成员。

启动时已经符合前两种情况的进程，如果用了进程内后端，又没有在 `fabric.allow_process_local` 中列出，就拒绝启动。运行期才加入集群时只写 warn，`/readyz` 保持可用。会话、缓存、任务存储与 Livecell 上传还会把各自的 `*_degraded` 指标置 1。Livecell 本地上传不能豁免，集群里必须使用共享对象存储。

## 4. 宏和 registration

宏在编译期生成静态描述符，由 `inventory` 收集。框架不扫描源码目录，也不用 `build.rs` 生成注册表。

### 4.1 `#[task]`

`#[task]` 标注在 `impl NormalTask`、`impl MapTask` 或 `impl MapReduceTask` 块上。模式、输出、错误与子任务类型都从 trait 签名得出，不用在结构体属性里再写一遍（参数见 [TASK 第 1 节](../../crates/runtime/docs/TASK.md#1-封闭类型和声明)）。

消息和存储记录用 `kxed_core::key_of(name)` 算出的 64 位键识别任务，不用人工分配编号。名称缺省直接取类型名，不含 crate 与模块路径，所以同一任务编进不同的二进制时名称不变（见 [SPEC 第 7.12 节](../reference/SPEC.md#712-跨进程名字与改名)）。

### 4.2 `#[event]` 和 `#[on]`

`#[on(E)]` 默认用 `OnDelivery::Once`，只在发布事件的实例上执行一次。这样应用从单实例扩到 N 副本时，发信或写库不会变成 N 次。要让每个实例都刷新本地缓存时，显式声明 `every_process`。

`#[on(E, durable)]` 使用持久 Task 存储，每次 `ctx.emit` 为各订阅者提交一个 `kxed.event.durable` 任务。带 `.within(&txn)` 时，同一事务再写一条 `after commit` 记录，内存订阅也要等事务提交后才触发。

`every_process` 订阅函数里不能再提交 Task 或 `emit`，否则 N 个实例会各产生一份。框架用 task-local 标记识别这种调用并拒绝。

### 4.3 `#[dispatch]`

首参为 `&AppCtx` 的异步函数标注后，可以在本机或其他节点执行，调用方写法相同。全部函数共用 `DISPATCH_KIND`，按 8 字节函数键区分。参数与返回值用保留字段名的 CBOR 编码，滚动升级时新增字段可以配合 `#[serde(default)]`。

选中本机时不走 TCP，也不组装信封。64KiB 帧长校验、非平凡类型的编解码往返和审计操作者的隔离照常执行，所以单机与跨机的行为一致（见 [SPEC 第 7.8 节](../reference/SPEC.md#78-result-dispatch)）。

### 4.4 `#[derive(Command)]` 与命令层

`#[kxed::main]` 把运维命令放进应用自己的二进制，不用另外维护一个管理程序。

`kxed-core` 只保存静态的 `CommandRegistration`，clap 依赖只在 `kxed` facade 里。标了 `#[command(owners = [P])]` 的命令，只在对应插件已注册时出现。

离线档不启动应用插件，但有的命令仍会联网，例如 `stat --remote` 查询管理端点。普通 `stat` 需要读取任务存储，和其他启动档命令一样在隔离的命令进程里执行。

### 4.5 Procedure 流水线与 REST 投影

如果为 REST、RPC、WebSocket、MCP、gRPC 与桌面 IPC 分别手写 handler，某个入口就容易漏掉鉴权、限流、参数校验或对象级权限。

`#[query]`、`#[mutation]` 与 `#[subscription]` 把函数变成同名的单元结构，原函数体不能直接调用。外部入口与进程内 `ctx.call` 都要经过 `kxed_runtime::procedure::execute` 的固定 8 步。每步的失败结果见[执行流水线](../reference/PROCEDURE.md#4-固定-8-步执行流水线)，顺序如下：

身份解析 -> 暴露面检查 -> 角色权限 -> 近期密码确认与入口限流 -> 输入与上传令牌校验 -> `Found<E>` 记录绑定 -> `Policy` 对象授权 -> 目标位置执行

REST 的输入由框架拼成一个对象。先取 JSON 请求体，`GET` 不接受请求体，`POST`/`PUT`/`PATCH`/`DELETE` 可以带。再写入查询串，按输入类型的规范化 JSON Schema 转成标量或数组。路径参数（如 `{id}`）最后写入。同名的标量字段以后写入的为准。

调用成功时，`/_rpc` 固定返回 HTTP 200，生成的各语言客户端可以用同一种方式解析。REST 路由可以改用 `201 Created`，或没有响应体的 `204 No Content`（见 [Procedure 参考](../reference/PROCEDURE.md)）。

## 5. Runtime 和私有 assembly

全部插件的启动和停机都由 `PluginManager` 安排。`FabricKernel` 不是插件，它最先启动，再把私有的 `FabricHandle` 与 `FabricState` 交给内置能力插件。图中实线为 `require` 强依赖，虚线为 `after` 顺序边：

```mermaid
flowchart LR
    handle["FabricHandle"] --> presence["PresencePlugin"]
    handle --> event["EventPlugin"]
    handle --> resident["ResidentPlugin"]
    presence --> view["RuntimeViewPlugin"]
    event --> view
    task["TaskPlugin"] -.-> view
    state["FabricState"] --> view
    view -.-> custom["应用与官方插件"]
    custom -.-> mailbox["MailboxPlugin"]
    view --> mailbox
    mailbox --> transport["TransportPlugin"]
    state --> mailbox
```

| 内置 Plugin | 启动期（build / start / ready）所有权 | 停机期（begin_drain / drain / shutdown）所有权 |
|---|---|---|
| `PresencePlugin` | 连接归属表、单持有者 LWW 路由与成员跟踪状态 | 发送最终退场同步帧并清理映射 |
| `EventPlugin` | 类型化订阅队列、编解码桥与消费协程 | 关闭接纳、排空在途事件并回收消费协程 |
| `ResidentPlugin` | 实体槽位、放置视图监听、租约续期与邮箱协程 | 拒绝新激活、以 `Shutdown` 停用实体并等待接任者视图更新 |
| `TaskPlugin` | 任务与 Cron 注册表、队列、图协调器与存储适配器 | 停止接收新任务，等在途任务与子图结束，归还许可 |
| `RuntimeViewPlugin` | 组装面向 handler 的受限 `Runtime` 视图与指标渲染器 | 清理运行时视图状态 |
| `MailboxPlugin` | 按精确 wire kind 安装内部 tell/ask 路由表 | 先等 Task 收尾，再停止接收新的路由调用，等在途处理结束 |
| `TransportPlugin` | 绑定运维端口及配置开启的 HTTP/WS/TCP/UDP 监听器 | 撤回就绪态、停止 accept、排空请求与长连接 |

`MailboxPlugin` 启动时排在 `TaskPlugin` 与自定义插件之后，所以停机时比它们先 `drain`。但在途的持久子图与内存 Cron 交接还要用跨节点路由，因此 `MailboxPlugin` 会先让 Task 收尾，再关闭路由。

## 6. HTTP 和 WebSocket 实现

- accept 循环由框架基于 `hyper` 实现，连接用 `TaskTracker` 跟踪。支持 TLS、证书后台轮换与 HTTP/2，独立 WS 端口与运维端口只用 HTTP/1。
- 同时处理的业务请求默认至多 4096 个，响应体发完才归还名额。运维端点另有 64 个名额。`HandlerDeadline` 不计入等待请求体的时间。
- gRPC 按 5 字节帧头核验 `server.http.grpc.max_message_bytes`，停机时在排空期限前写出 `grpc-status: 1`。`Sse::new` 和 Livecell 内置 SSE 路由会发送 `kxed.drain`。自定义 SSE 需要[接入停机信号](../reference/SPEC.md#51-http)。
- WebSocket 的单帧与单消息上限是 64KiB。每条连接至多预读 1 帧，handler 处理不过来时就停止读取。出站队列至多 256 项且 1MiB。
- 广播时，`ClientFrame` 用 `OnceLock` 缓存 JSON，只序列化一次。发给 `N` 条连接时每条只增加引用计数，不复制内容。

| 连接存活兜底机制 | 适用平台 | 触发行为 |
|---|---|---|
| 内核 TCP keepalive | 全平台 HTTP/WS 与业务 TCP（30s 空闲，3×10s 探测） | 发送缓冲为空时探测断网对端并回收连接槽 |
| `TCP_USER_TIMEOUT` | Linux 与 Android（60s） | 有未确认出站字节持续 60s 时由内核直接断开 |
| 应用层写超时与固定 Ping | 全平台 WS 与 TCP 写协程（单次写上限 60s） | WS 按 `read_idle_timeout / 4`（至多 15s）发 Ping，读空闲到期即断开 |

## 7. 业务 TCP 实现

- `App::tcp(name, TcpService)` 接受连接前，先检查全局与来源的连接配额。每条连接有自己的编解码器，默认用小端 `u32` 长度前缀，帧内容上限 64KiB，可用 `with_codec` 替换。
- 默认编解码器用 `IoSlice` 一次写出至多 32 帧。
- 出站数据全进程共用 64MiB 预算。余量低于 16MiB 时，积压已达 256KiB 的连接不能再入队，剩下的预算留给积压少的连接。
- 队首帧排队超过 120s，或积压持续 120s 不低于 256KiB 时，连接被断开并归还预算。
- 服务端正常关闭连接时，先关写端，再用至多 1s 读掉对端至多 1MiB 数据（lingering close），防止内核发 RST 让对端丢掉尾帧。同时进行的至多 256 个，超出时直接关闭。

## 8. 业务 UDP 实现

- 收到数据报时不为每个包新建协程。每个 `App::udp(name, UdpService)` 复用一块接收缓冲，用 `FuturesUnordered` 同时处理至多 256 个数据报，出站队列有 256 个位置。
- UDP 源地址可以伪造，攻击者能借服务端把放大的流量打给别人。因此回复额度取决于来源是否已完成业务认证并调用 `bind(uid)`，见下表。
- 已绑定的地址存在 64 个分片里，默认至多 4096 个。后台每次清理一批空闲项。

| 来源绑定状态 | 回复字节限制 | 超限处置与指标 |
|---|---|---|
| 尚未调用 `bind(uid)` | 普通处理器的累计回复预算为入站长度的 3 倍。已识别的公开契约可获得[结构化错误的回复额度](../reference/SPEC.md#62-业务-udp) | 拒绝发送并返回 `Reject::TooLarge`，累加 `kxed_udp_reply_reject_total{reason="amplification"}` |
| 已完成业务认证并 `bind(uid)` | 解除 3 倍放大限制，受单包 65507B 与每地址 1MiB 驻留预算约束 | 正常入队发送 |

## 9. 连接、Presence 和 topic

### 9.1 本机连接表

本机 `ConnMap` 分成 64 个分片，保存 `Uid -> Arc<[ConnEntry]>`，修改时复制一份新的列表。发送时在锁内只克隆一个指针，序列化与入队都在锁外进行。连接关闭由一个原子标志触发，最长用 1s 写完剩余数据。连接名额与路由各释放一次，不会重复。

### 9.2 Single-owner LWW Presence

各主机的时钟不完全一致。如果只比较时间戳，用户断线后重连到时钟略慢的节点，新路由会输给旧路由。

集群的 `PresenceTable` 为每个用户只保留一个持有者，后写入的胜出（LWW）。先后由混合逻辑时钟的序号决定，不要求各主机时钟严格同步。全表上限 262144 条，uid 共占至多 64MiB。

- 序号高 48 位是墙钟毫秒，低 16 位在同一毫秒内自增。收到远端序号后，本机时钟用 `fetch_max` 推进到不小于它。序号超前本机墙钟 24 小时以上的帧以 `NoRoute` 拒收。
- 远端接管某个用户的路由时，本机默认不强制断开旧连接，只把该用户记入「被顶替集合」，集合有容量上限。如果远端持有者随后下线，本机每 250ms 一次的对账会为仍存活的连接重发 `Put`，用户又能收到推送。
- 推送时找不到路由，就向全部候选节点发送并等待确认，同一 uid 每秒至多 4 次。等待超时返回 504 `PushError::Unconfirmed`。
- 新节点加入时，以及每隔 5s，节点间用 `Begin/Entry/End` 分段发送快照。已删除的条目由墓碑表记录，不会被旧快照恢复。

快照失败按阶段计入不同的指标：

| 快照握手阶段 | 异常指标归类 |
|---|---|
| `Begin` 帧收到 `NoRoute`（身份或时钟超界） | `kxed_presence_sync_failure_total{reason="no_route"}` |
| `Begin` 通过后 `End` 帧收到 `NoRoute`（条目不全或墓碑溢出） | `kxed_presence_sync_failure_total{reason="incomplete"}` |

### 9.3 Topic

客户端的主题订阅表只存在本机，主题名在各连接间用 `Arc<str>` 共享。每连接至多订阅 256 个主题，全进程默认至多 65536 条，主题名共占至多 16MiB。

`broadcast` 先发给本机订阅者，再向每个存活的远端节点发一帧 `Dest::Topic`。本机订阅表分成 64 个分片，修改时复制，发送时不持锁。服务端事件的 `KIND_EVENT` 帧不再发回本机，避免订阅者重复执行。

## 10. Task 实现

持久与显式内存 Task 的准入、租约续期、组提交、Cron 放置与子图重排实现见 [TASK 第 9 节](../../crates/runtime/docs/TASK.md#9-实现)。

## 11. Result dispatch 和 Event

### 11.1 Result dispatch

`#[dispatch]` 在开启了 `tasks.execution.enabled` 的存活节点中选负载最低的一个。本机也能执行且空闲时，直接选本机，不加锁。本机负载是采样的队列深度加正在执行的数量。远端负载取采样队列深度与本机已发往该节点的在途数中较大的一个，避免重复计算。

调用端与执行端都使用 `dispatch.timeout`（默认 5s）。应答用不同的标签区分业务 `Err(E)` 与基础设施错误。应答无法解码时返回 502 `dispatch_reply_undecodable`。

### 11.2 Event

每个 `#[on]` 订阅者有自己的队列，至多 256 项且 1MiB。全进程的队列共用 64MiB 预算，同一事件发给多个订阅者时共享一份 `Bytes`，只计一次。普通订阅单次执行受 `event.handler_timeout`（默认 30s）限制，停机时的等待时间见[第 19.1 节](#191-drain-阶段等待点)。

跨节点的事件帧以 5 字节标识开头，后面是事件名和 CBOR 内容，接收方直接引用原帧，不复制内容。坏帧会写限频日志，并计入 `kxed_event_wire_reject_total` 或 `kxed_event_decode_reject_total`。

## 12. Resident 放置与接管

候选集计算、视图一致性 quorum、进程租约、接管握手与存储条件写栅栏的实现见 [RESIDENT 第 11 节](../../crates/runtime/docs/RESIDENT.md#11-放置与接管实现)。

## 13. Fabric 本机路径

同进程消息免过内核协议栈的内存直通实现见 [FABRIC 第 1 节](../../crates/runtime/docs/FABRIC.md#1-本机路径)。

## 14. Fabric 成员和 mesh

集群如何找到其他节点、判断谁在线、复制业务状态，由不同接口负责。

| 问题 | 接口 | 选择 |
| --- | --- | --- |
| 到哪里找节点 | `PeerDiscovery` | 静态地址、DNS、UDP 组播、共享存储心跳或自定义发现 |
| 哪些节点在线 | `MembershipBackend` | 默认用 `ChitchatMembership` 交换加密 UDP 消息。无 UDP 时可用 `StaticMembership` 或自定义实现 |
| 哪些状态需要复制 | `ConsensusPlugin` | 单机用 `StandaloneEngine`，多节点用 `RaftEngine`。业务可在状态机上实现分布式账本 |

共识插件分别通过 `ConsensusEngine`、`ConsensusTransport`、`LogStore` 和 `StateMachine` 接入引擎、传输、日志与业务状态。

chitchat 如何得出成员列表、怎样更换发现方式、节点两两之间的加密 TCP 会话如何管理，见 [FABRIC 第 2 节](../../crates/runtime/docs/FABRIC.md#2-成员和-mesh)。

## 15. Fabric frame 和队列

帧编码、分级信用窗口、优先级写出与批量确认的实现见 [FABRIC 第 3 节](../../crates/runtime/docs/FABRIC.md#3-frame-和队列)。

## 16. Process capability 组合

应用在每个进程加载相同的插件图。`server.role` 和单项开关共同决定哪些工作可以在本进程执行。对端能力位在会话 `Hello` 阶段确定。调用方在入队前排除不具备相应能力的节点，减少无效转发。

下表说明每个开关控制哪一部分。实际取值还要应用[角色限制](../reference/SPEC.md#103-配置派生能力)。例如 `web` 进程即使保留默认的执行和调度开关，也不会领取任务。

| 运行组件 | `server.public.enabled` | `tasks.execution.enabled` | `tasks.scheduling.enabled` |
|---|---|---|---|
| 业务 HTTP / WS / TCP / UDP | 控制是否绑定与挂载 | 不影响 | 不影响 |
| 连接归属与在线表 | 控制是否接纳外部连接 | 不影响 | 不影响 |
| `TaskPlugin` | 始终运行（保留提交与查询） | 控制 Normal 与子任务领取 | 控制 Cron 扫描与子图协调 |
| `ResidentPlugin` | 始终运行 | `residents.hosting.enabled` 的前置条件 | 不影响 |
| `EventPlugin` / `PresencePlugin` / `FabricKernel` | 始终运行 | 始终运行 | 始终运行 |
| `TransportPlugin` | 决定是否接收业务连接。运维和[独立监听](../reference/HTTP.md#独立-http-监听)另有绑定条件 | 不影响 | 不影响 |

## 17. 配置和地址

没有配置 `fabric.seeds` 时，Fabric 默认绑 `127.0.0.1:0`，由系统分配临时端口，同机运行多个应用不会冲突。没有 `seeds`、只把 `fabric.discovery.mode` 设为 `"multicast"` 或 `"storage"` 时也一样。配置了 `fabric.seeds` 时，默认取 `127.0.0.1:7900` 与 `7901`。`fabric.discovery.mode = "seeds"` 必须同时配置 `fabric.seeds`，否则拒绝启动。

多节点部署还有三项要求，详见 [Fabric 传输](../../crates/runtime/docs/FABRIC-TRANSPORT.md#失效检测与-session-生命周期的配置)：

- advertise 必须是对端能访问的单播地址。bind 用通配地址时，可由 `fabric.advertise_cidr` 或 `fabric.pod_ip` 补出。
- `fabric.node_id` 与 `fabric.generation` 要么都配置，要么都省略。`fabric.generation` 必须严格递增。
- `fabric.placement.quorum` 默认按 `expected_nodes / 2 + 1` 推导。

## 18. Readiness、metrics 和日志

### 18.1 Readiness

`/healthz` 只反映进程存活。`/readyz` 与 `kxed_ready` 用同一组实时条件判断，以下各项都满足才算就绪：

- 进程没有在停机，插件准入已打开，全部插件就绪且无故障。
- 应用登记的健康检查没有失败。
- Fabric 可以接收消息，监听任务正常运行。最近 10 秒内拒绝过其他协议版本的节点、放置视图又没有达成一致时，不算就绪。
- 承载 Resident 的进程已首次放行接管（`kxed_placement_takeover_settled == 1`）。放行后即使再次变化，也不会退出流量。
- 承载 Resident 的进程已得到一致的放置视图，之后没有连续降级超过 30 秒。

活节点超过 32 个时，只有 Resident 放置降级，`/readyz` 不受影响。否则第 33 个节点误加入就会让全站退出流量。

受管常驻协程或 Fabric 核心协程发生无法恢复的故障时，`Supervised::wait` 执行完整停机并以非零码退出，由守护进程重启。

### 18.2 Metrics

核心指标由框架直接输出 Prometheus 文本，不经过全局锁，名称与标签固定。应用用 `metrics` 写的指标与插件指标追加在后面。关闭某项能力后，它的核心指标仍会输出，值为 0。这样拆分进程角色后，监控面板与告警规则仍有数据（告警规则见 [`deploy/observability/README.md`](../../deploy/observability/README.md)）。

#### 18.2.1 核心运行时、Procedure、传输与 Fabric 指标

| 领域 | Series |
|---|---|
| Runtime | `kxed_ready`、`kxed_lifecycle_phase{phase}`、`kxed_plugin_ready{name}`、`kxed_plugin_failure_total{name}`、`kxed_connection_registry_entries`、`kxed_http_request_in_flight`、`kxed_http_request_limit`、`kxed_http_request_admission_reject_total{reason}`、`kxed_http_responses_total{class}`、`kxed_http_request_abandon_total{reason}`、`kxed_http_operation_in_flight`、`kxed_http_operation_limit`、`kxed_http_operation_admission_reject_total{reason}`、`kxed_handler_panic_total`、`kxed_handler_slow_polls_total{surface}`、`kxed_log_line_drop_total`、`kxed_error_report_drop_total`、`kxed_build_info{kxed_version,app_version,hello_version,revision,kxed_revision,panic_strategy}`、`kxed_http_grpc_stream_drain_cancel_total`、`kxed_http_request_duration_seconds{method,route,class}`、`kxed_http_handler_timeout_total`、`kxed_connection_limit`、`kxed_connection_in_flight`、`kxed_connection_admission_reject_total{protocol,reason}`、`kxed_connection_read_timeout_total{protocol,reason}`、`kxed_dispatch_schema_mismatch_total{reason}`、`kxed_shutdown_reject_total{surface}`、`kxed_shutdown_cancel_total{surface}`、`kxed_shutdown_redirect_total{surface}` |
| Procedure | `kxed_procedure_calls_total{name,transport,origin,outcome}`、`kxed_procedure_stream_frames_total{name,transport}` |
| Fabric | `kxed_fabric_tell_ok_total{target}`、`kxed_fabric_tell_busy_total{target}`、`kxed_fabric_tell_reject_total{reason}`、`kxed_fabric_handshake_reject_total`、`kxed_fabric_auth_reject_total`、`kxed_fabric_gossip_auth_reject_total`、`kxed_fabric_foreign_settle_total`、`kxed_fabric_dial_failure_total`、`kxed_fabric_accept_handshake_failure_total`、`kxed_fabric_accept_peer_reject_total`、`kxed_fabric_hello_version_mismatch_total`、`kxed_fabric_cluster_consistent_mismatch_total`、`kxed_fabric_session_close_total{reason}`、`kxed_fabric_silent_session_reap_total`、`kxed_fabric_accept_error_total`、`kxed_fabric_task_reject_total`、`kxed_fabric_task_failure_total`、`kxed_fabric_wire_shape_mismatch_peers`、`kxed_fabric_psk_accept_total{key}`、`kxed_fabric_gossip_accept_total{key}`、`kxed_fabric_psk_accept_configured`、`kxed_fabric_seed_resolve_failure_total` |
| Ask/ack | `kxed_fabric_ask_ok_total`、`kxed_fabric_ask_timeout_total`、`kxed_fabric_ask_in_flight`、`kxed_fabric_ack_in_flight`、`kxed_fabric_ask_table_full_total`、`kxed_fabric_ack_table_full_total`、`kxed_fabric_ask_peer_quota_full_total`、`kxed_fabric_ack_peer_quota_full_total`、`kxed_fabric_ask_reject_total{reason}`、`kxed_fabric_remote_ask_in_flight`、`kxed_fabric_ask_cancel_send_total`、`kxed_fabric_ask_cancel_receive_total`、`kxed_fabric_ask_cancel_unknown_total`、`kxed_fabric_ask_cancel_queue_reject_total`、`kxed_fabric_ask_cancel_tombstone_evict_total` |
| Mesh | `kxed_fabric_sessions`、`kxed_fabric_live_nodes`、`kxed_fabric_peak_live_nodes`、`kxed_fabric_over_capacity`、`kxed_fabric_credit{peer}`、`kxed_fabric_inbound_drop_total{reason}`、`kxed_fabric_placement_quorum_undersized`、`kxed_fabric_placement_silent_peers`、`kxed_fabric_placement_excluded_peers`、`kxed_fabric_mesh_tick_stall_total`、`kxed_fabric_user_convergence_fanout_total`、`kxed_fabric_user_convergence_suppression_total`、`kxed_fabric_user_convergence_acked_full_total` |
| Connection | `kxed_presence_uids`、`kxed_presence_uid_bytes`、`kxed_presence_admission_reject_total`、`kxed_presence_sync_failure_total{reason}`、`kxed_presence_sync_complete_total`、`kxed_presence_final_snapshot_abandon_total`、`kxed_presence_sync_failing_peers`、`kxed_presence_resync_request_total`、`kxed_presence_delivery_miss_total`、`kxed_presence_sequence_ahead_reject_total`、`kxed_presence_clock_rebase_total`、`kxed_presence_peer_decode_reject_total{operation}`、`kxed_connection_push_reject_total{reason}`、`kxed_connection_admission_reject_total{protocol,reason}`、`kxed_topic_memberships`、`kxed_topic_key_bytes`、`kxed_topic_admission_reject_total{scope}`、`kxed_topic_partial_busy_total`、`kxed_topic_wire_drop_total`、`kxed_topic_subscription_drop_total`、`kxed_topic_outbound_filter_panic_total`、`kxed_connection_wire_drop_total` |
| Event/UDP | `kxed_event_drop_total{name}`、`kxed_event_in_flight_bytes`、`kxed_event_admission_reject_total{scope}`、`kxed_event_decode_reject_total`、`kxed_event_panic_total`、`kxed_event_wire_reject_total`、`kxed_event_handler_total{name}`、`kxed_event_handler_seconds_total{name}`、`kxed_event_handler_in_flight{name}`、`kxed_event_handler_timeout_total{name}`、`kxed_event_durable_skip_total{name}`、`kxed_event_durable_handler_missing_records`、`kxed_udp_drop_total{reason}`、`kxed_udp_handler_in_flight`、`kxed_udp_bindings`、`kxed_udp_binding_limit`、`kxed_udp_binding_admission_reject_total{reason}`、`kxed_udp_reply_reject_total{reason="amplification"}`、`kxed_protocol_busy_total{protocol}`、`kxed_protocol_error_total{protocol}`、`kxed_connection_stall_evict_total`、`kxed_connection_write_timeout_total{protocol,phase}`、`kxed_listener_error_total{protocol}`、`kxed_http_linger_connections`、`kxed_http_linger_skip_total` |

#### 18.2.2 业务能力与官方插件指标

| 领域 | Series |
|---|---|
| Task | `kxed_task_ready_items`、`kxed_task_ready_bytes`、`kxed_task_scheduled_items`、`kxed_task_scheduled_bytes`、`kxed_task_running_items`、`kxed_task_roots`、`kxed_task_children`、`kxed_task_results_items`、`kxed_task_results_bytes`、`kxed_task_result_reserved_bytes`、`kxed_task_cron_schedules`、`kxed_task_cron_occurrences`、`kxed_task_start_total{mode,trigger}`、`kxed_task_terminal_total{mode,state}`、`kxed_task_reject_total{scope,reason}`、`kxed_task_attempt_total{outcome}`、`kxed_task_panic_total{phase}`、`kxed_task_storage_error_total{operation}`、`kxed_task_storage_operation_total{operation}`、`kxed_task_storage_operation_seconds_total{operation}`、`kxed_task_settlement_ignore_total{reason}`、`kxed_task_route_total{scope}`、`kxed_task_cancel_total{outcome}`、`kxed_task_result_read_total{outcome}`、`kxed_task_lookup_total{outcome}`、`kxed_task_group_commit_batch_total`、`kxed_task_group_commit_write_total`、`kxed_task_group_commit_open_seconds_total`、`kxed_task_group_commit_apply_seconds_total`、`kxed_task_group_commit_commit_seconds_total`、`kxed_task_group_commit_queue_wait_seconds_total`、`kxed_task_group_commit_lanes`、`kxed_task_group_commit_lanes_busy`、`kxed_task_control_reject_total{reason}`、`kxed_task_cron_occurrence_total{outcome}`、`kxed_task_cron_migration_total`、`kxed_task_cron_cancel_total{outcome}`、`kxed_task_cron_fence_total{outcome}`、`kxed_task_cron_tombstone_evict_total{state}`、`kxed_task_cron_corrupt_total`、`kxed_task_cron_reconcile_retire_total`、`kxed_task_cron_reconcile_failure_total`、`kxed_task_remote_execute_total{outcome}`、`kxed_task_handoff_total{outcome}`、`kxed_task_cron_seen_transfer_total{outcome}`、`kxed_task_cron_placement_unavailable_total`、`kxed_task_duration_seconds{mode,state,name}`、`kxed_task_queue_wait_seconds{queue,name}`、`kxed_task_storage_degraded`、`kxed_task_unexplained_records_total{outcome}`、`kxed_task_storage_clock_jump_total{direction}`、`kxed_task_storage_clock_offset_seconds`、`kxed_task_unregistered_name_records`、`kxed_task_remote_reject_total{reason}`、`kxed_task_graph_phase_seconds_total{phase}`、`kxed_task_graph_phase_observations_total{phase}` |
| Resident | `kxed_resident_instances`、`kxed_resident_instance_limit`、`kxed_resident_mailbox_depth`、`kxed_resident_mailbox_bytes`、`kxed_resident_activate_total{outcome}`、`kxed_resident_activate_reject_total{reason}`、`kxed_resident_deactivate_total{reason}`、`kxed_resident_deactivate_force_total`、`kxed_resident_deactivate_panic_total`、`kxed_resident_call_total{outcome}`、`kxed_resident_handle_total{source,outcome}`、`kxed_resident_call_retry_total`、`kxed_resident_call_from_event_total`、`kxed_resident_mailbox_reject_total{reason}`、`kxed_resident_mailbox_drop_total`、`kxed_resident_notify_forward_total`、`kxed_resident_notify_drop_total{reason}`、`kxed_resident_supersede_total`、`kxed_resident_redirect_total`、`kxed_resident_release_total{outcome}`、`kxed_resident_call_abandon_total`、`kxed_resident_tick_total`、`kxed_resident_tick_error_total`、`kxed_resident_tick_in_flight`、`kxed_resident_tick_seconds_total`、`kxed_resident_activate_in_flight`、`kxed_resident_activate_seconds_total`、`kxed_resident_handle_in_flight{source}`、`kxed_resident_handle_seconds_total{source}`、`kxed_resident_deactivate_in_flight`、`kxed_resident_deactivate_seconds_total` |
| Placement | `kxed_placement_epoch`、`kxed_placement_candidates`、`kxed_placement_degraded`、`kxed_placement_degraded_reason{reason}`、`kxed_placement_quorum_agreeing_members`、`kxed_placement_quorum_size`、`kxed_placement_lease_expire_total`、`kxed_placement_lease_teardown_total`、`kxed_placement_clock_stall_total`、`kxed_placement_left_at_evict_total`、`kxed_placement_fence_skew_total`、`kxed_placement_fence_skew_max_seconds`、`kxed_placement_primed`、`kxed_placement_takeover_settled`、`kxed_placement_unstable_identity`、`kxed_placement_readiness`、`kxed_placement_claim_total{outcome}` |
| Livecell | `kxed_livecell_locate_total{outcome}`、`kxed_livecell_forward_total{operation,outcome}`、`kxed_livecell_forward_seconds_total{operation}`、`kxed_livecell_forward_owner_total{operation,outcome}`、`kxed_livecell_forward_owner_seconds_total{operation}`、`kxed_livecell_forward_in_flight_reject_total`、`kxed_livecell_forward_rate_reject_total`、`kxed_livecell_relay_total{target,outcome}`、`kxed_livecell_relay_asset_drop_total`、`kxed_livecell_push_drop_total{reason}`、`kxed_livecell_remount_total{outcome}`、`kxed_livecell_pages`、`kxed_livecell_sessions`、`kxed_livecell_replay_bytes{name}`、`kxed_livecell_mount_capacity_reject_total`、`kxed_livecell_retiring_components`、`kxed_livecell_command_busy_reject_total`、`kxed_livecell_session_push_lag_total`、`kxed_livecell_async_load_drop_total`、`kxed_livecell_retiring_overflow_total`、`kxed_livecell_drop_timeout_total`、`kxed_livecell_command_timeout_total`、`kxed_livecell_command_lock_timeout_total`、`kxed_livecell_mount_timeout_total`、`kxed_livecell_navigation_unavailable_total`、`kxed_livecell_upload_in_flight_bytes`、`kxed_livecell_upload_budget_reject_total`、`kxed_livecell_upload_handler_total{outcome}`、`kxed_livecell_upload_handler_seconds_total`、`kxed_livecell_upload_store_degraded`、`kxed_livecell_upload_discard_total{outcome}`、`kxed_livecell_upload_cleanup_fallback_total`、`kxed_livecell_streams`、`kxed_livecell_stream_bytes_total`、`kxed_livecell_stream_reject_total`、`kxed_livecell_i18n_miss_total{locale}` |
| Security / Session / Cache / OTP | `kxed_security_reject_total{reason}`、`kxed_security_rate_limit_process_local_clustered`、`kxed_security_forwarded_header_ignore_total`、`kxed_security_rate_backend_fallback_total`；`kxed_session_evict_total`、`kxed_session_anonymous_evict_total`、`kxed_session_record_reject_total{operation}`、`kxed_session_backend_error_total{operation}`、`kxed_session_sweep_failure_total`、`kxed_session_store_degraded`；`kxed_cache_degraded`、`kxed_cache_value_format_unknown_total`、`kxed_http_cache_requests_total{outcome}`；`kxed_otp_issue_total{outcome}`、`kxed_otp_verify_total{outcome}`、`kxed_otp_revoke_total{outcome}` |
| Auth / Identity | `kxed_auth_decisions_total{guard,outcome}`、`kxed_auth_unavailable_total{reason}`、`kxed_auth_store_timeout_total{guard,source}`、`kxed_auth_store_pool_exhaustion_total`、`kxed_auth_renew_failure_total`、`kxed_auth_login_limit_saturation_total{limit}`、`kxed_auth_observer_drop_total`；`kxed_identity_auth_total{realm,action,outcome}`、`kxed_identity_sessions_issue_total{realm,kind}`、`kxed_identity_sessions_revoke_total{realm,reason}`、`kxed_identity_login_limit_saturation_total{limit}` |
| TLS / I18n / Object store | `kxed_tls_certificate_expiry_timestamp_seconds`、`kxed_tls_reload_total{outcome}`、`kxed_tls_handshakes_total{protocol,version,key_exchange}`、`kxed_tls_handshake_failure_total{protocol}`；`kxed_i18n_miss_total{locale}`、`kxed_i18n_format_error_total{locale}`；`kxed_object_store_mirror_failure_total{disk}` |
| Database / Search / Notify | `kxed_database_pool_exhaustion_total`、`kxed_database_release_close_total{reason}`、`kxed_database_query_duration_seconds{operation,outcome}`、`kxed_database_pool_connections{state}`、`kxed_database_pool_connection_limit`；`kxed_search_stale_keys_total{index}`、`kxed_search_sync_lag_seconds{index}`、`kxed_search_sync_pending_rows{index}`、`kxed_search_sync_operations_total{index,outcome}`、`kxed_search_sync_batches_total`、`kxed_search_sync_rebuild_abandon_total{index}`、`kxed_search_sync_relay_last_success_timestamp_seconds`、`kxed_search_sync_relay_round_failure_total`、`kxed_search_sync_status_last_success_timestamp_seconds`、`kxed_search_sync_status_failure_total`、`kxed_search_dead_letters_total{index}`、`kxed_search_import_rows_total{index}`；`kxed_notify_deliveries_total{channel,outcome}`、`kxed_notify_dead_letters_total{channel}`、`kxed_notify_outbox_pending_rows{channel}`、`kxed_notify_outbox_oldest_age_seconds{channel}`、`kxed_notify_relay_round_failure_total`、`kxed_notify_relay_last_success_timestamp_seconds` |
| Mesh | `kxed_mesh_connections{direction}`、`kxed_mesh_handshakes_total{result}`、`kxed_mesh_rejects_total{reason}`、`kxed_mesh_sessions_evict_total{reason}`、`kxed_mesh_calls_total{direction,outcome}`、`kxed_mesh_notifies_total{direction,ack}`、`kxed_mesh_broadcast_failure_total{peer,topic}`、`kxed_mesh_streams_total{direction}`、`kxed_mesh_drains_total{direction}`、`kxed_mesh_rtt_seconds{peer}` |

### 18.3 Logging

如果同步写 stdout，容器或管道堵塞时会卡住 Tokio 工作线程，心跳与请求都会变慢。
因此 `App::run()` 与 `supervise()` 默认先把日志写进 8192 行的缓冲，再由后台写到 stdout。缓冲满时丢弃日志行，并累加 `kxed_log_line_drop_total`。命令进程同步写 stderr（默认 `warn`），stdout 只留给 `--json` 等命令结果。

| 环境条件 | 默认日志行为 |
|---|---|
| `RUST_LOG` 未设或为空 | 默认级别 `info` |
| `KXED_LOG_FORMAT` 未设或为空 | 默认 `text`，设为 `json` 输出结构化 JSON 行 |
| 过滤串或格式非法、全局 subscriber 已冲突 | 返回 `LoggingError`，不会改用默认值继续 |

过载与解码失败可能大量重复，所以每次都计数，但日志限频。事件、Fabric 与长连接、UDP 的窗口是 30 秒，HTTP 错误与超时是 10 秒。日志中的 `suppressed` 是窗口内省略的条数。框架日志不打印密钥、凭据、业务载荷或原始 uid。

## 19. 退出设计

SIGTERM 先撤回就绪状态，等待负载均衡器摘流。`Running::shutdown()` 直接进入排空。插件先停止接收新工作，再等在途工作结束，最后释放连接和外部资源。若连接池已经关闭，前面尚未结束的请求就无法提交结果，因此关闭顺序和保留清理时间同样重要。

### 19.1 Drain 阶段等待点

本节与下一节的表中，`10%≥250ms` 表示取 `server.shutdown.timeout` 的 10%，不足 250ms 时取 250ms，但不超过剩余时间。其他百分比加下限的写法含义相同。

| 阶段顺序 | 等待点 | 预算约束 | 超时动作 |
| --- | --- | --- | --- |
| `begin_drain` | 全部插件逆拓扑停止接纳 | 剩余时间的 25% 按插件数均分 | 丢弃钩子 future 并记超时 |
| Transport | 等待 HTTP 监听循环退出并释放端口 | 全局剩余时间 | 终止监听循环并报告停机错误 |
| Transport | HTTP 请求、SSE 和长轮询 | `server.shutdown.http_drain` 默认 5 秒 | 取消剩余连接与 `after_response` 任务，记录警告 |
| Transport | WebSocket、TCP 与 UDP 处理函数 | `server.shutdown.connection_drain` 默认 3 秒，与 HTTP 窗口同时起算。两者均受 `server.shutdown.timeout`（默认 12 秒）总剩余时间限制 | 关闭剩余连接，取消未结束的 UDP 处理函数并告警 |
| Transport | WS/TCP 写协程排空与运行时监听协程 join | 单连接写上限 1s，汇合受全局剩余约束 | abort 残余协程并 join |
| Mailbox | 先调用 `drain_for`，再用 `shutdown_for` 清理任务 | `server.shutdown.task_drain` 默认 3 秒，还需扣除后续清理的预留时间并受 `server.shutdown.timeout` 总剩余时间限制 | 取消剩余任务，交还持久租约。清理成功时只告警 |
| Mailbox | 等待已接收的路由调用 | 为后续阶段预留总窗口的 25%，至少 1 秒 | 记录入站超时警告，继续关闭其他插件 |
| 自定义与官方插件 | 插件 `drain` 钩子与受管任务（含 `reserve_after_drain` 预留） | 全局剩余减去声明的后置预留 | 丢弃钩子、abort 未完受管任务并 join |
| Resident | 在册活跃实体 `deactivate` 回调与放置视图摘除确认 | `min(call + deactivate + 10%≥250ms, 剩余 - 10%≥250ms)` | abort 实体协程后在预留窗内 join 并报告清理错误 |
| Event / Presence | 在途 `#[on]` 订阅与 Presence 退场 `Empty` 快照确认 | Event 取 10%（≥100ms），至多用剩余时间的一半。Presence 取 `min(剩余, 1s)` | 丢弃未完成的订阅。对没有响应的节点放弃重试并记 warn |

### 19.2 shutdown 阶段与 Fabric 的等待点

`shutdown` 开始时会检查剩余时间。前序排空耗时过长时，框架仍给关闭阶段和每个插件保留清理机会。核心屏障还要等被取消的任务真正退出。部署时应测量完整停机时间，见[预算计算](../reference/SPEC.md#13-生命周期)与[清理实现](../../crates/core/src/plugin/lifecycle/cleanup/mod.rs)。

| 阶段顺序 | 等待点 | 预算约束 | 超时动作 |
| --- | --- | --- | --- |
| `shutdown` | Resident 中止协程汇合 | `max(剩余, 250ms)` | 返回清理错误 |
| `shutdown` | Task 存储池关闭（SQL 与 Redis） | SQL 取 `max(10%≥250ms, connect_timeout + 250ms)`，上限 2.25 秒。Redis 取 `10%≥250ms` | SQL 记 warn 并继续停机。Redis 正在重连的客户端直接 abort，仅驱动 panic 报错 |
| `shutdown` | `RedisPlugin`、`SeaOrmPlugin` 与 `CachePlugin` 收尾 | Redis/Cache 各 `10%≥250ms`。SeaORM 取 `max(10%≥250ms, release_ping_timeout + 250ms)`，上限 2.25 秒 | 超时 abort 或记录关池超时日志 |
| `shutdown` | Livecell 页面组件 `drop_component` | 自有切片 25%（至少 500ms），单组件另受 `drop_timeout` 约束 | 累加超时计数并跳过剩余页面 |
| `Fabric` | 关闭全部会话、gossip 与 Fabric 自己的任务 | 单独计时，不占插件的停机预算 | 强制 abort 剩余的 Fabric 任务 |

SQL 与 SeaORM 关池还会给后面的插件留出时间，取剩余时间的四分之一，至多 1 秒。

多个节点同时停机时，对端可能已经离开。Presence 收到对端的 `Departing`，或对端同一代的 `Empty` 记录后，就不再重试发送退场快照。

`Running` 没有调用 `shutdown()` 就被 Drop 时，如果还在 Tokio 运行时内，框架在后台执行完整停机。如果已在运行时外，框架按依赖的逆序做一次不等待的紧急清理。

## 20. 安全边界

跨节点通信用 `fabric.psk` 派生的密钥加密，TCP 会话用 Noise，gossip 用 AES-256-GCM。Fabric 绑定或通告非回环地址而没有配置 PSK 时，拒绝启动。运维端口与 Fabric 端口要用网络策略限制在私网内。

HTTP 公开监听不在回环地址时，没有注册 `SecurityPlugin`、没有独立运维端口或没有设置 `security.trusted_proxy.policy` 都会拒绝启动。设置 `server.http.allow_without_security = true` 后可以不注册 `SecurityPlugin`，这时也不检查 `security.trusted_proxy.policy`。没有设置 `KXED_ENV` 却读到默认环境的配置文件时，同样拒绝启动。release 构建提供公开连接时，即使只绑回环地址也检查 `KXED_ENV`。完整的威胁模型与默认防线见 [`SECURITY.md`](../../SECURITY.md)。

## 21. 部署示例设计

`deploy/` 下三类生产模板运行同一个 `kxed-example-full-backend` 镜像，仅靠配置裁剪角色：

- Docker Compose（`deploy/compose`）提供 `n1`、`nginx`、`caddy`、`split` 与 `full-stack` 五种拓扑，运维端口 `9090` 仅绑宿主机回环。
- EC2（`deploy/ec2`）用 `kxed.service` 托管进程，设置 `LimitNOFILE=65536` 与 30s 停机窗口。NGINX/Caddy 不对公网开放 `/metrics`，NGINX 还限制单来源连接数。
- Kubernetes（`deploy/k8s`）用 Kustomize 提供 `app`、`split` 与两阶段 `rollback` 清单。

`cargo xtask kustomize-contract` 用清单里的数字检查滚动发布：

- `2 × quorum > sum(replicas + maxSurge)`，防止两组节点各自选出归属者。
- `sum(replicas) - sum(maxUnavailable) >= quorum`，防止在线节点少于多数。`quorum` 为 1 时不检查这一项。

## 22. 验证设计

测试只从外部可见的结果判断行为，不读取源码文本。验证分成八层，每层针对一类故障：

| 验证层 | 证明目标 | 拦截的典型缺陷 |
| --- | --- | --- |
| 编解码、状态机与 Fuzz | 协议往返、有界准入与畸形输入零崩溃 | 截断帧、整数溢出、重放与陈旧状态覆盖 |
| Plugin 生命周期夹具 | 拓扑顺序、激活屏障、回滚与逆序排空 | 启动失败泄漏、钩子死锁与晚到任务越界 |
| Task 与多后端存储 | 租约续期、组提交、取消竞态与容量归还 | 旧租约覆盖终态、幂等键分裂与字节配额泄漏 |
| Procedure、Livecell 与 Fly | 8 步安全流水线、多租户隔离、表单去重与跨节点重挂 | 主键枚举、跨租户越权、重复提交与 CSP 违规 |
| 多进程故障与可靠性 | SIGSTOP、SIGKILL、慢盘、写满与网络分区下的自愈 | 双重入账、死锁挂起、僵尸连接与孤儿实体 |
| 外部打包消费者 | `.crate` 归档在仓库外独立编译运行 | 遗漏依赖导出、误用工作区私有路径 |
| Release 性能与指令计数 | 吞吐、分位延迟、每请求指令数与 2 倍过载恢复 | 热路径多余装箱分配、锁竞争与内存缓慢爬升 |
| 部署静态与 kind 运行时 | 镜像、代理、Kustomize 与真实控制器端到端互通 | 清单渲染漂移、网络策略误拦与滚动断流 |

各层测试归属见 [仓库布局第 10 节](../maintainers/LAYOUT.md#10-测试所有权)，本地门禁见 [贡献指南](../../CONTRIBUTING.md#本地门禁)，容量上限见 [容量与限制](../reference/LIMITS.md)，性能阈值见 [性能与容量验收](../../benchmark/docs/BENCH.md)，故障注入判据见 [可靠性场景](../maintainers/RELIABILITY.md)。
