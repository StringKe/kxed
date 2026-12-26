# 设计与取舍

[运行模型](README.md) · [插件](#33-plugin-组合内核) · [常驻对象](#12-resident-放置与接管) · [指标](#18-readinessmetrics-和日志) · [进程退出](#19-退出设计)

## 1. 设计目标

一次 HTTP 请求可能写入任务、触发事件，再通知在线用户。它们共享上下文、配置和停机顺序。单实例用本地调用，多实例才需要发现成员、转发消息。

共享运行时也意味着共享资源。每类工作分别限制排队数量、消息大小和等待时间，具体数值见[容量限制](../reference/LIMITS.md)。

## 2. Workspace 和依赖方向

应用通过 `kxed` 取得默认实现。运行时通过接口接入集群传输，业务代码无需知道节点标识。Livecell 的页面和组件由宿主接入应用生命周期。各包的职责见[仓库布局](../maintainers/LAYOUT.md)。

## 3. Facade 和 prelude

`kxed::prelude` 只导出常用宏、类型和扩展 trait。其他类型按主题组织，减少不同模块之间的名字冲突。完整路径见[公开导出](../reference/SPEC.md#公开名字与-prelude)。

- **基础库重导出**：facade 提供自有 `kxed::http` 抽象层，并重导出 `bytes`、`serde`、`serde_json`、`metrics` 与 `tracing`；`kxed::tokio` 将 `main` 与 `test` 包装为自带 `crate = "kxed::tokio"` 的宏，应用无需单独依赖 `tokio`。
- **免额外依赖派生宏**：上游 serde 派生宏硬编码 `extern crate serde`，`kxed-macros` 通过生成同字段影子结构配合 `remote` 转发消除外部依赖；`kxed::prelude::Validate` 直接展开到 `#core::__garde::Validate`，对未标字段默认跳过，免去显式依赖 `garde` 与手写 `#[garde(skip)]`。
- **隐藏宏展开桥**：过程宏展开统一引用 `kxed::__private`，不受公开模块重排影响；`TaskPlugin`、`ResidentPlugin` 等装配级 SPI 留在各自能力包内。
- **禁止 `Deref` 到 `AppCtx`**：`AppCtxAccess` 基于 `AsRef<AppCtx>` 实现，防止无请求上下文的 `TaskCtx` 与 `ResidentCtx` 误调 `ctx.identity()` 静默拿到 `None`。
- **统一配置入口**：配置与依赖注入收敛在 `App::new().config(ConfigLoader)` 与 `App::provide_with(|config| ..)`，`main` 无需预读配置，`config check` 与正式启动共享同一份不可变 `ConfigRepository`。

公开错误类型统一是 `#[non_exhaustive]`，跨 crate 的 `match` 必须带通配臂；没带属性的公开错误枚举与 struct（名字以 Error 或 Err 结尾）必须列在下面「不加属性」一段，docs-check 按文件逐个核对。带属性的类型按所属列出：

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
- plugin（设备与投递） `DeliveryError`、`DeliveryTablesError`、`DeviceLeaseError`、`DomainEventError`、`DrawError`、`LedgerError`、`LedgerTablesError`、`BatchFlushError`、`BatchIngestError`、`DeviceError`、`JsonRpcClientError`、`JsonRpcProtocolErrorKind`、`MailError`、`MeshError`、`NshError`、`NshPlatform`、`NshTablesError`、`WebSsrError`
- plugin（查询与报表） `RangeBound`、`ReliablePushTablesError`、`RestrictedMcpAuthError`、`RestrictedMcpIdentity`、`RestrictedMcpRequest`、`RollupError`、`SpreadsheetError`、`TiFlashOutcome`、`UnmarkedSourceWriteError`、`WebhookOutboxError`、`WebhookTablesError`、`WebhookTransportError`、`InboundWebhookError`
- plugin（开关、检索与会话）：`FeaturesError`、`IpError`、`RedisError`、`SlotLeaseError`、`SearchError`、`NotifyError`、`WebPushError`、`FcmError`、`SmsError`、`SmsDeliveryStatus`、`SmsReportOutcome`、`RollbackError`、`TimedTransactionError`、`HttpClientError`、`SessionError`、`ParseSessionKeyError`、`SettingsError`、`SettingsFieldKind`、`SettingsTablesError`、`StateMachineError`、`StoreError`、`ConsensusError`、`FlowError`
- Livecell：`DocumentError`、`I18nError`（`kxed-livecell`）、`AssetDirError`、`AddressError`、`MountError`（应用的页面注册与 Fly 路由表返回它）、`LiveError`、`CommandError`、`RuntimeError`（应用只按 `LIVECELL.md` 列出的变体判断），`AccountLifecycleEvent`，`SubmitRejection`、`SubmitRejectionKind`，`SseWriteError`，统一渲染钩子类型（`RenderHookSlot`、`HookScope`、`HookLayoutKind`、`HookResourcePageKind`、`HookAccountPageKind`、`HookPayload`、`DocumentHook`、`ShellHook`、`PageHook`、`ResourceHook`、`TableHook`、`FormHook`、`DashboardHook`、`AccountHook`、`OverlayHook`），host adapter 的 `PageCallError` 与 `FlyAccountResourceError`
- SDUI：`RecordError`、`TreeError`、`GlobalSearchError`、`FilterValueError`、`FilterValueErrorKind`、`FieldHookError`
- i18n：`I18nError`、`MessageSourceProblem`（`kxed-i18n`），客户端文案发布的 `MessageReleaseError`
- Fly：`AccountError`、`AccountTablesError`、`ApiTokenError`、`StoreError`、`ResourceError`、`SheetError`、`TimezoneError`

`TaskOutcome` 的五个终态、Task 取消的结局 `CancelOutcome` 与 `CronCancelOutcome`、Fabric SPI 的 wire 枚举，以及框架内部合同与固定协议体的错误不加属性：前两类是封闭的业务结局，wire 枚举由 wire golden 锁定。不加属性的类型包括：

- livecell runtime 与 host adapter 之间的 `ProtocolError`（host adapter 穷尽匹配以免漏映射状态码）
- 授权诊断细节 `AccessDiagnosticError`（`kxed-plugins` 读 token scope 失败时按同一形状构造，再交给同一条日志路径）
- Presence 的 `FrameJsonError`、`FrameDeliveryError` 与 `FrameSink` 的 `FrameSendError`
- `#[doc(hidden)]` 的 `EventWireError`、`HandleFailure`、`DispatchRemoteError`
- Task 与 Mesh 的 SPI 错误 `RemoteExecuteError`、`CronHandoffError`、`MeshHandlerError`、`MeshAskError`
- Fabric 模块（`kxed-runtime`）内部的 `CodecError`、`AskError`、`AckError`、`AskHandlerError`、`FabricConfigError` 与 `LocalPushError`（应用不直接依赖，facade 只在宏私有路径再导出 `AskHandlerError`）
- 电子表格逐行导入回执数据载体 `ImportRowError`（业务回调需字面量构造）与 JSON-RPC 2.0 固定 `{code, message, data}` 协议错误体 `JsonRpcError`
- 持久事件投递内部任务错误 `DurableDeliveryError`、Outbox HTTP 投递错误结构 `HttpDeliveryError` 与集群传输协议握手版本不匹配错误 `VersionMismatchError`
- `kxed-view-core` 响应式运行时内部错误 `RuntimeError`（封闭的 6 变体运行时约束错误，与 `kxed-livecell` 带 `#[non_exhaustive]` 的 `RuntimeError` 区分）
- RFC 9110 单段 Range 解析错误 `RangeError`（封闭的 2 变体协议语义错误：`InvalidSyntax` 与 `Unsatisfiable`，静态文件与对象存储下载路径穷尽匹配区分 200 与 416）

字段全部公开的 `pub struct *Config` 同样强制带 `#[non_exhaustive]`，通过配置加载或 `Default` 加 `with_*` 构造，保证新增配置键不破坏下游编译。

### 3.1 Router

原生 axum `Router::layer` 只包裹调用前已注册的路由，顺序写反就会漏掉后续路由；且路由嵌套后难以离线导出完整路径表。
`kxed::http::Router` 暂存作用域内的 `layer`，在分组闭包返回或顶层封口时统一按 `route_layer` 包裹该范围的全部 HTTP 路由，使 `layer` 与书写位置无关。
- `group(prefix, |r| ..)` 将完整前缀展开进静态路由表供 `./app routes` 逐条列出，与只记录挂载点的 `nest_http` 区分。
- `/healthz`、`/readyz` 与 `/metrics` 为保留路径，启动前通过一次性守卫图拦截显式注册或 `merge_http` 冲突，冲突时逆序清理已启动插件并返回错误而非 panic。

### 3.2 App 单实例

集成测试常在同一进程内连续启停多个 `App`，若用进程级全局变量保存服务句柄会导致跨测试串线。

进程内仅用 `APP_SLOT` 互斥锁保证同一时刻至多运行一个生产 `App`，而 Task、Event、Resident、push 与 dispatch 服务实例全部挂在当前 `AppCtx` 持有的 `AppState` 下，随生命周期干净释放。

### 3.3 Plugin 组合内核

多个插件同时持有数据库连接、后台协程与 HTTP 中间件时，单轮停机遍历会让上游还在排空请求时下游连接池已提前关闭。
`Plugin` 定义六阶段生命周期，停机拆分为 `begin_drain`（停止接纳）与 `drain`（等待排空）两轮独立的逆拓扑遍历，最后再逆序执行 `shutdown` 释放底层连接。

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

- **拓扑与阶段租约**：`declare` 收集 `require`、`require_capability`、`provide_capability` 与软顺序 `after`；`PluginRun` 按阶段限制 `provide`（仅 `start`）与 `seal_http_pipeline`（仅 `ready`），钩子返回后上下文立即失效。
- **首次受控 poll 屏障**：`PluginRun::spawn` 登记的常驻协程在全部 `ready` 通过后统一做一次受控 `poll`；若提前返回、`Err` 或 panic 则立即中止启动并逆序回滚，全员 `Pending` 后才原子开放 `Active` 与外部准入。
- **受管任务与阻塞池**：`PluginTasks` 允许运行期派生至多 1024 个异步作业；`spawn_blocking` 使用独立进程级有界线程池（1..=32 线程，队列 1024），停机到期取消排队项并放弃观察运行中闭包，不阻塞进程退出。
- **子预算与三态解耦**：`begin_drain` 占剩余预算 25% 并按插件均分；`PluginStop::slice(fraction, floor)` 切分子预算，即使总期限耗尽仍对每个清理钩子偏向 `poll` 一次完成同步释放。运行态拆分为 `activation`、`admission` 与 `operational` 三个标志。

### 3.4 HTTP request pipeline

业务中间件与安全、会话、认证、授权层的叠加顺序若靠注册先后决定，极易因插件装配顺序调整导致未认证请求穿透或限流误扣。

设立固定的五加一阶段流水线，在 Transport `ready` 阶段一次性逆向套叠封存（seal），请求热路径零锁直走编译好的 Tower 服务图。

```mermaid
flowchart LR
    error_pages["ErrorPages"] --> security["Security"] --> session["Session"] --> authentication["Authentication"] --> authorization["Authorization"] --> hooks["ApplicationHooks"]
```

最外层请求守卫采用手写 Tower `Service`（省去 `from_fn` 的多层克隆与装箱），单次栈拼 `x-request-id`、提取 W3C `traceparent`、注入共享 `Arc<RequestContext>`（含多 guard `IdentitySet`、截止时间与取消令牌），并在同一审计与 panic 边界内驱动下游。

| Plugin | 底层依赖 | 流水线与状态设计摘要 |
|---|---|---|
| `SecurityPlugin` | 原生中间件、governor | 单一静态服务层覆盖 HTTP 与 WS 升级：外层先做无状态 CSRF、CORS 与 WS Origin 拦截（被拒不扣限流令牌），内层还原可信代理 IP、执行分档限流与请求体限制；`trusted_proxy.policy` 默认 `unset`，公网监听强制显式选 `peer` 或 `forwarded_headers`（见 [SECURITY](../../SECURITY.md#http-与-websocket-默认防线)） |
| `SessionPlugin` | Tower Sessions、SeaORM、SHA-256、AES-256-GCM | `new()` 按 `session.backend` 的 `memory`、`redis`、`database`、`cookie`（缺省 `memory`）选 `MemorySessionStore`、`RedisSessionStore`、`SqlSessionStore` 或 AEAD 加密 Cookie 会话；服务端存储仅存 SHA-256 会话 ID 摘要 |
| `AuthPlugin` | SHA-256、SeaORM、jsonwebtoken、Argon2 | 分离服务端可撤销认证记录与 Cookie 会话数据，杜绝并发写回恢复已登出身份；支持可选 JWT 与有界 Argon2 校验 |
| `CedarAuthorizer` | Cedar | 判断主体、动作和资源是否匹配策略，列表过滤和单条操作共用规则，见[授权设计](AUTHZ-CEDAR-REDESIGN.md) |
| `CachePlugin` | Moka、Fred | 内存后端用 Moka 双维权重加 300ms 维护协程；Redis 后端用代次键 `kxed:cache:<prefix>:<gen>:<key>`，`invalidate_all` 仅递增代次号免全库扫描 |
| `RedisPlugin` | Fred | 8192B URL 解析、有界命令缓冲与周期健康探测，空 URL 不建池 |
| `TemplatesPlugin` | MiniJinja | 按扩展名统一决定 HTML/XML 自动转义与响应 `Content-Type`，支持开发态文件指纹重建 |
| `SeaOrmPlugin` | SeaORM | 8192B URL、关闭每次取连 ping、改由后台周期探测维护就绪态并在停机时优雅关池 |

### 3.5 Config Repository

若按运行时实际注册的插件动态认领配置段，离线 `config check` 与条件装配分支就会得出不一致的未知字段结论。

采用编译期节认领。所有编入当前二进制的 `#[derive(ConfigSection)]` 自动认领各自顶层命名空间；在 `config.strict = true`（默认）下，未认领的未知顶层段直接触发 `ConfigError::UnclaimedNamespaces` 拒绝启动，拦截环境变量前缀拼写错误（详见 [配置参考](../reference/CONFIGURATION.md#section-的归属)）。

### 3.6 进程内状态的降级信号

单机开发常用的内存缓存、内存会话或本地 SQLite 在扩到多副本后会发生状态分裂，但运行期动态入群时若直接拉低 `/readyz` 会导致全集群同时摘流下线。

注入只升不降的拓扑锁存器 `ProcessTopology`（兼顾静态 `fabric.seeds`、显式 `fabric.discovery.mode` 与运行期 gossip 发现）。启动时已处集群且未在 `fabric.allow_process_local` 承认的进程内后端直接拒绝启动；运行期才入群则写 warn 并将对应 `*_degraded` 指标置 1，保持 `/readyz` 可用。Livecell 本地上传不设豁免，多实例集群强制使用共享对象存储。

## 4. 宏和 registration

全仓声明宏统一通过 `inventory` 收集编译期静态描述符，不扫描源码目录，也不依赖 `build.rs` 生成注册表。

### 4.1 `#[task]`

`#[task]` 直接标注在 `impl NormalTask`、`impl MapTask` 或 `impl MapReduceTask` 块上，从 trait 签名唯一推导模式、输出、错误与子任务类型，避免结构体属性重复声明（参数见 [TASK 第 1 节](../../crates/runtime/docs/TASK.md#1-封闭类型和声明)）。
- **机制要点**：线上信封与存储记录使用 `kxed_core::key_of(name)` 派生的 64 位键替代易碰撞的 16 位手工编号；跨进程名称缺省直接取类型名（不含 crate 与模块路径），消除多二进制目标下 crate 名不同引发的漂移（见 [SPEC 第 7.12 节](../reference/SPEC.md#712-跨进程名字与改名)）。

### 4.2 `#[event]` 和 `#[on]`

`#[on(E)]` 默认采用单实例本地投递 `OnDelivery::Once`，避免应用从单实例扩到 N 副本后发信或写库副作用静默放大 N 倍；需全实例广播刷新本地缓存时显式声明 `every_process`。
- **机制要点**：`#[on(E, durable)]` 复用持久 Task 存储，每次 `ctx.emit` 为各订阅者接纳 `kxed.event.durable` 任务（带 `.within(&txn)` 时同事务加写一条 `after commit` 记录，确保内存订阅也在提交后触发）。`every_process` 作用域内通过 task-local 禁止再次提交 Task 或 `emit`，阻断级联风暴。

### 4.3 `#[dispatch]`

将首参为 `&AppCtx` 的异步函数编译为位置透明调用，共享 `DISPATCH_KIND` 并按 8 字节函数键路由；参数与返回值使用保留字段名的 CBOR 编解码以支持 `#[serde(default)]` 滚动升级。
- **机制要点**：选路命中本机时跳过 TCP 与信封组装，但仍执行相同的 64KiB 帧长校验、非平凡类型编解码往返与审计操作者作用域隔离，确保单机与跨机行为一致（见 [SPEC 第 7.8 节](../reference/SPEC.md#78-result-dispatch)）。

### 4.4 `#[derive(Command)]` 与命令层

通过 `#[kxed::main]` 在同一个应用二进制内直接内置运维 CLI，省去维护独立管理二进制的成本。
- **机制要点**：`kxed-core` 仅保存纯静态 `CommandRegistration`，将 clap 依赖隔离在 `kxed` facade 内，并按 `#[command(owners = [P])]` 随已注册插件裁剪可见命令。离线档不启动应用插件，有的命令仍会联网，例如 `stat --remote` 查询管理端点。普通 `stat` 需要读取任务存储，和其他启动档命令一样在隔离的命令进程里执行。

### 4.5 Procedure 流水线与 REST 投影

若为 REST、RPC、WebSocket、MCP、gRPC 与桌面 IPC 分别手写 handler，鉴权、限流、参数校验与对象级权限极易在某条入口漏检。
`#[query]`、`#[mutation]` 与 `#[subscription]` 将函数封装为同名单元结构，隐藏裸函数体，强制所有外部适配器与进程内 `ctx.call` 汇入 `kxed_runtime::procedure::execute` 的固定 8 步安全流水线（身份解析 -> 暴露面检查 -> 角色权限 -> 近期密码确认与入口限流 -> 输入与上传令牌校验 -> `Found<E>` 记录绑定 -> `Policy` 对象授权 -> 目标位置执行）。
- **REST 输入自动合成**：启动期按输入类型的规范化 JSON Schema，将 `GET`/`DELETE` 查询串转为标量或数组，与 `POST`/`PUT`/`PATCH` 的 JSON 体合并，最后覆盖写入优先级最高的路径参数（如 `{id}`）。
- **双模状态码**：`/_rpc` 固定返回 HTTP 200 以便生成的跨语言客户端统一解析；REST 投影支持定制 `201 Created` 或无响应体的 `204 No Content`，兼顾标准 REST 语义与零胶水代码复用（见 [Procedure 参考](../reference/PROCEDURE.md)）。

## 5. Runtime 和私有 assembly

`PluginManager` 是唯一的生命周期协调器。`FabricKernel` 在插件图下方先行启动，将私有的 `FabricHandle` 与 `FabricState` 注入内置能力插件（实线为 `require` 强依赖，虚线为 `after` 顺序边）：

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
| `TaskPlugin` | 任务与 Cron 注册表、队列、图协调器与存储适配器 | 双层门控切换、在途任务与子图排空、释放许可 |
| `RuntimeViewPlugin` | 组装面向 handler 的受限 `Runtime` 视图与指标渲染器 | 清理运行时视图状态 |
| `MailboxPlugin` | 按精确 wire kind 安装内部 tell/ask 路由表 | 先驱动 Task 完成屏障，再关闭业务路由准入并等待在途处理 |
| `TransportPlugin` | 绑定运维端口及配置开启的 HTTP/WS/TCP/UDP 监听器 | 撤回就绪态、停止 accept、排空请求与长连接 |

`MailboxPlugin` 启动时排在 `TaskPlugin` 与自定义插件之后，停机 `drain` 时前置驱动一次 Task 完成屏障，确保在途持久子图与内存 Cron 交接在跨节点路由关闭前完成收尾。

## 6. HTTP 和 WebSocket 实现

- **自管 HTTP 循环**：基于 `hyper` 自管 accept 循环与 `TaskTracker`，支持证书后台热轮换 TLS 与 HTTP/2（独立 WS 端口与运维端口保持 HTTP/1）。业务请求受默认 4096 信号量守卫，许可随响应体持有至析构；`HandlerDeadline` 扣除慢请求体读取时间，运维端点独占 64 槽信号量。
- **流式收尾**。gRPC 按 5 字节帧头核验 `server.http.grpc.max_message_bytes`，在排空期限前写出 `grpc-status: 1`。`Sse::new` 和 Livecell 内置 SSE 路由会发送 `kxed.drain`。自定义 SSE 需要[接入停机信号](../reference/SPEC.md#51-http)。
- **WebSocket 读写泵与零拷贝广播**：升级前将单帧与单消息上限收紧至 64KiB（替代 Axum 默认 64MiB），单连接协程并发驱动 handler、1 帧预读背压读泵与有界写泵（256 项且 1MiB）。广播时 `ClientFrame` 通过 `OnceLock` 缓存单次 JSON 序列化结果，`N` 条连接仅做 `O(1)` 引用计数克隆。

| 连接存活兜底机制 | 适用平台 | 触发行为 |
|---|---|---|
| 内核 TCP keepalive | 全平台 HTTP/WS 与业务 TCP（30s 空闲，3×10s 探测） | 发送缓冲为空时探测断网对端并回收连接槽 |
| `TCP_USER_TIMEOUT` | Linux 与 Android（60s） | 有未确认出站字节持续 60s 时由内核直接断开 |
| 应用层写超时与固定 Ping | 全平台 WS 与 TCP 写协程（单次写上限 60s） | WS 按 `read_idle_timeout / 4`（至多 15s）发 Ping，读空闲到期即断开 |

## 7. 业务 TCP 实现

- **分帧与合批写出**：每个 `App::tcp(name, TcpService)` 先经全局与来源连接配额准入，再构造连接独占的编解码器（默认小端 `u32` 长度前缀、上限 64KiB，支持 `with_codec` 替换），写侧用至多 32 帧 `IoSlice` 向量化合批写出。
- **公平份额与慢读驱逐**：全进程共享 64MiB 出站字节预算；当余量低于 16MiB 时，已占满 256KiB 公平份额的连接暂停入队以保护轻载连接；持续积压达 120s 的慢读连接被主动驱逐回收许可；正常关闭执行至多 1s、1MiB lingering close（上限 256 槽）防内核 RST 冲掉尾帧。

## 8. 业务 UDP 实现

- **无每包派生任务**：每个 `App::udp(name, UdpService)` 复用单块接收缓冲、容量 256 的 `FuturesUnordered` 池与 256 槽出站队列。
- **防反射放大**：UDP 源地址可伪造，回复预算按来源是否已调用 `bind(uid)` 完成业务认证分级控制；Presence 映射表按 64 分片管理至多 4096 个地址并后台定额清理空闲项。

| 来源绑定状态 | 回复字节限制 | 超限处置与指标 |
|---|---|---|
| 尚未调用 `bind(uid)` | 普通处理器的累计回复预算为入站长度的 3 倍。已识别的公开契约可获得[结构化错误的回复额度](../reference/SPEC.md#62-业务-udp) | 拒绝发送并返回 `Reject::TooLarge`，累加 `kxed_udp_reply_reject_total{reason="amplification"}` |
| 已完成业务认证并 `bind(uid)` | 解除 3 倍放大限制，受单包 65507B 与每地址 1MiB 驻留预算约束 | 正常入队发送 |

## 9. 连接、Presence 和 topic

### 9.1 本机连接表

本机 `ConnMap` 按 64 个分片维护 `Uid -> Arc<[ConnEntry]>` 写时复制快照：热路径扇出在锁内仅做 `O(1)` 指针克隆，序列化与入队均在锁外执行；连接关闭通过原子终止位触发最长 1s 写排空，保证连接槽与路由解绑恰好执行一次。

### 9.2 Single-owner LWW Presence

跨主机墙钟存在偏斜，若靠纯物理时间戳裁决在线路由归属，用户断线重连到时钟略慢的节点时会被旧路由压制。

集群级 `PresenceTable`（上限 262144 条且 64MiB uid 字节）采用混合逻辑时钟序号实现单持有者最后写入胜出（LWW），不依赖精准 NTP。
- **混合逻辑时钟**：高 48 位为墙钟毫秒，低 16 位同毫秒自增，收发时 `fetch_max` 吸收远端序号（超前本机墙钟逾 24 小时的异常帧以 `NoRoute` 拒收）。
- **孤儿连接自愈**：远端抢占路由时不强踢本机旧连接；若远端持有者随后下线，本机 250ms 对账协程从有界「被顶替集合」中为仍存活的连接重发 `Put` 恢复可达。
- **限频收敛扇出与流式反熵**：未知路由推送执行每秒至多 4 次限频扇出，超时归为 504 `PushError::Unconfirmed`；新节点入网与 5s 周期对账采用 `Begin/Entry/End` 流式快照配合墓碑表合并：

| 快照握手阶段 | 异常指标归类 |
|---|---|
| `Begin` 帧收到 `NoRoute`（身份或时钟超界） | `kxed_presence_sync_failure_total{reason="no_route"}` |
| `Begin` 通过后 `End` 帧收到 `NoRoute`（条目不全或墓碑溢出） | `kxed_presence_sync_failure_total{reason="incomplete"}` |

### 9.3 Topic

客户端主题订阅表仅存于本机（每连接 256 个，全进程默认 65536 条、16MiB 键字节），跨连接共享 `Arc<str>`。`broadcast` 先对本机 64 分片写时复制集合做锁外扇出，再向存活远端各发一帧 `Dest::Topic`；服务端 `KIND_EVENT` 跳过本机网络回环防重复执行。

## 10. Task 实现

持久与显式内存 Task 的准入、租约续期、组提交、Cron 放置与子图重排实现见 [TASK 第 9 节](../../crates/runtime/docs/TASK.md#9-实现)。

## 11. Result dispatch 和 Event

### 11.1 Result dispatch

`#[dispatch]` 在开启了 `tasks.execution.enabled` 的存活节点间按「采样队列深度 + 发送方预占在途数」选路（本机空闲时零锁直调）。调用端与执行端共享 `dispatch.timeout`（默认 5s）；应答通过互斥标签区分业务 `Err(E)` 与基础设施错误，解码损坏返回 502 `dispatch_reply_undecodable`。

### 11.2 Event

每个 `#[on]` 订阅者独占容量 256、1MiB 队列，全进程共享 64MiB 字节池（多路扇出共享单份 `Bytes` 租约）。普通订阅受 `event.handler_timeout`（默认 30s）与停机 10% 切片保护；跨节点事件帧使用 5 字节魔数头加零拷贝 CBOR 载荷，坏帧限频告警并计入 `kxed_event_wire_reject_total` 或 `kxed_event_decode_reject_total`。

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

chitchat gossip 成员投影、可插拔发现与全网状加密 TCP 会话管理见 [FABRIC 第 2 节](../../crates/runtime/docs/FABRIC.md#2-成员和-mesh)。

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

零集群配置的单实例默认在 `127.0.0.1:0` 分配临时 Fabric 端口，同机运行多个应用互不冲突（启用 `fabric.discovery.mode = "multicast"` 或 `"storage"` 且未配 `seeds` 时同样可沿用临时端口免冲突；配置 `fabric.seeds` 或显式 `fabric.discovery.mode = "seeds"` 时默认取 `127.0.0.1:7900` 与 `7901`）。

多节点部署要求 advertise 为对端可达的单播地址（通配 bind 可由 `fabric.advertise_cidr` 或 `fabric.pod_ip` 自动补齐）；`fabric.node_id` 与严格递增的 `fabric.generation` 必须成对显式配置或同时省略；`fabric.placement.quorum` 默认按 `expected_nodes / 2 + 1` 推导，详见 [Fabric 传输](../../crates/runtime/docs/FABRIC-TRANSPORT.md#失效检测与-session-生命周期的配置)。

## 18. Readiness、metrics 和日志

### 18.1 Readiness

- **探针分工**：`/healthz` 仅反映进程存活；`/readyz` 与 `kxed_ready` 共用实时谓词，要求插件图处于 `accepting`、全部插件无故障、监听与 advertise 就绪、承载 Resident 的进程首次接管门控已放行（`kxed_placement_takeover_settled == 1`）且放置面未连续降级超 30 秒。
- **超限与故障收口**：活节点超过 32 个仅降级放置面，不拉低已收敛节点的 `/readyz` 以免第 33 个节点误入造成全站断流；受管常驻协程或 Fabric 核心协程发生终局故障时，`Supervised::wait` 主动执行完整停机并以非零码退出交守护进程重启。

### 18.2 Metrics

核心运维端点通过零全局锁的手写 Prometheus 文本渲染器输出固定 schema 指标，应用自定义 `metrics` 埋点与插件指标段追加在后；所有核心指标族在任意能力裁剪下始终输出（关闭面以 0 占位），确保监控面板与告警规则不因角色拆分断流（告警规则见 [`deploy/observability/README.md`](../../deploy/observability/README.md)）。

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
| Auth / Identity | `kxed_auth_decisions_total{guard,outcome}`、`kxed_auth_unavailable_total{reason}`、`kxed_auth_store_timeout_total{guard,source}`、`kxed_auth_store_pool_exhaustion_total`、`kxed_auth_renew_failure_total`、`kxed_auth_login_limit_saturation_total{limit}`、`kxed_auth_observer_drop_total`；`kxed_identity_auth_total{realm,action,outcome}`、`kxed_identity_sessions_issue_total{realm,kind}`、`kxed_identity_sessions_revoke_total{realm,reason}` |
| TLS / I18n / Object store | `kxed_tls_certificate_expiry_timestamp_seconds`、`kxed_tls_reload_total{outcome}`、`kxed_tls_handshakes_total{protocol,version,key_exchange}`、`kxed_tls_handshake_failure_total{protocol}`；`kxed_i18n_miss_total{locale}`、`kxed_i18n_format_error_total{locale}`；`kxed_object_store_mirror_failure_total{disk}` |
| Database / Search / Notify | `kxed_database_pool_exhaustion_total`、`kxed_database_release_close_total{reason}`、`kxed_database_query_duration_seconds{operation,outcome}`、`kxed_database_pool_connections{state}`、`kxed_database_pool_connection_limit`；`kxed_search_stale_keys_total{index}`、`kxed_search_sync_lag_seconds{index}`、`kxed_search_sync_pending_rows{index}`、`kxed_search_sync_operations_total{index,outcome}`、`kxed_search_sync_batches_total`、`kxed_search_sync_rebuild_abandon_total{index}`、`kxed_search_sync_relay_last_success_timestamp_seconds`、`kxed_search_sync_relay_round_failure_total`、`kxed_search_sync_status_last_success_timestamp_seconds`、`kxed_search_sync_status_failure_total`、`kxed_search_dead_letters_total{index}`、`kxed_search_import_rows_total{index}`；`kxed_notify_deliveries_total{channel,outcome}`、`kxed_notify_dead_letters_total{channel}`、`kxed_notify_outbox_pending_rows{channel}`、`kxed_notify_outbox_oldest_age_seconds{channel}`、`kxed_notify_relay_round_failure_total`、`kxed_notify_relay_last_success_timestamp_seconds` |
| Mesh | `kxed_mesh_connections{direction}`、`kxed_mesh_handshakes_total{result}`、`kxed_mesh_rejects_total{reason}`、`kxed_mesh_sessions_evict_total{reason}`、`kxed_mesh_calls_total{direction,outcome}`、`kxed_mesh_notifies_total{direction,ack}`、`kxed_mesh_broadcast_failure_total{peer,topic}`、`kxed_mesh_streams_total{direction}`、`kxed_mesh_drains_total{direction}`、`kxed_mesh_rtt_seconds{peer}` |

### 18.3 Logging

同步 stdout 日志在容器或管道拥塞时会阻塞 Tokio 工作线程，拖垮心跳与请求响应。
`App::run()` 与 `supervise()` 默认安装容量 8192 行的有界非阻塞 stdout 写入器，缓冲满时丢行并累加 `kxed_log_line_drop_total`；命令进程改为同步写 stderr（默认 `warn`），将纯净 stdout 留给 `--json` 输出。

| 环境条件 | 默认日志行为 |
|---|---|
| `RUST_LOG` 未设或为空 | 默认级别 `info` |
| `KXED_LOG_FORMAT` 未设或为空 | 默认 `text`，设为 `json` 输出结构化 JSON 行 |
| 过滤串或格式非法、全局 subscriber 已冲突 | 返回类型化 `LoggingError`，拒绝静默降级 |

高频过载与解码拒绝一律采用计数器加 30 秒窗口限频日志（附 `suppressed` 计数），框架日志永不打印密钥、凭据、业务载荷或原始 uid。

## 19. 退出设计

SIGTERM 先撤回就绪状态，等待负载均衡器摘流。`Running::shutdown()` 直接进入排空。插件先停止接收新工作，再等在途工作结束，最后释放连接和外部资源。若连接池已经关闭，前面尚未结束的请求就无法提交结果，因此关闭顺序和保留清理时间同样重要。

### 19.1 Drain 阶段等待点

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
| Event / Presence | 在途 `#[on]` 订阅与 Presence 退场 `Empty` 快照确认 | Event 取 10%（≥100ms）；Presence 取 `min(剩余, 1s)` | 丢弃未完订阅；对无响应死节点放弃重试并记 warn |

### 19.2 Shutdown 与底座等待点

`shutdown` 开始时会检查剩余时间。前序排空耗时过长时，框架仍给关闭阶段和每个插件保留清理机会。核心屏障还要等被取消的任务真正退出。部署时应测量完整停机时间，见[预算计算](../reference/SPEC.md#13-生命周期)与[清理实现](../../crates/core/src/plugin/lifecycle/cleanup/mod.rs)。

| 阶段顺序 | 等待点 | 预算约束 | 超时动作 |
| --- | --- | --- | --- |
| `shutdown` | Resident 中止协程汇合 | `max(剩余, 250ms)` | 返回清理错误 |
| `shutdown` | Task 存储池关闭（SQL 与 Redis） | SQL 取 `max(10%≥250ms, connect_timeout + 250ms)`；Redis 取 `10%≥250ms` | 重连中客户端直接 abort，仅驱动 panic 报错 |
| `shutdown` | `RedisPlugin`、`SeaOrmPlugin` 与 `CachePlugin` 收尾 | Redis/Cache 各 `10%≥250ms`；SeaORM 结合 `release_ping_timeout` | 超时 abort 或记录关池超时日志 |
| `shutdown` | Livecell 页面组件 `drop_component` | 自有切片 25%（至少 500ms），单组件另受 `drop_timeout` 约束 | 累加超时计数并跳过剩余页面 |
| `Fabric` | 关闭全部会话、gossip 与底座自有任务 | 独立绝对期限 | 强制 abort 全部残余底座任务 |

Presence 退场同步在多节点同时停机时识别对端 `Departing` 或已确认的同代 `Empty` 记录立即结束重试，避免浪费等待窗口；`Running` 在运行时外被意外 Drop 时触发无阻塞逆拓扑紧急清理。

## 20. 安全边界

跨节点通信由 `fabric.psk` 派生的 Noise 会话与 AES-256-GCM gossip 封装保护，非回环部署缺 PSK 直接拒绝启动；运维端口与 Fabric 端口由网络策略隔离在私网。HTTP 公开监听离开回环时强制核验 `SecurityPlugin`、独立运维端口、`security.trusted_proxy.policy` 与 `KXED_ENV`。完整威胁模型与默认防线由 [`SECURITY.md`](../../SECURITY.md) 唯一维护。

## 21. 部署示例设计

`deploy/` 下三类生产模板运行同一个 `kxed-example-full-backend` 镜像，仅靠配置裁剪角色：

- **Docker Compose（`deploy/compose`）**：提供 `n1`、`nginx`、`caddy`、`split` 与 `full-stack` 五种拓扑，运维端口 `9090` 仅绑宿主机回环。
- **EC2（`deploy/ec2`）**：统一 `kxed.service` 配合 `LimitNOFILE=65536` 与 30s 停机窗口托管，NGINX/Caddy 屏蔽公网 `/metrics` 并限制单来源连接数。
- **Kubernetes（`deploy/k8s`）**：基于 Kustomize 提供 `app`、`split` 与两阶段 `rollback` 清单；`cargo xtask kustomize-contract` 静态校验滚动发布不变量 `2 × quorum > sum(replicas + maxSurge)` 且 `sum(replicas) - sum(maxUnavailable) >= quorum`，防止滚动期间双主脑裂或跌破多数派。

## 22. 验证设计

框架采用黑盒边界验证原则，禁止读取源码文本断言行为，按八层故障模型正交覆盖：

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
