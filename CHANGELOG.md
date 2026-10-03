# Changelog

本文件记录 kxed 各 crate 用户可见的行为变化，格式参照 [Keep a Changelog 1.1.0](https://keepachangelog.com/zh-CN/1.1.0/)，版本号遵循 [Semantic Versioning](https://semver.org/lang/zh-CN/)。标「破坏性」的条目需要应用改代码、配置或部署，迁移方式写在同一条里。发布步骤见 [发布流程](docs/RELEASING.md)。

## [Unreleased]

### 破坏性变化

- Fabric `HELLO_VERSION` 由 6 升到 7，Hello 携带 wire 形状表。v6 与 v7 进程建不成 session，滚动升级必须整批替换 binary。
- `fabric.psk` 下限由 8 字符改为 32 字节（按 UTF-8 字节计，常量 `kxed_fabric::MIN_PSK_BYTES`）。迁移：换成至少 32 字节的随机值，例如 `openssl rand -hex 32`。
- `AppErr` 的 dispatch 应答与 Resident 业务错误 wire 形状改为 `(status, message, code, retry_after_secs, details)`，与旧进程不兼容，滚动升级整批替换。
- postcard 解码要求恰好用尽输入，Event、Task、Resident 与 dispatch 帧末尾多出字节按解码失败处理，旧进程不再丢弃新进程追加的尾字段。
- `#[local]` 宏删除，它没有任何效果。迁移：删掉该属性。
- 宏的显式 `kind = N` 落在保留段 `0..=31` 时编译失败。
- `#[event]` 与 `#[task]` 结构体字段上的 `#[serde(flatten)]`、`#[serde(skip_serializing_if = ..)]` 编译失败。
- Task 与 Resident handler 改为 `async fn`：`NormalTask::run`、`MapTask::map`、`MapReduceTask::{map, reduce}` 与 `Resident::{activate, handle, tick, deactivate}` 返回 `impl Future + Send`，不再手写 `Box::pin` 与显式生命周期。迁移：把 `fn run(self, ctx: TaskContext) -> TaskFuture<'static, Result<T, E>> { Box::pin(async move { .. }) }` 改成 `async fn run(self, ctx: TaskContext) -> Result<T, E> { .. }`，Resident 方法去掉 `'a`。
- `MapReduceTask::reduce` 由 `&mut self` 改为 `self`。
- `ResidentFuture` 不再公开，`TaskFuture` 移出 prelude。
- plugin lifecycle 上下文（`PluginBuild`、`PluginStart`、`PluginReady`、`PluginDrain`、`PluginShutdown`）的 `state::<T>()` 改名 `require_state::<T>()`，返回 `PluginResult<Arc<T>>`；handler 侧的 `AppCtx::state` 保持返回 `Option`。迁移：plugin hook 里的 `ctx.state::<T>()?` 改为 `ctx.require_state::<T>()?`。
- facade 的 `kxed::PluginRoutes` 删除，统一用 `kxed::WsRoutes`（prelude 同步）。
- `kxed_presence::EventJsonError` 改名 `FrameJsonError`，与 Event 的 `EventJsonError` 区分。
- `kxed_fabric::ConfigError` 改名 `FabricConfigError`。
- `kxed::auth`、`kxed::search` 等 9 个官方 plugin module 与 `kxed_fabric` 根部改为显式再导出，plugin crate 新增的公开项不再自动出现在 facade。
- `ConfigError` 加 `#[non_exhaustive]`。core、Task、Resident、Security 等公开错误枚举一律 `#[non_exhaustive]`，跨 crate 的 `match` 要加通配臂。
- 未被任何 `ConfigSection` 认领的配置 namespace 默认让启动失败（`ConfigError::UnclaimedNamespaces`）。迁移：改正拼错的键；应用自己的 namespace 在 `App::start` 之前经 `RuntimeConfig::repository().section::<T>()` 读取；确实要保留时设 `config.strict = false`。
- 显式选择的环境（builder、`KXED_ENV` 或 `.env` 里的 `KXED_ENV`）在 config 目录存在、但 `environments/<env>` 与 `.env.<env>` 都不存在时启动失败（`ConfigError::MissingEnvironment`）。
- `.env.<env>` 里写 `KXED_ENV` 或 `KXED_CONFIG_DIR` 时启动失败（`ConfigError::EnvironmentSelector`）。
- 时长配置统一为 humantime 文本，键名去掉单位后缀；写整数或旧键名都启动失败。涉及的键：`fabric.detector.gossip_interval`、`fabric.detector.dead_node_grace`、`fabric.session.retire_deadline`；`session.backend_timeout`、`session.anonymous.ttl`、`session.expiry.duration`（原 `expiry.seconds`）；`cache.time_to_live`、`cache.time_to_idle`；`redis.startup_timeout`、`connection_timeout`、`command_timeout`、`health_check_interval`、`health_check_timeout`、`reconnect_min_delay`、`reconnect_max_delay`；`database.startup_timeout`、`acquire_timeout`、`idle_timeout`、`max_lifetime`、`statement_timeout`、`health_check_interval`、`health_check_timeout`、`release_ping_timeout`；`search.analytics.acquire_timeout`、`search.analytics.statement_timeout`、`search.sync.lease`、`poll_interval`、`max_backoff`、各引擎的 `timeout`、`search.meilisearch.task_timeout`、`search.lake.query_timeout`；`fly.accounts.challenge_ttl`（原 `challenge_seconds`）。迁移：`backend_timeout_ms = 500` 改写为 `backend_timeout = "500ms"`，环境变量同样去掉 `_MS`、`_SECS` 后缀，例如 `KXED__FABRIC__SESSION__RETIRE_DEADLINE=3s`。
- 上一条涉及的 Rust 字段改为 `Duration`；`RedisConfig` 与 `DatabaseConfig` 的 `startup_timeout()`、`health_check_interval()`、`health_check_timeout()` 方法删除，直接读同名字段。
- session 有效期与 database 连接保留期的上限由 365 天改为 `1year`（365.25 天）。
- `database.statement_timeout` 默认 `30s`（`null` 关闭），PostgreSQL 为 `statement_timeout`，MySQL 与 TiDB 为每条新连接的 `max_execution_time`（MySQL 只约束只读 `SELECT`）。
- `kxed_plugin_seaorm::bound_release` 增加第三个参数 `statement_timeout`。
- 新配置 `server.http.max_body_bytes`（默认 2097152，范围 1..=1073741824，常量 `kxed::MAX_HTTP_BODY_LIMIT`）约束全部 HTTP 路由的请求体，含直接读 `Body` 流的 handler 与 plugin 路由；读到超限回带 `Connection: close` 的 413，handler 自己已回 413 时保留其响应。与 `security.body_limit_bytes` 同时存在时取较小值。迁移：Livecell 上传或其他接收超过 2MiB 请求体的路由调大该值。
- 新配置 `presence.max_owner_routes`（默认 8192，范围 1..=262144）取代写死的 Presence 单进程 route 上限，本机 bind 与对端快照 count 校验都用它，集群内必须一致。
- `AppErr::from(Reject)` 的响应体由 Debug 名纯文本改为 JSON `{"error":"<code>","message":"<说明>"}`。按响应文本判断的客户端改读 `error` 字段。
- `UdpCtx::reply_bytes(bytes)` 只回复本数据报来源，`bind_addr` 删除；来源未 `bind` 时回复累计不超过入站字节的 3 倍，超出返回 `Reject::TooLarge`。迁移：把 `bind_addr(addr, uid)` 改为对当前数据报调用 `bind(uid)`。
- request id 改为 `<node 8 位 hex>-<generation 8 位 hex>-<序号 16 位 hex>`，业务 TCP 连接不再是 `tcp-<hex>`。合法的入站 `x-request-id` 原样沿用。
- `Ws::with_read_pump` 新增读空闲期限参数，读泵 future 返回 `ReadPumpExit { Ended, IdleTimeout }`。
- `RetryPolicy::fixed` 默认只重试确定没有运行过 handler 的 attempt（`NotExecuted`），不再默认重试 `Business` 与 `AttemptTimeout`。迁移：需要原行为时 `with_retryable_failures(&[RetryableFailure::Business, RetryableFailure::AttemptTimeout])`，并给 `with_idempotency_key`。
- `TaskOptions::default()` 的结果上限跟随声明的 `max_result`，`max_encoded_result_bytes()` 返回 `Option<usize>`；`TaskOptions::with_timeout` 返回 `Self`，越界值在提交时报错。
- `TaskStore` trait 新增必需方法 `hold_unexplained` 与 `clock`。
- SQL 表 `kxed_task_records` 新增 `cp_generation`、`cp_attempt`、`cp_sequence`、`unexplained` 四列，启动时自动补列。
- 指标改名：`kxed_task_duration_seconds_total` 由直方图 `kxed_task_duration_seconds{mode,status}` 取代；`kxed_livecell_forward_micros_total`、`kxed_livecell_forward_owner_micros_total`、`kxed_livecell_upload_handler_micros_total` 改为同名的 `*_seconds_total`，单位为秒。迁移：更新 dashboard 与告警表达式。
- `kxed_dispatch_schema_mismatch_total` 增加 `reason="decode|identity|version"` label。
- `ResidentCtx::state::<T>()` 返回 `Option<Arc<T>>`，与 `AppCtx::state` 同形；`ResidentError::StateMissing` 删除。
- `ResidentSettingsError` 改为 `{ field, rule }`，新增 `ResidentSettingRule` 与 `ResidentSettingBound`；facade 按 `residents.*` 公开键报错。
- `residents.call_timeout + residents.deactivate_timeout` 超过 9s 600ms 时启动失败。
- facade 再导出的 `kxed::tower_http` 为 tower-http 0.7，`kxed_plugin_session::tower_sessions` 为 tower-sessions 0.15。直接使用这两个再导出的应用按上游 0.7 与 0.15 的变更调整。
- `security.request_timeout_ms` 与 `SecurityReject::Timeout` 删除，handler 期限改由核心 `server.http.handler_timeout`（默认 30s）约束，到期返回 504 而不是 503。迁移：把配置值换算后写到 `server.http.handler_timeout`，告警改用 `kxed_http_handler_timeout_total`。
- Security 默认开启 CSRF（`security.csrf.enabled`）与 WebSocket Origin 校验（`security.cors.enforce_websocket_origin`），缺 `Origin` 的 upgrade 返回 403。非浏览器 WebSocket 客户端要发送与 `Host` 同源的 `Origin`；任意来源跨站写入的公开 API 要关闭 CSRF 且不能依赖 cookie 认证。部署入口必须保留原始 `Host`。
- `security.trusted_proxy.policy = "disabled"` 改为按连接对端 IP 分限流 key。
- `security.trusted_proxy.policy = "forwarded_headers"` 取 `X-Forwarded-For` 最右一项，只支持单层可信代理。
- 注册 SecurityPlugin 后 axum extractor 的请求体上限跟随 `security.body_limit_bytes`，不再是 axum 默认的 2MiB。
- `SecurityPlugin` 由单元结构体改为带字段的结构体，用 `SecurityPlugin::new()` 构造；start 读取 framework state `ProcessTopology`。kxed host 与 `PluginHarness` 已提供，直接用 `PluginManager` 的宿主要 `provide_framework_state(ProcessTopology::single_process())`。`SecurityReject` 新增 `RateBackend`。
- Auth：`auth.default_policy` 默认改为 `required`，未声明的路径要求身份。迁移：把登录等公开入口写进 `auth.anonymous_paths`，Fly 应用写入账户前缀（例如 `/account`）；装了 AuthorizationPlugin 的公开路径还要写进 `authorization.public_paths`。
- Auth：`AuthPlugin::with_store` 与 `AuthGuard::with_store` 改为 `with_store(store, validator)`，`with_validator` 删除；`AuthSessions::new` 增加 `validator` 参数，`AuthSessions::has_validator` 与 `UnavailableCause::ValidatorMissing` 删除。迁移：没有账户表的应用自己实现一个 `AuthSessionValidator`。
- Auth：`auth.stateful.token_lifetime_seconds` 默认由 2592000（30 天）改为 604800（7 天），它同时是单次签发的上限。需要更长有效期的集成 token 显式调大该值。
- Auth：`auth.jwt.keys[].material` 的 HMAC key 解码后至少 32（HS256）、48（HS384）、64（HS512）字节，过短启动失败。
- Auth：有状态 token 的 abilities 成为账户权限上限：受限 token 只拿到 grants 与 abilities 的交集、没有角色，空 abilities 只能访问 public 路径。
- Livecell：`NavigationAuthorizeRequest.reason` 的类型由 `MountReason` 改为 `AuthorizeReason { Navigate, Remount, Command }`。
- Livecell：engine 的 `Notification` 改名为 `NotificationRecord`，`NotificationRenderer` 参数为 `&[NotificationRecord]`。
- Livecell：`kxed_livecell::REQUIRED_CSP` 的 `connect-src` 收窄为 `'self'`。
- SDUI 内置校验与字段默认文案由中文改为英文，例如 `The :attribute field is required.`。依赖原文案的断言与覆盖需要更新。
- Fly：`AccountService::login` 新增 `source: Option<IpAddr>` 参数。
- Fly：`RecordError::permanent` 映射为 `ResourceErrorKind::Invalid`（原为 `Conflict`）；SeaORM 适配的无效游标、筛选值、字段类型不符与非对象写入返回 Invalid。
- fly-tenant 示例的账户表改由 `SeaOrmAccountService::migrate` 建出，用户 id 由数据库分配；旧版本留下的 SQLite 文件要删掉重建。
- fly-tenant 示例新增必填环境变量 `FLY_TENANT_TOTP_KEY`（64 个十六进制字符，全部进程同一个值），恢复码格式改为 `xxxxx-xxxxx-xxxxx-xxxxx`。
- 部署：k8s app overlay 要求先创建 `kxed-fabric` Secret（PSK），运维端点只在 9090，公网 Ingress 与 HTTPRoute 不再发布 `/healthz`、`/readyz`。
- 部署：Compose 的 PostgreSQL 18 数据卷挂到 `/var/lib/postgresql`，旧卷数据不迁移。
- 部署：k8s base 新增 `kxed-egress` NetworkPolicy，应用 Pod 只能访问 `kube-system` 的 DNS、同 namespace 应用 Pod 的 Fabric 端口，以及 TCP 5432、3306、4000、6379。访问外部检索引擎、对象存储或 OTLP collector 的部署要在 overlay 里补 egress 规则，见 [Kubernetes 部署](deploy/k8s/README.md)。

### 新增

- `App::cron(task, schedule, options)`：全部 plugin ready 后、`start` 返回前排 Cron 计划，失败时启动回滚并返回错误。启动时就要排的 Cron 不再需要 `App::supervise()` 与手写的失败停机。
- `kxed::prelude` 的 `#[derive(Serialize, Deserialize)]` 改由 `kxed-macros` 提供，只依赖 `kxed` 的应用不再需要 `#[serde(crate = "kxed::serde")]`，其他 `#[serde(..)]` 属性不变。`Deserialize` 不支持泛型类型，这类类型继续用 `kxed::serde::Deserialize` 加 crate 属性。
- `App::version`：写入 `kxed_build_info{app_version}` 与就绪日志 `kxed ready`。
- `App::provide`：不写 Plugin 注入业务 state。
- `App::run_blocking`：同步 main 入口，停机后 runtime 至多再等 10 秒。
- `Running::reset_fabric_peak_live_nodes` 与 `kxed::testing::TestApp`。
- `kxed::logging::init()`：按 `RUST_LOG`（默认 `info`）与 `KXED_LOG_FORMAT`（`text` 或 `json`）安装非阻塞 stdout subscriber，缓冲 8192 行，满了丢行并经 `LogGuard::dropped_lines()` 计数；另有 `Logging` builder。示例改用它，默认日志级别由 warn 变为 info。
- `ConfigError::ensure_duration_range`：时长字段的范围校验，越界消息按 humantime 写出上下界。
- 配置：`server.http.handler_timeout`、`server.connections.max`、`server.connections.max_per_source`、`server.connections.exempt_sources`、`server.tcp.first_frame_timeout`、`server.tcp.read_idle_timeout`、`server.websocket.read_idle_timeout`、`server.udp.max_bindings`、`dispatch.timeout`、`config.strict`、`presence.single_connection`、`tasks.storage.allow_process_local_in_cluster`、`search.allow_process_local_in_cluster`、`security.csrf.enabled`、`security.rate_limit.routes`、`fly.accounts.trusted_proxy`。见 [配置参考](docs/CONFIGURATION.md)。
- 列表配置在环境变量里可写逗号分隔文本，对象列表用 `KXED__A__B__0__FIELD` 下标写法。
- `.env` 里的 `KXED_ENV`、`KXED_CONFIG_DIR` 生效。
- 启动写一行 `configuration loaded` 来源日志，`ConfigRepository::sources()` 返回同样的信息。
- `AppErr::with_code`、`with_retry_after`、`with_detail` 与对应 getter；带 code 或 detail 的响应是平铺 JSON。`kxed_core::StatusCode` 再导出。
- `Reject` 实现 `Display` 与 `Error`，新增 `code()` 与 `is_retryable()`。
- Task：`RetryableFailure::NotExecuted`、`Indeterminate`，`RetryPolicy::exponential`，`NormalTask::is_retryable`。
- Task：`TaskFailure::NotExecuted`、`Indeterminate`、`Unreadable` 与 `business_error()`，`TaskSubmitError::ResultsFull` 与 `TransactionUnsupported`。
- Task：各错误的 `is_retryable()` 与到 `AppErr` 的转换（`commit_unknown` 为 504 带 `task_id`）。
- Task：`TaskService::submit_in` 在调用方的 sea-orm 事务里接纳 Task（outbox），另有 `TaskService::with_sql_storage`、`SqlTaskStore::admit_in`、`TaskStoreScope`。
- Resident：`ResidentCallError::is_retryable()` 与 `may_have_executed()`，`ResidentCallError` 与 `ResidentError` 到带 `resident_*` code 的 `AppErr` 的转换。
- 宏：`#[task]`、`#[dispatch]`、`#[event]` 接受 `identity = ".."`，`#[event]` 接受 `name = ".."`；整个 binary 内 Event kind 重名启动失败。
- 宏：四个宏登记 wire 形状指纹（`kxed_core::wire_shapes()`），进程间形状不同的 kind 按 NoRoute 拒绝。
- 宏：`#[on]` 可选第二个参数 `ctx: AppCtx`，`#[dispatch]` 允许一个不进 wire 的 `AppCtx` 参数。
- `#[dispatch]` 框架错误一律带 code：`dispatch_unavailable`、`dispatch_timeout`、`dispatch_reply_undecodable`、`dispatch_encode`、`dispatch_panic` 等；远端应答解不开返回 502。
- Fabric：`WireShape`、`MAX_WIRE_SHAPES`、`HELLO_VERSION`、`FabricHandle::boot_gated_with_wire_shapes`、`peer_wire_shape_matches`；`reset_peak_live_nodes` 公开并返回 u64。
- Fabric：未配置 PSK、被动加入且 quorum 为 1、bind 或 advertise 为公网地址时启动写 warn。
- Presence：`presence.single_connection` 在每个进程 start 时打开单登录；只用 `set_single_connection` 打开且进程处于集群时写 warn。
- Livecell：`UploadHandler::locality(UploadLocality::{Unspecified, ProcessLocal, Shared})`，集群中声明 `ProcessLocal` 时启动失败；`LivecellRuntime::upload_locality()`、`report_upload_store_degraded()`、`recovery_enabled()`。
- Auth：`AuthGuards::requires_identity`、`TokenScope` 与 `AuthGuards::token_scope`。
- Security：`SecurityPlugin::redis()`（package feature `redis`，facade `security-redis`）把全局与分档限流计数放进 `RedisPlugin` 的 Redis，集群内所有进程共用一个上限；Redis 出错或超过 `security.rate_limit.redis_timeout_ms`（默认 100）时返回 503，计入 `kxed_security_reject_total{reason="rate_backend"}`。
- Security：`SecurityPlugin::new()` 的进程内限流计数在进程处于集群中时启动写 warn。
- SDUI：`Validator::from_schema`、`without`、`schema`，`Dehydrator::from_schema`（白名单提交面）、`without`、`schema`，`impl IntoSchema for SchemaSource`，`Action::modal_form()`，`Infolist::from_schema`。
- Fly：`ResourceContract` 的 `validator`、`dehydrator`、`infolist`、`routes`、`record_id` 有默认实现，从 `form()` 等派生；`ResourceErrorKind::Invalid` 与 `ResourceError::invalid`、`on_field`、`field`。
- Fly：`seaorm::SeaOrmAccountService` 是 `AccountService` 的参考实现，支持 SQLite、PostgreSQL、MySQL 与 TiDB：argon2 密码哈希、按（账户, 来源）、来源与账户三维登录限流、AES-256-GCM 加密落库的 TOTP 密钥与待启用期限、逐条加盐的恢复码、成员资格与安全戳轮换；管理面 `migrate`、`create_tenant`、`create_user`、`find_user`、`add_member`、`remove_member`、`role`、`import_totp`。fly-tenant 示例改用它。
- 指标：`kxed_http_request_duration_seconds{method,route,class}`、`kxed_http_handler_timeout_total`、`kxed_build_info{kxed_version,app_version,hello_version,revision}`、`kxed_connection_limit`、`kxed_connections_open`、`kxed_udp_binding_limit`、`kxed_connection_read_timeout_total{protocol,reason}`、`kxed_udp_reply_reject_total{reason}`、`kxed_connection_admission_reject_total{reason="source_busy"}`、`kxed_task_duration_seconds`、`kxed_task_storage_degraded`、`kxed_task_unexplained_total`、`kxed_task_storage_clock_jump_total`、`kxed_task_storage_clock_offset_seconds`、`kxed_fabric_psk_configured`、`kxed_fabric_wire_shape_mismatch_total`、`kxed_fabric_wire_shape_mismatch_peers`、`kxed_livecell_upload_store_degraded`。
- 框架手写的 `kxed_*` 指标 family 全部带 `# HELP`。
- `/readyz` 在 503 时正文首行为 `not ready`，之后每行一个 `reason:`。
- 可观测性：`deploy/observability/prometheus-service.yaml`（kxed-service 组 12 条告警）与 Grafana dashboard `grafana-kxed.json`。
- 部署：镜像接受 `KXED_REVISION` 与 `KXED_VERSION` 构建参数并带 5 个 OCI LABEL；多进程 preset 写出 `expected_nodes`；k8s 副本按节点分散；`deploy/README.md` 补数据层运维手册。
- CI：`ci.yml`、`deploy.yml`、`services.yml` 三个 workflow，action 固定到 commit SHA，Dependabot 覆盖 github-actions。
- xtask：`cargo xtask docs-check` 核对 LAYOUT 目录树、相对链接与标题锚点。
- xtask：`cargo xtask reliability` 聚合发布前的可靠性场景。
- xtask：`cargo xtask services rounds` 是真实库轮次的唯一来源。
- xtask：release 新增 `license` 与 `rustdoc` 步；gate 启动时清除 `KXED_TEST_*` 并预检 smoke 端口；package consumer 带上根 `[patch.crates-io]`。
- xtask：guide-check 编译每个二级标题结束时自洽的中间工程，并按代码块的 `run`、`exec`、`input`、`output` 标记启动进程、执行 curl 与 WebSocket 命令，输出与教程的预期输出逐行比对，`<n>` 匹配正整数；教程端口换成本轮预留的空闲端口。规则见 [CONTRIBUTING](CONTRIBUTING.md)。
- xtask：`cargo xtask db-outage` 每个场景的 PASS 行汇总 Task 的 Lost、接管、读不到结果与存储时钟跳变和偏差，结算失败时随容器现场一起输出。
- benchmark：基线记录与比较（`KXED_BENCH_RECORD`、`KXED_BENCH_BASELINE`、`KXED_BENCH_BASELINE_TOLERANCE`、`KXED_BENCH_REVISION`），surfaces 绝对下限只在参照画像上判定，ssh 放置预检硬件画像与 binary SHA-256，Resident R11 不可传递分区，Task `--partition` 场景。
- benchmark：S24 Fly Resource 表格事件面，测排序、翻页、筛选的服务端每事件耗时与回执字节。
- 示例：`examples/resident-sql` 把 Resident 状态存在 SQL 里，用激活 fence 做条件写。
- 示例：`examples/result-dispatch` 与 `examples/search`。
- workspace lints：`unsafe_code = "deny"` 与 rustdoc `broken_intra_doc_links = "deny"`，各 crate 继承。
- code-shape 不把 rustdoc fenced 代码块的行计入 3 行注释上限。
- docs.rs：全部发布 crate 配置 `all-features` 与 `--cfg docsrs`，feature 门控的公开项在文档里标注所需 feature。
- 文档：上手教程新增第 9 节 Result dispatch 与第 10 节 Search，代码进入 chat-backend 工程并由 guide-check 运行；原排查与下一步顺延为第 11、12 节。
- 文档：Kubernetes 部署给出由框架内存预算推导 `limits.memory` 的公式与算例，以及自加 HPA 时副本区间的约束。
- 文档：Redis plugin README 写明下游需要的 Fred `[patch.crates-io]`。
- 文档：`third_party/README.md` 记录 fred 与 sqlx-core 补丁所基于的上游 `.crate` SHA-256 与核对方法。

### 变更

- `kxed::testing` 改为 facade 模块，继续再导出 `PluginHarness`。
- `kxed::tokio` 由 crate 再导出改为模块，原有路径不变，其中 `main` 与 `test` 自动补 crate 路径，只写 `#[kxed::tokio::main]` 不再要求 `tokio` 在作用域。
- 应用没有任何 Task 声明时，默认 assembly 不打开 Task 存储。
- 没有注册 `on_tcp` 或 `on_udp` 时不绑定业务 TCP、UDP listener，`Running::tcp`、`Running::udp` 为 `None`。
- Task 结果保留区满时立即返回 `ResultsFull`，不再等 `tasks.admission_timeout`。
- Task SQL 后端在同一租约内拒绝 attempt 或写序号倒退的检查点；无法解释的记录第 5 次领取时以 `Failed/Unreadable` 结算。
- 存储 URL 的 scheme 受支持但没开 feature 时报 `TaskStoreError::FeatureDisabled`，写出 kxed-task 与 facade feature 名。
- Livecell 的 navigate、remount、event、query 与上传都按页面路径复查认证与授权。
- Livecell 的 owner 侧复核转发来的已认证 viewer。
- `livecell.forward.enabled` 与 `livecell.recovery.mode` 的 `auto` 跟随运行期 membership 激活。
- `kxed_fabric_peak_live_nodes` 在对端优雅退出时下降。
- Fabric 入站 ask handler 额度按类别分四条队列，一类挂满不再阻塞其他类别。
- Fabric 的 Ask 与 Ack 表按 corr 分成 16 个分片，全表上限改由在途计数原子预占；表空闲时 10ms 清扫不再取锁。
- Resident：集群内未显式配置 `fabric.node_id` 的提示由 warn 降为 info，告警以 `kxed_placement_unstable_identity` 为准。
- Search：`sync_processes` 在独立的 `kxed_search_proc` schema 或库中自建自删。
- Search：`search.analytics.statement_timeout` 在 MySQL 与 TiDB 生效。
- 仓库工具链升到 Rust `1.98.1`。
- Security 的 CORS 响应 `Vary` 只列影响结果的请求头：`security.cors.allow_origins` 为来源列表时是 `Origin`，为 `["*"]` 时不带 `Vary`，不再固定附带 `Access-Control-Request-Method` 与 `Access-Control-Request-Headers`。
- HTTP 5xx 的 warn 日志改为每个路由模板每 10 秒一条（原为全进程一条），新增 `code` 字段取 `AppErr` 的 code，不写 message。
- `AppErr` 转成响应时把 code 附在 response extensions 的 `kxed_core::AppErrCode` 上。
- Auth：jsonwebtoken 改用 plugin 内的 ring `CryptoProvider`（`kxed_plugin_auth::RING_PROVIDER`、`install_crypto_provider()`），`auth`、`auth-session`、`authz` 与 `livecell-fly` 不再编译 aws-lc-rs，构建不再需要 cmake。`kxed_plugin_auth::jsonwebtoken` 的 `encode` 与 `decode` 先安装该后端；直接依赖 jsonwebtoken、在 AuthPlugin 启动前签发 JWT 的应用先调用 `install_crypto_provider()`。
- 部署：production 下 session cookie 为 `Secure`；代理拓扑的 `server.connections.max_per_source` 设为 4096；EC2 binary 按 revision 安装；nginx、caddy、redis 与 debian 镜像升级。
- 示例 full-backend 与 plugin-stack 删除手写的提交结局包装，Task 提交错误直接经框架转换成 `AppErr`。504 `commit_unknown` 正文多一个 `message` 字段，`error` 与 `task_id` 不变。
- 示例 full-backend 的心跳 Cron 改用 `App::cron`，`main` 回到 `App::run()`。

### 修复

- Redis plugin：rustls 显式选择 CryptoProvider，`redis-rustls` 与 `redis-rustls-ring` 同时开启时不再启动 panic（两者都开时用 ring）。
- Redis plugin：URL 校验按原因报错并写出缺少的 facade feature。
- Resident wire 解码拒绝有效帧之后的剩余字节，按 `Codec` 处理。
- Livecell 的 connection 与 csrf token 改用常量时间比较。
- Livecell 准入的 `X-Forwarded-For` 取最右一项。
- Fly 登录限流不再能只凭用户名锁定已知账户。
- Fly 的 TOTP 待启用密钥 600 秒过期。
- k8s app overlay 的探针与抓取改到 9090 运维端口。
- db-outage 场景改用 `server.http.handler_timeout`，挂住的请求按 504 计入有界失败。
- Task SQL 真实库用例的 `KXED_TEST_TASK_DATABASE_URL` 指向 SQLite 时直接失败，不再打印 SKIP 后计为通过。
