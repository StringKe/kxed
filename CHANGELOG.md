# Changelog

本文件记录 kxed 各 crate 用户可见的行为变化，格式参照 [Keep a Changelog 1.1.0](https://keepachangelog.com/zh-CN/1.1.0/)，版本号遵循 [Semantic Versioning](https://semver.org/lang/zh-CN/)。破坏性变化每条一行，迁移步骤、改前改后与定位旧写法的搜索式在 [升级指南](docs/UPGRADING.md) 的同名小节。发布步骤见 [发布流程](docs/RELEASING.md)。

## [Unreleased]

### 破坏性变化

- 启用 PostgreSQL 或 MySQL feature 的应用，根 `[patch.crates-io]` 必须照抄 README「依赖补丁」的 `sqlx-core` 一项，漏掉时编译失败；`chitchat`、`fred` 改为 path 依赖，补丁表删掉这两项；tower-http 升到 0.7，tower-sessions 升到 0.15。见 [dependency-patches](docs/UPGRADING.md#dependency-patches)。
- facade feature `session-memory` 改名 `session`，`kxed-plugin-session` 删除 `memory-store` feature。见 [feature-names](docs/UPGRADING.md#feature-names)。
- 删除 `SessionPlugin::redis()`、`CachePlugin::redis()`、`SecurityPlugin::redis()`，后端改由 `session.backend`、`cache.backend`、`security.rate_limit.backend`（`auto`、`memory`、`redis`）选择；`CachePlugin` 发布 `Cache` 句柄，操作返回 `Result`。见 [plugin-backends](docs/UPGRADING.md#plugin-backends)。
- 各 plugin 的 `allow_process_local_in_cluster` 与 `security.rate_limit.per_process_in_cluster` 删除，统一为 `fabric.allow_process_local`；集群里未承认的进程内实现启动失败。见 [process-local](docs/UPGRADING.md#process-local)。
- `MemoryAuthStore` 与内存 SQLite 的 `SqlAuthStore` 进入进程内数据门：带 `fabric.seeds` 启动且 `fabric.allow_process_local` 未列出 `auth` 时 `AuthPlugin` start 失败；`ProcessLocalSurface` 新增 `Auth`，`ALL` 变为 6 项。见 [auth-process-local](docs/UPGRADING.md#auth-process-local)。
- `security.trusted_proxy.policy` 取值改为 `unset`、`peer`、`forwarded_headers`，`disabled` 改名 `peer`，公网绑定未声明时启动失败；Livecell 与 Fly 的同名键改为 `inherit`、`peer`、`forwarded_headers`。见 [trusted-proxy](docs/UPGRADING.md#trusted-proxy)。
- 全站 CSP 不再覆盖路由自带的值，Livecell 页面改由 `livecell.content_security_policy` 下发，封死 Livecell 或过宽时启动失败。见 [csp](docs/UPGRADING.md#csp)。
- 业务 TCP、UDP 改为具名监听 `App::tcp(name, TcpService)`、`App::udp(name, UdpService)`，删除 `ConnCtx`、`UdpCtx`、`TcpFramer` 与 `on_tcp`、`on_udp`、`tcp_framer`、`tcp_bind`、`udp_bind`，配置键改为 `server.{tcp,udp}.listeners.<name>.bind`；WebSocket handler 改为 `Fn(Ws)`；单值 setter 重复调用时启动失败。见 [listeners](docs/UPGRADING.md#listeners)。
- prelude 收敛到常用名字，框架上限常量移到 `kxed::limits`。见 [prelude](docs/UPGRADING.md#prelude)。
- 跨能力调用统一从上下文发起，Task 上下文改名 `TaskCtx`、`MapCtx`、`ReduceCtx` 并按引用传入，删除宏生成的 `submit`、`emit` 与 `JobCtx`、`ResidentCtxExt` 等入口，`Running::app_ctx()` 改为 `app()`。见 [context-calls](docs/UPGRADING.md#context-calls)。
- `AppCtxPush::push` 改为 async 并返回 `PushError`，`Unconfirmed` 表示可能已送达；Fabric 未 ack 的 `tell(Dest::User)` 扇出被抑制时返回 `Busy`。见 [push](docs/UPGRADING.md#push)。
- 错误分类由 `CallFailure` 推导 HTTP 状态；`AppErr::message` 改名 `internal` 且响应体固定为 `internal error`，`AppErr` 增加字段级 `fields`，`Reject` 响应改为 JSON，面向应用的公开错误枚举是 `#[non_exhaustive]`（清单与豁免见 DESIGN 第 3 节）。见 [errors](docs/UPGRADING.md#errors)。
- `Valid<Json<T>>` 与 `Valid<Form<T>>` 读请求体失败（超过 body 上限的 413 等）改为带 code `invalid_body` 的 JSON 响应，原为 `text/plain` 原文。见 [errors](docs/UPGRADING.md#errors)。
- 官方 plugin、capability 与 Livecell 面向应用的错误枚举补上 `#[non_exhaustive]`（`ObjectStoreError`、`AuthError`、`PasswordVerifyError`、`AuthorizationError`、`CsrfError`、`AccountError`、Fly `StoreError`、`EventJsonError`、`PresenceStartError`、`PresenceShutdownError`、`DocumentError`、`I18nError`、`AssetDirError`）；`CsrfError::Unavailable` 的 503 带 code `csrf_unavailable`。见 [non-exhaustive-plugin-errors](docs/UPGRADING.md#non-exhaustive-plugin-errors)。
- 按来源 IP 计数的 Security 限流、Livecell 转发准入与 Fly 登录失败计数改为 IPv4 按地址、IPv6 按 /64、IPv4-mapped 按 IPv4 计数，Redis 限流 key 与 Fly `login_limit.bucket` 的 IPv6 来源文本随之变化。见 [rate-limit-source-prefix](docs/UPGRADING.md#rate-limit-source-prefix)。
- Cron 持久模板新增 format 5（带 `CRON_TZ=` 的计划），旧版本读到时按 `CorruptRecord` 拒绝；显式内存模式的 Cron 准入请求带时区前缀，混合版本集群里旧对端拒绝。见 [cron-time-zone](docs/UPGRADING.md#cron-time-zone)。
- `DispatchError::NoRoute` 改名 `NoExecutor`，code 由 `dispatch_no_route` 改为 `dispatch_no_executor`，仍是 503 与 `NotExecuted`；`DispatchError` 加 `#[non_exhaustive]`。见 [dispatch-no-executor](docs/UPGRADING.md#dispatch-no-executor)。
- 宏：`#[task]` 与 `#[resident]` 的 `error` 缺省为 `AppErr`，`kind` 参数删除，wire 改用 64 位键；`#[resident]` 删除 `messages`，消息由 `#[handles]` 登记；`#[dispatch]` 首参必须是 `&AppCtx`；`#[on]` 签名为 `(event)` 或 `(ctx: &AppCtx, event)`；缺省 identity 改为 `<crate 名>::名字`；`#[local]` 与 `App::events` 删除。见 [macros](docs/UPGRADING.md#macros)。
- `Plugin` 收敛为 7 个方法与 `PluginBuild`、`PluginRun`、`PluginStop` 三种上下文，`dependencies` 与 `cleanup_barrier` 合并为 `declare`，`state::<T>()` 改名 `require_state::<T>()`。见 [plugin-api](docs/UPGRADING.md#plugin-api)。
- Task 与 Resident handler 改为 `async fn`，`MapReduceTask::reduce` 改为按值接收 `self`。见 [async-handlers](docs/UPGRADING.md#async-handlers)。
- `TaskStore` 新增必需方法与 `DeadLetterStore`，`TaskAdmission` 新增 `priority` 与 `trace`，SQL 表与 Redis 布局随之变化，远端执行帧版本升到 4。见 [task-storage](docs/UPGRADING.md#task-storage)。
- `RetryPolicy` 默认只重试确定未执行的 attempt，`TaskOptions` 的结果上限跟随声明。见 [task-retry](docs/UPGRADING.md#task-retry)。
- `#[on(E, durable)]` 订阅者只经 `emit_durable` 执行，普通 `emit` 跳过它们。见 [events](docs/UPGRADING.md#events)。
- Fabric `HELLO_VERSION` 升到 9，节点间流量走 Noise 与 AES-256-GCM，离开回环时必须配置至少 32 字节的 `fabric.psk`，quorum 由 `expected_nodes` 推出，`Envelope` 新增 `trace`。见 [fabric-wire](docs/UPGRADING.md#fabric-wire)。
- 没有 `fabric.seeds` 时 `fabric.cluster.bind` 缺省改为 `127.0.0.1:0`，gossip 随之取 0；有 seeds 时仍是 7900 与 7901。见 [fabric-cluster-bind](docs/UPGRADING.md#fabric-cluster-bind)。
- 时长配置统一为 humantime 文本，未认领的 namespace、缺失的环境与超过上限的请求体都让启动失败。见 [config-format](docs/UPGRADING.md#config-format)。
- `KXED_CONFIG_CHECK` 预检与 `App::check_config()` 改用 `start` 的同一判定：公网暴露缺 SecurityPlugin、management 端口或 `trusted_proxy.policy`，带 `fabric.seeds` 时未经 `fabric.allow_process_local` 承认的进程内数据面，以及 `config.strict` 下未认领的 namespace，都计为 error 并以 78 退出；预检与 start 只认领框架、应用在 `run()` 之前读过与已注册 plugin 的 section，start 在任何 plugin 启动之前检查未认领，配了 section 却没注册对应 plugin 时两边都失败；`ConfigError::UnclaimedNamespaces` 新增 `unregistered_owners` 字段，不带 `..` 解构这个变体的代码编译失败。见 [config-check](docs/UPGRADING.md#config-check)。
- `AppCtxDurableEvents::emit_durable_in` 只接受 `&sea_orm::DatabaseTransaction`，传非事务连接编译失败；事务内后续订阅者接纳失败时保留单条 `Submit` 的分类，调用方回滚事务。见 [emit-durable-in](docs/UPGRADING.md#emit-durable-in)。
- `kxed-plugin-templates` 的 `render_template` 与 `Templates::render` 返回 `Rendered` 而不是 `Html<String>`；`.htm` 与带 `.j2`、`.jinja`、`.jinja2` 后缀的 HTML 模板改为转义，非 HTML 模板的 `Content-Type` 改为 `application/xml` 或 `text/plain`。见 [templates-rendered](docs/UPGRADING.md#templates-rendered)。
- `ResidentRef::call`、`call_until`、`notify` 改为返回 `ResidentCallFuture`、`ResidentNotifyFuture`（`.await` 后才发出调用），手写 `Resident` 的 `Call`、`Reply` 需要 `Send + Sync`。见 [resident-call-future](docs/UPGRADING.md#resident-call-future)。
- `run()` 默认安装日志，示例不再调用 `kxed::logging::init()`。见 [logging](docs/UPGRADING.md#logging)。
- `Html::trusted` 改名 `Html::dangerously_from_raw`，`Html::as_str` 删除。见 [html](docs/UPGRADING.md#html)。
- Livecell 组件错误改为 `LiveError`，`LC_VERSION` 升到 6，vendor 换成 Alpine CSP 构建，删除内联资产，入站 Relay 按成员与资产形状准入。见 [livecell](docs/UPGRADING.md#livecell)。
- SDUI 与 Fly 的若干名字改名，内置文案改为 `sdui-*`、`fly-*` 目录 key，`ResourceContract::Record` 要求 `Serialize`。见 [sdui-fly](docs/UPGRADING.md#sdui-fly)。
- Security 与 Auth：handler 期限改由 `server.http.handler_timeout` 约束，CSRF 与 WebSocket Origin 校验默认开启，公网绑定要求 SecurityPlugin 与 management 端口，`auth.default_policy` 默认 `required`，`with_store` 接收 validator。见 [security-auth](docs/UPGRADING.md#security-auth)。
- `SecurityPlugin` 不再是 unit struct，也不再实现 `Copy`，用 `SecurityPlugin::new()` 构造。见 [security-plugin](docs/UPGRADING.md#security-plugin)。
- `HttpDrainSignal` 在 Transport drain 开始时取消，流式 gRPC 按单条消息限长，request id 与 `kxed_build_info` 的格式变化。见 [http](docs/UPGRADING.md#http)。
- 指标改名：`kxed_task_duration_seconds` 改为直方图，Livecell 的 `*_micros_total` 改为 `*_seconds_total`，`kxed_fabric_psk_configured` 删除。见 [metrics](docs/UPGRADING.md#metrics)。
- 部署：运维端点只在 9090，示例删除 `resources.mode`，full-backend 监听名为 `main`，清单显式声明 `trusted_proxy.policy` 与 `fabric.allow_process_local`，k8s 新增 egress 策略。见 [deploy](docs/UPGRADING.md#deploy)。
- 其余改名：`FrameJsonError`、`WsRoutes`、`Udp::bind`、`ResidentSettingsError` 等，smoke 的 `/pid` 路由删除。见 [renames](docs/UPGRADING.md#renames)。
- `ResidentCallError::NotRegistered` 改为 `NotExecuted`，`is_retryable()` 为真，HTTP 由 500 改为 503 并带 `Retry-After: 1`；本进程的 `ResidentError::NotRegistered` 仍为 500。见 [resident-not-registered](docs/UPGRADING.md#resident-not-registered)。

### 新增

- 持久 Event：`AppCtxDurableEvents::emit_durable(event)` 与 `emit_durable_in(&transaction, event)`（prelude 已引入）为每个 `#[on(E, durable)]` 订阅者接纳一条 identity 为 `kxed.event.durable` 的持久 NormalTask，幂等键是 `blake3(event_id + handler)`；handler 返回 `Err` 按指数退避重试，handler 已改名删除或版本不符时不重试并进入死信。显式内存 Task 模式返回 `EmitDurableError::DurableStorageRequired`，不能加入调用方事务的存储在 `emit_durable_in` 返回 `TransactionUnsupported`。普通 `emit` 遇到只有 durable 订阅者的事件计 `kxed_event_durable_skipped_total{identity}`。
- `kxed::sse`：`Sse::new(&ctx, stream)` 默认 15s keep-alive，drain 时发 `retry` 与 `event: kxed.drain` 后正常结束；`Sse::from_topic(&ctx, topic)` 把 topic 广播转成事件流，缓冲满时丢帧计 `kxed_http_sse_dropped_total`。
- 流式 gRPC：`server.http.grpc.streaming` 与 `server.http.grpc.max_message_bytes`，tonic 的 `server::Grpc` 可直接作为路由 handler；drain 切片快到期仍未结束的流以 `grpc-status: 1` 收尾并计 `kxed_http_grpc_stream_drain_cancel_total`。
- 请求体校验（facade feature `validate`）：`kxed::extract::Valid<Json<T>|Form<T>|Query<T>>` 与 `kxed::garde`，失败回 422，code 为 `validation_failed`，逐字段错误在 `fields`。
- OTel：`otel` 构建安装跨进程 trace 钩子，Event 跨进程帧、Resident ask 与 notify、Task 持久记录与远端执行帧携带 25 字节 trace context，对端在 `event.handle`、`resident.handle`、`task.run` span 里执行；`telemetry.logs.enabled`（默认 false）与 `telemetry.logs.level`（默认 info）经 OTLP `/v1/logs` 导出日志。OTLP/HTTP 导出 traces 与两项 HTTP 指标，入站 `traceparent` 成为导出 span 的父节点。
- 配置：`server.addr_file` 在就绪后原子写出实际监听地址（`kxed::AddrFile::read` 读回）；`server.slow_poll_threshold` 计数单次 poll 过慢的 handler（`kxed_handler_slow_polls_total{surface}`）；`App::check_config()` 与环境变量 `KXED_CONFIG_CHECK=1` 只检查配置，通过退出 0，否则 78；`kxed_core::config_section!` 登记第三方 section 与集群内必须一致的键。
- 默认值推导：`tasks.control_timeout` 缺省取 min(1s, lease_duration/3)，`tasks.storage.poll_interval` 缺省取 min(100ms, lease_duration/3)，`residents.deactivate_timeout` 缺省取 min(2s, call_timeout, 停机窗口的 80% 减 call_timeout)。
- `kxed::HttpDrainSignal` 作为框架 state 提供，长响应据此在 drain 时主动结束。
- `kxed::testing::TestCluster`（Unix）用同一个 binary 起 N 个进程，全部绑定 `:0`，Task 存储共用一个 SQLite 文件，提供 `kill`、`stop`、`resume`、`restart` 与 `wait_live_nodes`；`TestApp::tcp(name)`、`udp(name)` 返回 `TestTcp`、`TestUdp`。
- facade feature：`session-sqlite`、`session-postgres`、`session-mysql`（`SqlSessionStore`）、`cluster-backends`（编入 `redis` 与 `task-redis`，并为已选入的 session、cache、security 打开 Redis 后端）、`templates` 与 `templates-autoreload`、`object-store`、`livecell-object-store`。
- Session：`SqlSessionStore` 与 `SessionPlugin::sql(store)`，record 存在应用数据库的 `kxed_session_records` 表，`SqlSessionStore::migrate` 建表；共享数据库按 `Shared` 处理，内存 SQLite 按 `ProcessLocal` 处理。
- 新官方 plugin `kxed-plugin-templates`（MiniJinja 2.24）：`TemplatesPlugin::new()` 从 `templates.dir` 加载模板，`with_env` 注册过滤器与函数，handler 经 `AppCtxTemplates::render_template(name, ctx)` 得到 `Rendered`（实现 `IntoResponse`，`body()`、`into_body()`、`content_type()`）；模板名去掉 `.j2`、`.jinja`、`.jinja2` 后缀后，`.html`、`.htm` 按 HTML 转义并返回 `text/html`，`.xml` 按 HTML 转义并返回 `application/xml`，其余不转义并返回 `text/plain`；转义回调在 `with_env` 之后设置，不能被它覆盖；错误返回 500；`templates.autoreload` 需要 feature `autoreload`，只用于开发态。
- Livecell i18n：`Catalog`、`Locale`、`Text::msg`、`RenderContext::locale` 与 `t`；locale 按 `kxed_locale` cookie、Viewer 偏好、`Accept-Language` 协商并随 page 保存，缺 key 计入 `kxed_livecell_i18n_missing_total{locale}`；配置 `livecell.i18n.default_locale` 与 `livecell.i18n.supported`，`POST {endpoint}/locale` 与浏览器 `$kxed.setLocale` 切换语言。
- SDUI 与 Fly 内置文案目录（en、zh-CN）：`ClosureCtx::localized`、`t`、`text`，`Validator::run_localized`、`FormState::submit_localized`；Fly `Panel::locales`、`catalog(locale, ftl)`、`build_catalog`，`AccountError::message_key`。
- 新官方 plugin `kxed-plugin-object-store`（facade feature `object-store`）：`ObjectStorePlugin::new()` 按 `object_store.s3.*` 连接 S3 兼容存储，凭据以 `SecretString` 脱敏，ready 时做一次有界探测；`ObjectStorePlugin::with_stores` 使用调用方构造的存储；handler 经 `AppCtxObjectStore::object_stores()` 读写。
- Livecell 对象存储上传（feature `upload-object-store`，facade `livecell-object-store`）：`LivecellPlugin::object_store_uploads()` 复用 `ObjectStorePlugin` 的连接建 `ObjectStoreUploads`，locality 为 `Shared`，`livecell.uploads.prefix` 与 `timeout` 控制对象 key 前缀与单次请求上限；没有注册 `ObjectStorePlugin` 时启动失败。
- Security：`SecurityPlugin::rate_limit_key` 让限流按应用给出的 key 计数，闭包返回 `None` 时回落来源 IP；Redis 后端把 key 存成定长摘要。
- Livecell：`LivecellRuntime::check_relayed`、`registered_file`、`registered_remote`、`mount_localized`、`remount_localized`；`ViewerProfileSource::locale`。
- Task：`#[task(aliases = [..])]` 让新声明认领旧 identity 的记录；`TaskPlugin` 启动时做一次 identity 普查，没有认领的未结束记录逐组写 warn，条数写入 `kxed_task_unregistered_identity_records`。
- Task 死信、优先级与队列：`#[task(dead_letter)]` 进入 `TaskStatus::Dead`，`TaskService::dead_letters`、`requeue_dead`、`purge_dead`；`TaskPriority` 与 `#[task(priority = "high")]`；`#[task(queue = "reports")]` 与 `tasks.queues.<name>.{concurrency, consume}`。
- Task：PostgreSQL 与 MySQL 的服务器时钟跳变用例（`server_clock::`）覆盖前跳越过租约、后跳与前跳越过 `result_ttl`。
- Fabric：`FabricHandle::push_user` 与 `UserPushError`，没有 route 时收敛扇出等 ack 1 秒，并按 uid 记录否定确认；`FabricHandle::traced(trace)` 让同名发送方法携带 trace context；`fabric.psk_accept` 支持滚动轮换 PSK，见 [Fabric 传输](docs/FABRIC-TRANSPORT.md#密钥轮换)。
- 补丁副本导出编译期标记 `REQUIRES_KXED_PATCH_CRATES_IO_IN_ROOT_CARGO_TOML`，`kxed-task`、`kxed-plugin-seaorm`、`kxed-plugin-auth` 与 `kxed-plugin-session` 按 feature 引用，漏配补丁表时编译失败。
- Security：counter `kxed_security_forwarded_header_ignored_total` 统计 `unset` 或 `peer` 下被忽略的转发头，每进程每 60 秒至多一条 warn；`RateLimitBackendKind`；gauge `kxed_security_rate_limit_process_local_clustered`。
- 进程内 TLS（facade feature `tls`、`tls-ring`）、HTTP/2（`http2`）、响应压缩（`compression`）、静态文件（`static-files`）与 multipart（`multipart`），配置见 [配置参考](docs/CONFIGURATION.md)。
- `AppErr` 实现 `CallFailure`，按状态码分类（503 为 `NotExecuted`，502 与 504 为 `Indeterminate`，其余为 `Settled`），没设 code 或从 wire 解码时 `code()` 为 `app_error`；`EmitDurableError` 实现 `CallFailure`，`DurableStorageRequired` 与 `TransactionUnsupported` 转为带 code `event_durable_storage_required`、`event_transaction_unsupported` 的 500。
- `From<TaskOptionsError> for AppErr`：handler 里对 `TaskOptions::new`、`TaskAffinity::new`、`IdempotencyKey::new` 与 `RetryPolicy` 直接用 `?`，结果为 500 `task_internal`，原文只进日志。
- `kxed::config_check_requested()` 判断预检模式，供 `run()` 之前连库、迁移的应用跳过这些步骤；facade 导出 `kxed::config_section!`。`AuthStore::is_process_local()`（默认 `false`）声明认证存储是否按进程各存一份。
- `kxed::CallRetry` 与 `Retried` 按 `FailureClass` 重发；`kxed::codec` 再导出 tokio-util 编解码器；`kxed::tracing` 再导出 tracing；`App::cron`、`App::provide`、`App::version`、`App::run_blocking`、`App::logging`、`App::without_logging`。
- full-backend 示例用 utoipa 6 为全部 HTTP 路由生成 `/openapi.json`，经 `App::axum_router` 匿名挂载；livecell-cluster 示例新增 `object-store` feature；`examples/resident-sql`、`examples/result-dispatch` 与 `examples/search`。
- 可观测性：告警组 `kxed-delivery`（`KxedEventDurableSkipped`、`KxedTaskUnregisteredIdentityRecords`、`KxedSseEventsDropped`、`KxedGrpcStreamsCancelledAtDrain`）；k8s component `deploy/k8s/forwarded-headers`。
- xtask：`doctor`、`config-check`、`manifest-check`、`perf-smoke`、`verify-all`、`bench-compare`、`reliability`、`readme-consumer --patch-guard`；`services rounds` 新增 `task-sql-clock`、`task-sql-blackhole`、`session-sql`、`upload-s3`、`cache` 与 `security-shared` 轮次；`KXED_SMOKE_PORT_BASE` 整体挪动 smoke 端口。
- xtask：docs-check 核对 LAYOUT 目录树、Markdown 链接与锚点、README 补丁表、feature 名、`docs/en` 译文结构、仓库路径、full-backend curl 的认证头、告警条数与 promtool 用例、破坏性变化的升级链接、前置工具表、指标名与错误码；guide-check 编译每个自洽的中间工程，运行教程里的验证命令并逐行比对输出，要求教程依赖与 README 快速开始一致。
- fuzz：`fuzz/` nightly 独立 workspace，target 清单由 `cargo xtask fuzz list` 列出（含 `livecell_upload_headers`、`livecell_locale`、session 记录解码 `session_record`、Fly 账户表单 `fly_account_form` 与 relay morph 结构检查 `livecell_relay_markup`），`cargo xtask fuzz list|lock|check|run|replay|cmin`。
- Cron 本地时区：`CronSchedule::parse` 接受首个 token `CRON_TZ=<IANA 名>`（tzdb 随 binary 打包，新增依赖 jiff），新增 `CronSchedule::time_zone()`；夏令时拨快跳过的本地时刻当天不触发，拨回重复的时刻只触发一次。
- `/metrics` 导出 `kxed_log_dropped_lines_total`，统计 `run()` 默认安装或经 `kxed::logging::init()` 安装的 stdout 日志因缓冲写满丢弃的行数，应用自装 subscriber 时不导出；告警 `KxedLogLinesDropped`。full-backend 示例改用 `run()` 的默认日志。
- `MapEmitError` 与 `TaskKeyError` 实现 `CallFailure` 与到 `AppErr` 的转换，mapper 里直接用 `?`；新增 code `task_map_duplicate_key`、`task_map_sealed`、`task_map_capacity`、`task_map_closed`、`task_deadline_exceeded`、`task_invalid_key`。
- `EmitDurableError::PartiallyAdmitted { admitted, error }`：`emit_durable` 在已有订阅者被接纳之后再失败时返回它，分类 `Indeterminate`，504，code `event_partially_admitted`；原先返回 `Submit`，可能被按 503 重发而让已接纳的订阅者再执行一次。
- `Plugin::process_local_surfaces(&ProcessLocalProbe)`（默认空）按配置与注册清单报出 plugin 会选用的进程内实现面，`ProcessTopology::check_process_local` 是 build/start 与预检共用的集群判定；`PluginBuild::process_local_probe`、`PluginRun::process_local_probe`、`ProcessLocalUse`、`RedisPlugin::provides_pool`、`FabricConfig::starts_clustered`。`config_section!(T, plugins = [P, ..])` 登记读取 section 的 plugin，`kxed_core::check_registered_sections` 按注册清单读取并认领。
- `kxed_core::source_prefix`：按来源计数的统一口径，Security 限流与 Livecell 转发准入共用。
- 宏诊断：`Event`、`TaskSpec` 漏写 `#[kxed::event]`、`#[kxed::task]` 时报自定义 E0277；Resident 调用未登记的消息时报 `` `{R}` does not handle `{M}` ``；`#[dispatch]` 与 `#[resident]` 的 `kind` 迁移提示改为各宏实际接受的 `identity` 或 `namespace`；`#[on("Notice")]` 给出 `#[on(Notice)]` 写法。
- xtask：`verify-all` 在 release 与 services-up 之间新增 `deploy` 阶段，按 HEAD 构建 full-backend image、核对 revision LABEL，再跑 Compose、容器与 EC2 proxy 的真实 smoke，缺 Docker 记 UNKNOWN；`perf-smoke` 新增 S2 与 S2-16K 两项比值，B 系列取 3 次中位数；`kxed-gates --channel-control` 接受只给载荷与窗口两个参数。
- fuzz：新增 `sdui_markdown`、`sdui_table_cursor` 与 `fly_table_cursor` 三个 target；`kxed-livecell-fly` 新增 `fuzz` feature 导出 SeaORM 游标入口。
- `App::declare_plugin::<P>()` 按类型声明 plugin：预检据此认领它读取的 section，`start` 要求每个声明都有 `App::plugin` 注册的实例；在 `run()` 之前连库的应用，预检分支与正式启动共用一个构造 `App` 的函数，见 [config-check](docs/UPGRADING.md#config-check)。
- `AppCtx::require_state::<T>() -> Result<Arc<T>, AppErr>`：缺失时 500、code `state_missing`、响应体 `internal error`，替代 `state::<T>().ok_or_else(..)?` 的样板。
- `CacheError`、`SearchError`、`AuthError`、`PasswordVerifyError`、`AuthorizationError` 实现 `CallFailure` 与到 `AppErr` 的转换，handler 直接 `?`；`CsrfError` 补 `CallFailure`。状态码与 code 见 [SPEC 第 3.2 节](docs/SPEC.md)；`SearchError::Unsupported` 为 501 `search_unsupported`。
- facade 按能力分组的模块 `kxed::task`、`kxed::event`、`kxed::resident`，模块文档写明各方法返回哪种错误；`kxed::TaskService` 等根路径照常可用。
- `examples/task-queues`：Task 优先级、队列隔离与受 token 保护的死信列出、重放、清理路由。
- fuzz：新增 `sdui_rich_text` target，覆盖 `sanitize_html` 的标签与链接白名单。
- xtask：`verify-all` 在 release 与 deploy 之间新增 bench 阶段（完整 `kxed-gates`、N=10 `kxed-orchestrator`、N=1 的 10 个性能面、3 次 `kxed-saturate L17 L49-search`），判定写进记录的「bench 明细」；`perf-smoke` 新增 F1 / F1d 比值（上限 80.3），每个比值、预算与 gates 结局写进记录的「perf-smoke 明细」；`docs-check` 新增 Rust 示例接线与 `third_party` 副本许可证正文两条检查；`default-process-smoke` 对 fly-tenant 运行一次 `KXED_CONFIG_CHECK=1` 预检。
- `Plugin::check_config(&self, &ProcessLocalProbe)`（默认 `Ok`）报出只凭配置与构造参数就能判定的错误；`KXED_CONFIG_CHECK` 预检对每个注册实例调用它，plugin 在自己的 build 或 start 开头调用同一函数。Session 内存预算与 backend 取值、Auth 的 session cookie 与 AuthStore、Redis Cache 的期限、`search.sync.enabled` 缺 `with_sync`、Task 设置与 Livecell 的 endpoint、CSP、i18n 与转发限额由此在预检报出。
- `App::exit_on_config_error(result)`：`run()` 之前读配置的结果交给它，预检模式下出错时打印 `config check: FAIL` 报告并以 78 退出；`default-process-smoke` 断言 fly-tenant 缺 TOTP 密钥时预检以 78 退出。
- `kxed-plugin-seaorm` 的 `DbError` 与 `kxed-plugin-session` 的 `SessionError`（facade `kxed::plugins::seaorm::DbError`、`kxed::plugins::session::SessionError`）实现 `CallFailure` 与到 `AppErr` 的转换，handler 写 `.map_err(DbError::from)?`；连接与锁类错误 503，执行期断连 504，唯一与外键冲突 409，记录缺失 404，其余 500 且响应体固定，对照表见 [上手教程第 2 节](docs/GUIDE.md#2-http-路由)。
- `ResidentIdError` 实现 `CallFailure` 与到 `AppErr` 的转换，返回 400、code `resident_invalid_id`，handler 可直接写 `ctx.resident::<R>(ResidentId::new(id)?)?`。
- `kxed::task`（及根路径）再导出 `CancellationToken`、`TaskKeyError`、`TriggerError`、`MapChildOutcome`、`ParseTaskIdError`、`TaskResult`、`AfterTrigger`、`AtTrigger`、`ParseCronScheduleIdError`、`ParseCronOccurrenceIdError`、`TaskSettingRule`、`TaskSettingsError`、`TaskPlugin`；`kxed::limits` 补 `MAX_TASK_KEY_BYTES`、`MAX_IDEMPOTENCY_KEY_BYTES` 与 `MAX_RESIDENT_MAILBOX_BYTES`。
- fuzz：新增 `grpc_message_limit`（流式 gRPC 帧头上限）与 `fly_record_key`（Fly 记录主键路径段）两个 target。
- 文档：[升级指南](docs/UPGRADING.md)、[扩容指南](docs/SCALING.md)、[已知问题](docs/KNOWN-ISSUES.md)，以及英文版 [README](docs/en/README.md)、[GUIDE](docs/en/GUIDE.md) 与 [MODEL](docs/en/MODEL.md)。上手教程新增 Event 订阅、Result dispatch、Search 与认证各节；Fly 教程第 7 节是可运行的账户、租户与 session 接线。

### 变更

- 应用没有任何 Task 声明时，默认 assembly 不打开 Task 存储；只有 durable 订阅者或其他 Task 声明时才打开。
- 没有注册 TCP 或 UDP 监听时不绑定业务 TCP、UDP listener。
- Task 持久领取一次领满一批时把接纳提示接力给下一个进程；MySQL 的接纳、开始检查点与结算合进 group commit，每批一次提交与一次 redo fsync，PostgreSQL、TiDB 与应用传入的连接池不变。
- Task SQL 自建连接池：回池探测通过后不再追加 ping，PostgreSQL 只对空闲 1s 以上的连接在取出前探活，每次借用连接在语句之外只多 1 个往返；等连接超时返回 `Overloaded`（503 `task_storage_overloaded`）。
- Fabric record 层用 Noise split 出的密钥原地加解密，读侧在明文缓冲为空时原地解密切出 record，免一次拷贝；writer 把批次拷贝进连续缓冲加密后一次写出。
- Fabric `fabric.gossip.bind` 缺省取 cluster bind 的同一 IP、端口加 1，cluster 端口为 0 时也取 0。
- 公开连接进程没有注册 SecurityPlugin、HTTP 与 WebSocket listener 都绑在回环时，启动写一条 `kxed::runtime` info（category `security`），提示同机反向代理对外服务时要注册 SecurityPlugin；承认键放行公网绑定的 warn 改为写明缺少 CSRF 检查，请求体只受 `server.http.max_body_bytes` 约束。回环 bind、注册了 SecurityPlugin 而 `security.trusted_proxy.policy` 仍为 `unset` 时，启动写一条 `kxed::runtime` warn：同机反向代理下全部客户端共用代理 IP 的一个限流桶。
- `cargo xtask verify-all` 每个阶段结束后即更新验收记录与索引行，中断时未结束的阶段记 UNKNOWN 并在结论栏标注未完成；`--only`/`--skip` 局部运行时记录文件名带阶段后缀，结论与索引写明局部运行，不再打印整体 PASS。
- `manifest-check` 核对 crate 依赖方向（[LAYOUT 第 1 节](docs/LAYOUT.md#1-分层和依赖方向)），违反时打印 `crate -> dep`；`docs-check` 核对 `third_party/README.md` 的编译期标记使用方清单与生产代码一致，并把 `AppErr` 与 `EmitDurableError` 的 code 纳入错误码文档检查。
- `cargo xtask verify-all` 的 rounds 阶段总是运行 `search-engines`、`redis-cluster` 与 `redis-sentinel`，services-up 阶段同时启动 `search` profile 的 meili、typesense、clickhouse、elasticsearch 与 opensearch。
- 承载 Resident 的进程在接管门控第一次放行前 `/readyz` 返回 503，原因行为 `resident takeover pending`；`/readyz` 在 503 时正文首行为 `not ready`，之后每行一个 `reason:`。
- 框架手写的 `kxed_*` 指标 family 全部带 `# HELP`；HTTP 5xx 的 warn 日志改为每个路由模板每 10 秒一条。
- advisory 门禁对根锁、fuzz 锁与 third_party 合成锁的 `cargo audit` 都带 `--deny warnings`，不带任何 ignore。
- 依赖：根 `Cargo.toml` 新增 `[workspace.dependencies]`，成员改为 `workspace = true` 继承，由 gate 的 `manifest-check` 强制；`kxed-macros` 改用 syn 3，WebSocket 客户端改用 tungstenite 0.30；Auth 的 jsonwebtoken 改用 ring，构建不再需要 cmake。
- 部署：full-backend 镜像以固定 digest 的 `# syntax=docker/dockerfile:1.27` 开头，target 与 Cargo 缓存用 `sharing=locked` 的 BuildKit cache mount；compose 演示拓扑的 secret 改由 POSIX sh 脚本生成；没有 Redis 的 compose split 与 ec2 background 承认 `rate_limit`。
- 示例：fly-tenant 改用 `SqlSessionStore` 与 `SessionPlugin::sql`；livecell-foundation 默认装载 SecurityPlugin，页面在 `REQUIRED_CSP` 下运行。
- 仓库工具链升到 Rust `1.98.1`；xtask 启动时把子进程的工具链固定到 `rust-toolchain.toml` 的 channel，mise 等工具换掉 rustc 时 gate 照常运行。
- `KXED_CONFIG_CHECK=1` 与 `App::check_config()` 还按 `start` 的同一判定报告 App 登记错误（单值 setter 重复调用、`App::version` 长度、Event 校验、kind 冲突）、路由冲突、具名监听重名或名称非法，以及公开连接进程上 `TcpService::max_frame_len` 越界，这些配置原本就会启动失败，现在预检也以 78 退出。
- release 的 `deploy-static` 总是带 `KXED_DEPLOY_DOCKER=1` 运行，本机缺的校验工具改在固定 digest 的容器里运行，不再输出 SKIP；`docs-check` 的错误码来源改为自动发现，Session README 纳入错误码文档，UPGRADING 每个小节要求「引入提交」行（未提交时写 `Unreleased`）。
- Livecell：事件阶段的 `Unavailable` 不自动重发；`runtime.js` 体积预算为 116 KiB；navigate、remount、event、query 与上传都按页面路径复查认证与授权。
- 缺 SecurityPlugin 时的两条 `kxed::runtime` 安全日志在缺项清单里加上 WebSocket Origin check。
- 没有配 `fabric.psk` 的进程第一次观察到远端成员时写一条 warn，单进程不触发；[SECURITY.md](SECURITY.md#fabricpsk-的安全属性) 写明回环默认 key 由公开常量派生，同机进程都能用它入网，多用户主机与多容器 Pod 必须配 PSK。
- `cargo xtask verify-all` 的 bench 阶段在本机放置下把 `kxed-surfaces` 的 N=1 吞吐下限单列为 `kxed-surfaces N=1 floors` 一行 UNKNOWN，原步骤的 PASS 只覆盖正确性、过载恢复与预算，本机 verify-all 因此以非零退出；`services rounds` 的 cache 轮次同时运行 lib 内的 ignored 用例。
- Livecell：`livecell.forward.enabled` 为 `auto` 时，不接公开连接的进程照常启动且不建转发器，原来在集群里启动失败；显式 `true` 加不接公开连接仍启动失败，`KXED_CONFIG_CHECK` 预检按同一判定报错。

### 修复

- Livecell 与 Fly 的 `trusted_proxy = inherit` 只跟随已注册的 `SecurityPlugin`：没有注册时，配置里残留的 `security.trusted_proxy.policy` 不再让 Livecell 转发准入与 Fly 登录来源采信转发头，按连接对端计；`FlyAccountPlugin` 排在 `SecurityPlugin` 之后启动。
- Fly SeaORM 写事务的 COMMIT 遇数据库明确回滚（SQLSTATE `40001`、`40P01`，MySQL 1213，TiDB 9007、8022）时返回 `ResourceErrorKind::Conflict`，新建页保留表单。
- Session Redis 后端的 create 只发一次 `SET NX`，断连按后端不可用返回，回复丢失不再留下无人引用的记录。
- Auth SQL 存储的连接层复查与 SeaORM plugin 用同一 `ErrorCause` 判定，PostgreSQL `57P01` 等服务端断开的错误码也触发复查。
- fred 副本的 `utils::static_str` 去掉 unsafe，chitchat 与 fred 副本都加 `#![forbid(unsafe_code)]`。
- Task SQL 自建连接池：回池时池已关闭、超龄与探测判否三种情况直接丢弃连接，不再走无期限的优雅关闭（`third_party/sqlx-core`）。
- Fabric：每个 hostname seed 至多一个在途 resolver 线程，挂起的系统 resolver 不再按轮数累积线程。
- facade 用户写 `#[task]` 而省略 `max_input` 或 `max_result` 时不再因缺省上限常量不可见编译失败（E0603）；公开路径仍是 `kxed::limits`。
- Presence 快照同步失败的 warn 如实描述重试节奏：`retrying with per-peer backoff capped at 5s`。
- `kxed-plugin-seaorm` 不带 driver feature 时编译失败；Redis plugin 的 rustls 显式选择 CryptoProvider；Resident wire 解码拒绝有效帧之后的剩余字节。
- Livecell 的 connection 与 csrf token 改用常量时间比较；Fly 登录限流不再能只凭用户名锁定已知账户；TOTP 待启用密钥 600 秒过期。
- Fabric：引入 `third_party/chitchat`（0.13.0 补丁），多字节字符开头的 gossip key 不再让 chitchat panic。
- Task：持久记录过保留期后读成 410 而不是 404（见 [验收记录](docs/verification/2026-10-04-b645-task-storage.md)）；`max_attempts` 接近 `u32::MAX` 时解码为 `CorruptRecord`，不再溢出 panic。
- Livecell：浏览器消息与跨节点转发载荷里的大指数浮点重编码后保持原值。
- Livecell：入站 Relay 的 morph HTML 经结构检查，含 `script`、`iframe` 等元素、`on*` 属性、`javascript:` URL、改写 URL 或事件属性的 Alpine 绑定、`x-html`、注释或未闭合标签时整帧拒绝，失陷成员不能借 relay 注入脚本。
- SDUI：跨进程投递的富通知保留 icon 与 actions，发送节点剥离本进程封印验不过的片段，owner 结构检查后用自己的封印重新封印；此前 owner 校验失败会静默丢掉它们。
- Resident：`KIND_RESIDENT_RELEASE` 按 Fabric 会话认证的请求方判定，只有本机视图判定的接任者能停用活跃实体，其他持有组 PSK 的成员伪造的 release 回 `Retained`。
- 宏诊断：`impl Handles<M>` 漏写 `#[kxed::handles]` 时报 E0277「is missing `#[kxed::handles]`」并指向该 impl，不再提示手写内部常量 `ADD_KXED_HANDLES_ATTRIBUTE`。
- Redis：Fred 补丁把握手期间对端关闭连接报为 IO 错误并按重连策略重试。
- 定时验证：kv 轮次构建 `valkey-faketime` 镜像，`services rounds` 开跑前核对所需本地镜像；缺环境变量的真实库用例直接失败，不再打印 UNKNOWN 后通过；fuzz 崩溃样本进入 `fuzz/regressions/` 并在每次运行前回放。
- `kxed-saturate` 与 `kxed-surfaces` 的若干判定改为同轮中位数，macOS 上不再因整机网络内存耗尽而间歇 FAIL。
