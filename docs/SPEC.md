# kxed 产品规格

目录：

- [1. 产品定义](#1-产品定义)：[1.1 能力边界](#11-能力边界)
- [2. 应用依赖和入口](#2-应用依赖和入口)
- [3. App 组合根](#3-app-组合根)：[3.1 Plugin 系统](#31-plugin-系统)、[3.2 官方插件和请求 pipeline](#32-官方插件和请求-pipeline)
- [4. 入站执行模型](#4-入站执行模型)
- [5. HTTP 和 WebSocket](#5-http-和-websocket)：[5.1 HTTP](#51-http)、[5.2 WebSocket](#52-websocket)
- [6. 业务 TCP 和业务 UDP](#6-业务-tcp-和业务-udp)：[6.1 业务 TCP](#61-业务-tcp)、[6.2 业务 UDP](#62-业务-udp)
- [7. Task、result dispatch 和 Event](#7-taskresult-dispatch-和-event)：[7.1 封闭类型和声明](#71-封闭类型和声明)、[7.2 TaskId、handle、状态和结果](#72-taskidhandle状态和结果)、[7.3 Normal、Map 和 MapReduce](#73-normalmap-和-mapreduce)、[7.4 Deadline、retry 和幂等](#74-deadlineretry-和幂等)、[7.5 Trigger 和 Cron occurrence](#75-trigger-和-cron-occurrence)、[7.6 有界 ownership 和 Bytes](#76-有界-ownership-和-bytes)、[7.7 N=1、N>1、Fabric adapter 和 durability](#77-n1n1fabric-adapter-和-durability)、[7.8 Result dispatch](#78-result-dispatch)、[7.9 Event](#79-event)、[7.10 载荷编码与兼容](#710-载荷编码与兼容)、[7.11 死信、优先级与队列分组](#711-死信优先级与队列分组)、[7.12 跨进程名字与改名](#712-跨进程名字与改名)
- [8. Presence、push 和 broadcast](#8-presencepush-和-broadcast)
- [9. Resident：有状态长期实体](#9-resident有状态长期实体)
- [10. N=1、N>1 和进程能力](#10-n1n1-和进程能力)：[10.1 N=1](#101-n1)、[10.2 N>1](#102-n1)、[10.3 配置派生能力](#103-配置派生能力)
- [11. 统一 Config Repository](#11-统一-config-repository)
- [12. 有界接纳和错误语义](#12-有界接纳和错误语义)：[12.1 跨能力调用一览](#121-跨能力调用一览)
- [13. 生命周期](#13-生命周期)
- [14. 可观测性](#14-可观测性)
- [15. 安全和部署示例](#15-安全和部署示例)
- [16. 完成和验收](#16-完成和验收)

## 1. 产品定义

kxed 是 Rust backend 框架。HTTP、WebSocket、业务 TCP 与 UDP、Task、Cron、Event 和 Resident 写在同一份代码里，编译成一个 binary。facade crate `kxed` 提供私有默认 assembly，但不是强制依赖入口。

`N=1` 是一台普通 backend 进程。增加相同进程只增加执行面，不改变业务 API、handler 签名或类型。运行时可以在进程间完成显式工作投递和连接通知，但成员、mesh、`NodeId`、steal、`tell`、`ask` 和选主都不是业务编程模型，`kxed::prelude` 不导出这些内部概念。

同构指运行时和编程模型同构。不存在 standalone 与 cluster 两套业务写法，也不存在按进程职责分叉的业务源代码。

同一 binary 里还可以选入浏览器 UI 栈与官方集成，它们与上述能力共用同一套进程模型：Livecell 由服务端 Rust 组件渲染并接收浏览器事件，SDUI 是建在它上面的通用组件库，Fly 是建在 SDUI 上的后台应用层；官方 plugin 提供 security、session、auth、authz、cache、redis、seaorm、search（检索与分析）、object-store（S3 兼容对象存储）、http-client（出站 HTTP）、templates（服务端模板）、openapi（OpenAPI 文档）、inspect（请求调试记录）、notify（站内信与在线推送通知）与 i18n（普通 HTTP 多语言文案）。它们都是 optional feature，不选入时不进入默认 assembly。

kxed 不是以下产品：

- 分布式框架、Distributed Actor 或服务网格。
- 通用 CLI 框架、文件生成器或脚手架（应用 binary 自带运维命令，见第 2 节）。
- 独立消息数据库或跨进程事务系统。
- 用 Redis、Kafka 或 PostgreSQL 充当框架内部总线的 Web 框架。
- 自动迁移既有 WebSocket、TCP 或 UDP 映射的连接平台。

### 1.1 能力边界

下列常见后端能力分三类：可选 feature 内置、由应用接入、不做。表里写明现状和应用的接入方式，选型时不必再读代码确认。

| 能力 | 现状 | 应用怎么做 |
|---|---|---|
| TLS 终止 | 可选 feature 内置：facade feature `tls`（aws-lc-rs）或 `tls-ring`（ring），两者同开时固定 aws-lc-rs；`server.tls.*` 默认关闭，证书按内容轮询热加载（第 5.1 节）。不做 ACME、UDP 的 DTLS 与客户端证书 | 打开 feature 并配置证书路径；在反向代理或负载均衡终止 TLS 仍是可选部署方式，见 [`deploy/`](../deploy/README.md)，示例见 [http-features](../examples/http-features/README.md) |
| HTTP/2 | 可选 feature 内置：facade feature `http2`，`server.http.h2.*` 默认关闭；TLS 下按 ALPN 协商，明文需 `h2c = true` 且只支持 prior knowledge（第 5.1 节） | 打开 feature 与 `server.http.h2.enabled`，示例见 [http-features](../examples/http-features/README.md) |
| gRPC | 可选 feature 内置（部分）：facade feature `grpc` 隐含 `http2`，提供 `kxed::grpc::GrpcRoutes`、`kxed::grpc::ctx` 与 `kxed::grpc::status`，框架负责流式限额与停机收尾，`./app routes` 为每个 service 列出一行；service 定义由应用接入 | 打开 `http2`（TLS 或 h2c）后经 tonic 0.14 挂入，与业务路由共用同一端口；接入、错误映射与消息上限见第 5.1 节的 [gRPC](#grpc) |
| OpenAPI | 可选 feature 内置：facade feature `openapi`，`kxed::plugins::openapi`（utoipa 6） | handler 上写 `#[utoipa::path]`，`router.api(routes!(..))` 一条登记同时挂路由与进文档，组前缀进文档路径；`OpenApiPlugin` 在 `openapi.path`（默认 `/openapi.json`）返回文档，设了 `openapi.docs_path` 时挂 Scalar 参考页；`Collection<T>`、`PageQuery`、`CursorQuery` 与 `AppErr`（含 `violations`）自带 schema，见 [openapi README](../plugins/openapi/README.md)。[full-backend](../examples/full-backend/README.md) 的全部 HTTP 路由经 `router.api(routes!(..))` 登记，`OpenApiPlugin::new().with_document(..)` 只补安全方案与标签 |
| GraphQL | 不做。框架没有 GraphQL feature、集成与示例，仓库不验证任何 GraphQL 库与 kxed 的组合 | 普通 axum `Router` 都能经 `App::axum_router` 挂入同一端口，与 `routes` 共用 Security、Auth 层与 `max_body_bytes`；`App::ws_with_protocols` 只负责协商 `Sec-WebSocket-Protocol`，子协议的消息循环由 handler 自己实现。库自带的 `WebSocketUpgrade` 经 `axum_router` 挂载时不进入框架连接表，见第 5.2 节 |
| 在线状态与房间成员 | 内置：在线查询、topic 成员查询，以及 `join_with` 与 presence channel 的成员跟踪与加入离开通知 | `PresenceRuntime` 与 `PresenceService` 的 `is_online(uid)`、`is_online_local`、`online_count`、`online_count_local` 读本进程的 Fabric presence 表副本：本进程强一致，集群最终一致（增量广播，漏投由 5 秒全量快照补齐，membership 移出的 owner 立即不计）；handler 经 `AppCtxPresence` 调用 `is_online`、`is_online_local`、`online_count`、`online_count_local`、`topic_connection_count_local(topic)` 与 `topic_members(topic, limit)`，`online_count_local` 的成本见表下；`topic_connection_count_local` 只有本进程视图，数连接，同一 uid 的两条连接计 2；`topic_members` 返回集群级成员 uid 列表（去重、按字节序），本进程部分强一致，远端是各 live 成员应答那一刻的视图，`limit` 至多 1024，单进程应答至多 64 KiB，2 秒内未应答的成员计入 `unreachable`，topic 名或 `limit` 越界返回 `TopicMembersError`（`Settled`，转为 400、code `presence_invalid_topic` 或 `presence_invalid_limit`）；每进程全部在途查询发往对端的 ask 合计至多 64 个（`MAX_CONCURRENT_TOPIC_MEMBER_QUERIES`），剩余名额少于 min(对端数, 8) 时返回 `Busy`（`NotExecuted`，转为 503、code `presence_topic_members_busy`，查询没有发出，可重试），没有对端的查询只读本机、不占名额、不会 `Busy`，语义见 [`capabilities/presence/README.md`](../capabilities/presence/README.md#topic-成员查询)；成员跟踪与 `topic_presence` 见表下；查询结果不能替代推送结局，见第 8 节 |
| Server-Sent Events | 内置：`kxed::http::sse` | `Sse::new(&ctx, stream)` 默认 15s keep-alive，drain 时先发 `event: kxed.drain` 再正常结束，带身份时每秒至多复查一次身份；`Sse::from_topic(&ctx, topic).await` 按频道规则授权后把 topic 广播转成事件流（第 5 节），示例见 [http-features](../examples/http-features/README.md) |
| multipart 上传 | 可选 feature 内置：facade feature `multipart`，handler 参数写 `kxed::http::extract::Multipart`，按规则逐个读 part 用 `next_part(&FileRule)` | 总量受 `server.http.max_body_bytes`（与 `security.max_body_bytes` 取较小值）约束，超限 413 并关闭连接；带 `filename` 的 part 是 `FormPart::File`，其余是 `FormPart::Text`，去掉 `filename` 的上传只会以文本出现；`FileRule` 限单个 part 字节数（413 `file_too_large`）、part 个数（413 `too_many_fields`）与文件按内容前 8 KiB 判定的类型（422 `validation_failed`，`violations` 规则 code `file_type`，自报的 `Content-Type` 不作数，SVG 判不出 `image/*`），外层规则的 `.field(name, rule)` 按字段名覆盖大小与类型；`FilePart::chunk` 流式读取；同时开 `object-store` feature 时 `FilePart::store(&stores, &path)` 边读边写进对象存储，出错或请求被取消时 abort 已上传的分片。Livecell 页面上传另有 `UploadHandler`，见 [`LIVECELL.md`](LIVECELL.md)，示例见 [http-features](../examples/http-features/README.md) |
| 静态文件 | 可选 feature 内置：facade feature `static-files`，`static_files.mounts[]` 配置挂载 | 挂载在 HTTP pipeline 之前进入应用 graph，与业务路由经过同一组 Security 与 Auth 层；N>1 时各进程的目录内容要一致，示例见 [http-features](../examples/http-features/README.md) |
| 响应压缩 | 可选 feature 内置：facade feature `compression`，`server.http.compression.*` 默认关闭 | 只压缩公网端口的业务路由；打开前确认 BREACH 风险，见 [`SECURITY.md`](../SECURITY.md) |
| OpenTelemetry | 可选 feature 内置：facade feature `otel`，`telemetry.*` 配置 OTLP/HTTP 导出 traces、logs 与 `http.server.request.duration`、`http.server.active_requests` | HTTP 入站 span 即当前上下文；Event 跨进程帧、Resident ask 与 notify、Task 持久记录与远端执行帧携带 25 字节 trace context，对端分别在 `event.handle`、`resident.handle`、`task.run` span 里执行，与入站请求同一个 trace id。logs 经 OTLP `/v1/logs` 导出：`telemetry.logs.enabled` 默认 false，`telemetry.logs.level` 默认 `info`；exporter、hyper、h2、reqwest 与 tower 自身的日志不导出。`telemetry.metrics.enabled` 时每个 `telemetry.metrics.interval` 另把 management 端口 `/metrics` 的同一份内容经 OTLP 导出：全部 `kxed_*` 与应用 `metrics::` 埋点，名字与标签不变，counter 为单调 Sum、gauge 为 Gauge、histogram 保留桶界、summary 保留分位数，`/metrics` 照旧；Collector 只需 OTLP receiver，配置片段见 [observability](../deploy/observability/README.md#经-opentelemetry-collector-汇入) |
| 错误上报 | 内置：`App::report_errors(reporter)` 把 HTTP 5xx、被兜住的 panic、最终失败的 Task 与失败的 Event 订阅者各交成一条 `ErrorEvent`，`dont_report` 按 code 过滤，`report_sample` 抽样 | reporter 里转发到 Sentry 或告警系统；事件只带来源、code、源码位置与请求 id，不带业务 message，见 [错误上报合同](../crates/core/src/report/README.md) |
| 测试工具 | 可选 feature 内置：facade feature `testing` 提供 `TestApp`（整个 App 跑在回环临时端口上）、`TestResponse` 断言、`acting_as` 与 `session_client` 身份、Task 提交与 Event 发布记录；同时开 `seaorm-*` 时带 `Factory` 与 `TestDatabase`，开 `http-client` 时带 `HttpFake` | 写法见 [HTTP 路由教程的自动化测试](guide/02-http.md#自动化测试) 与 [testing README](../crates/kxed/src/testing/README.md)，可运行的测试见 [full-backend](../examples/full-backend/README.md) 的 `src/tests/` |
| 共享 cache | `CachePlugin::new()` 按 `cache.backend` 选择后端：缺省 `memory` 是进程内 Moka，`redis` 用 `RedisPlugin` 连接池上的共享 Redis（第 3.2 节）。`Cache` 句柄有 `get`、`insert`、逐 key 期限的 `insert_with_ttl`、条件写 `insert_if_absent`（Redis 为 `SET NX PX`）、带持有者令牌的锁 `try_lock`（`CacheLock::release` 只删自己的锁，锁与缓存值分开存放）与取锁、运行、释放一次完成的 `run_exclusive`、原子计数 `increment`（计数不是缓存值，`get` 读不到）、`get_or_compute` 与按 JSON 编解码的 `get_or_compute_json`、过期后先返回旧值并后台刷新的 `get_or_compute_stale`、延长期限的 `touch`、按标签批量失效的 `tags`；读穿不做单飞，并发未命中各算一次，条件写落败的读回先写入的值，读回不到时返回自己算出的值；后端 `Unavailable` 或 `Indeterminate` 时返回算出的值、不报错 | 多进程部署设 `cache.backend = "redis"`，注册 `RedisPlugin` 并设 `redis.url`，Cache 后端对照见 [扩容指南](SCALING.md)，方法语义见 [cache README](../plugins/cache/README.md#cache-句柄) |
| 分布式锁与跨进程互斥 | Cache 的 `try_lock` 是带持有者令牌、不等待的锁，`release` 只删自己的锁；不提供 fencing token；Task 自带全集群互斥与去重 | 同一件事的 Task 同时只跑一份用互斥键 `#[task(exclusive = "..")]` 或提交处 `.exclusive(key)`，只保留一条待执行用唯一键 `#[task(unique = "..")]` 或 `.unique(key)`，两者都需要持久 Task 存储，见 [去重与并发限制](guide/04-tasks.md#去重与并发限制)；Task 之外同一时刻只跑一份、偶发重复可以接受的场合（命令单实例）用 `run_exclusive(key, ttl, work)`，取不到锁时得到 `None`，`work` 结束、出错、panic 或被取消都释放锁，`ttl` 只兜底崩溃；HTTP 防重复提交要在工作结束后仍挡住重复请求，用 `insert_if_absent(key, .., window)` 按时间窗去重，写法见 [cache README 的 Cache 句柄](../plugins/cache/README.md#cache-句柄)；锁要跨越一段闭包表达不了的流程时用底层的 `try_lock(key, ttl)` 加 `release`；锁只按自己的 `ttl` 到期，`time_to_idle`、容量淘汰、`invalidate` 与 `invalidate_all` 都不释放它；`cache.backend = "redis"` 时全集群互斥，锁与缓存共用的 Redis 要求 `maxmemory-policy` 为 `noeviction`（[cache README 的 Redis 后端](../plugins/cache/README.md#redis-后端)）；进程内后端只在本进程内，锁表上限见 [LIMITS](LIMITS.md#1-有界资源)；持有者停顿超过 `ttl` 或 Redis 主节点故障切换时别人可能取得同一把锁；正确性依赖互斥的场合用 Resident 单 owner 串行（第 9 节），或数据库唯一约束与行锁 |
| 数据库连接与 ORM | 可选 feature 内置：facade feature `seaorm-postgres`、`seaorm-mysql`（同时覆盖 TiDB）或 `seaorm-sqlite` 提供 `SeaOrmPlugin`，按 `database.*` 建 SeaORM 连接池，带健康探测、只读节点检测与停机关池，`DbErr` 经 `?` 按连接、锁、冲突分类转成 `AppErr`；ORM 固定为 SeaORM，再导出为 `kxed::plugins::seaorm::sea_orm`；同时开了 `auth`、`session` 或 `livecell-fly` 时，驱动 feature 一并打开认证与 session 的同名 SQL 存储与 Fly 数据服务的同名驱动；`seaorm-postgres`、`seaorm-mysql` 还打开 Task 的同名 SQL 存储（即 `task-postgres`、`task-mysql`）；没写 `tasks.storage.url` 时 Task 存储沿用这个业务库（内存 SQLite 除外），规则见 [配置参考](CONFIGURATION.md) 的 `tasks.storage.url` 行 | 注册 `SeaOrmPlugin::new()`，handler 用 `ctx.db()?` 取连接池；另有具名连接 `database.connections.<name>`（`ctx.db_of(name)?`）、冲突重放事务 `ctx.transaction(attempts, work)` 与乐观锁 `#[kxed::lock_version]`，见 [具名连接](../plugins/seaorm/README.md#具名连接)、[事务与冲突重试](../plugins/seaorm/README.md#事务与冲突重试) 与 [乐观锁](../plugins/seaorm/README.md#乐观锁)；连接串、池大小与错误分类见 [SeaORM plugin](../plugins/seaorm/README.md)，多进程的连接总数估算见同一文档 |
| 业务表迁移 | 可选 feature 内置：facade feature `seaorm-migration` 再导出 `kxed::plugins::seaorm::sea_orm_migration`，并提供串行迁移：PostgreSQL 取事务级 advisory lock，MySQL 与 TiDB 在同一连接上 `GET_LOCK`，SQLite 用 IMMEDIATE 事务，N 个进程同时启动时只有一个执行迁移 | 注册时写 `SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("app.migrations"))`，`start` 在发布 `DatabaseConnection` 之前迁移，失败即启动失败；不经 plugin 时对连接池调用 `migrate_serialized::<Migrator>(&db, lock)`。Fly 账户表等其他 package 提供的迁移（`SeaOrmAccountService::migrations()`）并进应用自己的 `Migrator::migrations()` 最前面，与业务表在同一把锁下执行。只有迁移前要在同一事务里执行不属于任何迁移的步骤时，才用进阶的 `SerializedMigration` 加 `SeaOrmPlugin::from_connection`：PostgreSQL 与 SQLite 上前置步骤与迁移在同一事务里原子提交，MySQL 与 TiDB 的 DDL 隐式提交，只串行、不原子，迁移要写成失败后可以重跑。各后端的边界见 [SeaORM plugin 的业务表迁移](../plugins/seaorm/README.md#业务表迁移) |
| 审计列 | 可选 feature 内置：打开 `seaorm-postgres`、`seaorm-mysql` 或 `seaorm-sqlite` feature 后，业务表的 SeaORM 实体加 `#[audit]` 注入创建、修改与软删除的 9 个审计字段，操作者取当前请求的认证身份或 `kxed::audit::Actor`；Task、Cron、Fly 资源与认证记录的存储层按同一组列写入 | actor id 类型由 `audit.actor_id_type` 配置，列定义、操作者来源与写入规则见 [`AUDIT.md`](AUDIT.md) |
| 服务端模板 | 可选 feature 内置：facade feature `templates`，`kxed::plugins::templates`（MiniJinja 2.24） | `TemplatesPlugin` 从 `templates.dir` 加载模板，handler 经 `AppCtxTemplates::render_template` 渲染，可运行示例是 [http-features](../examples/http-features/README.md) 的 `GET /welcome`；编译期模板（askama）不需要框架集成，见 [templates README](../plugins/templates/README.md) |
| i18n | Livecell 页面内置：按 cookie 与 `Accept-Language` 协商 locale，SDUI 与 Fly 内置文案有 `en` 与 `zh-CN` 两份目录。普通 HTTP 与 JSON handler 用 facade feature `i18n`：`I18nPlugin` 加载 `i18n.dir` 下的 FTL 目录，handler 参数 `RequestLanguage` 按 `kxed_locale` cookie、`Accept-Language` 在 `i18n.supported` 里协商，账户偏好由 handler 经 `RequestLanguage::prefer` 加入（排在 cookie 之后、请求头之前），`RequestLanguage::switch_cookie` 写入用户选择的语言；Livecell 页面读同一份 `i18n.default_locale` 与 `i18n.supported`，同一个请求在页面与 API 上得到同一种语言；两边共用 `kxed-i18n` 的协商与回退（请求语言、默认语言、`en`、key 本身）；数字、金额与日期由 `I18n::format_number`、`format_currency`、`format_date` 与 Fluent 函数 `NUMBER`、`DATETIME` 按语言格式化 | Livecell 应用文案编进 `Builtin` 后经 `LivecellPlugin::with_messages` 交给 runtime（不开 `livecell-sdui` 时用 `with_catalog`）；render、mount 与事件里取文案都收同一种 `PageLanguage`，`EventCtx` 带着 page 的 locale 与应用目录，`FormState::submit` 与 `Validator::report` 的失败文案随之按页面语言显示；通知关闭键按 page locale 显示（开了 `livecell-sdui` 时 `LivecellPlugin` 缺省装 SDUI 的通知渲染器，只用 runtime 层时是 engine 的默认渲染器），见 [`SDUI.md`](SDUI.md#界面语言)。Fly 内置的 Resource 失败（权限拒绝、默认动作拒绝、SeaORM service 的找不到、范围、筛选、游标、冲突与数据库失败）按 page locale 显示，应用自己传入 `ResourceError` 的文案原样显示；SeaORM 实体配置错误与 `LiveError` 级协议错误只有英文，见 [`FLY.md`](FLY.md#界面语言)。HTTP handler 的写法见 [HTTP 扩展教程](guide/14-http-extras.md) 与 [`plugins/i18n/README.md`](../plugins/i18n/README.md)，目录与协商在不依赖 kxed runtime 的 `kxed-i18n`。错误响应与校验文案的本地化见表后的说明 |
| 对象存储 | 可选 feature 内置：facade feature `object-store` 提供 `ObjectStorePlugin`，按 `object_store.s3.*` 连接 S3 兼容存储，或按 `object_store.local.root` 存到本机目录，`object_store.disks.<name>.*` 另配具名存储，handler 经 `AppCtxObjectStore::object_store()` 与 `object_store_of(name)` 读写（第 3.2 节）；`get`、`put` 整个对象缓冲在内存、在一次 `timeout` 内传完，大对象用 `signed_url` 签限时 URL 让客户端直连存储，或用 `reader`、`writer` 分段读写，每段单独计时；`download` 把对象流式下发为附件，`inline` 只对图片、PDF、音视频白名单类型内联显示，两者都认单段 `Range`（206，越界 416）；`list` 按 key 字典序分页（`ObjectPage { objects, next }`）；与 `multipart` 同开时 `FilePart::store` 把上传的文件一步写入（不足 8 MiB 一次 PUT，更大的分片上传）；`livecell-object-store` 让 Livecell 上传复用同一连接 | 注册 `ObjectStorePlugin::new()`；本机开发写 `object_store.local.root`，测试用 `ObjectStorePlugin::memory()`（进程内，重启即丢）；GCS、Azure 不内置，同样经 `with_stores` 接入，见 [Object Store README](../plugins/object-store/README.md)。Livecell 上传再加 `LivecellPlugin::with_object_store_uploads()`，见 [`LIVECELL.md`](LIVECELL.md) |
| 请求体结构校验 | 可选 feature 内置：facade feature `validate` 提供 `kxed::http::extract::Valid<Json<T>|Form<T>|Query<T>>` 与 `kxed::garde` | 校验失败回 422，code 为 `validation_failed`，字段级错误在 `fields`，同一批错误另在 `violations` 数组里带规则 code（`rule`）与参数（`params`），Rejection 类型是 `kxed::http::extract::ValidationRejection`，`?` 转成 `AppErr` 后两者都保留；garde 的 derive 展开写死 `::garde`，应用在 Cargo.toml 直接依赖同版本 `garde`（当前 0.23） |
| JSON 列表分页 | 内置：handler 参数写 `PageQuery`（`?page=&per_page=`）或 `CursorQuery`（`?after=&limit=`），返回 `Collection<T>`；Fly 的 Resource 表格自带分页，只用于 Livecell 页面；SeaORM 查询用 `PaginateJson` 的 `paginate_json`、`cursor_json`、`cursor_json_desc` 直接得到 `Collection`（[SeaORM plugin 的分页](../plugins/seaorm/README.md#分页)） | `per_page` 与 `limit` 缺省 15、上限 100，越界、非整数、重复键或游标解不开是 400 `invalid_page`（`parameter` 指出参数）；超过最后一页返回空 `data`。响应 `{data, meta, links}`：页码版 `meta` 为 `page`、`per_page`、`total`、`last_page`，游标版为 `limit`、`next_cursor`、`has_more`；`links` 的 `first`、`last`、`prev`、`next` 是按客户端原始路径生成、保留其余查询参数的绝对路径，无对应页时为 `null`。游标是（排序列, 主键）列值 JSON 数组的 base64url，最长 2048 字节，只编码不防篡改。框架另有 `TaskService::dead_letters`（`limit` 1..=256，返回下一页游标 `next`），`task dead list --json` 输出 `{items, next}`，每条含 `id`、`name`、`failed_at_ms`、`code`、`message` |
| 后台队列存储（Task 存储后端） | 内置：位置按三档取，写了 `tasks.storage.url` 用它，其次是开了 `seaorm-*` 且 `database.url` 指向 SQL 库（内存 SQLite 除外）时的业务库，都没有时是工作目录下的 SQLite 文件 `kxed-tasks.sqlite`；何时打开见第 7.9 节的「存储何时打开」；facade feature `task-postgres`、`task-mysql`（同时覆盖 TiDB）、`task-redis` 与 `task-redis-tls`（Redis 或 Valkey）换成共享存储，`tasks.storage.*` 选择后端与连接。全部后端支持重试、死信、优先级、队列分组、Map 与 MapReduce、持久 Cron 及其错过触发与防重叠策略；只有 SQL 后端支持 `.within(&txn)` 与业务事务同提交；相对路径或内存 SQLite 每个进程一份，多进程部署用 PostgreSQL、MySQL、TiDB、Redis 或 Valkey | 单进程开发不用配置；多进程选共享后端（已开 `seaorm-postgres` 或 `seaorm-mysql` 时不必再写同名 `task-*` feature），业务库已是共享 SQL 库时不必另写 `tasks.storage.url`；需要与业务写入同提交时用沿用的业务库或指向业务库的 SQL `tasks.storage.url`；沿用 SQLite 业务库而业务写入密集、又不需要 `.within` 时，用 `tasks.storage.url` 把 Task 存储分到独立文件（两个连接池争用同一个文件的写锁）。连接、容量与一致性合同见 [Task 存储协议](../capabilities/task/STORAGE.md)，Redis 的持久化要求见 [Redis/Valkey Task 存储](../capabilities/task/REDIS.md) |
| Task 与业务事务同提交 | SQL 存储下提供：`ctx.submit(task).within(&txn)` 在调用方的 sea-orm 事务里接纳 Task，事务必须开在 Task 存储所在的同一个库上，开在别的库上返回 500 `task_transaction_database_mismatch`（第 7.4 节）；`tasks.storage.url` 没写而 `database.url` 指向 SQL 库时 Task 存储缺省就是业务库，没有 Task 声明与 durable 订阅者的应用不打开它；`database.url` 是内存 SQLite 时不沿用 | 只写 `database.url`，事务用 `db.begin_write()` 开；Redis 存储与显式内存模式不支持，业务自建 outbox 表 |
| Task 死信、优先级与队列分组 | 内置：`#[task(dead_letter)]`、`#[task(priority = "..")]`、`#[task(queue = "..")]`（第 7.1 节）；死信的列表、重放与清理是 `TaskService` 方法，应用 binary 自带 `task dead list/retry/purge` 命令，框架不带运维 HTTP 路由 | 语义见第 7.11 节；命令见 [运维命令教程](guide/09-commands.md)，示例见 [task-queues](../examples/task-queues/README.md)；需要远程 HTTP 运维接口时应用把这些方法包成受保护的路由 |
| Task 积压统计 | 内置：`TaskService::backlog()` 按声明 `name` 返回共享存储里未结束记录的条数（`TaskBacklog`）：`unfinished` 是总数，`scheduled`（延迟提交与 Cron 触发、尚未领取）、`queued`（立即提交或执行后放回、等待领取）、`running`、`mapping`、`waiting_children`、`reducing` 按状态细分，各进程读到同一结论；SQL 存储是一次 GROUP BY，Redis 存储按每页 512 条逐条读记录状态，耗时随积压线性增长，页间记录仍在流转，细分之和可能与某一时刻的实际总数略有出入；整次普查以 `tasks.storage.startup_timeout`（缺省 10s，上限 300s）为期限，不受 `tasks.control_timeout` 约束，超过时返回 `TaskControlError::Timeout`，积压大到这个期限内扫不完时调大它；内存模式返回空列表。不做：在途记录列表、积压 gauge | 命令行用 `task list` 与 `stat` 查看；运维路由或定时采样调用 `backlog()`，告警阈值由应用按声明设定；`#[task(queue = "..")]` 是声明的属性，队列积压是该队列各声明之和；`kxed_task_*` 指标只反映本进程负载，不代表集群积压。Redis 存储不计入被 Map 并发上限挡住、暂未入队的 child |
| 队列看板（Laravel Horizon 这类 Web 界面） | 可选 feature 内置：facade feature `livecell-fly` 带两个 Fly 运维页，`QueuesResource` 列每个队列的暂停状态与积压细分（定时待领取、排队、执行中、等待子任务），行内暂停与恢复；`DeadLettersResource` 分页列死信与最后一次失败，单条与批量重放、清除。数据经 Fly 的 `QueueAdmin`，facade 用 `TaskService` 实现并在 start 后以 `Arc<dyn QueueAdmin>` 放进 AppState；两页的 `access` 只放 `Operators` 登记的运维。不做吞吐图表与实时刷新 | 应用 plugin 的 start 里取 `Arc<dyn QueueAdmin>` 与 `FlyAccounts`，把两页交给一个 `Panel`，写法见 [FLY 的队列页与死信页](FLY.md#队列页与死信页)；命令行仍可用 `stat`、`task list`、`task dead list` 与 `task dead retry`；趋势图把 `/metrics` 接进 Prometheus，导入仓库自带的 Grafana 面板 [`grafana-kxed.json`](../deploy/observability/grafana-kxed.json)，见 [observability](../deploy/observability/README.md) |
| Cron 本地时区与夏令时 | 内置：表达式前缀 `CRON_TZ=<IANA 名>`，tzdb 随 binary 打包（第 7.5 节） | 拨快跳过的本地时刻当天不触发，拨回重复的时刻只触发一次；必须每天运行的计划避开当地切换时段（通常 01:00-03:00），需要连续固定间隔的计划用 UTC |
| Cron 错过触发与防重叠 | 内置，持久模式：`.cron(CronSchedule::parse(expr)?.with_misfire(..), task)` 的 `with_misfire` 选 `CronMisfire::Latest`（缺省，停机积压合并成最后一次）、`CatchUp`（积压逐个补跑，每期都要跑的计划用）或 `Skip`（积压跳过，最后一次落后不超过 `tasks.cron.misfire_grace` 时照常触发）；`with_overlap` 选 `CronOverlap::Allow`（缺省）、`Skip`（上一次 occurrence 未结束时跳过）或 `Queue`（游标停住，结束后再触发）。策略写在计划模板里，共用存储的全部进程按同一份执行（第 7.5 节） | 显式内存模式只接受缺省策略，落后时同样合并成不晚于当前时刻的最后一次，合并计一次 `skipped`；判定只看这一代次最近一次 occurrence |
| Event 至少一次送达 | 内置：`ctx.emit(event).await` 为每个 `#[on(E, durable)]` 订阅者接纳一条持久 Task，同时按普通方式投递其余订阅者；每个 durable 订阅者一条持久 Task、一次存储提交，依次提交，延迟随订阅者数线性增长；handler 的 `Err` 按 `CallFailure::class()` 退避重试或直接进死信（第 7.9 节） | 需要与业务写入同提交时写 `.within(&txn)`，全部订阅者在事务提交后执行，只支持 SQL Task 存储，事务必须开在 Task 存储所在的同一个库上（没写 `tasks.storage.url` 时就是 SQL 业务库） |
| Event 历史与离线补收 | 不做。普通 Event 是进程内有界 best-effort 扇出，加历史就要引入持久日志、消费位点与重放，kxed 不是持久消息系统 | 需要可靠处理的订阅用 `durable`；需要回放历史时用自有消息系统 |
| push 与 broadcast 的顺序与补偿 | 不做。跨进程的 push 与 broadcast 不保证到达顺序，丢失不补发（第 8 节） | 需要顺序或补收的业务在消息里带序号，客户端缺号时回源拉取 |
| 浏览器频道订阅 | 内置：`App::channel(pattern, rule)` 登记 topic 订阅规则，`kxed::net::channels()` 是现成的 WebSocket handler，`kxed::net::channels_script` 提供浏览器客户端 `KxedChannels`；没有规则匹配的 topic 一律拒绝 | 规则在每次订阅（含重连后的重新订阅）时判定；连接的身份每秒复查一次，失效时退出全部 topic、发 `unauthorized` 帧后关闭，认证存储连续 3 次复查不可用时退出全部 topic 后关闭、不发 `unauthorized`，撤销用户全部凭据或 `disconnect_user` 时连接立即关闭；写法见 [WebSocket 教程的频道与浏览器客户端](guide/03-websocket.md#频道与浏览器客户端) |
| 加密、签名 URL 与 cookie | 内置：配置 `app.key` 后 `ctx.crypto()?` 加解密，`ctx.signer()?` 签发签名 URL 与签名 token，路由上的 `require_signature()` 校验，handler 参数 `Cookies` 写 signed 与 private cookie，handler 参数 `VerifiedWebhook<S>` 按原始 body 验入站 webhook 的 HMAC-SHA256 签名与时间戳，格式支持 Stripe、GitHub、Standard Webhooks 与 kxed 自有格式；`app.previous_keys` 支持轮换 | 集群内各进程配同一组密钥，未配置时返回 500 `app_key_missing`；格式见 [加密与签名](#加密与签名)，写法见 [签名与 webhook 教程](guide/18-signing-webhooks.md#加密与签名) |
| CSRF | 可选 feature 内置：`SecurityPlugin`（`security`）提供默认开启的无状态 CSRF（Fetch Metadata 加 Origin）；`SessionPlugin`（`session`）提供同步器令牌 `CsrfToken`、`RequireCsrfHeader` 与 `verify_csrf`，登录轮换 session 后 token 作废 | 浏览器表单默认靠无状态判定；需要 token 时在表单里放 `CsrfToken`、提交时校验，写法见 [Session README](../plugins/session/README.md#csrf-token) |
| 会话与认证 | 可选 feature 内置：`session`（cookie session，进程内、Redis 或 SQL store（`session.backend` 取 `memory`、`redis` 或 `database`，缺省 `memory`））、`auth`（服务端可撤销 token 与 session、可选 JWT、Argon2 密码校验，另带按身份的角色与权限检查，见下一行）、`auth-session` 把认证记录绑到 cookie session | 注册 `SessionPlugin` 与 `AuthPlugin`，路径规则与撤销合同见 [认证合同](AUTH.md)；用户名加密码加可选 TOTP 的账户页由 Fly 提供，见下文邮件与 OIDC 行；不用 Fly 的 JSON 应用用 `ctx.two_factor_login()?` 做密码加 TOTP 或恢复码的两步登录，见 [auth README](../plugins/auth/README.md#json-两步登录)；用户表也不必自己写：`auth` 加任一 `seaorm-*` 时 `AuthPlugin::new().with_accounts()` 在 `SeaOrmPlugin` 的库上建 `kxed_users`，handler 经 `ctx.accounts()?` 取 `SeaOrmAccounts`（注册、登录、改密、停用、删除，并持久化两步登录与 TOTP 管理；面向当前登录者的方法收身份、别的 guard 401，按账户 id 操作的方法收 `i64`，与 `FlyAdmin` 同名；用户名按 NFKC 加小写规整，不合法 422 `invalid_username`，已被占用 409 `username_taken`，密码过短 422 `password_too_short`，登录失败 401 `invalid_credentials`，登录超出 `SOURCE_QUOTA`、`LOGIN_QUOTA` 时 429 `rate_limited`，业务表经外键引用时删除 409 `account_referenced`，`delete_current_within` 与 `delete_user_within` 的事务开在别的库上 500 `account_transaction_database_mismatch`），运维命令是 `auth user` 与 `auth totp`，对应 Laravel Fortify，见 [SeaORM 账户表](../plugins/auth/README.md#seaorm-账户表)。Fly 后台用 `FlyAccountPlugin::seaorm(base, home)` 一个 plugin 在 `SeaOrmPlugin` 的库上接好账户、session、认证存储与成员角色授权，不再单独注册这两个，见 [Fly 的账户与会话](FLY.md#账户与会话) |
| 授权 | 可选 feature 内置，两层：只开 `auth` 就有按身份判定的角色与权限，`AuthPlugin::with_access` 注册 `GuardAccess`，handler 里写 `ctx.require_role(..)`、`ctx.require_permission(..)` 或读 `ctx.grants()`，路由组写 `.layer(require_role("admin"))` 或 `.layer(require_permission(..))`，判定与 `ctx.require_role` 相同，缺角色返回 403、code `forbidden`；`authz` 是另一层，`AuthorizationPlugin` 按路径与业务对象（URL path 加 HTTP method）写策略统一裁决，是按 guard 索引的 domain RBAC、deny override 与 default deny（第 3.2 节） | 「这个路由要 admin 角色」只开 `auth` 加 `with_access`，写法见 [角色与权限教程](guide/13-auth.md#角色与权限)；要把路径规则集中成策略时再注册 `AuthorizationPlugin`，两者的分工见 [授权入口对照](AUTH.md#授权入口对照)；对象级权限（这条记录是否属于当前用户）用 `App::policy::<Post>(PostPolicy)` 登记 `Policy`，handler 与 WebSocket 里写 `ctx.authorize("update", &post).await?`，Task 与 Resident 没有请求身份，代发起方写 `ctx.authorize_as(&self.who, "update", &post).await?`（`Identity` 可序列化，发起方把它作为 Task 字段放进 payload，认证会话不写出），Livecell 页面与 Fly 写 `app.authorize(viewer, ..)` 与 `app.record_access(viewer, &post)`，`App::gate_before` 先于全部 Policy 生效，写法见 [对象级授权](AUTH.md#对象级授权) |
| 限流 | 可选 feature 内置：`security` 的全局加按路径前缀分档限流，`SecurityPlugin::with_rate_limit_key` 自定义 key，`security.rate_limit.backend` 选 `memory`（缺省）或 `redis`（`security-redis`） | 多进程部署用 Redis 后端或在 `fabric.allow_process_local` 列出 `rate_limit`，见 [`SECURITY.md`](../SECURITY.md)。认证之后按账户、租户或操作限流用 `SecurityPlugin` 发布到 `AppState` 的 `RateLimiter`：配额写成 `static`，速率可按秒、分钟或小时写（`RateQuota::new("export", 1, 5)`、`RateQuota::per_minute("export", 1, 1)`、`RateQuota::per_hour(..)`），构造函数是 `const fn`，数值非法时编译失败；运行期拼出的配额用 `RateQuota::try_per`，非法时返回 `RateQuotaError`，不转成 `AppErr`，`security.rate_limit.routes` 的每档同样可写 `requests_per_minute` 或 `requests_per_hour`，handler 里调用 `ctx.rate_limiter()?.check(&quota, &user_id).await?`；只在失败时计数的场景（登录失败）先 `check(&quota, key).await?` 占一次，失败时保留这一次，成功时 `clear(&quota, key)`，跨用户名的来源计数成功时只 `refund(&quota, key, 1)` 退回自己这一次，并发请求也越不过上限；只查不扣的 `peek` 与扣指定次数的 `hit` 留给允许并发多出在途请求数次尝试的场景，`hit` 放不下时整笔不扣；key 应取已认证主体；登录前由请求决定的 key（如手机号）要同时在 `security.rate_limit.routes` 给该路径加按来源的分档，否则填满计数表后新主体都会收到 503 `rate_limit_unavailable`，与 HTTP 层同一后端与 GCRA，超限返回 429 `rate_limited`，见 [Security README](../plugins/security/README.md)，可运行示例是 [plugin-stack](../examples/plugin-stack/README.md) 的 `POST /private/notes/export` |
| 检索与分析 | 可选 feature 内置：`search` 提供 `SearchPlugin`，数据库检索与回表、分组聚合、只读原生 SQL；外部引擎 feature `search-elasticsearch`、`search-opensearch`、`search-clickhouse`、`search-meilisearch`、`search-typesense`、`search-lake` | 在 `SeaOrmPlugin` 之后注册 `SearchPlugin`，业务表到引擎的同步见 [Search README](../plugins/search/README.md)，可运行示例见 [search](../examples/search/README.md) |
| 服务端驱动的交互页面（Livecell、SDUI、Fly） | 可选 feature 内置：`livecell` 是 runtime 层，页面由服务端 Rust 组件渲染，浏览器只做 morph 并回传事件，页面状态留在持有它的进程内存里，N>1 时请求转发到该进程；`livecell-sdui` 加字段、表格、表单、详情与仪表盘等通用组件；`livecell-fly` 加 Panel、Resource、CRUD 与账户页组成的后台应用层，`livecell-fly-seaorm` 再加 SeaORM 数据服务与数据库账户存储 | 注册 `LivecellPlugin`，组件写法见 [Livecell 合同](LIVECELL.md)、[SDUI 组件](SDUI.md) 与 [Fly 合同](FLY.md)，从零搭后台见 [Fly 教程](FLY-GUIDE.md)，可运行示例见 [livecell-foundation](../examples/livecell-foundation/README.md) 与 [fly-tenant](../examples/fly-tenant/README.md) |
| 多租户与后台 | 内置：`CurrentTenant` extractor 与 `tenant_route` layer 取可信身份的租户并与路径参数比对；`seaorm-*` feature 下 `#[kxed::tenant]` 实体的 `Entity::find`、`find_by_id`、`ActiveModel::insert`/`update`/`save`/`delete` 等同名写法第一个参数是租户来源，不带租户的写法编译失败。可选 feature `livecell-fly` 另有 Panel、Resource、CRUD 与账户页，`tenant_parameter` 把路径里的租户与可信 `Viewer::tenant()` 比较 | 不是数据库行级安全：显式 trait 路径 `<Entity as EntityTrait>::find()`、泛型代码、原生 SQL 与关联加载仍由应用带租户条件，见 [SeaORM plugin](../plugins/seaorm/README.md#多租户作用域)、[Fly 合同](FLY.md) 与 [Fly 教程](FLY-GUIDE.md) |
| 维护模式 | 内置：`./app down [--retry <secs>] [--secret \| --secret-stdin] [--message <text>]` 写 Task 共享控制行（没有打开 Task 存储时写 SQL 业务库 `database.url` 的共享控制表，服务进程每秒读一次；两者都没有时写工作目录下的 `kxed-maintenance` 文件，只覆盖本机同一工作目录的进程，配置按多进程写时 `down` 与 `up` 以 69 拒绝执行；输出的 `scope` 是 `shared` 或 `local`），共用存储的全部进程在一个 `tasks.storage.poll_interval`（缺省 100ms）内对业务路由与 WebSocket upgrade 回 503 `maintenance`，运维端点、已建立的 WebSocket、Task 与 Cron 不受影响；`./app up` 结束（第 5 节 HTTP pipeline） | 发布前执行一次 `down`，完成后 `up`；`--secret` 生成随机口令（`--secret-stdin` 读入自选口令），打开 `/_kxed/maintenance/<secret>` 的浏览器带 cookie 放行，`App::maintenance_page` 自定义维护页，见 [维护模式](../crates/kxed/src/protocol/http/maintenance/README.md) 与 [部署的运维命令](../deploy/README.md#执行运维命令) |
| 应用运维命令（迁移、死信重放、手动触发 Cron、配置检查、统计） | 内置：同一个应用 binary 不带参数或带 `serve` 时启动服务，带子命令时执行一条命令后退出（第 2 节）。内建命令有 `about`、`routes`、`config check`、`config show`、`credentials show`、`credentials update`、`event list`、`resident list`、`stat`、`task`、`task dead`、`cron`、`down`、`up`，选入的 plugin 各自加命令（`migrate` 另需 `seaorm-migration` feature，`db seed`、`search`、`auth`、`session`、`fly`）；应用与 plugin 的命令都写 `#[derive(Command)]` 加 `impl Command`。命令分两档：离线档只读编进 binary 的声明与配置，不启动 plugin；启动档在服务进程的同一份配置（`App::config` 或缺省 loader）上改写执行面后启动全部 plugin，执行命令体后停机，改写的键与各能力在命令进程里的结局见[第 2.1 节](#21-命令进程) | 写法见 [运维命令教程](guide/09-commands.md)；服务进程的业务表迁移登记在 `SeaOrmPlugin::new().migrate::<Migrator>(lock)` 上，命令进程不自动迁移，用 `migrate up`；service 要拿着连接才能构造时在 `App::plugins_with` 的闭包里连库，返回 `SeaOrmPlugin::from_connection(db).migrate::<Migrator>(lock)`，闭包在每条启动档命令里也执行，里面不迁移、不写数据，每个环境都要的初始数据写成迁移，演示与开发数据写成 `Seeder`（`SeaOrmPlugin::seed`，由 `db seed` 执行） |
| 认证相关邮件与 OIDC 登录 | 不做。认证范围是用户名加密码加可选 TOTP：认证流程不发邮件，没有经邮件的自助密码重置、邮箱验证、更换邮箱与邮件 MFA。忘记密码与丢失验证器由运维按账户来源恢复：Fly 账户用 `fly user password` 与 `fly totp reset`，`AuthPlugin::with_accounts()` 的账户用 `auth user password` 与 `auth totp reset`，应用自建的账户表由应用自己写同类命令；不支持 OIDC 的 redirect、callback、PKCE、state 与 JWKS discovery | 由独立 Plugin 在固定 request pipeline 中实现 |
| 事务邮件（通知、回执） | 由应用接入，框架不带邮件客户端 | 用 lettre 等 SMTP 或邮件服务 SDK，首选在 `#[on(E, durable)]` 订阅里发送：它自带指数退避重试与死信，SMTP 的瞬时故障按 `class()` 退避重试（第 7.9 节），地址非法这类结论返回 4xx 或 `Settled` 进死信。Normal Task 默认不重试、不进死信，改用它时声明 `#[task(dead_letter, retry = "at_least_once")]`，得到与 durable 投递相同的重试策略；订阅者首参写 `&TaskCtx`，用 `ctx.delivery_key()` 作邮件服务的幂等键或 Message-ID 防重复发送，投递方式的选择见 [扩容指南](SCALING.md#代码要核对的两处)；同一封邮件还要写进站内信时，把发信写成 notify 的应用通道（`NotifyChannel`），重试与死信走 notify 的 outbox；lettre 加 durable 订阅、带死信 Task 与 notify 应用通道三种可编译写法与测试见 [mailer 示例](../examples/mailer/README.md)，说明见 [发送事务邮件](guide/04-tasks.md#发送事务邮件) |
| 出站 HTTP 调用 | 可选 feature 内置：facade feature `http-client` 提供 `HttpClientPlugin`，按 `http_client.*` 建共享连接池，handler、Task 与 durable 订阅经 `AppCtxHttp::http()` 发请求（第 3.2 节）；`HttpClientError` 实现 `CallFailure`：DNS 或建连失败与上游 503、408 都是 503 `http_client_unavailable`，上游 429 是 503 `http_client_rate_limited`（带上游的 `Retry-After`），`AppCtx::deadline()`（HTTP 是准入时刻加 `server.http.handler_timeout`，Task 是提交时的期限）在发出前用完是 503 `http_client_deadline_exceeded`；本进程在途出站请求达到 `http_client.max_in_flight`、本次尝试期限内等不到名额是 503 `http_client_busy`（以上 `NotExecuted`）；超时（含读回包时在本次尝试的期限内等不到 `http_client.max_in_flight_response_bytes` 预算）504 `http_client_timeout`，发出后连接中断 502 `http_client_transfer_failed`，上游其余 5xx 502 `http_client_server_error`（三者 `Indeterminate`）；上游其余 4xx 与 `receive_*` 收到没有跟随的 3xx 502 `http_client_rejected`（`Settled`，原状态码与回包经 `response()` 取）；2xx 回包超过 16 MiB 502 `http_client_response_too_large`，不是期望的 JSON 502 `http_client_invalid_response`（两者 `Settled`，已执行）；URL 或请求体不合法 500 `http_client_invalid_request`，测试 fake 漏网 500 `http_client_fake_route_not_found`；目标不是公网地址时经 `only_public_targets()` 发出的 422 `http_client_private_target_denied`、只由 `http_client.only_public_targets` 过滤的 500 `http_client_private_upstream_denied`（`Settled`，未发出）。响应体是固定文案，上游地址只进日志 | 注册 `HttpClientPlugin::new()`。`.retry(attempts, backoff)` 与 `CallRetry` 同一规则，只重发 `NotExecuted` 与幂等请求的 `Indeterminate`，上游 `Retry-After` 比退避长时照它等，比一次尝试的期限还长时不再重发，POST 带幂等键时加 `.idempotent()`。必须送达的调用放进带死信的 Task 或 durable 订阅，分类规则见 [重试与错误分类](guide/04-tasks.md#重试与错误分类)。测试用 `testing` feature 的 `HttpFake`，见 [http-client README](../plugins/http-client/README.md)。重定向只在同一 origin 内跟随（另放行同 host 升到 https 默认端口），跨 origin 的 3xx 原样返回；收尾方法是 `receive_json::<T>()`、`receive_text()` 与 `send()`；目标地址缺省不检查，URL 来自用户输入时用 `ctx.http()?.only_public_targets()`，整进程只调公网 API 时另设 `http_client.only_public_targets = true`，在建连用的 DNS resolver 里拒绝非公网地址，见 http-client README「重定向与 SSRF」 |
| 站内与在线推送通知 | 可选 feature 内置：`notify` 提供 `NotifyPlugin`。通知类型实现 `Notification`，由 `via` 选通道：站内信与业务写入在同一事务（`ctx.notify(&to, n).within(&txn)`），经 `ctx.notifications(&to)` 分页、计未读、标已读；在线推送提交后由 outbox relay 按租约投递，离线不补发；应用实现 `NotifyChannel` 并用 `NotifyPlugin::with_channel(name, ..)` 登记的通道（`Channels::custom(name)` 选用，正文是 `to_channel(name)`）走同一个 outbox 与 relay，按 `outbox_id` 幂等投递至少一次，`HttpChannel::post_json(url)` 是 POST webhook 的通用实现；失败退避、进死信，死信按 `notify.dead_letter_retention` 到期删除，有 `notify status`、`notify dead list`、`notify dead retry`、`notify dead purge` 与改写升级前用户收件人的 `notify recipient update` 命令 | 在 `SeaOrmPlugin` 之后注册 `NotifyPlugin`，`NotifyStore::migrations()` 放进应用 Migrator 最前面，见 [Notify README](../plugins/notify/README.md)；框架不带邮件与短信客户端，应用通道的写法见 [Notify README 的应用通道](../plugins/notify/README.md#应用通道) |
| 功能开关与运行期设置 | 功能开关是可选 feature 内置：`features` 提供 `FeaturesPlugin`，开关与缺省放量（`FeatureRollout::all`、`none`、按 scope 稳定分桶的 `percent`）在代码里声明，`ctx.features()?.is_active(name, scope).await?` 判定，`require_feature(name)` 保护路由，关闭时 404 `feature_denied`；`feature enable`、`feature disable` 与 `feature reset` 命令按 scope 或全局写入覆盖表 `kxed_features`，`reset` 删除覆盖回到声明的放量，各进程每 `features.refresh_interval` 重读，不经 Event。运行期设置是可选 feature 内置：`settings` 提供 `SettingsPlugin`，结构体写 `#[derive(SettingsGroup)]` 声明一组设置，`ctx.settings::<T>().await?` 返回取值与版本（未写过时是 `Default` 与 0），`ctx.save_settings(&value, version).await?` 以版本为条件整组保存，别处先保存时 409 `settings_version_conflict`、存储不变；整组存在 `kxed_settings`，各进程每 `settings.refresh_interval` 重读；再开 `livecell-fly` 时 `SettingsPage` 按字段渲染 Fly 设置页，只对运维开放 | 开关在 `SeaOrmPlugin` 之后注册 `FeaturesPlugin`，`FeaturesPlugin::migrations()` 并进应用 Migrator，见 [features README](../plugins/features/README.md)；设置同样在 `SeaOrmPlugin` 之后注册 `SettingsPlugin`，`SettingsPlugin::migrations()` 并进 Migrator，冲突时重新读取再改，见 [settings README](../plugins/settings/README.md) |
| 变更历史（逐次修改的审计日志） | 内置：`#[audit(history)]` 让 update、软删除、恢复与 `force_delete` 在执行语句的同一个连接上写一行 `kxed_audit_log`（表名、主键、操作、只含变化业务列的前后值 JSON、操作者、时刻），`#[audit(redact)]` 的列与 `Encrypted` 列只记列名；读旧行、写日志与语句在同一个事务（已在事务里时是 savepoint）里，语句失败不留行；`audit::history::<E>(db, id)` 按时间倒序读回，`#[tenant]` 实体用 `audit::history_in::<E>(&ctx, db, id)` 只读当前租户；表由 `audit::history_migrations()` 建；`update_many_stamped`、`update_many_in`、SeaORM builder 与 `prune_deleted` 不记 | 见 [变更历史](AUDIT.md#变更历史)；认证事件经 `AuthPlugin::with_audit_log()` 写同一张表，`kind` 为 `auth` |
| Task 中间件 | 内置：`App::task_middleware(m)` 登记 `TaskMiddleware`，按登记顺序由外向内包住每次 Normal Task attempt，返回 `Err` 时按 `CallFailure` 分类计入这次 attempt（第 7.4 节）；不做逐声明的中间件列表，不带互斥、限速中间件 | 所有 Task 共用的前后逻辑写成一个中间件；只有部分 Task 需要的逻辑写成普通函数在各自 `run` 里调用，互斥与限速用声明的 `exclusive`、`rate` |
| API 版本 | 由应用接入 | 用路由分组区分版本：`router.group("/v1", ..)` 与 `router.group("/v2", ..)` |
| 模拟登录（以其他账户身份操作） | 内置：`AuthSessions::impersonate(&ctx, &session, target)` 在当前 cookie 上换成目标账户并记下真实操作者，准入由应用登记的 `Policy<AuthPrincipal>` 对 `"impersonate"` 判定，`Deny`、模拟会话再模拟与模拟自己都是 403 `auth_impersonation_denied`；`stop_impersonating(&session)` 把操作者进入模拟前那条认证记录原样绑回，不签发新记录；`Identity::impersonator()` 返回操作者，审计列与认证事件记它；目标或操作者改密、停用、被撤销后模拟会话失效；Fly 用户管理页的行动作「以此用户身份」经它进入，模拟期间页头横幅带「退出模拟」 | 见 [AUTH 模拟登录](AUTH.md#模拟登录) 与 [Fly 的模拟登录](FLY.md#模拟登录) |
| 密码确认（sudo mode，对应 Laravel `password.confirm`） | 内置：`ctx.recent_auth()?.confirm(&identity, password, stored)` 重新校验当前账户的密码后签发确认 token，密码不符 422 `invalid_password`，按账户计 `PASSWORD_CONFIRMATION_QUOTA`，满额 429 `rate_limited`，身份既无认证记录也无 JWT `jti` 与到期时刻时 500 `auth_password_confirmation_unsupported`；路由上的 `require_recent_auth(max_age)` 要求请求头 `x-password-confirmation`（缺失时读 session 的 `RECENT_AUTH_SESSION_KEY`）带着属于当前登录、`max_age` 内签发的 token，否则 403 `auth_password_confirmation_required` | 改密、停用两步验证、删除账户这类路由挂 `require_recent_auth`，客户端收到 `auth_password_confirmation_required` 时弹出密码确认；token 用 `app.key` 签名，不写认证存储，JWT 身份绑定 `jti`，没有 `jti` 时绑定到期时刻，见 [auth README 的确认密码](../plugins/auth/README.md#确认密码) |
| 登录时升级密码哈希与 JSON 应用的 TOTP 管理 | 内置：登录只用 `PasswordVerifier::verify_and_upgrade`，账户不存在传 `None` 做同成本占位运算，密码正确而存储哈希的参数与 `auth.password.hash_*` 不同时返回新哈希，Fly 的 `SeaOrmAccountService` 登录时自己写回；`TotpSetup` 提供 TOTP 开始启用、确认、停用与重新生成恢复码，取得时绑定账户表：`with_accounts()` 的账户表用 `ctx.accounts()?.totp_setup()`，自己的账户表实现 `TotpAccounts` 后用 `ctx.totp_setup(accounts)?`；已启用时再开始 409 `totp_enabled_conflict`，没启用时重新生成恢复码 409 `totp_disabled_conflict`，setup token 无效 422 `totp_invalid_setup`，确认码不符 422 `totp_invalid_code`（登录第二步码不符是 401 `invalid_two_factor`，已登录的设置页不应被带回登录流程） | 新哈希以旧哈希为条件写回账户行；TOTP 管理路由由应用挂载并放在 `require_recent_auth` 之后，见 [auth README](../plugins/auth/README.md#登录时升级哈希) |
| 未登录跳转登录页（Laravel `auth` 中间件的 `redirectTo`） | 内置：`AuthPlugin::with_login_page("/login")` 或 `AuthGuard::with_login_page(..)` 按 guard 登记登录页，这个 guard 的 `required` 路径上未登录、不带 bearer 的 GET 与 HEAD 页面导航（`Accept` 含 `text/html`）302 到 `login?return_to=<原路径与查询串>`；其余请求与没有登录页的 guard 仍是 401 `unauthorized`，认证存储不可用时 503 `authentication_unavailable`，都不跳转 | 不用 Fly 的服务端渲染 session 站点一行登记，页面路径保持 `required`，登录页自动匿名；未登录的浏览器 GET 登录页时认证层按 guard 存下校验过的 `return_to`，登录后 `take_intended` 取回（Laravel 的 `redirect()->intended()`），见 [auth README 的未登录跳转](../plugins/auth/README.md#服务端渲染页面的未登录跳转)；自己挂载登录页的 plugin 在 `declare` 里发布 `LoginPageRegistration`，Fly 这样为账户所属 guard 登记 `{base}/login` |
| 命名路由与 URL 生成（Laravel `route('orders.show', $id)`） | 内置：`get(show).name("orders.show")` 登记名字，`ctx.route_url("orders.show", &[("id", "42")])?` 生成逐段 percent-encode 的相对路径，普通参数的值不能含 `/` 或为 `.`、`..`（编码后的 `%2F`、`%2E` 地址会被按解码路径裁决的 Auth 与 Authz 回 400），`{*rest}` 通配段保留值里的 `/`、拒绝空段与 dot 段（以免生成 `//host` 这类站外地址）；名字在整张应用路由表里唯一，组的前缀不进名字，重名是启动错误（`config check` 同样列出）；名字不存在、缺参数、参数为空、普通参数含 `/` 或为 `.`、`..`、通配值有空段或 dot 段、给了路径里没有的参数返回 500 `http_route_not_found`；`./app routes` 的 name 列显示它 | 绝对地址另拼 `app.url`；要签名的链接把生成的路径交给 `ctx.signer()?.sign_url(..)`，见 [路由进阶的命名路由](guide/21-routing.md#命名路由) |
| 认证事件（登录、登出、失败的监听） | 内置：`AuthPlugin::with_observer(observer)` 登记 `AuthObserver`，`AuthEvent` 有 `LoggedIn`、`TokenIssued`、`LoginFailed`、`LoggedOut`、`Revoked`、`LoginRateLimited`，带 guard、账户 id 与发生时的操作者，不含密码、token 与 TOTP 码；事件进容量 1024 的有界队列后由 plugin 受管 task 异步交给观察者，签发不等它，队列满时丢弃并计入 `kxed_auth_observer_drop_total`，观察者出错只写 warn；`with_audit_log()` 把事件写进 `kxed_audit_log`，`kind = "auth"` | 见 [AUTH 认证事件](AUTH.md#认证事件)；队列满与停机时会丢事件，要逐条不丢的后续处理仍在登录 handler 里写库或提交 Task |
| Livecell 大列表差量（LiveView `stream`） | 内置：`EventCtx::stream_insert(name, key, html, StreamAt)` 与 `stream_delete(name, key)` 产生 `Effect::StreamInsert`、`Effect::StreamDelete`，浏览器在 `data-kxed-stream` 容器里按 key 插入、原位替换与删除，`StreamAt::start()` 或 `end()` 接 `.limit(n)` 时在浏览器端裁到 n 项；列表项只在浏览器里，服务端不保留，整页 morph 不清掉已插入的项 | 事件与 `info` 里调用，事件之外经 `broadcast(topic, effect)` 推给订阅页，见 [Livecell 的列表差量](LIVECELL.md#列表差量) |
| Livecell mount 期异步加载（LiveView `assign_async`） | 内置：`mount` 里 `ctx.load_async(key, future)`，首屏先出不等它，future 完成后结果以 `name` 等于 key 的 `TopicMessage` 交给本页 `info`，在页锁内执行并重渲染；页面卸载时取消，同 key 只采用最后一次，只在 `MountReason::Initial` 与 `Navigate` 生效 | 首屏渲染加载态，在 `info` 里按 `message.is(key)` 写入结果，见 [LIVECELL 的 mount 期异步加载](LIVECELL.md#mount-期异步加载) |
| Livecell 事件中途输出（Livewire `wire:stream`） | 内置：`EventCtx::append_html(target, html)` 在 handler 返回前把片段接到 `lc-{target}` 末尾，本机 WebSocket 上逐帧早于事件回执到达，每个事件至多单独送出 256 帧；POST 与经 mesh 代理的连接上片段随回执送达。不做 `wire:poll` | 片段不进组件状态，最终结果写进状态或在流式输出前 `skip_render()`，见 [LIVECELL 的事件中途追加片段](LIVECELL.md#事件中途追加片段) |
| 日志文件滚动 | 内置按天滚动：`App::logging(Logging::from_env()?.file(dir, LogRotation::Daily).max_files(n))` 把服务进程的日志改写到 `dir` 下的 `<可执行文件名>.<YYYY-MM-DD>.log`，每天 UTC 零点换文件，启动与换文件时只删本 binary 名字恰为 `<可执行文件名>.<YYYY-MM-DD>.log` 的最旧文件、文件权限按进程 umask，保留份数（含当天）不超过 `n`，缺省 7；与 stdout 二选一，仍经同一个 lossy 写入线程，丢行计入 `kxed_log_line_drop_total`；目录建不出或写不进时 `run()` 在启动前返回错误。命令进程照旧写 stderr。按大小滚动与压缩不做 | 容器与 systemd 部署照旧写 stdout，由容器日志驱动或 journald 保存；只有直接跑在主机上、没有日志收集的进程才写文件，要按大小滚动或压缩时交给 logrotate |
| Host 白名单（Laravel `TrustHosts`、Rails `HostAuthorization`） | 内置：`security.trusted_hosts` 列出精确主机名、IP 字面量或 `*.后缀`（不收正则），缺省空表不检查；非空时 Security stage 最先比对 `Host`（没有时取 URI authority）去掉端口后的主机名，不在表里、缺主机名或带多个 `Host` 时 400 `http_host_denied` 并计 `kxed_security_reject_total{reason="host"}`；运维端点不检查；非法条目在 `config check` 与启动时同样失败 | 规整与匹配规则见 [Security README 的 Host 白名单](../plugins/security/README.md#host-白名单)；签名 URL 与应用生成的绝对地址仍按 `app.url` 拼接，不读请求的 `Host` |
| 依赖自检命令（Loco `doctor`） | 内置：`./app doctor` 以启动档命令进程启动全部 plugin，再把每个 `App::health_check` 各跑一次，每个 plugin 与检查一行 PASS 或 FAIL，reason 去掉连接串凭据与配置里的 secret 值；全部通过退出 0，否则 69；plugin 连不上依赖时启动停在它那里，它那一行 FAIL，没轮到的记 UNKNOWN；`--json` 是 `{status, checks}` | 配置错误不进表，与其他启动档命令一样按配置错误退出；配置本身用 `./app config check` 预检，见 [配置预检](CONFIGURATION.md#配置预检)；命令写法见 [内建命令](guide/09-commands.md#内建命令)。服务进程的依赖可达性看 `/readyz`：plugin 连不上依赖时启动失败、进程不就绪，应用自己的依赖经 `App::health_check(name, check)` 接入，连续失败时 `/readyz` 503 并列出 `reason: health check <name>`，见 [就绪检查](guide/08-config.md#就绪检查) |
| 软删除行定期清理（Laravel `model:prune`） | 内置：`audit::prune_deleted::<E>(db, older_than, batch_size)` 按主键分批物理删除 `deleted_at` 早于 `now - older_than` 的软删除行，每批一个事务，返回删除总数，未删除与保留期内的行留下；与 `force_delete` 一样不加租户条件；没有 `db prune` 命令 | 一条 Cron 触发的 Task 在 `run` 里调 `audit::prune_deleted::<E>(&ctx.db()?, retention, 1000)`，见 [定期清理软删除行](AUDIT.md#定期清理软删除行) |
| 按名字或队列批量取消 Task（Laravel `queue:clear`） | 内置：`TaskService::cancel_pending(name, queue, limit)` 取消共享存储里还没开始执行（`Scheduled` 与 `Queued`）的 Task，`name` 是声明名、别名（取整个声明）或存储里的遗留名，`queue` 取该队列的 Normal 声明，两者同给取交集、都不给取全部；单次至多 10000 条，返回 `PendingCancelReport { cancelled, more }`；状态在写入时重新核对，执行中的记录与图的 child 不受影响，Queued 的图 root 连同 child 一起关闭；`limit` 为 0 返回 `InvalidLimit`，显式内存模式返回 `Storage(UnsupportedBackend)`。命令是 `task cancel --all [--name <task>] [--queue <queue>]`，破坏性命令 | 只作废一部分输入时仍在业务表记作废标记，Task 的 `run` 开头读到就返回 `Ok(())`；`more` 为 true 时重跑同一条命令，见 [内建命令](guide/09-commands.md#内建命令) |
| 慢请求与慢 Task 单条记录（Laravel Pulse 的 slow requests、slow jobs） | 内置：`server.http.slow_request_threshold`（缺省 `0s` 关闭，`1ms`..=`60s`）打开后，业务端口上从准入到响应头超过阈值的请求写一条 WARN（`method`、`route`、`status`、`elapsed_ms`、`request_id`），每个路由模板每 10 秒至多一条，其余计入下一条的 `suppressed`；探针、`/metrics` 与管理端口的请求不写。`tasks.slow_threshold`（缺省 `0s` 关闭，`1ms`..=`24h`）对 Normal Task 与图 child 的单次 attempt 同样写一条 WARN（`task`、`task_id`、`attempt`、`elapsed_ms`、`threshold_ms`），每个声明名每 10 秒至多一条；`#[task(slow = "5s")]` 覆盖全局值，`slow = "0s"` 对该声明关闭。`server.slow_poll_threshold` 另外统计 handler 单次 poll 过长 | 先按 `kxed_http_request_duration_seconds` 与 `kxed_task_duration_seconds` 的分位数定阈值，再打开单条记录查具体请求与 Task；要看慢请求的完整调用链时开 `otel` feature，在 OpenTelemetry Collector 用 tail sampling 的 latency 策略只保留慢请求的 trace；要看某个请求执行了哪些 SQL、写了哪些告警时用下一行的请求调试记录，趋势面板见 [observability](../deploy/observability/README.md) |
| 请求调试记录（Laravel Telescope 的请求页、Phoenix LiveDashboard 的请求日志） | 可选 feature 内置：facade feature `inspect` 的 `InspectPlugin`，tracing Layer 把最近 `inspect.max_entries`（缺省 1000，上限 10000）个业务请求的摘要存进进程内环形缓冲：路由模板、方法、状态码、耗时、`x-request-id`、该请求经 SeaORM 执行的语句数与耗时（按语句形状合并，字面量换成 `?`，不记绑定参数）与 WARN 以上日志（sqlx 慢语句告警里的 SQL 同样只记形状）；不记 query string、请求头、cookie 与请求体。只在运维端口（`server.management.bind`）提供 `GET /inspect/requests`（按 `route`、`status`、`request_id`、`min_elapsed_ms` 筛选），不进业务端口；release 构建要写 `inspect.enabled = true` 才记录。开了 `livecell-fly` 时 `ops::RequestsResource` 是只对运维开放的只读请求记录页，详情列出这个请求的 SQL 与告警 | 只在本进程内存里，N>1 部署每个进程只看得到自己处理的请求，重启后清空；跨进程的调用链用 `otel`。字段、上限与筛选见 [inspect README](../plugins/inspect/README.md)，Fly 页面见 [Fly 的请求记录页](FLY.md#请求记录页) |
| 积压阈值命令（Laravel `queue:monitor`） | 内置：`task list --name <task> --max <COUNT>` 照常输出这一个声明（别名记录计入主名一行）的积压，`unfinished` 大于 COUNT 时以 1 退出，否则 0，`--json` 的文档不变；`--max` 不带 `--name` 以 64 退出 | 交给定时任务或监控脚本按退出码告警，多个声明各跑一条，见 [内建命令](guide/09-commands.md#内建命令)；按队列汇总或别的阈值规则时自己写一条命令读 `ctx.tasks()?.backlog().await?`；持续告警把 `/metrics` 接进 Prometheus |
| Accept 内容协商与 406（Phoenix `accepts`） | 内置：handler 参数 `Accepts`，`accepts.negotiate(&["application/json", "text/csv"])` 按 q 值与通配（更具体的范围优先，q 相同取靠前的）选响应类型，没有 `Accept` 头取第一项，都不接受时返回 406 `not_acceptable` | 格式固定的接口按路径区分（`/reports.csv`）更直接；选出类型后的序列化由 handler 自己写，见 [HTTP 教程的内容协商](guide/14-http-extras.md#内容协商) |
| 动态响应 ETag 与 304 | 内置：handler 返回 `kxed::http::Etagged<T>`，body 是 `T` 序列化的 JSON，响应头带弱 ETag（序列化后 body 的 blake3 摘要，`W/` 前缀）；GET 与 HEAD 请求的 `If-None-Match` 按弱比较列出它或为 `*` 时返回 304，不带 body，保留 `ETag`、`Vary` 与 `Set-Cookie` 等头；不命中照常 200，其他方法不做判定；序列化失败是 500 `encode_failed`。`static-files` 挂载的文件另带强 ETag | handler 每次照常执行；要按版本列或修改时刻省掉查询时自己比较 `If-None-Match` 并返回 `StatusCode::NOT_MODIFIED`，handler 手写的 `ETag` 头框架不比较，见 [响应进阶的 ETag 与 304](guide/22-responses.md#etag-与-304) |
| HTTP 跳转 HTTPS | 内置：`security.https_redirect.enabled`（缺省 false）打开后，明文请求的 GET 与 HEAD 308 到 `https://` 同主机名同路径（不带端口），其余方法 400 `http_https_required`；`trusted_proxy.policy = "forwarded_headers"` 且连接对端是可信代理时按 `X-Forwarded-Proto` 判定，否则看连接本身（进程内 TLS listener 的请求不跳转）；运维端点不跳转 | 判定与 host 契约见 [Security README 的 HTTPS 跳转](../plugins/security/README.md#https-跳转)；入口代理已经做跳转时不必打开，`app.url` 写 `https://` |
| 服务端代码订阅 topic（Phoenix `PubSub.subscribe`） | 内置：`ctx.subscribe_topic(topic)?` 返回 `TopicSubscription`，它是 `Stream<Item = TopicMessage>`，不经频道规则；本进程与其他进程 `broadcast` 到这个 topic 的 Event 都送达 | `TopicMessage` 带 `topic`、Event 名 `name` 与 JSON `payload`，`message.is(name)` 判断、`message.decode::<E>()?` 取值；进程内缓冲 64 条，读得慢时丢新消息并计 `kxed_topic_subscription_drop_total`，广播方不受影响；丢弃返回值即退订；每个订阅在本进程连接表里占一项，计入 `kxed_connection_registry_entries`，不占 `server.connections.max`。broadcast 尽力投递，要可靠处理同一件事时发布方另 `ctx.emit(event)`，由 `#[on(E, durable)]` 处理；写法见 [WebSocket 教程的服务端订阅 topic](guide/03-websocket.md#服务端订阅-topic) |
| 加密列与 Task 输入加密（Laravel encrypted cast、`ShouldBeEncrypted`） | 加密列内置：SeaORM 字段类型 `Encrypted<T>` 存 TEXT，内容是 `Crypto` 的 base64url 密文，`Encrypted::seal(&crypto, purpose, &value)?` 生成、`encrypted.open(&crypto, purpose)?` 解出，不挂自动加解密 hook；错误 key 或篡改返回 `decrypt_failed`；轮换 `app.key` 后破坏性命令 `db rekey <entity> <column>` 把旧密文按当前 key 重写。Task 输入加密内置：`#[task(encrypted)]` 让持久存储里的输入（记录、Cron 模板、后继与 Map child）是 `app.key` 派生的 `Crypto` 密文，purpose 是声明名，领取后解开 | 用途按列取名（`"users.phone"`），一列的密文贴到另一列解不开，见 [加密列](../plugins/seaorm/README.md#加密列)；Task 的加密输入、缺 `app.key` 的预检与轮换见第 7.1 节 |
| 读写分离（Laravel 的 `read`/`write` 连接与 `sticky`） | 内置读连接，不做查询自动分流：`database.read_connection` 指向一个具名连接，`ctx.read_db()?` 配了时返回它、否则返回主库；同一 HTTP 请求里调用过 `ctx.db()`（含 `ctx.transaction`）之后 `read_db` 回到主库，sticky 只在请求内，Task、命令与 WebSocket 连接任务里不回 | 只读副本配成 `database.connections.<name>`，只读查询写 `ctx.read_db()?`，写入与写后立即要读到结果的查询用 `ctx.db()?`，见 [读写分离](../plugins/seaorm/README.md#读写分离) |
| Task 推迟自己（Oban `snooze`） | 内置：`ctx.snooze_for(delay)?` 后返回 `Ok` 时这次执行不结算，记录回到 `Scheduled`，`delay` 后以同一 attempt 再运行，不计重试，唯一键与互斥键照旧；`delay` 至多 30 天（第 7.4 节） | `run` 里条件还不满足时 `ctx.snooze_for(delay)?` 再返回 `Ok`；要从头计数或换输入时仍用 `ctx.submit(..).after(delay)` 提交一条新记录 |
| 批量提交 Task（Rails `perform_all_later`） | 内置：`ctx.submit_all(tasks).await?`（或 `TaskService::submit_all`）一次立即接纳同一类型的一批 Task，返回同序的 handle，选项取声明缺省值；至多 1000 条，超过返回 `TooLarge`。SQL 存储一个事务、Redis/Valkey 一次脚本，全成或全不成，一条冲突时整批以 `IdempotencyConflict` 失败；结论未知时返回 `Storage(CommitUnknown(id))`，`id` 是第一条不带唯一键的记录，读它即知整批是否写入（整批都带唯一键时它可能命中已有记录，按同样的键重提收敛） | 显式内存模式逐条接纳、不保证原子；自建存储没有实现批量接纳时返回 `Storage(UnsupportedBackend)`。每条要带链式设置（`.at`、`.key` 等）时逐条 `ctx.submit(task)`，要与业务写入同提交时在 SQL 存储所在库上开事务逐条 `.within(&txn)` |
| Task 业务检查点续跑（Rails `ActiveJob::Continuable`） | 内置：`ctx.checkpoint(&state).await?` 在租约下把可序列化的进度写进这条记录（编码后不超过声明的 `max_input`），`ctx.last_checkpoint::<S>()?` 在重试或接管后读回（第 7.4 节）；不做自动按段拆分 | 每做完一段写一次检查点，`run` 开头从读回的位置继续；能拆成独立分片的工作用 Map Task |
| 逐次退避表与 Cron 便捷构造（Laravel `$backoff` 数组、`dailyAt`） | 内置：`RetryPolicy::steps(max_attempts, &[..])` 第 n 次重试前等表的第 n 项，表用完后一直取最后一项，表 1 到 16 项、每项不超过 1 小时，越界在提交时报 `TaskOptionsError`；`CronSchedule::hourly_at(minute)`、`daily_at(hour, minute)`、`weekly_at(weekday, hour, minute)` 生成与手写六段表达式相同的计划（星期按 ISO 8601，1 是周一，7 是周日，按 UTC 解释），越界返回 `TriggerError::CronSyntax` | `RetryPolicy::steps(5, &[Duration::from_secs(1), Duration::from_secs(5), Duration::from_secs(30)])`，每天 9:30 是 `CronSchedule::daily_at(9, 30)?`；按时区触发与其他节奏写表达式，见 [Cron 教程](guide/05-cron.md#表达式) |
| 缓存过期后先返回旧值、后台刷新（Laravel `Cache::flexible`） | 内置：`Cache::get_or_compute_stale(key, fresh, stale, compute)`，fresh 内直接返回，fresh 到 stale 之间返回旧值并在 plugin 受管任务里后台重算一次（同 key 同时只一份，Redis 后端全集群一份），超过 stale 同步重算；`Cache::touch(key, ttl)` 延长已有值的期限。不做请求内 memo | 值是 JSON 编码的，写法见 [`Cache` 句柄](../plugins/cache/README.md#cache-句柄)；后台刷新失败只写 `warn`，继续返回旧值 |
| 会话锁（Laravel `Route::block`） | 可选 feature 内置：`session` 的路由 layer `session_block(lease_duration, wait)` 让同一 session 的请求按 backend 租约串行，租约在 record 保存之后释放；`wait` 内取不到返回 429 `session_busy` 加 `Retry-After`，租约到期自动失效、不续期；memory、redis、database 三个内置后端都支持，自定义 `SessionBackend` 不实现租约原语时挂了这个 layer 的应用启动失败 | 改购物车这类同一 session 并发写的路由挂 `post(add).layer(session_block(Duration::from_secs(10), Duration::from_secs(5)))`，见 [Session README 的会话锁](../plugins/session/README.md#会话锁)；跨 session 的共享状态仍放进业务表，用行锁或乐观锁 `#[kxed::lock_version]` |
| 附件模型（Rails `has_one_attached`） | 可选 feature 内置：`kxed-plugin-seaorm` 的 `object-store` feature（facade `seaorm-object-store`）提供 JSON 列值类型 `Attachment { key, mime, bytes, filename }`；`Attachment::store(&stores, &path, file_part)` 经 `FilePart::store` 写入对象并返回列值，`attachment.delete(&stores)` 删除对象（对象已不存在也成功，可重复调用）；不做自动级联，行删除时对象由应用 Task 调用 `delete` | 实体字段写 `Attachment`，列类型 `Json`，可空列写 `Option<Attachment>`；下发用 `download` 或 `inline`，见 [SeaORM 附件列](../plugins/seaorm/README.md#附件列) |
| Livecell 表单直传对象存储（Phoenix external uploads、Rails direct upload） | 内置：`FileUpload::direct()` 的字段由浏览器把字节直接 PUT 进对象存储，不经过本进程；授权只签给渲染时声明了 `direct()` 的字段，浏览器写进服务端生成的暂存 key，类型固定为 `application/octet-stream`；回报的授权 token 绑定 page、字段与租户，服务端把暂存对象复制到新的最终 key 并核对大小后才换成普通上传 token 写进字段 | 需要 `livecell-object-store` 与能签名的 S3 兼容存储，页面 CSP 的 `connect-src` 与 bucket CORS 放行存储域名，bucket 只对暂存前缀配生命周期规则，见 [`LIVECELL.md` 的直传](LIVECELL.md#直传对象存储) |
| Fly 跨 Resource 全局搜索（Filament global search） | 内置：`Panel::with_global_search()` 在顶栏放 SDUI `GlobalSearch`，实现了 `ResourceContract::global_search(viewer, query)` 的 Resource 各成一组并发查询（在途至多 `AUTHORIZE_CONCURRENCY`），`PanelAccess` 拒绝其列表地址或 viewer 不能进列表的 Resource 整组不出现，每条结果再经 `access(viewer, Some(id))` 核对 `View`，链到详情页；一组失败只在该组报错，其余组照常可选 | 搜索按 Resource 自己的 service 匹配，不建跨表索引；要全文检索时 `global_search` 里调 `search` plugin 的查询，见 [FLY 的全局搜索](FLY.md#全局搜索) |
| Fly 通知中心（Filament database notifications） | 内置：`Panel::database_notifications(source)` 在顶栏放带未读数的铃铛与 Drawer，分页列出登录者的站内信，逐条或全部标为已读；数据经 `PanelNotificationSource`（未读数、分页、标已读、全部已读，均收可信 `Viewer`），facade 同时开 `livecell-fly` 与 `notify` 时用 `ctx.notifications(&uid)` 实现并经 `FlyPanels::notifications()` 交出，在线推送经过时按 viewer 的 topic 刷新打开着的页面，不轮询 | 只选 `database` 通道的通知在不带 `.within` 的发送提交后同样刷新；带 `.within(&txn)` 且只选 `database` 的通知不实时刷新，下次进入页面或打开 Drawer 时出现；按租户分开站内信时自己实现这个 trait，见 [FLY 的通知中心](FLY.md#通知中心) |
| Fly 账户与成员管理页（Filament 用户 Resource） | 内置：`MembersResource` 是本租户成员页（列表、加入已有账户、从声明的角色里选角色并有授予上限、改角色、移出），`UsersResource` 是只对运维角色开放的全站「用户」页（按用户名开头搜索、开户、开通租户、停用与启用、重置密码、重置两步验证、删除，接管别人账户的操作要输入自己的密码），两者经 `AccountAdmin` 读写，与 `fly user`、`fly member` 命令同一组方法：改角色与移出都走保住最后一个管理员的 `update_member` 与 `remove_member`，开通租户走一个事务的 `provision_tenant`，授予或改变访问的写入各留一条 `kxed::livecell::admin` 日志 | 在账户 plugin 上登记 `with_roles::<Roles>()` 与 `with_operators(Operators::new(tenant, roles))`，在 `with_panels` 回调里用 `FlyAccounts::members_resource::<Roles>()?` 与 `users_resource::<Roles>()?` 取得后交给 `Panel::resource`，`Roles` 实现 `TenantRoles`，见 [内置成员页与用户管理页](FLY.md#内置成员页与用户管理页)，可运行示例是 [fly-tenant](../examples/fly-tenant/README.md)；页面结构不合用时照它们的写法自己写 Resource：`access` 先判定谁能打开这一页，列表经 `list_members`、`list_users` 取得，写入经 `ctx.fly_accounts()?.admin_of(&viewer).await?` 的 `update_member`、`add_member` 等方法（等价于 `admin_for(actor)?`，`actor` 由 `actor_of(&viewer).await?` 取得），与内置页面按同一组上限判定，abilities 不含 `*` 的 token 取不到调用者；不带调用者的 `admin()` 只给命令、Seeder 与没有登录者的 handler，自助注册用 `FlyAccounts::register` |
| Fly 回收站与恢复（Filament `RestoreAction`） | 内置：`ResourceContract::list_deleted(viewer, query)` 与 `restore(viewer, id)` 缺省未实现；`access(viewer, None)` 放行 `ResourceOperation::Restore` 时列表页页头出现「回收站」切换（同一地址加 `trashed=1`），回收站没有整行链接与删除，行操作是恢复，批量恢复在写入前按 `access(viewer, Some(id))` 逐条重新裁决，任一条不放行整批不执行；`ResourceAccess::all()` 不含 `Restore`。启用审计的 `SeaOrmStore` 用 `list_deleted` 与 `restore` 给出实现，归属与行级条件照常 | 物理清理不在页面上做：Cron 触发的 Task 调 `audit::prune_deleted::<E>`，见上面「软删除行定期清理」；写法见 [FLY 的回收站](FLY.md#回收站) |
| Fly 表格导出与导入（Filament `ExportAction`、`ImportAction`） | 内置：`ResourceContract::actions()` 里放 `ExportAction::make()` 与 `ImportAction::make()`，`authorize_action` 放行 `export` 或 `import` 时列表页头出现「导出」「导入」。导出按当前筛选、排序与搜索把表格可见列写成 UTF-8 带 BOM 的 CSV，逐页经 `list` 取数、每行要 `View`，单次至多 10000 行，由 host 的 `{list}/export` 流式返回、不落对象存储；导入在 `{list}/import` 上传至多 1000 行、2 MiB 的 CSV，列名对应表单字段，逐行按字段规则校验并经 `create` 独立写入，结果页给出成功数与带行号的失败清单。路由只为在 `FlyAccountPlugin::with_panels` 里注册的 Panel 挂载 | 超过 10000 行或要异步生成的导出照旧写成 [自定义动作](FLY.md#自定义动作)，动作提交 Task 写对象存储，见 [便签导出](../examples/livecell-foundation/src/notes/export.rs)；合同见 [FLY 的导出与导入](FLY.md#导出与导入) |
| Fly 自助注册页（Filament `->registration()`） | 内置，缺省关闭：`FlyAccountPlugin::seaorm(..)?.with_registration()` 打开匿名可达的 `{base}/register`（用户名、密码与确认密码），提交与登录占同一份来源额度，开户后建立登录并轮换 session id，新账户不加入任何租户；只有用户名、密码与可选 TOTP，没有邮箱验证 | 不打开时没有这条路由（404）；SPA 与移动端的 JSON 注册在 handler 里调 `ctx.fly_accounts()?.register(&session, ctx.client_ip(), username, password).await?`，与页面同一个入口，路径写进 `auth.anonymous_paths`，写法见 [`examples/fly-tenant/src/signup.rs`](../examples/fly-tenant/src/signup.rs)；新账户由租户管理员邀请加入，见 [FLY 的自助注册](FLY.md#自助注册) |
| 上传图片的变体与缩略图（Rails Active Storage `variant`） | 内置：`ObjectStoreClient::variant(path, &VariantSpec)` 读出 PNG、JPEG、GIF 或 WebP 原图，按 EXIF 方向转正后保持比例缩进 `VariantSpec::png`、`jpeg` 或 `webp` 的宽高（不放大），写到 `<path>.variants/<spec>` 并返回 key，已存在时不读原图；原图超过 32 MiB、单边 16384 或 4000 万像素时不解码，与非图片、解码失败一样返回 422 `object_store_invalid_image`；原图、像素缓冲与缩略图占读缓冲额度，解码在 blocking 线程上进行 | 下发用 `inline(&key, spec.mime(), &headers)`；大图或高并发时在上传后提交的 Task 里预先生成，见 [图片变体](../plugins/object-store/README.md#图片变体) |
| 交互式控制台（Laravel `tinker`） | 不做 REPL | 一次性的数据修补或排查写成启动档命令（`#[derive(Command)]`，不写 `offline`），命令体拿到与服务进程同一份配置和 plugin，`./app <命令>` 执行完即退出，见 [写一条命令](guide/09-commands.md#写一条命令) |
| 逐请求访问日志（Rails、Phoenix `Plug.Logger` 的 `GET /x 200 3ms` 行） | 内置，缺省开启：`server.http.access_log.enabled = true` 时业务端口上每个经过准入的请求在响应头产生时写一条 INFO 事件，target 是 `kxed::access`，字段 `method`、`route`（路由模板，没有匹配时为 `unmatched`）、`status`、`elapsed_ms`（从准入到响应头）、`request_id`、`client_ip`（与 handler 的 `ClientIp` 同一结论：注册了 SecurityPlugin 时按 `security.trusted_proxy` 还原，否则是连接对端）；探针、`/metrics` 与管理端口的请求不写，准入前就被拒的 503 只计入 `kxed_http_request_admission_reject_total`。它与其他日志走同一个 lossy writer，写不及时丢行并计入 `kxed_log_line_drop_total` | 不要访问日志时设 `server.http.access_log.enabled = false`，或在过滤器里写 `RUST_LOG=info,kxed::access=off`；只留错误时 5xx 另有每个路由模板每 10 秒一条的 WARN（第 14 节）。按路由看耗时分布用 `kxed_http_request_duration_seconds{method,route,class}`，单条慢请求见上面的慢请求行 |
| 提前校验（Laravel Precognition） | 内置：`Valid<..>` 识别请求头 `Precognition: true`，校验失败照常 422，通过返回 204 并带 `Precognition-Success: true`，handler 不执行；不支持 `Precognition-Validate-Only` 按字段过滤 | 前端要只看某些字段的错误时，从 422 的 `fields` 与 `violations` 里按字段名取，见 [HTTP 教程的提前校验](guide/14-http-extras.md#提前校验) |
| HTTP/3（QUIC） | 不做 | 由入口代理（Caddy、nginx、云负载均衡）终止 HTTP/3，以 HTTP/1.1 或 HTTP/2 转给应用 |
| API 弃用响应头（RFC 9745 `Deprecation`、RFC 8594 `Sunset`） | 内置：组上写 `RouteGroup::deprecated(since)` 与可选的 `.sunset(at)`，组内路径上的响应（含方法不符的 405 与组内中间件拒绝的）带 `Deprecation: @<unix 秒>` 与 `Sunset: <HTTP-date>`，未匹配任何路由的 404 不带，只作用于这一组与其中嵌套的组，内层组的时刻优先，handler 自己写的同名头不覆盖；`sunset` 早于 `deprecated`、时刻在 1970 年之前或 9999 年之后、组里有 WebSocket 路由或没有路由都是启动错误 | 版本按组区分，见 [路由进阶的 API 弃用响应头](guide/21-routing.md#api-弃用响应头) |
| MCP server（laravel/mcp） | 不做 | 用 rmcp 的 Streamable HTTP 服务建 axum `Router`，经 `App::axum_router` 挂到同一端口，与业务路由共用 Security 与 Auth 层；可运行示例见 [mcp](../examples/mcp/README.md)，tool 用 `AppCtx::from_extensions` 取认证身份与业务 state |
| 迁移基线（Laravel `schema:dump`） | 不做 | 迁移链过长时，把已在全部环境执行过的迁移合并成一条基线迁移（内容取 `pg_dump --schema-only` 或 `mysqldump --no-data` 的输出），已有环境手工补登基线的迁移记录 |
| 编译期检查 SQL（sqlx `query!`） | 不做集成 | 应用直接依赖与 `Cargo.lock` 同版本的 `sqlx`，`ctx.db()?.get_postgres_connection_pool()`（MySQL、SQLite 同名方法）取连接池；构建环境连不上库时先 `cargo sqlx prepare` 生成 `.sqlx/`，构建时设 `SQLX_OFFLINE=true` |
| 客户端事件转发（Laravel Echo `whisper`） | 内置：`kxed::net::channels()` 的上行 `whisper` 帧转给同 topic 的其他连接，`KxedChannels` 用 `whisper(topic, event, data)` 发、`onWhisper(event, listener)` 收 | 缺省关闭，`App::allow_whisper(pattern)` 按 topic 模式打开；只对这条连接经 channels 订阅成功的 topic 生效；`data` 至多 4 KiB，每条连接每秒至多 10 帧、每个 topic 在本进程每秒至多 50 帧，超出回 `denied`，连接不断开；服务端不解读内容，要校验内容或落库的输入仍走自己的 WebSocket handler 或 HTTP，再 `ctx.broadcast(topic, event)`。帧格式见 5.2 节「频道规则」 |
| 命令单实例互斥（Laravel `Isolatable`） | 不做 `#[command(isolated)]` | 命令体写 `let Some(orders) = ctx.cache()?.run_exclusive(key, ttl, \|\| reconcile(ctx)).await? else { return Err(AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "already running").with_code("orders_reconcile_busy")); };`，工作结束（含出错、panic）后锁已释放，释放失败只写 warn，不改写工作的结果；另一个实例在跑时返回 503，命令以 69 退出，跑完释放后下一次运行立即取得到。`ttl` 取命令最长耗时，只在进程崩溃时兜底；取锁在 `SET NX` 结局未知时读回比对令牌，调用方不用处理 `Indeterminate`。要设 `cache.backend = "redis"`，进程内后端在各命令进程之间不互斥，命令进程里第一次在进程内后端上取锁时写一条 warn，完整写法见 [写一条命令](guide/09-commands.md#写一条命令) |
| SQLite 存储在线备份 | 不做内建命令 | 运行中的 SQLite 文件（缺省 Task 存储 `kxed-tasks.sqlite`）直接复制可能缺 WAL 里的写入，用 `sqlite3 tasks.sqlite ".backup /backup/tasks.sqlite"` 或 `VACUUM INTO '/backup/tasks.sqlite'` 得到一致快照 |
| Mock 数据库（SeaORM `MockDatabase`） | 不开 | 测试用 `seaorm-sqlite` 的 `sqlite::memory:` 加迁移；PostgreSQL、MySQL、TiDB 上每个测试一个独立库用 `testing` feature 的 `TestDatabase`；查询都走真实 SQL |
| Task 优先级防饿死（Oban Pro `DynamicPrioritizer`） | 不做动态提升。高优先级持续积压时，同一队列的低优先级 Task 可能一直领不到 | 要保证吞吐的低优先级 Task 放进独立的 `#[task(queue = "..")]` 队列，用 `tasks.queues.<name>.concurrency` 给它固定的并发 |
| 会话来源 IP 与 UA（Rails sessions 表） | 内置：`LoginOptions::ip` 与 `user_agent` 由登录入口传值（`ctx.client_ip()` 与请求的 `User-Agent`，后者至多 256 字节），写进认证记录，`AuthSessionInfo::ip`、`user_agent` 由 `sessions` 返回 | 见 [AUTH 签发与使用](AUTH.md#签发与使用)；这是个人信息，会话列表只给账户本人与运维 |
| 模型事件（Laravel Observer） | 不做。保存模型时框架不自动发事件 | 在 service 的写入处 `ctx.emit(..).within(&txn)`，事务提交后才投递；只需在同一连接上附带写一行、用不到 `AppCtx` 时，用 SeaORM 的 `ActiveModelBehavior::after_save`，它在 `ActiveModelTrait` 的 `insert`、`update`、`save` 与乐观锁更新时调用，Fly 的 SeaORM 数据服务不调用这些 hook |
| PostgreSQL `LISTEN`/`NOTIFY` | 不做集成 | kxed 进程之间的通知用 Event，需要可靠处理时写 `durable`；要收库外程序发出的 `NOTIFY` 时自写 Plugin，在 `start` 里用 sqlx 的 `PgListener` 连库并 `listen` 频道，后台循环在 `drain` 时退出，`sqlx` 取与 `Cargo.lock` 同版本 |
| 响应后执行（Laravel `defer`） | 内置：HTTP handler 里 `ctx.after_response(\|ctx\| async move { ..; Ok(()) })?` 登记的闭包在响应 body 写完（或客户端断开）之后于本进程按登记顺序执行；闭包收到的 `ctx` 沿用本请求的 request id、身份与客户端 IP，不随请求结束取消，期限是该任务开始执行的时刻加 `server.http.handler_timeout`；返回 `Err` 时写 warn 日志（带 status 与 code），panic 计入 handler panic；5xx 响应、handler 超时与 panic 时丢弃不执行，4xx 照常执行；每个请求至多 16 个，第 17 个返回 500 `http_after_response_exceeded`；不在 HTTP 请求里（Task、Cron、Event、WebSocket 连接）或响应已产生之后调用返回 500 `http_after_response_unsupported`；停机时计入 HTTP drain 等待，graceful 窗口到期与连接一起取消，停机错误把它们与连接分开计数（`cancelled M after_response task(s)`）；进程崩溃时丢失 | 要求不丢、要重试或要在别的进程执行时用 `ctx.submit(task).await?`，Task 在持久存储下进程退出也不丢，见 [响应进阶的响应后执行](guide/22-responses.md#响应后执行) |
| 快照测试（insta） | 不内置 | 测试直接依赖 `insta` 并打开它的 json 支持，`TestResponse::json_redacted(&["/id"])` 把每次不同的字段换成 `"[redacted]"` 后交给 `insta::assert_json_snapshot!` |
| 通用替身（Laravel `Mail::fake`、`Bus::fake`） | 不做。框架没有 Mail 与 Bus 抽象，出站 HTTP 另有 `HttpFake`，Task 提交、Event 发布与 broadcast、push 在 `TestApp` 里另有记录（`submissions`、`emitted`、`broadcasts`、`pushes`） | 外部依赖写成 trait，生产与测试分别 `App::provide` 真实实现与记录调用的替身（`Arc<dyn Mailer>`），handler 用 `ctx.require_state::<Arc<dyn Mailer>>()?` 取 |
| 拨动测试时钟触发延迟 Task 与 Cron（Laravel `travel`） | 不做。`TestClock` 只改进程内的应用时间，Task 存储在 SQL 里用同一个时间表达式判断到期与租约，跟随前移会让执行中记录的租约一起过期 | Cron 用 `app.tasks()?.trigger_cron(id)` 立即触发；延迟 Task 用 `app.perform(task)` 执行，执行时刻断言 `Submission::run_at`，见 [Task 的测试](guide/04-tasks.md#测试) |
| session 闪存（Laravel `session()->flash`） | 可选 feature 内置：`session` 的 `Session::flash(key, value)` 写入只保留到下一次请求结束的值，`Session::take_flash::<T>(key)` 读出即删；session layer 在请求结束时清掉上一次请求留下且本次未读的闪存，只有读写过 session 的请求才算一次；闪存计入 `session.max_record_bytes`，超限按 session 写入拒绝处理 | 重定向前 `session.flash("notice", "saved").await?`，目标页 `session.take_flash::<String>("notice").await?`，见 [Session README 的闪存与表单回显](../plugins/session/README.md#闪存与表单回显) |
| 表单校验错误与原输入回显（Laravel `withErrors`、`old()`） | 可选 feature 内置：`Session::flash_input(&input, &error)` 把表单原输入与 `AppErr` 的逐字段错误存为闪存，`Session::take_input::<T>()` 取回 `Option<FlashedInput<T>>`（字段 `input`、`errors`，`errors` 与 422 响应体的 `fields` 同形）；名字含 `password` 的字段不写进 session，`Session::flash_input_except(&input, &error, &["card_number"])` 另排除列出的字段。`Valid<Form<T>>` 的拒绝仍固定是 422 JSON，不带原输入 | 参数写 `Form<T>`，handler 里调用 garde 的 `validate()`，失败时经 `kxed::http::extract::validation_error`（facade feature `validate`）取逐条字段错误；当场渲染时和原输入一起交给模板并返回 422，先重定向再显示时 `session.flash_input(&input, &validation_error(&report)).await?`，见 [templates README 的表单校验失败后重渲染](../plugins/templates/README.md#表单校验失败后重渲染) |
| 开发期改代码自动重启 | 不做 | 用 bacon 或 watchexec 监听源码变化，变化后重新执行 `cargo run` |
| 按配置改队列（Laravel `Queue::route`） | 内置：配置 `tasks.routes.<声明名> = "<队列名>"` 把一个 Normal Task 改投到 `default` 或另一个 `#[task(queue = "..")]` 声明过的队列，覆盖声明上的 `queue`：本进程按改投后的队列领取、计并发与暂停，别名名下的旧记录随主声明一起改投；声明名不是本 binary 的 Normal `#[task]` 主名，或目标队列没有声明时，`config check` 与启动都以 `TaskServiceError::UndeclaredRoute` 失败。`tasks.routes.*` 是集群一致键 | 不做提交处 `.queue(..)`：同一份工作的不同调用要进不同队列时声明两个 Task 类型，`run` 调用同一个函数，见 [Task 的死信、优先级与队列](guide/04-tasks.md#死信优先级与队列) |
| Task 标签（Oban tags） | 不做 | 按业务维度查 Task 时，提交处把 `TaskHandle` 的 id 与业务键记进业务表；按声明看积压用 `backlog()` |
| WebSocket 出站按接收方改写（Phoenix `intercept`） | 内置：`ws.filter_outbound(\|topic, frame\| -> Option<WsFrame>)` 在 topic 广播写进这条连接之前同步执行 | `frame` 是带 `topic` 的 JSON 信封，返回 `Some` 写出（可改写成别的文本或二进制帧），`None` 丢弃且不计为送达；回调 panic 按丢弃处理并计 `kxed_topic_outbound_filter_panic_total`，同 topic 的其他连接照常收到原帧。N>1 时每个进程对本机连接执行，结论与单进程相同；presence channel 的成员帧与 `send*` 不经过它，见 5.2 节 |
| 加密配置文件（Rails credentials、Laravel `env:encrypt`） | 内置：`<config-dir>/credentials/<environment>.toml.enc` 是用 `KXED_CREDENTIALS_KEY` 以 AES-256-GCM 加密的配置 TOML，用途串带环境名；优先级在 TOML 文件之上、`.env` 与进程环境变量之下；密钥缺失、密钥不对、内容被改或文件属于别的环境时以 `ConfigError::Credentials` 拒绝启动，报错不带明文与密钥；`config show` 把它写出的键显示为 `<redacted>` | `credentials show` 解密输出，`credentials update` 从 stdin 读整份 TOML 加密替换，已有文件用当前密钥解不开时拒绝写入，换密钥带 `--rekey`，见 [加密配置文件](CONFIGURATION.md#加密配置文件)；密钥只经进程环境变量或部署平台的 secret 注入，不进仓库 |
| 向量检索（pgvector） | 不做。`search` 只做全文检索与聚合 | 向量列与相似度查询写 SeaORM 的原生 SQL，或用 Search 的只读原生 SQL |
| 多个具名对象存储（Laravel `Storage::disk`） | 可选 feature 内置：`object_store.disks.<name>.*` 配置具名 disk，与缺省存储同一组 `s3` 或 `local` 键，外加 `prefix` 与 `read_only`；`object_store.default` 让缺省存储改用某个 disk | handler 用 `ctx.object_store_of("archive")?` 取具名存储，`ctx.object_store()?` 取缺省存储；只读 disk 的写入返回 500 `object_store_write_forbidden`，见 [具名存储](../plugins/object-store/README.md#具名存储) |
| 缓存按标签批量失效（Laravel `Cache::tags`） | 内置：`Cache::tags(&["user:7"])` 返回 `TaggedCache`，有 `get`、`insert`、`insert_with_ttl`、`get_or_compute_json`；key 内嵌各标签的当前代次，`TaggedCache::invalidate()` 给每个标签换新代次，旧 key 按各自期限过期；memory 与 redis 结论一致，Redis 后端对所有进程立即生效 | 写法见 [`Cache` 句柄](../plugins/cache/README.md#cache-句柄)；不带标签的 key 与带标签的 key 互不可见 |
| 自定义 HTML 错误页（Laravel `resources/views/errors/404.blade.php`、Rails 的 public/500.html） | `templates` feature 内置：`TemplatesPlugin::with_error_pages("errors")` 在最外层的 `ErrorPages` stage 把 `Accept` 首选 `text/html` 的请求得到的非 HTML 4xx、5xx（含 handler 与 extractor 的 `AppErr`、405 与未匹配路由的 404，以及 Security、认证与授权中间件返回的 401、403、429 等，含 `security.max_body_bytes` 超限的 413 与限流计数后端不可用的 503）换成 `errors/<status>.html`，没有时用同目录的 `4xx.html` 或 `5xx.html`，状态码与其余响应头保留；模板只拿到 `status`、`code` 与 `request_id`，不拿 `AppErr` 的 message；模板缺失或渲染失败时发出原响应，每个状态码写一次 warn；经过它的错误响应都追加 `Vary: Accept`。只写 `*/*` 或要 JSON 的请求、handler 自己返回的 HTML 不受影响 | host 准入层直接给出的响应不经过它，原样发出：handler panic 的 500、handler 超时的 504、请求体超时的 408、`server.http.max_body_bytes` 超限的 413、过载、请求体预算耗尽与停机的 503，以及维护模式的 503 `maintenance`；要按业务数据定制的错误页由 handler 自己渲染并返回，见 [templates README 的错误页](../plugins/templates/README.md#错误页) |
| 资源路由（Laravel `Route::resource`、Rails `resources`） | 内置：`router.resource("posts", ResourceRoutes::new().index(h).create(h).store(h).show(h).edit(h).update(h).destroy(h))` 只登记给出的动作：GET `/posts`、GET `/posts/create`、POST `/posts`、GET `/posts/{id}`、GET `/posts/{id}/edit`、PUT 与 PATCH `/posts/{id}`、DELETE `/posts/{id}`，路由名是 `posts.index` 这样的 `<资源名>.<动作>`；资源名不是单个路径段（字母、数字、`_`、`-`）时是启动错误；在组里路径接组前缀，名字不带前缀；`./app routes` 逐条列出。不做嵌套资源与 shallow 路由 | 父资源下的路由用 `route` 逐条写，见 [路由进阶的资源路由](guide/21-routing.md#资源路由) |
| API resource 与 transformer、FormRequest（Laravel `JsonResource`、`FormRequest`） | 不做。没有响应转换层与带授权钩子的请求类型 | 响应形状由 serde 结构体决定，模型到响应写 `From<Model>`，字段用 `#[serde(skip)]`、`#[serde(rename = "..")]` 调整；请求校验用 `Valid<..>`，授权在 handler 开头写 `ctx.authorize(..)`，两者分开 |
| 多存储复制（Rails Active Storage mirror） | 可选 feature 内置：具名 disk 的 `object_store.disks.<name>.mirror_to = "<other>"` 让写入先落主存储再同步写到镜像 disk，读只走主存储；`mirror_policy = "fail"`（缺省）在镜像失败时返回 500 `object_store_mirror_failed`，`"warn"` 只写 warn，两者都计入 `kxed_object_store_mirror_failure_total{disk}`，镜像暂不可用时先在调用内重试 3 次，主存储不回滚，没有后台补写 | 镜像要自动补齐或跨区域时用存储服务自带的复制；见 [镜像](../plugins/object-store/README.md#镜像) |
| 浏览器端到端测试（Laravel Dusk） | `testing` feature 内置：`kxed::plugins::livecell::LiveBrowser` 对 `TestApp` 起好的应用启动 headless Chrome，`visit` 打开页面，按文字 `click`、按标签 `fill`，`assert_see`、`assert_dont_see`、`assert_path` 断言可见结果，每步轮询到就绪；只认文字与标签，不做 DOM 选择器；找不到 Chrome 时 panic，不跳过 | 需要 `livecell` 与本机 Chrome（`KXED_BROWSER_CHROME` 可指定路径），写法见 [Livecell 的浏览器测试驱动](LIVECELL.md#浏览器测试驱动)，示例是 [fly-tenant 的登录到列表用例](../examples/fly-tenant/src/tests/browser.rs)；不经浏览器的组件测试用 `LiveTest` |
| HTTP Basic 认证 | 不做。`auth` 不把 `Basic` 头当凭据 | 内部工具要 Basic 时在路由组上加 `kxed::axum::middleware::from_fn`，用常量时间比较（`subtle` crate）核对用户名与密码，不符时返回 401 并带 `WWW-Authenticate: Basic` |
| 单节点身份 | 不做。Fabric 只有组 PSK，支持 `fabric.psk_accept` 滚动轮换 | 理由见 [`SECURITY.md`](../SECURITY.md) 的 `fabric.psk` 安全属性 |
| 超过 32 个活进程 | 不支持。32 是 Fabric 活进程上限，全网状 session 与放置探针是 O(N²)；超过时 Resident 与显式内存 Cron 拒绝新激活，其余协议面照常服务（第 10.2 节） | N>32 没有验证证据，记 UNKNOWN，见 [扩容指南](SCALING.md#32-个活进程上限) |
| Windows | 不支持。产品 crate 有非 Unix 的编译分支，但没有构建与测试证据 | 在 Linux 上部署，macOS 用于开发 |

i18n 一行里数字、金额与日期的格式化，以及错误响应与校验文案的本地化：

- 数字、金额与日期按语言格式化由 `kxed-i18n` 用 ICU4X 的 CLDR 数据完成：`I18n::format_number`、`I18n::format_currency`、`I18n::format_date` 收协商出的 `Locale`（HTTP handler 取 `RequestLanguage::locale()`），Fluent 目录注册的 `NUMBER`（分组、`minimumFractionDigits`、`maximumFractionDigits`、`style: "currency"`、`type: "ordinal"`）与 `DATETIME`（`dateStyle`）按文案所属的语言输出，文案里直接写的数字参数同样按语言分组；ICU4X 没有数据的语言按 `en` 输出。不做时区换算与相对时间，日期按调用方给出的本地时刻显示。SDUI 的 `NumberColumn`、`NumberEntry` 与 `Stat` 调用 `viewer_locale()` 后按页面语言格式化。规则见 [kxed-i18n README](../plugins/i18n/catalog/README.md#数字金额与日期)。
- 错误响应按顶层 `error` code（`validation_failed`、`invalid_json` 等稳定机器码）在客户端或 handler 里映射成本地化文案，不按 message 原文翻译。
- 选入 `validate` 时 `Valid<..>` 的字段文案按同一协商逐语言依次查 Fluent key `validation-<rule>--<field>` 与 `validation-<rule>`（规则 code 的下划线换成连字符，例如 `validation-length-min`；字段路径的 `.` 换成 `-`、下标去掉，例如 `items[0].name` -> `items-name`），`$field` 与 `$other` 先查 `field-<field>` 显示名，约定见 [plugins/i18n 的校验文案](../plugins/i18n/README.md#校验文案)。

在线状态一行里的成员跟踪：`Ws::join_with(topic, meta)` 与 presence channel（第一段是 `presence` 的 topic，经 `kxed::net::channels()` 订阅，成员 `info` 由 `App::presence_info` 给出）把连接以 uid 和至多 512 字节的 JSON 元数据登记为成员，每进程至多 16384 条，每个进程持有全集群副本。`ctx.topic_presence(topic, limit)` 只读本机副本、按 uid 去重。uid 在 topic 的第一条连接登记时产生加入，最后一条撤销或所在进程离开 membership 时产生离开，语义见 [`capabilities/presence/README.md`](../capabilities/presence/README.md#成员跟踪)，同步与崩溃语义见第 8 节。

在线状态一行里的 `online_count_local`：每次调用逐个分片加锁遍历本进程全部连接，与 bind、unbind 和推送争同一组分片锁；每个请求都要显示的人数用 `online_count`（只读各 live 成员的计数）或自行缓存。

下列事项也不在当前范围：

- crates.io 发布与版本 tag：应用按 [README 快速开始](../README.md#快速开始) 用 git 依赖加补丁表。
- CI 托管：仓库不带 GitHub Actions workflow 与 dependabot 配置，门禁与定时验证由本地 `cargo xtask gate` 与 `cargo xtask verify-all` 执行，见 [CONTRIBUTING](../CONTRIBUTING.md)。
- 文档以简体中文为主，API、命令与术语保持英文；README、上手教程与运行模型另有[英文版](en/README.md)。
- AWS 上的扩容倍率与 2 小时 soak（S21）复测不在当前 revision 的验收里，结论见 [验收记录](verification/README.md)。
- 框架开销相对裸 axum 的差距不作为缺陷修改，取舍见 [BENCH 第 3.11 节](BENCH.md#311-框架固定开销)。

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

semver 承诺只覆盖逐项命名的公开 API。以下两类不受 semver 约束，可能在任何版本中增删或改变：

- glob 再导出带进来的名字：`kxed::plugin` 对 `kxed_core::plugin::*`（另从 `kxed_core::command` 再导出 `RouteInfo`、`RouteKind`、`StatSections`，从 `kxed_core` 再导出 `ManagementRoutes`）、`kxed::testing` 对 `kxed_core::testing::*`、`kxed::tokio` 对 `::tokio::*`。这些名字的稳定性跟随源 crate，依赖它们的应用应直接依赖源 crate 并按其版本约束。
- `#[doc(hidden)]` 项：`kxed::__private` 与宏展开引用的其他入口。名字公开只是因为宏展开在应用 crate 里，应用代码不得直接调用。

启动 App 的进程入口写 `#[kxed::main]`：

```rust,no_run
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/", get(|| async { "hello\n" }));
        })
        .run()
        .await
}
```

`#[kxed::main]` 自建多线程 Tokio runtime 运行 `async fn main`，`run()` 返回后 runtime 至多再等 2 秒阻塞任务，卡住的 `spawn_blocking` 不会让进程挂住（第 13 节）。不启动 App 的进程（工具、测试）写 `#[kxed::tokio::main]` 或 `#[kxed::tokio::test]`：`kxed::tokio` 原样再导出 tokio，其中 `main` 与 `test` 换成自动补 `crate = "kxed::tokio"` 的包装，应用不必自己依赖 tokio。`kxed::Result<T>` 用于 binary 入口，不进入 prelude，避免覆盖普通 `Result<T, E>`。

### 命令行分发与输出

`#[kxed::main]` 只接受 `async fn main() -> kxed::Result<()>`，并记下命令行。`run()` 与 `supervise()` 据此分发：没有参数、只有全局选项或第一个参数是 `serve` 时启动服务；否则按命令树（clap builder，内建命令加上 inventory 里本 App 可见的 `#[derive(Command)]`）解析并执行一条命令，`supervise()` 此时成功返回 `None`、失败返回 `kxed::app::Exit`。不经 `#[kxed::main]` 的进程（测试里直接调 `run()`）不分发命令：命令行首词不是本 App 的命令时启动服务，是命令时不启动服务，在 stderr 说明要写 `#[kxed::main]` 并以 64 退出；测试里执行命令用 `testing` feature 的 `App::call(argv)`，得到退出码、stdout 与 stderr。

全局选项是 `--json`（结果输出一份 JSON 文档，出错时 stderr 写 `{"error":{"code","message","exit"}}`）、`--color <auto|always|never>`、`--env <name>`（等于 `ConfigLoader::environment`）、`-v`/`-vv`（日志提到 info、debug，对 `serve` 同样生效并盖过 `RUST_LOG`）与 `-h`、`-V`。`--json` 与显式的 `--color` 只作用于命令结果，用在 `serve`（含不带命令词的启动）上以 64 退出。

输出的分工与形状：

- stdout 只放结果，日志与错误写 stderr；命令进程的日志缺省 `warn`，设了 `RUST_LOG` 时以它为准。
- 表格无边框，列间两个空格；JSON 里表格是对象数组，时间列写 `*_ms`（Unix 毫秒），分页结果是 `{items, next}`。只有一个结果的命令也输出键值对象，例如 `task cancel` 是 `{id, cancelled, status}`（`--foreign-format` 时是取消条数 `{cancelled}`，`--all` 时是 `{cancelled, more}`）、`cron run` 是 `{schedule, task_id}`、`task dead purge` 是 `{purged, more}`。
- 全部文本输出里的控制字符（换行与制表符除外）与 Unicode 双向控制符换成 U+FFFD，远端节点与存储返回的文本因此不能向终端注入转义序列或翻转显示方向；表格与键值结果的单元格连换行与制表符也换成 U+FFFD，一个值伪造不出另一行或另一列。
- `Output::Value` 在文本模式下同样清理：键与字符串值里的控制字符与双向控制符换成 U+FFFD；`--json` 的文档不清理，由 JSON 的转义保证不含裸控制字符。
- 框架自己的帮助、提示与错误都是英文；应用命令的帮助取自它的 rustdoc 或 `about`、`help` 属性，语言由应用决定。

破坏性命令（`task cancel`、`task dead purge`、`notify dead purge`、`down`、`migrate down`、`migrate reset`、`migrate refresh`、`migrate fresh`、`db seed`、`db rekey`、`feature reset`、`search outbox purge`、`auth session revoke`、`auth user password`、`auth user disable`、`auth user delete`、`auth totp reset`、`fly user password`、`fly user disable`、`fly user delete`、`fly member remove`、`fly totp import`、`fly totp reset`）在终端上确认一次，提示带环境名与完整命令行（`Run "task dead purge --all" in environment "production"? [y/N] (input is not shown)`），实现了 `Command::target` 的命令另在命令行之后写出解析到的目标（`fly user` 与 `auth user` 的破坏性命令写账户 id 与库里存的用户名，如 `Run "fly user delete Alice" (user 2 "alice") in environment ..`），等待回答时终端不回显，提示之前预先键入的输入被丢弃，答否时输出 `Cancelled.` 并以 1 退出；非终端必须带 `--force`，否则以 64 退出。

`fly user password` 与 `auth user password` 在终端上先确认再不回显地提示新密码，没有终端时新密码从 stdin 读并要带 `--force`；`fly totp import` 的密钥同样从 stdin 读。括号里的清单由 `docs-check` 按 `#[command(destructive)]` 标记逐条核对，全部命令见 [运维命令教程的命令表](guide/09-commands.md#内建命令)。

`task dead retry` 的结果列固定为 `old_id`、`new_id`、`error`：有任何一条没能重投时，已重投的行照常输出，没能重投的行 `new_id` 为空并带 `error`，命令以 1 退出（`Output::failed`）；`--json` 是 `{items, next}`，`--all` 一次至多处理 10000 条，没处理完时带 `next`，由 `--all --after <next>` 续接。

`Output::interrupted(error)` 用于做到一半被错误打断的命令：已完成的部分照常写到 stdout，再把 `error` 写到 stderr 并按它给退出码（503 为 69），`task dead retry`、`task dead purge`、`search dead retry`、`notify dead retry` 与 `notify dead purge` 被存储错误打断时走这条路径。`Output`、`Cell`、`CommandTier`、`ArgKind`、`RouteKind` 是 `#[non_exhaustive]`。

分页命令共用一组约定，常量与辅助函数在 `kxed::command`（`PAGE_LIMIT`、`MAX_PAGE_LIMIT`、`MAX_RUN_ROWS`、`page_of`、`empty_page`、`assert_page_limits`）：

- `--limit` 缺省 64、上限 256。
- `--all` 与批量重放一次运行至多 10000 行。
- `next` 只在确有下一页时给出，把它传给 `--after`。
- 带 `--after` 读到的空页写 `No more <things>.`，从头读到的空表写 `No <things>.`。

命令需要的登记缺失时以 422 拒绝并以 1 退出，每种缺失有稳定 code：`migrate` 各命令没有登记 Migrator 是 `migration_not_registered`，`db seed` 与 `--seed` 没有登记 seeder 是 `seeder_not_registered`、`--class` 的名字不存在是 `seeder_not_found`，`search` 命令缺 `with_sync` 是 `search_sync_not_registered`，`auth` 命令缺 `AuthPlugin` 发布的 guard 表是 `auth_guards_not_registered`、所选 guard 已声明但没有 AuthStore 是 `auth_store_not_registered`，`auth user` 与 `auth totp` 缺 `with_accounts()` 的账户表是 `auth_accounts_not_registered`，`session stat` 缺 `SessionPlugin` 的存储是 `session_store_not_registered`，`fly` 命令缺 `FlyAccounts` 是 `fly_accounts_not_registered`。名字写错不属于缺登记：`task`、`cron`、`search` 的名字过滤条件与 `auth session list/revoke/prune --guard` 写了没声明的名字时以 64 退出并列出可选名字。

`stat --remote` 的 `--json` 固定为 `{nodes: [{node, stat, error}], total}`，形状不随节点数变化：取到快照的节点 `error` 为 null、`stat` 是完整的 `/stat` 文档，取不到的相反；`total` 含 `node_count`、`reachable`、求和的 `http_in_flight`、`connections_in_flight`、`online_local`、`resident_instances`、`resident_mailbox_depth`、`task_queue_depth`，以及各节点取值去重后的数组 `versions`、`online_cluster`、`fabric_live_nodes`（多于一个值即集群视图不一致）。节点快照里与 gauge 读同一个值的计数与上限字段用该 gauge 的名词，如 `connections.in_flight` 对应 `kxed_connection_in_flight`，`resident.instances`、`resident.instance_limit` 对应 `kxed_resident_instances`、`kxed_resident_instance_limit`，`resident.placement.quorum_agreeing_members`、`quorum_size` 对应 `kxed_placement_quorum_agreeing_members`、`kxed_placement_quorum_size`。文本模式每节点一行，多于一个节点时末行 TOTAL，取不到的节点在 NODE 之后写 `ERROR: <原因>`。

### 命令的两档与退出码

命令分两档：

- 离线档只读编进 binary 的声明与配置，不启动 plugin、不绑端口、不连外部服务：`about`、`routes`、`config check`、`config show`、`credentials show`、`credentials update`、`event list`、`resident list`、`help`，以及 `stat --remote`。
- 启动档按[第 2.1 节](#21-命令进程)的改写启动全部 plugin，再执行命令体。收到 SIGINT 或 SIGTERM 时停机并以 130 退出；启动期收到信号时回滚并以 130 退出，命令体不执行；停机卡住时第二个信号以 1 强制结束；命令体成功而停机失败时先输出结果再以 1 退出。

命令的可见性与冲突：

- owner 是 plugin `P` 的命令（`#[command(owners = [P])]`，可列多个 owner，任一满足即可）只在 `P` 已注册、按类型声明或被内嵌时出现，与 section 认领用同一份 plugin 清单；某个组下没有可见命令时整组不出现。
- 执行一条编进 binary、但 owner 没注册的命令时，用法错误之后另有一行 `note: "migrate up" belongs to SeaOrmPlugin, which this app does not register`。
- 组在 `--help` 里的说明由 `kxed::command_group!("orders", "..")` 登记，官方组的说明在各自的 crate 里。
- 两条命令路径相同，或一条路径既是命令又是组，属于命令冲突：分发以 70 结束并列出两边的来源，`config check` 把每条冲突列为一条 `error:`。

| 退出码 | 含义 |
|---|---|
| 0 | 成功，含 `--help` 与 `--version` |
| 1 | 命令体返回的其他 `AppErr`；`Output::failed` 的部分失败结果；确认提示上答否；命令体成功而停机收尾失败（结果已写到 stdout，stderr 的错误以 `command "<name>" completed` 开头）；停机卡住时的第二个信号 |
| 64 | 未知命令（带近似名建议）、`usage_error` 与参数解析错误（含 `#[arg(range = ..)]` 之外的取值、不存在的 Task 名与 namespace、写错的死信 `--name`、缺少 `required_unless` 的二选一必填参数）、非终端缺 `--force` |
| 69 | 存储或远程节点不可用：503 或 `NotExecuted` 一类的 `AppErr`，`stat --remote` 有节点连不上，命令进程没有与服务进程共享的 Task 存储（code `task_shared_storage_required`） |
| 70 | 命令冲突、命令体 panic |
| 78 | 配置加载或校验失败：`config check` 的 FAIL，命令体里 `?` 带出的 `ConfigError`，以及 `serve` 与启动档命令在启动时遇到的配置类错误（plugin 的 `build` 阶段、依赖图、登记、暴露检查，以及框架在 build 之前给出的 `check_config` 与进程内实现面的结论） |
| 130 | 启动期或执行中收到 SIGINT 或 SIGTERM，已回滚或停机；启动期收到时命令体不执行 |

退出码按错误的类别判定：只有 `usage_error` 与框架自己的错误带类别，业务错误自取的 code 文本不影响退出码，命令进程不保留任何 code 字符串。命令体里 `AppErr::internal(..)` 与 `?` 带出的 `String`、`io::Error`、`ConfigError` 的原文显示在 `error:` 行与 `--json` 的 message 里，不进 HTTP 响应体。

`--json` 错误的 `code` 取 `AppErr` 自带的 code；框架自己的错误按类别给出：用法错误 `usage`，配置错误 `config`，命令冲突 `command_conflict`，命令体 panic `panic`，收到停机信号 `interrupted`，确认提示上答否 `cancelled`，没有 code 的 69 类错误 `unavailable`，其余 `error`。

`Command` 除 `run` 外有缺省不校验的 `async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr>`，在 `run` 之前执行，目标是否存在这类只读校验写在这里；另有缺省返回 `None` 的 `async fn target(&mut self, ctx: &AppCtx) -> Result<Option<String>, AppErr>`，返回的文字在确认提示里写在命令行之后，例如按用户名解析到的账户 id 与库里存的用户名；解析结果写回参数字段，`run` 按它执行，提示停留期间同名目标换了一行也不会改错。破坏性命令的顺序是：参数解析，启动 plugin，`check`，`target`，确认提示，`run`；`target` 只在要提示时执行，带 `--force` 时跳过；答否时什么都没有改。没有终端又缺 `--force` 时在启动 plugin 之前以 64 结束，`check` 不执行。官方的破坏性命令把确认之前能判定的错误放在 `check` 里：`task dead purge` 的 `--name`、`auth session revoke` 的 guard、`migrate down` 的迁移器与共享库。`Command` 要求 `Send + Sync`。

`routes --json` 是 `{items, unlisted_plugins, unexpanded_mounts}`：`items` 是路由行（plugin 经 `Plugin::routes` 给出的行是 `#[non_exhaustive]` 的 `RouteInfo`，用 `RouteInfo::http`、`ws`、`mount` 或 `grpc` 构造），行的 `name` 是 `MethodRoute::name` 登记的路由名，没有名字时为 null，`kxed::grpc::GrpcRoutes` 挂入的 service 各占一行 kind 为 `grpc` 的 `/<package.Service>/*`；`unlisted_plugins` 是只按类型声明、没有实例（`App::plugins_with` 构造）因而给不出路由的 plugin 类型名，`unexpanded_mounts` 是 kind 为 `mount` 的行的路径（axum Router 或静态目录，其下路由不展开；`*` 来自 `map_axum`、`merge_axum`、`fallback` 或 `App::axum_router`），文本模式把两者各写成表后的一行 note。`--path <prefix>` 保留路径以它开头的行，以及可能包含它的 mount 行（mount 路径是它的前缀，或为 `*`）。`about` 的 `ws` 只在 WebSocket 单独绑定时是地址，否则为 null。

`about` 的 `task_storage` 是 Task 存储的 scheme，应用经 `App::task_store` 注入时是 `custom`，存储不会打开时是 `not opened`。本机 `stat` 有一段读取失败时，文本模式在 stderr 写 `note:` 行，`--json` 的文档带 `errors` 数组（没有失败时为空数组）。

### 公开名字与 prelude

每个公开名字只有一条规范路径，另外最多出现在 prelude 里。根路径 `kxed::` 只有下面这些名字：

| 类别 | 名字 |
|---|---|
| 类型 | `App`、`AppCtx`、`AppErr`、`Result`、`CallFailure`（trait 与 derive 同名） |
| 宏 | `main`、`dispatch`、`task`、`event`、`on`、`resident`、`handles`、`command_group`、`username_or_id_command` |
| 依赖 crate | `axum`、`bytes`、`metrics`、`serde`、`serde_json`、`tower_http`、`tracing`；打开 `validate` feature 时另有 `garde` |

其余名字按主题放在模块里：

| 模块 | 内容 |
|---|---|
| `kxed::app` | `Running`、`Supervised`、`PluginSet`、`AddrFile`、`AppCtxAccess`、命令失败的 `Exit` |
| `kxed::command` | `Cell`、`Command`（trait 与 derive）、`CommandArg`、`CommandProcess`、`IntoRow`、`Output`、`Record`、`Table`、`usage_error`、`USAGE_CODE`，分页列表命令的 `PAGE_LIMIT`、`MAX_PAGE_LIMIT`、`MAX_RUN_ROWS`、`assert_page_limits`、`page_of`、`empty_page`，读密码与密钥的 `prompt_password`、`prompt_secret`（终端上不回显，管道下读 stdin 第一行）；登记组说明的宏 `kxed::command_group!` 与声明「用户名或 `--id`」参数组的 `kxed::username_or_id_command!` 在根路径 |
| `kxed::config` | `ConfigLoader`、`ConfigRepository`、`ConfigSection`（trait 与 derive）、`ConfigError`、`ConfigSources`、`EnvironmentOrigin`、`Secret`、`SecretString`、`ExposeSecret`、`config_schema_error`、预检报告 `ConfigReport`、`DeclaredName`、`NameKind` |
| `kxed::http` | `Router`、`RouteGroup`、`MethodRoute`、`IntoMethodRoute`、资源路由的动作表 `ResourceRoutes` 与 `get`、`post`、`put`、`patch`、`delete`、`head`、`options`、`any`、`on`、`MethodFilter`、`StatusCode`、`RequestContext`、`HttpDrainSignal`，按来源计数的聚合函数 `source_prefix`，浏览器导航判定 `accepts_html` 与站内回跳地址校验 `local_return_path`（上限 `MAX_RETURN_PATH_BYTES`），列表响应 `Collection`、`PageMeta`、`PageLinks`、`Cursor`，带弱 ETag 的 JSON 响应 `Etagged`，只出现在类型里的作用域标记 `Grouped` 与 `TopLevel`，子模块 `sse` 与 `extract`（`Json`、`Path`、`Query`、`Form`、`PageQuery`、`CursorQuery`、`ClientIp`、`IdempotencyKeyHeader`、`Accepts`，feature 下的 `Multipart`、`MultipartError`、`FileRule`、`FormPart`、`FilePart`、`Valid`、`ValidationRejection`、`FieldViolation`、`validation_error`） |
| `kxed::net` | `Ws`、`WsExt`、`WsFrame`、`WsRoutes`、`ConnectionSink`、`channels`、`channels_script`、`ChannelCtx`、`ChannelParams`、`CloseReason`、`ConnectionId`、`Tcp`、`TcpService`、`Udp`、`UdpService`、`Uid`，子模块 `codec`（tokio-util 的 `Decoder`、`Encoder`、`LengthDelimitedCodec`、`LinesCodec`、`BytesCodec`、`AnyDelimiterCodec`） |
| `kxed::identity` | `Identity`、`IdentitySet`、`Guard`、`GuardName`、`Authenticated`，写进 Task 与 Resident payload 的发起人身份 `TaskIdentity`（`identity.for_task()` 返回），错误 `IdentityError`、`IdentitySetError`、`GuardNameError` |
| `kxed::error` | `FailureClass`、`CallRetry`、`Retried`、`Reject`、`call_failure_error_of`、`AfterSideEffect`、`SideEffectFailure` |
| `kxed::dispatch` | `DispatchError` |
| `kxed::presence` | `AppCtxPush`、`AppCtxPresence`、`Broadcast`、`PushError`、`BroadcastError`、`TopicMembers`、`TopicMembersError`，服务端订阅 topic 的 `TopicSubscription`（`ctx.subscribe_topic(..)` 的返回值）与其消息 `TopicMessage`，成员跟踪的 `TopicPresence`（`ctx.topic_presence(..)` 的返回值）与其成员 `PresenceMember` |
| `kxed::event` | `AppCtxEvent`、`Event`、`Emit`、`EmitError`；capability 层的 `EventService` 不经 facade 导出，自定义 assembly 直接依赖 `kxed-event` |
| `kxed::resident` | 声明与上下文（`Resident`、`ResidentCtx`、`Handles`、`DeclaredResident`、`DeactivateReason`、`OwnershipToken`）、调用（`AppCtxResidents`、`ResidentRef`、`ResidentId`、`ResidentCallFuture`、`ResidentNotifyFuture`）、服务与观测（`ResidentService`、`PlacementWatch`、`PlacementMetricsSnapshot`、`ResidentMetricsSnapshot`）、错误（`ResidentCallError`、`ResidentError`、`ResidentIdError`） |
| `kxed::task` | 上下文与声明（`TaskCtx`、`MapCtx`、`ReduceCtx`、`NormalTask`、`MapTask`、`MapReduceTask`、`TaskSpec`、`TaskMode`、`TaskOrigin`、`ChildKey`、`ChildOutcomeOf`、`MapChildOutcome`、`MapReport`）、中间件（`TaskMiddleware`、`TaskNext`、`TaskFuture`）、提交（`AppCtxTasks`、`Submit`、`RetryPolicy`、`IdempotencyKey`、`TaskPriority`、`TaskAffinity`、`CancellationToken`、`AtTrigger`、`AfterTrigger`、`InstanceTrigger`）、句柄与服务（`TaskHandle`、`TaskId`、`IntoTaskId`、`TaskStatus`、`TaskOutcome`、`TaskResult`、`TaskFailure`、`TaskInfo`、`TaskBacklog`、`TaskService`、`CancelOutcome`、`PendingCancelReport`、`RetentionWarnings`）、死信（`DeadLetter`、`DeadLetterFailure`、`DeadLetterPage`、`DeadLetterQuery`、`DeadLetterCursor`、`DeadLetterReplay`、`DeadCensus`）、队列控制、互斥、唯一键与限额（`QueueState`、`Exclusive`、`ExclusivePolicy`、`Unique`、`UniquePolicy`、`TaskRate`）、批次进度（`BatchProgress`）、Cron（`CronSchedule`、`IntoCronSchedule`、`CronHandle`、`CronScheduleId`、`IntoCronScheduleId`、`CronScheduleInfo`、`CronSchedulePage`、`CronScheduleRow`、`CronMisfire`、`CronOverlap`、`CronOccurrence`、`CronOccurrenceId`、`CronOccurrenceCursor`、`CronCancelOutcome`）、错误（`TaskSubmitError`、`TaskOutputError`、`TaskLookupError`、`TaskControlError`、`TaskStatusError`、`TaskKeyError`、`TaskOptionsError`、`ResultReadError`、`MapEmitError`、`QueueControlError`、`TriggerError`、`ParseTaskIdError`、`ParseDeadLetterCursorError`、`CronScheduleError`、`CronControlError`、`CronLookupError`、`CronReadError`、`CronReconcileError`、`CronTriggerError`、`ParseCronScheduleIdError`、`ParseCronOccurrenceIdError`），子模块 `storage` |
| `kxed::maintenance` | 维护模式：`Maintenance`、`MaintenanceError`、`MaintenanceSnapshot`，读写经 `ctx.tasks()?` 的 `maintenance()` 与 `set_maintenance(..)`，见第 7.11 节 |
| `kxed::limits` | 框架的上限、下限与缺省常量 |
| `kxed::grpc`（feature） | `GrpcRoutes`、`ctx`、`status` |
| `kxed::crypto` | `Crypto`、`CryptoError`、`Signer`、`SignatureError`、`AppKey`、`AppConfig`、`AppCtxCrypto`、`Cookies`、`Cookie`、`SameSite`、`CookieLayer`、`require_signature`、`VerifiedWebhook`、`Webhook`、`WebhookScheme`、`WebhookSecretError`、`WebhookConfigError`、`WebhookSource`、`WebhooksConfig`、`WEBHOOK_TOLERANCE` 等，见[加密与签名](#加密与签名) |
| `kxed::tenant` | `CurrentTenant`、`tenant_route`、`TenantId`、`TenantSource`、`TenantRoute`、`TenantRouteService` 与错误码常量 `TENANT_MISMATCH`、`TENANT_REQUIRED`；开任一 `seaorm-*` feature 时是 SeaORM plugin 的 `tenant` 模块，另有 `TenantScoped`、`insert_in`、`update_in`、`update_many_in`、`delete_in` 与写入 builder 的返回类型 `TenantInsert`、`TenantInsertMany`、`TenantUpdateMany`，同名属性宏 `#[kxed::tenant]` 声明租户列 |
| `kxed::lock_version`（任一 `seaorm-*` feature） | SeaORM plugin 的 `lock_version` 模块：`LockVersion`、`update_checked`、`VERSION_CONFLICT`，同名属性宏 `#[kxed::lock_version]` 声明版本列；乐观锁一律写这条根路径，`kxed::plugins::seaorm::lock_version` 是同一个模块 |
| `kxed::report` | `ErrorReporter`、`ErrorEvent`、`ErrorOrigin` 与上报设置不合法时的 `ReportingError`；reporter 只经 `App::report_errors` 注册，见 [错误上报合同](../crates/core/src/report/README.md) |
| 其他 | `logging`、`plugin`、`plugins`、`access`、`audit`、`tokio`，`testing`（feature） |
| `kxed::plugins::auth`（feature） | Plugin 与配置（`AuthPlugin`、`AuthConfig`、`AuthGuard`、`AuthGuardConfig`、`AuthGuards`、`GuardPathConfig`、`StatefulAuthConfig`、`PasswordConfig`、`JwtConfig`、`JwtKeyConfig`、`JwtKeyMaterial`、`JwtAlgorithm`、`IdentityClaimConfig`、`AnonymousPaths`、`AnonymousRule`、`AuthPolicy`、`LoginPolicy`、`AuthCapability`、`LoginPageRegistration`、`AuthMetrics`、`AuthAudit`、`AuthKind`、`AuthOutcome`、`AuthStoreOrigin`、`UnavailableCause`）、签发与会话（`AppCtxAuth`、`AuthSessions`、`AuthPrincipal`、`AuthSessionInfo`、`AuthSessionValidator`、`IssuedToken`、`LoginOptions`、`RevokeScope`、`TokenScope`、`StoredAuthSession`）、登录页（`login_url`、回跳地址校验 `return_path`；`auth-session` feature 下 `AuthSessions` 另有 `take_intended`）、存储（`AuthStore`、`SharedAuthStore`、`MemoryAuthStore`，SQL feature 下的 `SqlAuthStore` 与 `sea_orm`）、账户表（SQL feature 下的 `SeaOrmAccounts`、`TotpRekey`、`users`、`user_recovery_codes`、`MIN_PASSWORD_CHARS`、`LOGIN_QUOTA`、`ACCOUNT_LOGIN_QUOTA`、`SOURCE_QUOTA`，经 `ctx.accounts()?` 取）、密码（`PasswordVerifier`、`PasswordCheck`、`PasswordVerifyError`、`argon2`）、确认密码（`RecentAuth`、`require_recent_auth`、`RequireRecentAuth`、`RequireRecentAuthService`、`RECENT_AUTH_HEADER`、`RECENT_AUTH_SESSION_KEY`、`RECENT_AUTH_LIFETIME`、`PASSWORD_CONFIRMATION_QUOTA`）、TOTP 管理（`TotpSetup`、`TotpAccounts`、`TotpEnrollment`、`TOTP_SETUP_LIFETIME`、`RECOVERY_CODE_COUNT`）、两步登录（`LoginStep`、`TwoFactorLogin`、`PendingLogin`、`TwoFactorAccounts`、`StoredTotp`、`TotpSecret`、`TotpError`、`LOGIN_CHALLENGE_LIFETIME`、`TWO_FACTOR_QUOTA`、`TOTP_STEP_SECONDS`、`recovery_codes`、`hash_recovery_code`、`matches_recovery_code`）、认证事件（`AuthObserver`、`AuthEvent`）、`AuthError`、`jsonwebtoken`、`install_crypto_provider` |
| `kxed::plugins::authz`（feature） | `AuthorizationPlugin`、`AuthorizationConfig`、`AuthorizationCapability`、`AppCtxAuthorization`、`AuthorizationService`、`AuthorizationOutcome`、`AuthorizationMetrics`、`AuthorizationError`，策略（`PolicyRule`、`PolicyAction`、`PolicyEffect`、`PolicyPrincipal`、`GroupingRule`、`ObjectMatch`） |
| `kxed::plugins::cache`（feature） | `CachePlugin`、`CacheConfig`、`CacheRedisConfig`、`CacheBackendKind`、`CacheCapability`、`AppCtxCache`、`Cache`、`CacheKey`、`CacheValue`、`CacheScope`、`CacheLocality`、`CacheLock`、`CacheUsage`、`CacheError`、`MAX_KEY_BYTES`、`MAX_TTL`、`WEBHOOK_PROCESSING_TTL` |
| `kxed::plugins::features`（feature） | `FeaturesPlugin`、`FeaturesConfig`、`FeatureRollout`、`AppCtxFeatures`、`Features`、`FeaturesError`，路由 layer（`require_feature`、`RequireFeature`、`RequireFeatureService`），覆盖表名 `FEATURES_TABLE`，上限 `MAX_FEATURE_NAME_BYTES`、`MAX_SCOPE_BYTES`、`MAX_OVERRIDES` |
| `kxed::plugins::http_client`（feature） | `HttpClientPlugin`、`HttpClientConfig`、`HttpClientCapability`、`AppCtxHttp`、`HttpClient`、`HttpRequest`、`HttpResponse`、`Method`、`HttpClientError`、`MAX_RESPONSE_BYTES`，另有 `testing` feature 下的 `HttpFake`、`FakeResponse`、`RecordedRequest` |
| `kxed::plugins::i18n`（feature） | `I18nPlugin`、`I18nConfig`、`I18nCapability`、`AppCtxI18n`、`I18n`、`DateLength`、`Catalog`、`CatalogBuilder`、`Locale`、`LocaleInputs`、`LocaleCookie`、`RequestLanguage`、`LanguageSetup`、`Language`、`PageLanguage`、`MessageArg`、`I18nError`、`check_setup`、`load_dir`、`negotiate`、`cookie_locale`、`locale_set_cookie`、`render_metrics`、`LOCALE_COOKIE`、`LOCALE_COOKIE_MAX_AGE`、`MAX_ACCEPT_LANGUAGE_BYTES`、`MAX_LOCALE_BYTES` |
| `kxed::plugins::livecell`（feature） | 运行时与 Plugin（`LivecellPlugin`、`LivecellConfig`、`LivecellRuntime`、`LivecellLimits`、`LivecellMetricsSnapshot`、`LivecellAppCtx`、`AppCtxLivecell`、`Livecell`、`RecoveryConfig`、`ForwardConfig`、`LivecellSwitchMode`、`LivecellCookieConfig`、`runtime_metrics`、`idle_metrics`、`PROTOCOL_VERSION`）、组件（`LiveComponent`、`ComponentBox`、`ComponentCall`、`ComponentEvent`、`ComponentFuture`、`ComponentOperation`、`ComponentUpdate`、`MountCtx`、`MountReason`、`MountError`、`MountedPage`、`EventCtx`、`QueryCtx`、`RenderCtx`、`RenderOperation`、`Effect`、`StreamAt`、`Dispatch`、`LiveTest`，另有 `testing` feature 下的 `LiveBrowser`）、页面与 HTML（`Document`、`DocumentError`、`Layout`、`PageChrome`、`HeadTag`、`Html`、`Text`、`Slot`、`elements`、`html`、`ConnectedPage`、`ConnectOutcome`、`PageAddressing`、`LocalAddressing`、`AddressError`、`PageCallError`、`ClientKind`、`ClientMessage`、`ServerMessage`、`NoticeCopy`）、资产（`Assets`、`AssetConfig`、`AssetSource`、`AssetDescriptor`、`AssetDescriptorSource`、`AssetDirError`、`AssetOverrideReport`、`AssetPublishReport`、`Script`、`ScriptOrder`、`Style`、`script`、`style`、`ALPINE_VERSION`、`ASSET_VERSION`、`REQUIRED_CSP`、`STYLE_CSS`、`THEME_ATTRIBUTE`、`THEME_STORAGE_KEY`）、访问者与多语言（`Viewer`、`ViewerProfile`、`ViewerTenant`、`AuthorizeReason`、`Catalog`、`Locale`、`LocaleInputs`、`MessageArg`、`PageLanguage`、`Language`、`RequestLanguage`、`RequestViewer`、`I18nError`、`negotiate`、`LOCALE_COOKIE`）、topic 与多进程（`TopicAuthorizer`、`TopicMessage`、`LivecellForward`、`LivecellInbound`、`InboxFuture`、`mesh`、`store`、`MAX_TOPIC_MESSAGE_BYTES`）、上传（`UploadHandler`、`UploadRequest`、`UploadCredentials`、`UploadLocality`、`UploadTokenKey`、`UploadedFile`，另有 `livecell-object-store` feature 下的 `ObjectStoreUploads`、`ObjectStoreUploadConfig`）、通知（`NotificationRecord`、`NotificationRenderer`、`LiveNotice`）、错误（`LiveError`、`LiveErrorKind`、`LiveResult`、`LiveResultExt`、`RuntimeError`、`CommandError`、`into_live_error`、`runtime_error_of`）、字段动作常量（`FIELD_ADD`、`FIELD_APPEND`、`FIELD_DATE`、`FIELD_DUPLICATE`、`FIELD_LOAD_MORE`、`FIELD_NEXT`、`FIELD_PREV`、`FIELD_REMOVE`、`FIELD_REORDER`、`FIELD_SELECT`、`FIELD_TOGGLE`）；子模块 `sdui`（`livecell-sdui` feature）与 `fly`（`livecell-fly` feature，整体再导出 `kxed-livecell-fly`，另有与 `ResourceError` 同处导入的 `into_resource_error`），`livecell-fly` 下另有 `FlyAccountPlugin`、`FlyAccountConfig`、`FlyAccounts`、`FlyActor`、`FlyAdmin`、`FlyRecordAudit`、`FlyTwoFactor`、`FlyAccountResourceError`、`USERNAME_TAKEN_CODE`，`livecell-fly-seaorm` 下另有 `FlyDatabaseAccountPlugin`、`FlyPanels` |
| `kxed::plugins::notify`（feature） | `NotifyPlugin`、`NotifyConfig`、`NotifyCapability`、`AppCtxNotify`、`Notify`、`Notification`、`DatabaseNotification`、`Notifications`、`Recipient`、`RecipientUpdate`、`Channels`、`ChannelStatus`、`NotifyChannel`、`ChannelDelivery`、`HttpChannel`（另开 `http-client`）、`Sent`、`NotifyStore`、`NotifyRelay`、`RelayReport`、`DeadLetter`、`DeadLetterReplay`、`NotifyError`，表名与上限（`NOTIFICATIONS_TABLE`、`OUTBOX_TABLE`、`DEAD_LETTER_TABLE`、`MAX_BATCH_SIZE`、`MAX_BODY_BYTES`、`MAX_COUNTED_PENDING_ROWS`、`MAX_NAME_BYTES`、`MAX_PURGE_IDS`、`MAX_RECIPIENT_ID_BYTES`、`MAX_RECIPIENT_KIND_BYTES`、`MAX_REPLAY_ROWS`） |
| `kxed::plugins::object_store`（feature） | `ObjectStorePlugin`、`S3Config`、本机目录后端的 `LocalStoreConfig`、两种后端共用的 `ObjectStoreConfig`、`ObjectStoreCapability`、`AppCtxObjectStore`、`ObjectStoreClient`、`ObjectPath`、`ObjectPage`、`MAX_LIST_PAGE`、`ObjectReader`、`ObjectWriter`、`ObjectStoreError`、上游 crate `object_store`，`multipart` feature 下的 `FilePartStore`、`StoredFile` |
| `kxed::plugins::inspect`（feature） | `InspectPlugin`、`InspectConfig`、`InspectedRequests`、`InspectedRequest`、`InspectedStatement`、`InspectedLog`、`layer`、`MAX_ENTRIES` |
| `kxed::plugins::openapi`（feature） | `OpenApiPlugin`、`OpenApiConfig`、`Routes`、宏 `routes!`、上游 crate `utoipa` |
| `kxed::plugins::redis`（feature） | `RedisPlugin`、`RedisConfig`、`RedisCapability`、`RedisPool`、`AppCtxRedis`、`RedisError`、`redis_error_of`、上游 crate `fred`，另有 `redis-replicas` feature 下的 `RedisReplicaConfig` |
| `kxed::plugins::search`（feature） | Plugin 与句柄（`SearchPlugin`、`SearchConfig`、`SearchCapability`、`AppCtxSearch`、`Search`、`ConfiguredSearchEngine`、`SearchLimits`、`SearchError`）、检索（`Searchable`、`SearchRequest`、`SearchHits`、`SearchPage`、`Scope`、`Filter`、`FilterValue`、`Comparison`、`Sort`、`SortOrder`、`Total`、`Hydrated`、`hydrate`、`scope_condition`）、索引（`IndexSchema`、`IndexWriter`、`IndexOperation`、`OperationOutcome`、`FieldType`、`ColumnMeta`、`ColumnRole`、`sync`）、聚合（`AnalyticsConfig`、`AnalyticsEngine`、`AnalyticsQuery`、`AnalyticsOrder`、`AnalyticsRows`、`Dimension`、`Metric`、`Having`、`Interval`、`RawQuery`）、引擎（`Engine`、`EngineCapabilities`、`SearchEngineKind`、`SearchEngine`、`DatabaseEngine`、`MemoryEngine`，各引擎 feature 下的 `ElasticsearchEngine`、`ElasticsearchOptions`、`OpenSearchEngine`、`OpenSearchOptions`、`ClusterAuth`、`ClusterConfig`、`Refresh`、`RefreshSetting`、`ClickHouseConfig`、`ClickHouseEngine`、`ClickHouseOptions`、`LakeConfig`、`LakeEngine`、`LakeTable`、`TextMatch`、`TextMatchSetting`、`DEFAULT_LAKE_QUERY_TIMEOUT`、`MAX_LAKE_QUERY_TIMEOUT`、`MeilisearchConfig`、`MeilisearchEngine`、`TypesenseConfig`、`TypesenseEngine`）、上限（`DEFAULT_ANALYTICS_ROWS`、`DEFAULT_LIMIT`、`DEFAULT_TEXT_SEARCH_CONFIG`、`MAX_ANALYTICS_ROWS`、`MAX_IN_VALUES`、`MAX_LIMIT`、`MAX_TEXT_BYTES`、`MAX_WINDOW`） |
| `kxed::plugins::security`（feature） | `SecurityPlugin`、`SecurityConfig`、`SecurityCapability`、`SecurityMetrics`、`SecurityRejectReason`、`SecurityHeadersConfig`、`CorsConfig`、`CsrfConfig`、`HttpsRedirectConfig`、`TrustedProxyConfig`、`TrustedProxyPolicy`，限流（`RateLimitConfig`、`RouteRateLimitConfig`、`RateLimitBackendKind`、`AppCtxRateLimiter`、`RateLimiter`、`RateQuota`、`RateStatus`、`RateLimitError`、`RateQuotaError`） |
| `kxed::plugins::session`（feature） | Plugin 与配置（`SessionPlugin`、`SessionConfig`、`SessionCookieConfig`、`SessionMemoryConfig`、`SessionAnonymousConfig`、`SameSiteConfig`、`CookieProtection`、`SessionBackend`、`SessionBackendKind`、`SessionCapability`、`SessionMetrics`、`SessionBackendOperation`、`AppCtxSession`）、会话锁（`session_block`、`SessionBlock`、`SessionBlockService`）、extractor 与记录（`Session`、`SessionError`、`FlashedInput`、`SessionExpiry`、`Expiry`、`SessionClass`、`SessionKey`、`ParseSessionKeyError`、`SessionRecords`、`LoadedRecord`、`StoredRecord`）、存储（`SessionStore`、`SessionReader`、`SessionStoreLocality`、`SessionStoreScope`、`MemorySessionStore`，`session-redis` 下的 `RedisSessionStore`，`seaorm-*` 下的 `SqlSessionStore`）、认证与 CSRF（`mark_authenticated`、`clear_authenticated`、`is_authenticated`、`cycle_id_keep_old`、`persist_until`、`csrf_token`、`verify_csrf`、`CsrfToken`、`CsrfError`、`RequireCsrfHeader`、`AUTHENTICATED_KEY`、`CSRF_HEADER`、`CSRF_SESSION_KEY`、`PERSIST_UNTIL_KEY`）、上游 crate `tower_sessions` |
| `kxed::plugins::settings`（feature） | `SettingsPlugin`、`SettingsConfig`、`SettingsGroup`（trait 与 derive）、`AppCtxSettings`、`SettingsError`，设置页字段 `SettingsField`、`SettingsFieldKind`，再开 `livecell-fly` 时的 Fly 设置页 `SettingsPage`，表名 `SETTINGS_TABLE`，上限 `MAX_SETTINGS_BYTES` |
| `kxed::plugins::templates`（feature） | `TemplatesPlugin`、`TemplatesConfig`、`TemplatesCapability`、`AppCtxTemplates`、`Templates`、`Rendered`、上游 crate `minijinja` |
| `kxed::plugins::seaorm`（任一 `seaorm-*` feature） | Plugin 与连接（`SeaOrmPlugin`、`DatabaseConfig`、`DatabaseCapability`、`DatabaseConnection`、`NamedConnections`、`AppCtxDatabase`、`AsConnection`、`SqlDialect`、`SqliteJournalMode`、`SlowStatementLevel`、`ErrorCause`、`DATABASE_CONNECTION_MISSING`、`dialect`、`bound_release`、`close_budget`、`fence`、`transaction`、上游 crate `sea_orm`）、路由模型绑定（`Found`、`FoundWithTrashed`、`RouteBinding`）、分页（`PaginateJson`）、子模块 `audit`、`tenant`、`lock_version`、种子（`Seed`、`Seeder`、`Seeders`），`seaorm-migration` 下的迁移（`sea_orm_migration`、`async_trait`、`MigrationLock`、`MigrationState`、`SeaOrmMigrations`、`SerializedMigration`、`RollbackError`、`migrate_serialized`、`down_serialized`），`seaorm-object-store` 下的附件列（`Attachment`），`testing` feature 下的子模块 `testing` |

`task`、`event`、`resident`、`dispatch` 与开了 `seaorm-*` feature 时的 `audit`、`tenant`、`lock_version` 既是属性宏也是模块，两者分属宏与类型命名空间，`#[task]` 与 `kxed::task::TaskService` 互不影响。Plugin、capability 标记、settings 与注册 SPI（`TaskPlugin`、`TaskSettings` 等）不在 facade 上，自定义 assembly 直接依赖对应 capability crate。根路径表与模块表由 `docs-check` 按 `crates/kxed/src/lib.rs` 的导出逐名核对，`kxed::plugins::<name>` 各行按 `crates/kxed/src/plugins/` 下各 plugin 的文件核对；`kxed::tokio` 整体再导出 tokio，不逐名列出。

prelude 只放写 handler、Task、Resident 与监听服务时常用的名字：

| 类别 | 名字 |
|---|---|
| 宏 | `dispatch`、`event`、`handles`、`on`、`resident`、`task`，`Serialize`、`Deserialize`、`CallFailure` 与 `ConfigSection` derive |
| 类型 | `App`、`AppCtx`、`AppErr`、`SideEffectFailure`、`ConfigLoader`、`ConfigSection`、`DispatchError`、`TaskCtx`、`NormalTask`、`TaskFailure`、`CronSchedule`、`CronMisfire`、`CronOverlap`、`Resident`、`Handles`、`ResidentCtx`、`Ws`、`WsFrame`、`ChannelCtx`、`ChannelParams`、`CloseReason`、`Command`（trait 与 derive）、`Output`、`usage_error` |
| 匿名引入的 trait | `AppCtxAccess`（含 `ctx.http_drain_signal()`）、`AppCtxCrypto`（`ctx.crypto()`、`ctx.signer()`、`ctx.webhook::<S>()`）、`AppCtxTasks`、`AppCtxEvent`、`AppCtxResidents`（`ctx.resident(id)`、`ctx.residents()`）、`AppCtxPush`、`AppCtxPresence`、`AfterSideEffect`、`BeginWrite`（sea-orm 连接上的 `db.begin_write()`，`.within(&txn)` 的事务用它开）、`CallFailure`、`ExposeSecret`、`WsExt`，打开 `auth`、`authz`、`cache`、`features`、`http-client`、`i18n`、`livecell`、`notify`、`object-store`、`redis`、`search`、`security`、`session`、`settings`、`templates`、`seaorm-*` feature 时另有 `AppCtxAuth`（`ctx.default_guard()`、`ctx.password_verifier()`、`ctx.auth_sessions()`、`ctx.auth_sessions_of(guard)`、`ctx.two_factor_login()`、`ctx.two_factor_login_of(guard)`、`ctx.totp_setup(accounts)`、`ctx.totp_setup_of(guard, accounts)`、`ctx.recent_auth()`，再开任一 `seaorm-*` 时的 `ctx.accounts()`）、`AppCtxAuthorization`（`ctx.authorization()`）、`AppCtxCache`（`ctx.cache()`、`ctx.cache_scope()`）、`AppCtxFeatures`（`ctx.features()`）、`AppCtxHttp`（`ctx.http()`）、`AppCtxI18n`（`ctx.i18n()`）、`AppCtxLivecell`（`ctx.livecell()`，再开 `livecell-fly` 时的 `ctx.fly_accounts()` 与 `ctx.fly_two_factor()`，再开 `livecell-object-store` 时的 `ctx.livecell_uploads()`）、`AppCtxNotify`（`ctx.notify(..)`、`ctx.notifications(..)`）、`AppCtxObjectStore`、`AppCtxRedis`（`ctx.redis()`）、`AppCtxSearch`（`ctx.search()`）、`AppCtxRateLimiter`（`ctx.rate_limiter()`）、`AppCtxSession`（`ctx.session_scope()`、`ctx.session_reader()`）、`AppCtxSettings`（`ctx.settings::<T>()`、`ctx.save_settings(..)`）、`AppCtxTemplates`（`ctx.render_template(..)`）、`AppCtxDatabase`（`ctx.db()`、`ctx.db_of(name)`、`ctx.db_dialect()`、`ctx.db_connections()`、`ctx.transaction(attempts, work)`、`ctx.transaction_of(name, attempts, work)`）、`PaginateJson`（`find()` 链上的 `paginate_json`、`cursor_json`、`cursor_json_desc`）、`TenantScoped`（泛型代码的 `E::scoped(&ctx)`）、`FilePartStore`（再开 `multipart` 时的 `file.store(&stores, &path)`） |
| 其他 | `tokio`、`Json`、`Form`、`Path`、`Query`（解析失败返回带 code 的 JSON，见[第 5.1 节](#51-http)的拒绝表），分页参数 `PageQuery`、`CursorQuery` 与列表响应 `Collection`，客户端地址 `ClientIp`（经可信代理还原，见[第 3.2 节](#32-官方插件和请求-pipeline)；按来源计数时用 `ClientIp::bucket()` 聚合，IPv4 取地址，IPv6 取 /64），`kxed::http` 的 `get`、`post`、`put`、`patch`、`delete`、`head`、`options`（返回记下方法的 `MethodRoute`，原生 axum `Router` 用 `kxed::axum::routing::*` 或 `.into_axum()`），`kxed::access` 的 `require_role`、`require_permission`（按角色或权限保护路由的 layer）与对象级授权的 `Policy`、`Decision`、`Grants`，`kxed::tenant` 的 `tenant_route`、`CurrentTenant`（路径租户比对 layer 与当前租户 extractor），`kxed::crypto` 的 `Cookies`、`Cookie`、`require_signature`（校验签名 URL 的 layer）与 `VerifiedWebhook`、`WebhookSource`、`WebhookScheme`（入站 webhook 验签），`kxed::report` 的 `ErrorEvent`、`ErrorReporter`（`App::report_errors` 的错误上报），`StatusCode`，`Bytes` |

匿名引入的 trait 只引入方法，trait 名字不进入用户命名空间；同名的 `CallFailure` derive 在宏命名空间里，`#[derive(CallFailure)]` 可以直接写。feature 下取句柄的方法在未注册对应 plugin 时返回 500 `state_not_registered`。表格由 `docs-check` 按 `crates/kxed/src/prelude.rs` 逐名核对。

`kxed::prelude::tokio` 是 tokio crate 本身。prelude 与 facade 都不提供 Fabric 节点 API。

### 示例与多进程验证

可运行应用的清单、用途和运行命令以 [`examples/README.md`](../examples/README.md) 的表格为准，本规格不重复列举；Livecell 与 Fly 示例的行为合同见 [`LIVECELL.md`](LIVECELL.md) 与 [`FLY.md`](FLY.md)。其中三个示例同时是多进程验证的被测应用，前两个属于 gate 的 `cluster-smokes`，`fly-cluster` 属于 `cargo xtask reliability`：

- [`examples/full-backend`](../examples/full-backend) 对应 `cargo xtask task-cluster-smoke`：两个进程在 `placement.quorum=2` 下证明非 coordinator 的 Task lookup/status/result/cancel、转发到另一进程执行的亲和 Task 写检查点与推迟、owner SIGKILL 后不伪造终态，以及 Cron 跨进程取消不复活与同内容重建。
- [`examples/livecell-cluster`](../examples/livecell-cluster) 对应 `cargo xtask livecell-cluster-smoke`，覆盖 N>1 下的 Pinned 归址、跨节点代理、共享存储上传与 store 快照重挂。
- [`examples/fly-tenant`](../examples/fly-tenant) 对应 `cargo xtask fly-cluster`，覆盖多租户登录、行级授权与跨节点重挂。

### 2.1 命令进程

启动档命令在服务进程的同一份配置（`App::config` 或缺省 loader）上改写执行面后启动全部 plugin，执行命令体后停机。改写的键：

- `tasks.execution.enabled`、`tasks.scheduling.enabled`、`residents.hosting.enabled`、`server.public.enabled` 为 `false`。
- `fabric.seeds` 置空，`fabric.placement.expected_nodes` 与 `quorum` 为 1，`fabric.cluster.bind` 与 `fabric.gossip.bind` 置空，按单进程缺省用进程内随机 key。
- HTTP 绑定为 `127.0.0.1:0`，不开运维端口与 WebSocket 独立端口，`server.addr_file` 置空。
- `fabric.psk`、`fabric.psk_accept`、`fabric.cluster.advertise`、`fabric.gossip.advertise` 与 `fabric.pod_ip` 置空：部署配置里的集群 PSK 与 advertise 在命令进程里不生效。
- `App::cron` 的声明不排程。

进程因此不领取 Task、不扫描 Cron、不承载 Resident、不加入集群。应用自己注册的 plugin 照常启动，并能读到框架 state `CommandProcess`：带后台工作的 plugin 据此在命令进程里不启动（Search 的同步 relay），SeaORM 据此跳过自动迁移，Livecell 不建转发器。

命令进程里写共享存储的能力有效，依赖在线连接或集群视图的出站调用被拒绝，在线查询只看到命令进程自己，进程内后端上的读写不到服务进程：

| 调用 | 结局 |
|---|---|
| `ctx.submit(task)`、`TaskService` 的死信与 Cron 管理 | 有效：写进 Task 存储（`tasks.storage.url`，没写时为沿用的 SQL 业务库），由服务进程执行 |
| `ctx.emit(event)` | durable 订阅者各得到一条持久 Task，由服务进程执行。事件有缺省或 `every_process` 订阅者时：没有 durable 订阅者则拒绝，`EmitError::Emit(Reject::Closed)`，code `closed`，69；与 durable 混合订阅则命令成功并写一条 warn，这些订阅者不执行。带 `.within(..)` 时由服务进程在提交后派发给全部订阅者 |
| `ctx.push(uid, event)` | 拒绝：`Rejected(Reject::Closed)`，503、code `closed`，命令以 69 退出；命令进程没有任何连接 |
| `ctx.broadcast(topic, event)` | 拒绝：`Rejected(Reject::Closed)`，同上 |
| `ctx.resident::<R>(id)` 的 `call` 与 `notify` | 拒绝：立即返回 `ResidentCallError::Closed`（code `resident_closed`，69），不等重试；命令进程不承载 Resident 也不在集群里 |
| `#[dispatch]` 函数 | 拒绝：`DispatchError::NoExecutor`（code `dispatch_no_executor`，69），不在命令进程自己的状态上执行函数体 |
| `is_online`、`online_count`、`topic_members` | 空视图：`false`、0 与空列表；命令结束后 stderr 写一行 note（`--json` 下不写） |
| `Cache` 句柄在进程内 Moka 后端上的读写 | 只作用于命令进程自己的副本，命令退出即丢，服务进程读不到；Redis 后端上读写的是共享数据 |
| `RateLimiter` 在进程内后端上的计数 | 同上：配额只在命令进程里累计，不与服务进程的计数合并 |
| `ObjectStorePlugin::memory()` 上的对象 | 同上：对象只在命令进程的内存里 |

`push`、`broadcast`、只有缺省或 `every_process` 订阅者的 `emit`、Resident 调用与 `#[dispatch]` 这五种调用被拒时，stderr 另有一行 note 说明是命令进程拒绝了它们。在线查询不拒绝，命令照常结束，命令体调用过任一在线查询时 stderr 写一行 note（每条命令只写一次），说明命令进程没有连接、查询只看到它自己。Cache、限流计数与内存对象存储没有这项判定，调用照常返回成功。要通知在线用户或改服务进程里的状态时提交 Task，在它的 `run` 里做，由服务进程执行。

读写进程内存储的官方命令以 69 拒绝，读命令也不输出空结果：

- 命令进程没有与服务进程共享的 Task 存储时，`task`、`cron` 命令与本机 `stat` 拒绝。三种情况属于此类：应用没有 Task 声明与 durable 订阅者因而存储没有打开，TaskPlugin 的内存模式，`tasks.storage.url` 是内存 SQLite。
- `auth` 与 `session` 命令在进程内 store 上同样拒绝。
- `database.url` 是内存 SQLite 时 `migrate`、`search` 与 `fly` 命令拒绝，`fly` 的判定在开了 `livecell-fly-seaorm` 时生效。应用自己读写数据库的命令在开头写 `kxed::plugins::seaorm::DatabaseCapability::require_shared(ctx)?` 得到同一个结论。

## 3. App 组合根

一个进程同时只运行一个 `App`。`App` 是所有产品表面的组合根：

| API | 用途 |
|---|---|
| `routes` | 使用 kxed Router 组装 axum route 和 WebSocket route |
| `axum_router` | 合并已有 axum Router 的路由，与 `routes` 注册的路由共存；传入 Router 自带的 fallback 被丢弃，未匹配的路径仍回应用的 `Router::fallback` 或 404，要让它的 fallback 成为应用兜底时在 `routes` 里用 `Router::merge_axum`；也收 `kxed::grpc::GrpcRoutes`，`routes` 命令为其中每个 service 列出一行 |
| `ws` | 注册 WebSocket handler，签名 `Fn(Ws) -> Future<Output = Result<(), AppErr>>` |
| `tcp(name, TcpService)` | 注册一个具名业务 TCP 监听，`TcpService` 持有连接 handler、分帧 codec、帧长上限与可选的代码内地址（第 6.1 节） |
| `udp(name, UdpService)` | 注册一个具名业务 UDP 监听，`UdpService` 持有数据报 handler 与可选的代码内地址（第 6.2 节） |
| `config(ConfigLoader)` | 配置来源，缺省为 `ConfigLoader::new()`（工作目录下 `config/**/*.toml`，文件路径即 namespace，再叠加 `config/environments/<KXED_ENV>/**/*.toml`、`.env`、`.env.<KXED_ENV>` 与 `KXED__*` 环境变量，见 [CONFIGURATION](CONFIGURATION.md#来源与优先级)）；换配置根或在测试里覆盖键时传自己的 loader（第 11 节） |
| `provide(value)` | 不写 Plugin 注入业务 state，handler 与 plugin 按类型读到同一个实例；同一类型提供两次或与框架 state 同类型时预检与 `start` 报同一条 `plugin state .. is provided by both ..` |
| `provide_with(\|config\| ..)` | 与 `provide` 相同，值由已加载的 `ConfigRepository` 构造；闭包同步执行、不做 I/O，预检同样执行它并报出同一条错误 |
| `config_rule(\|config\| ..)` | 应用级配置判定，返回 `kxed::Result<()>`；闭包同步执行、不做 I/O，预检与 `start` 各执行一次，失败时报同一条带调用位置的错误 |
| `webhook::<S>()` | 登记 webhook 来源 `S`：预检与 `start` 各按 `S::SCHEME` 检查一次 `webhooks.<name>`（`<name>` 是 `S::NAME`）的密钥，缺失、解不开或 `kxed` 格式没有 `app.key` 时报同一条带调用位置的错误；没登记的来源照常可用，首次用到时写一条 warn，见 [加密与签名](#加密与签名) |
| `uses_config::<S>()` | 声明应用自己使用某个 plugin 认领的 section（例如在 `plugins_with` 闭包里用 `DatabaseConfig` 自己连库、不注册 `SeaOrmPlugin`）；预检与 `start` 各读取校验一次，缺键时报同一条带调用位置的错误，这段配置算应用自用 |
| `plugins_with(\|config\| async { .. })` | service 要拿着连接与配置才能构造的 plugin；预检与离线命令不执行闭包，按返回的元组类型认领 section 与判定 `check_type_config`；服务进程与启动档命令都执行它，闭包里只连库与构造，不迁移、不写数据 |
| `version` | 写入 `kxed_build_info{app_version}` 与就绪日志 `kxed ready` |
| `http_bind`、`ws_bind` | 用代码覆盖 HTTP 与独立 WebSocket 的监听地址 |
| `management_bind` | 用代码覆盖运维端口（`/metrics`、`/healthz`、`/readyz`）的监听地址，同 `server.management.bind` |
| `task_store` | 注入应用自己构造的 `TaskStore`，替代按 `tasks.storage` 建立的存储（第 7 节） |
| `cron(schedule, task)`、`cron_named(name, schedule, task)` | 登记一个 Cron 计划，`schedule` 写表达式字符串或 `CronSchedule`（要设 misfire、overlap 时）。表达式错误、名字越界与同一 Task 类型下的重名在登记时记下，进 `config check` 预检，与 `start` 报同一条。全部 plugin ready、`start` 返回之前按登记顺序声明：`cron` 以 Task 的 `name` 为计划名，同一 Task 类型的多个计划用 `cron_named`，它的 `name` 是 `&'static str`，运行期拼出的名字改用 `declare_cron`。同名计划内容不变时复用，表达式或 payload 变化时替换，声明完成后对账取消本应用不再声明的计划（第 7.5 节）；声明失败时启动回滚，`start`、`run` 与 `supervise` 返回指名 Task 的错误。要拿 `CronHandle` 时在 `running.app()` 上调用 `declare_cron` 或 `schedule_cron` |
| `task_concurrency` | 覆盖 `tasks.concurrency`，设置本进程 Normal Task 并发上限；范围 1..=4096 且不低于 `tasks.map.per_root_in_flight`，不满足时 `start` 在注册 plugin 前返回指名配置键的错误 |
| `udp_idle_timeout` | 设置 UDP Presence 空闲回收时间，范围大于 0 且不超过 1 小时 |
| `metrics_renderer`、`metrics_text` | 向核心 `/metrics` 追加应用指标文本；renderer 在 async worker 上同步调用，必须廉价且不得阻塞 |
| `maintenance_page(\|message\| ..)` | 维护期间业务路由的响应，参数是 `down --message` 的文案，返回任意 `IntoResponse`；状态码固定 503，`Retry-After` 由框架写入；不调用时回 JSON 错误 `maintenance`；重复调用时 `start` 报 `DuplicateState` |
| `plugin` | 注册一个静态链接的 custom `Plugin` 实例 |
| `plugins` | 追加一个 `PluginRegistry` collection，供官方或第三方组合包一次注册 |
| `declare_plugin::<P>()` | 只按类型声明 plugin，供预检判定 `check_type_config` 与认领 section |
| `logging(Logging)`、`without_logging()` | 替换或关闭 `run`、`supervise` 默认安装的进程日志（第 14 节）；`Logging::layer` 在 stdout 之外追加 tracing Layer，与 stdout 共用过滤器；命令进程沿用这里的过滤器与追加的 Layer，输出改写 stderr |
| `report_errors(reporter)`、`dont_report(codes)`、`report_sample(rate)` | 把 HTTP 5xx、被兜住的 panic、Task 失败结算（`failed`、`dead`、`lost`；panic 结算的 `failed` 只报 panic 那一条）与 Event 订阅者 `Err` 交给 `ErrorReporter`（闭包 `Fn(&ErrorEvent)` 也可以），可注册多个；业务经 `ctx.report(&error)` 上报自己处理掉的失败，事件来源 `ErrorOrigin::Reported`；`dont_report` 按 `AppErr` code 过滤；`report_sample` 缺省 1.0，超出 `0..=1` 时 `start` 与 `config check` 同样失败；事件来源与投递见 [`kxed_core::report`](../crates/core/src/report/README.md) |
| `check_config()` | 加载并校验全部配置，返回 `ConfigReport`，不启动 plugin、不绑定端口；用 `start` 的同一判定检查公网暴露（业务端口离开回环时缺 `SecurityPlugin`、`server.management.bind` 或 `security.trusted_proxy.policy`，或没设 `KXED_ENV` 而读到缺省环境 `local` 的 overlay；release 构建绑回环时也检查最后一项）与 `config.strict` 下未认领的 namespace，两项都计为失败（第 11 节） |
| `run` | 按命令行分发（第 2 节）；启动服务时等待 SIGINT、SIGTERM 或终局失败，然后完整退出；终局失败时返回错误，进程非零退出，配置错误退出 78（第 13 节） |
| `supervise` | 先注册 SIGINT 与 SIGTERM 再启动，返回 `Supervised`；启动期收到信号时中止启动并返回 `None` |
| `start` | 启动并返回 `Running`，供测试、嵌入和显式退出使用；不安装日志 |

单值 setter（`config`、`metrics_text`/`metrics_renderer`、`task_store`、`version`、`http_bind`、`ws_bind`、`management_bind`、`task_concurrency`、`udp_idle_timeout`）每个 App 只能调用一次，重复调用时 `start` 返回 `App::<method> was called more than once; each App takes a single <method>`；`metrics_text` 与 `metrics_renderer` 共用一个槽位，方法名显示为 `metrics_text/metrics_renderer`。

`Router::ws` 对同一路径注册两次时 `start` 返回 `duplicate WebSocket route <path>`。`Router` 上 axum 会 panic 的登记（任意写法的同路径同方法重复、参数名不同的同形路径、合入冲突）在 `start` 返回启动错误，预检报同一条，清单见 [配置参考](CONFIGURATION.md)：

- `route` 与 `get`、`post` 等按路径登记的写法为 `conflicting HTTP route <path>: <axum 原因>`。
- `map_axum`、`merge_axum`、`nest_axum`、`fallback` 与 `App::axum_router` 为 `conflicting axum router: <axum 原因>`。
- `Router::group` 的登记错误为 `route group prefix <prefix> must be empty or start with '/' and not end with '/'`、`conflicting route group <prefix>: <axum 原因>`、`route group <prefix> panicked: <panic 原文>`、`route group <prefix> has a layer and WebSocket routes` 与 `route group <prefix> has a layer but no routes`；顶层对应的两条以 `Router::layer is written on the top level and WebSocket routes are registered there` 与 `Router::layer is written on the top level but no HTTP routes are registered` 开头。
- 路径漏写前导 `/` 在顶层与组内都是 `path <path> must start with '/'`（组内前面带 `route group <prefix>:`）。
- `App::routes` 闭包内其余 panic 返回 `App::routes panicked: <panic 原文>`。

`tcp` 与 `udp` 的名字只能用 `[a-z0-9_]`，长度 1..=64；同名注册两次在绑定任何端口之前失败，错误给出两处调用位置。

`./app config check` 不启动应用，只打印 `check_config()` 的报告后退出，检查的是 serve 会用的配置。`main` 不预读配置：编入 binary 的应用 section 在预检与 `start` 里总是读取校验，`provide_with` 与 `config_rule` 的闭包在两边各执行一次，`uses_config` 声明的 section 与 `webhook` 登记的来源在两边各读取校验一次。`plugins_with` 的闭包在 `start` 配置校验通过后、Fabric 启动前执行；启动档命令走同一启动，同样执行。注册实例的 `Plugin::check_config` 由预检判定，只按类型声明的由 `check_type_config` 判定，所以不连外部服务的 plugin（如 `LivecellPlugin`）用 `App::plugin` 直接注册，只把要连库的放进闭包。报告格式、`--json`、退出码、检查项与不在预检范围的项见 [配置预检](CONFIGURATION.md#配置预检)。

类型声明只用宏，进程接线只用 builder：

| 注册什么 | 方式 | 校验时机 |
|---|---|---|
| Task、Event、Event 订阅、dispatch 函数、Resident 与其消息 | `#[task]`、`#[event]`、`#[on]`、`#[dispatch]`、`#[resident]`、`#[handles]` 经 inventory 登记 | `App::start` 由默认 assembly 统一校验，不需要 builder 调用 |
| 路由、WebSocket、业务 TCP 与 UDP 监听、Plugin、业务 state、Cron 排程、监听地址、配置来源、Task 存储与并发、指标渲染、版本、日志、错误上报 | `routes`、`axum_router`、`ws`、`tcp`、`udp`、`plugin`、`plugins`、`plugins_with`、`provide`、`provide_with`、`config_rule`、`uses_config`、`webhook`、`cron`、`cron_named`、`http_bind`、`ws_bind`、`management_bind`、`config`、`task_store`、`task_concurrency`、`udp_idle_timeout`、`metrics_*`、`version`、`logging`、`report_errors`、`dont_report`、`report_sample` | 重复的单值 setter、重复的监听名与重复的 WebSocket 路径在 `start` 失败 |

`App::cron` 与 `App::cron_named` 留在 builder，因为它们是一次排程动作，不是类型注册。宏不生成文件，也不创建第二套 runtime。声明的跨进程名字、缺省值与改名规则见第 7.12 节。

`kxed-task` 缓存并校验完整 `Tasks` declaration set；直接 package consumer 与 facade 获得相同的名字重复、别名冲突、声明总数（`MAX_STORE_DECLARATIONS`，1024，超出返回 `TooManyDeclarations`）、Task mode、Trigger、Cron 数量、id 长度和 5/6/7-field expression 拒绝。facade 只增加跨 capability 的键冲突和 builder 声明一致性校验。未注册类型、重复日程和 128-bit Event codec collision 都在启动时返回明确错误，不 panic，并列出完整身份。

facade 的运行配置由 `App::config` 给出的 loader 加载，类型不公开。`kxed` facade 与 `kxed::prelude` 不公开 FabricSettings、NodeId、generation、成员地址、路由操作或节点职责类型，默认 assembly 只从第 11 节 typed config 派生执行能力，facade 不提供任何读取 Fabric 状态的 typed accessor。直接依赖 `kxed-core` 或 `kxed-fabric` 的 low-level assembly 可以使用公开的 `ProcessCapabilities`（`kxed-fabric` 原样再导出）和 `FabricSettings`；这些类型不进入 `kxed::prelude` 或 facade 根命名空间。任何显式把 `kxed-fabric` 列入自己 Cargo.toml 的 crate（包括 custom Plugin）都能从通用 `AppState` 经 `TypeId` 取回同一份 `FabricHandle`。这条路径与 direct assembly 同级，不受 N=1/N>1 一致性承诺保护。

`App::start()` 成功后，`Running` 提供实际绑定的 HTTP、WebSocket 地址、按名字读取的 `tcp_addr(name)` 与 `udp_addr(name)`、配置了运维端口时的 `management_addr()`；固有方法 `app()` 返回 `&AppCtx`，与 `RunningPluginHarness::app()` 同名同形；它实现 `AsRef<AppCtx>`，`state()`、`require_state()`、`config()` 与 handler 上下文同一写法（第 5.1 节）。配置了 `server.addr_file` 时，进程就绪后用同目录临时文件加 rename 原子写出 JSON `{http, ws, tcp{name}, udp{name}, management, fabric_cluster, fabric_gossip, pid}`，写不进去时启动失败并回滚；测试与运维脚本用 `kxed::app::AddrFile::read` 读回，监听全部绑 `:0` 时也能拿到实际端口。`Running::shutdown()` 与 signal 退出使用同一条生命周期。

### 3.1 Plugin 系统

`App::new()` 使用 facade 私有默认 assembly，把 Presence、Event、Resident、Task、runtime view、Mailbox 和 Transport 放入同一个 `PluginManager`。该 assembly 始终安装唯一的 `TaskPlugin`；typed config 独立控制本进程的 Task execution、Task scheduling 和公开连接资格，不创建或删除另一种任务 plugin。`App::start()` 始终校验当前 binary 链接的 Task、Event inventory 及 builder 声明。HTTP、WebSocket、业务 TCP 与业务 UDP 由 Transport plugin 持有；使用 facade 时，现有 builder API 配置这些实例，应用无需重复注册 framework 基础组件。直接组合 capability crate 的 assembly 可只依赖 `kxed-core` 和 `kxed-task`，并按相同 SPI 安装 `TaskPlugin`，不要求依赖 facade。

Fabric 是 PluginManager 下方的 framework substrate，不是 plugin。`App::start()` 先启动 `FabricKernel`，再把 crate-private Fabric state 注入 framework state，随后执行 plugin graph。Fabric 没有 plugin identity，不进入 dependency graph，也不出现在 `Running::plugin_statuses()`。启动失败、正常退出和 Drop 都必须先完成 PluginManager lifecycle cleanup，再停止 Fabric；已经运行的 process-scoped blocking closure 服从第 13 节独立边界。

应用扩展实现 `kxed::plugin::Plugin` 并调用 `App::plugin(value)`，或通过 `App::plugins(registry)` 追加 `PluginRegistry` collection。Plugin concrete type 是 identity，一个 App 内重复 concrete type 会在启动前失败；多个同实现实例必须使用不同 newtype。Plugin 不由 inventory 自动发现，不加载动态库，不生成源码，也不引入另一种 binary 或进程写法。

不使用默认 facade assembly 时，应用可以直接依赖 `kxed-core`。下列是正式 public SPI，不是隐藏测试入口，也不要求依赖 `kxed`：

- plugin graph：`PluginRegistry::extend` 组合多个 collection；`PluginManager::provide` 在 build 前以同一 `Arc` 注入 host state；`register_all`、`build`、`start`、`ready`、`boot`、`app_state` 和 `shutdown` 管理完整 graph。
- HTTP host：自定义 HTTP host 使用公开的 `PublicHttpGraphs::new/into_parts`、`PluginRun::seal_http_pipeline`（只在 ready 阶段可用）和 `SealedHttpPipeline::apply` 一次构建 HTTP/WebSocket Router。
- WebSocket：handler 从 framework state 的 `WsRoutes` 注册，签名是 `Fn(Ws) -> Future<Output = Result<(), AppErr>>`；plugin 只能在 `build` 或 `start` 注册，host 在全部 `start` 之后、第一个 `ready` 之前 `seal` 一次路由表，并为每条连接提供 `ConnectionSink` 实现。

`Plugin` 有 7 个 lifecycle hook，共用 3 种上下文，异步 hook 写 `async fn`；另有三个只读配置的判定方法：

| 方法 | 上下文 | 允许的工作 |
|---|---|---|
| `declare` | `&mut PluginDeclaration` | 注册期一次性声明：`require::<P>()` 声明 concrete 依赖，`require_capability::<C>()` 和 `provide_capability::<C>()` 声明 typed capability，`after::<P>()` 声明可选顺序，`completion_barrier(..)` 声明 cleanup completion barrier，`publish(value)` 发布一个只凭构造参数确定的值，其他 plugin 的 `check_config` 经 `ProcessLocalProbe::published::<T>()` 在预检与启动里读到同一组（自己挂载登录页的 plugin 发布 `LoginPageRegistration`，由 AuthPlugin 核对）；自建 host 的预检 probe 经 `ProcessLocalProbe::with_published(registry.published())` 装入 |
| `build` | `&mut PluginBuild` | 同步校验配置并提供同步 typed state，不 bind、不 spawn |
| `process_local_surfaces` | `&ProcessLocalProbe` | 按配置与注册清单报出会选用的进程内实现，不连外部服务，结果交给 `ProcessTopology::check_process_local`（第 3.2 节） |
| `check_config` | `&ProcessLocalProbe` | 报出只凭配置与构造参数就能确定的错误，不连外部服务；预检对每个注册实例调用，启动时框架在每个 plugin 的 `build` 之前调用同一函数 |
| `check_type_config` | `&ProcessLocalProbe`（关联函数，无 `self`） | 对这个类型的任何实例都成立的配置判定；`App::plugins_with` 或 `App::declare_plugin::<P>()` 只按类型声明时预检执行它，`check_config` 的默认实现调用它，覆写 `check_config` 时在开头调用 `Self::check_type_config` |
| `start` | `PluginRun` | 按拓扑正序获取异步资源、`provide` typed state、注册 managed task 与 HTTP transform |
| `ready` | `PluginRun` | 完成真实 readiness 检查，不接受尚未完成初始化的流量；`seal_http_pipeline` 只在这里可用 |
| `begin_drain` | `PluginStop` | 按逆拓扑停止接纳新工作，保持已接纳工作可用 |
| `drain` | `PluginStop` | 按逆拓扑等待在途工作收尾 |
| `shutdown` | `PluginStop` | 按逆拓扑释放资源；即使其他 plugin 失败也必须执行，`abandoned()` 列出被超时丢弃的阶段 |

`PluginRun::provide` 与 `seal_http_pipeline` 在不允许的阶段调用时返回 `PluginError::WrongPhase`。三种上下文都有 `require_state::<T>()`，返回 `PluginResult<Arc<T>>`，缺失时是带类型名的错误。

#### 六阶段退出

退出是六阶段：`build -> start -> ready -> begin_drain -> drain -> shutdown`。`begin_drain` 与 `drain` 是两轮独立的逆拓扑遍历：全部 plugin 的 `begin_drain` 都返回之后，才执行第一个 `drain`。`begin_drain` 的语义是「停止接纳，但已接纳的工作继续」：它只关闭本 plugin 的入口，不等待、不释放资源，收尾留给 `drain`。单轮 drain 做不到这件事：逆拓扑下每个 plugin 的「停止接纳」和「收尾」绑在一起，一个 plugin 还在服务已接纳工作时，它依赖的下游可能已经关掉了入口。

两轮共享同一个 shutdown deadline。`begin_drain` 只占其中一段：本轮总预算是剩余时间的 25%，按本轮 plugin 数均分成单体上限，并被总 deadline 夹住，因此一个卡死的 `begin_drain` 吃不掉 `drain` 的窗口。`begin_drain` 收到的 `PluginStop::deadline()` 与 `remaining()` 就是这个单体上限，`drain` 收到的才是总 deadline。停止阶段超时先取消 `stop_token()`，再给 min(250ms, 预算的 10%) 宽限，仍未完成才丢弃 future，被丢弃的阶段经 `shutdown` 的 `PluginStop::abandoned()` 报告。`begin_drain` 失败不跳过其余 hook，错误进入该 plugin 的 health 并汇总到退出错误。

自定义退出窗口在 shutdown 与 rollback 中使用同一时间范围处理：通常转换为平台可表示的绝对 deadline，溢出时沿用 Tokio duration timer 的远期 deadline，不因时间加法 panic 跳过清理。`total_budget()` 保留传入窗口，`remaining()` 以实际 deadline 为准。`slice(fraction, floor)` 的浮点计算即使遇到极大总预算也不得 panic；比例先限定在 0..=1，转换溢出时使用整数总预算作上界，最终仍受 `remaining()` 限制。正常窗口保持原有计算精度。

启动前必须拒绝 duplicate plugin、missing dependency、duplicate capability provider、missing capability、dependency cycle 和重复 state type。Config Repository 只决定进程执行资格及 Transport 是否打开公开协议；内部 bitset 不进入 PluginManager、应用或 custom Plugin API，应用注册的 plugin 在每个进程运行。`after::<P>()` 只在 P 已注册时排序，不构成 capability 依赖。Transport 是 terminal plugin，必须排在全部 custom plugin 之后，退出时最先停止 listener 并等待连接；custom plugin 不允许依赖 Transport。start 或 ready 失败必须对当前和已启动 plugin 执行逆序 rollback；cleanup 错误与 primary error 一起返回。显式 shutdown 幂等，一个 plugin 的 drain/shutdown 错误不能跳过其他 plugin。

`PluginBuild`、`PluginRun` 和 `PluginStop` 读取 per-App typed state。`PluginBuild::provide<T>()` 与 `start` 阶段的 `PluginRun::provide<T>()` 发布的值由 `Arc<T>` 共享；三种 Plugin 上下文用 `require_state::<T>()` 读取，缺失时返回 `PluginResult` 错误，没有 `state::<T>()`；业务 handler 与嵌入代码在任何业务上下文与 `Running` 上用 `state::<T>()`（`Option`）或 `require_state::<T>()` 读取（第 5.1 节）。state 不跨 App 生命周期，不进入 global registry，shutdown 完成后不可再取得。每个 hook context 只在该次 hook future 活跃期间有效；保存或 clone context 不能在 hook 返回、失败、panic 或 cancel 后继续 provide 或注册 task。

#### service task 与 work task

`PluginRun::spawn(name, future)` 在 `start` 与 `ready` 里注册长期 service task。task 先进入 staged；全部 active plugin 的 ready hook 成功后，manager 打开 service activation，并让每个 service future 完成一次受控 poll。首次 poll 已返回、panic 或 `Err` 会在 admission 打开前触发 rollback；返回 Pending 的 future 暂停到 Active。全部 service 都确认 armed 并通过全局 health recheck 后，manager 先发布 Active，再打开 admission。因此 custom consumer 与内建 Task、Event 使用同一个启动屏障，不存在 admission 已开放而 service 尚未被 poll 的窗口。service task 在 Active 期间 panic、返回 `Err` 或在 drain 前正常退出都会把所属 `PluginHealth` 置为 failed，使 `/readyz` 和 `kxed_ready` 同步失败，并在 shutdown 返回聚合错误。

`PluginRun::tasks()` 返回可保存的 `PluginTasks` scope，用于同一 plugin 在 admission active 期间登记有限 work task。

- 上限：每个 plugin 的 managed service 加 work 总计最多同时持有 1024 个 task，task name 最多 256 bytes；达到上限同步返回 `PluginError`。
- 接纳：work 的接纳点要求 global activation 仍为 Active 且 plugin health 仍通过；接纳成功后进入 owned registry 并参与 drain，不因随后关闭 admission 而静默遗失，deadline 到期时仍可按合同取消。Staged、Services、Closed 或 failed health 阶段明确返回错误。
- 执行：`PluginTasks::spawn` 和 lifecycle `spawn` 的每个 async future 只创建一个 Tokio task，TaskGroup 直接拥有其 `JoinHandle`；future 每次 poll 必须有界且不得执行 blocking I/O。
- 收尾：finish 超时先 abort 仍 pending 的 async handle，再逐一 join 后才继续 dependency cleanup，不留下未受管的 async task。

同一约束适用于全部业务 handler：HTTP、WebSocket、业务 TCP、业务 UDP、Task、Event、Resident 的 handler 与 `metrics_renderer` 和 Fabric 共用同一批 Tokio worker，future 每次 poll 必须有界，不得执行 blocking I/O、同步查库或长时间持锁。deadline、cancel 与 shutdown 只能在 `.await` 处生效，无法抢占没有让出的 poll；阻塞工作交给 `PluginTasks::spawn_blocking`、`tokio::task::spawn_blocking`（`tokio::fs` 也建在它上面）或异步驱动。这两种 `spawn_blocking` 的停机边界不同：前者跑在框架自有的有界 worker 上，停机到期后不再等待已运行的 closure，不拦进程退出；后者跑在 Tokio 阻塞线程池，`App::run()` 返回后 runtime 析构会一直等它们结束，采用者要按第 13 节在 `run()` 之后有界收尾。

已经提交 Active 的 service，即使下一次 poll 才同时观察到 Active 和 stop，也必须进入自身的 drain 路径处理已接纳工作。stop 只阻止尚未提交的启动继续，不把已 Active 的 consumer 当成未启动任务直接丢弃。退出窗口到期仍按 managed async task 合同取消并等待析构。

等待受管 task 的 cleanup future 被调用方取消时，TaskGroup 请求取消仍在运行的任务，并保留尚未完成的 handle。随后再次 shutdown 必须等待这些 async task 释放，才能继续 dependency cleanup。再次 shutdown 的重跑范围取决于取消发生的阶段：drain 阶段被取消时从 `begin_drain` 起全部重跑；shutdown 阶段被取消时 drain 已经完成、不再执行，只对全部已启动的 plugin 重跑 `shutdown` hook。两种情况下共享 deadline 都按这次调用重新计算，已经完成的 hook 会再执行一次，因此 cleanup hook 必须可以重复执行。

`PluginTasks::detachable` 登记一个由调用方 task 执行的 work，准入与配额同 `spawn`，返回的 `PluginDetachable` 被 await 到结束时不创建额外 Tokio task。调用方在完成前丢弃它时，剩余 future 转进本组新建的 async task 执行到结束，从此与 `spawn` 的 task 同一合同：drain 等待、finish 超时 abort 并 join、panic 记为 task 失败。自己的 poll 中途 panic 的 future 不再续跑，panic 沿调用方的栈传播；同一 task 其他分支 panic 时它照常转交。finish 超时后仍由调用方执行的部分在下一次 poll 被中止：未完成的 future 被丢弃，`PluginDetachable` 返回 `Err(PluginTaskAborted)`；无法抢占正在进行的同步 poll，finish 不再等待它。

#### PluginTasks::spawn_blocking

`PluginTasks::spawn_blocking` 是显式的同步工作边界。它使用 process-scoped 有界 worker pool：

| 项 | 上限 | 满载时 |
|---|---|---|
| worker 数 | 可用并行度，限制在 1..=32 | 无 |
| global queue | 1024 | 提交同步返回 `PluginError`，并继续占用所属 plugin 的 managed task 配额 |

- 丢弃句柄：丢弃返回的 `PluginBlockingTask` 不取消已提交的作业。请求路径上客户端断开、handler future 被丢弃后，作业仍排队执行并占用 worker 与队列名额；需要随请求限流的调用方把 permit 移进 closure，让名额在作业结束时才释放。
- 不可抢占：Rust 不能抢占已经开始的 `FnOnce`，operation 必须自行限制输入、计算量和最长耗时，且不能依赖 App、Fabric 或 plugin shutdown hook 才能结束。
- 停机：shutdown 在共享 deadline 内等待；deadline 到达后标记仍排队的 operation 为取消，停止等待已经运行的 closure，记录 timeout 并继续逆拓扑 cleanup，因此 shutdown 有界返回。
- 停机之后：已经运行的 closure 可以在 App 和 Fabric 停止后继续占用 process worker，捕获的 owned value 也保留到 closure 自行返回；这是 blocking API 的公开边界，不属于 async task 的 abort/join 保证。

#### task 失败记录与停机预算

work task 正常完成不是 health failure，panic 或 infrastructure `Err` 是 failure；每条保留的 task/health failure 在 UTF-8 边界截断到 1024 bytes。health history、TaskGroup completed history、owner JoinError history 和 shutdown 返回的最终 task error list 各最多 64 条；shutdown timeout 必须占用最终 list 的一个保留槽，不能被较早失败挤掉。所有 task failure 仍由 `PluginHealth` 的独立饱和 counter 累计，不以截断后的 history 长度冒充总数。scope 在该 plugin 进入 drain 前原子关闭，不能产生晚到 task。`PluginStopToken` 是 service task 的退出信号。

`PluginStop` 暴露同一个绝对 `deadline()`、动态 `remaining()`、进程级总预算 `total_budget()` 和按比例取子预算的 `slice(fraction, floor)`。`total_budget()` 是 `shutdown_timeout` 本身；`slice` 返回 `total_budget() * fraction`，不小于 `floor`，也不超过 `remaining()`，`fraction` 为负、为 `NaN` 或过大时按 `floor` 与 `remaining()` 夹住。需要「主体收尾加一小段兜底 grace」的 cleanup 用 `slice` 派生自己的子预算，不硬编码常量：`shutdown_timeout` 被调小时子预算随之缩小，测试 harness 也能把整个退出压到几百毫秒。内建和 custom cleanup 都不得重新创建逐节点完整超时。所有节点共享一个 shutdown deadline，不按节点叠加 graceful 等待窗口。

| 条件 | 行为 |
|---|---|
| deadline 已耗尽，仍有 hook 没执行 | 其余 bounded hook 仍按逆序创建并优先 poll 一次；立即完成的 cleanup 被保留，进入 Pending 的 hook 才被取消，一个 plugin 的失败或超时不会跳过其他 hook |
| hook 被取消 | 记为 `PluginError::LifecycleTimeout{plugin, phase, timeout}`，计入退出错误聚合 |
| plugin 以 `CleanupBarrier::Drain` 或 `Shutdown` 注册 | 不受这条 deadline 约束，由 hook 自己有界收口 |
| terminal Transport 与双 gate Task drain | facade assembly 的内部 completion barrier，deadline 结束 graceful wait 后仍完成它们拥有的 async task abort 和逐一 join |
| PluginManager lifecycle 完成 | `FabricKernel` 使用独立 3 秒 deadline 收口 session、ask/ack、membership 与 owned task |

取消是在当前 await 点直接丢弃该 hook future，plugin 收不到任何取消回调或第二次 poll 机会，未完成的清理不会重试；因此 hook 实现必须在自己内部用 `deadline()`/`remaining()` 主动收口，不能依赖框架事后通知；除上表注册了 `CleanupBarrier` 的 plugin 外，其余 plugin 一律可能被硬取消。

#### activation、admission 与 operational

框架分别维护三个状态，不用一个 bool 混合语义：activation 表示全图 ready 后 service task 可以执行，admission 表示本节点可以接纳新 HTTP/WS/TCP/UDP/Fabric 工作，operational 表示依赖资源仍可供已接纳工作和 drain hook 使用。Task 另有 external root 与 internal child 两个 admission gate。shutdown 先关闭全局 admission 和 Task external gate，但 operational 与 Task internal gate继续服务已接纳 graph，直到 graph terminal 或统一 deadline 到期。因此在途 handler 可以完成远端清理、Task timer/Seen 迁移和已有工作的下游调用，同时所有新入站都 fail closed。

默认 backend 的 Plugin context 不提供任何 typed accessor 主动暴露 Fabric handle、NodeId、Dest、Envelope、tell、ask、steal、成员或选主；`kxed::prelude` 与 facade 根命名空间不导出这些类型。`Plugin` authoring contract 的所有者是 `kxed-core`，`kxed::plugin` 便利 re-export 同一组类型；这些类型不进入业务 prelude。需要构建替代 runtime 或底层集成的 crate 可以显式依赖能力 package，从通用 `AppState` 取回 `FabricHandle`；这条路径与 direct assembly 同级，不受 N=1/N>1 一致性承诺保护，但默认业务 handler 不因此暴露节点身份。

### 3.2 官方插件和请求 pipeline

应用可以在 `kxed` dependency 上启用 feature，并从 `kxed::plugins::<name>` 导入，也可以直接依赖对应 `kxed-plugin-*` package；两种路径都用 `App::plugin(...)` 显式注册同一个 Plugin 类型。feature 只负责便利 re-export 与依赖选择，不绕过 PluginManager，也不隐式建立外部连接。第三方 Plugin 只需实现 `kxed_core::plugin::Plugin`，不需要依赖 facade。

| Facade feature | Plugin | Config namespace | 当前能力 |
|---|---|---|---|
| `security`、`security-redis` | `SecurityPlugin::new()` | `security` | tower-http body limit、CORS、WebSocket Origin 校验、无状态 CSRF、安全 header（CSP 与 Referrer-Policy 只在响应没有时补上）、敏感 header 标记和有界 rate limit（全局一档加按路径前缀分档）；限流计数后端由 `security.rate_limit.backend` 选择；限流 key 缺省是来源 IP，`SecurityPlugin::new().with_rate_limit_key(f)` 的闭包返回 `Some(key)` 时按应用给出的 key 计数，返回 `None` 时回落来源 IP；可信转发 header 合计最多 2048 bytes |
| `session`、`session-redis`、`session` 加 `seaorm-*` | 应用写 `SessionPlugin::new()`；自带 store 时 `SessionPlugin::sql(store)`、`SessionPlugin::backend(..)` | `session` | Tower Sessions 的 expiry、cookie flags 与 signed/private protection；`session.backend` 选 `new()` 的 store（缺省进程内，`redis` 或 `SeaOrmPlugin` 连接的库 `database`），取值、与各构造器的组合规则和作用域判定见 [Session README](../plugins/session/README.md#config)；存储与认证记录只存 session id 的 SHA-256 摘要；同步器令牌 CSRF：`CsrfToken`、`RequireCsrfHeader`、`csrf_token`、`verify_csrf`，失败 403、code `csrf_token_mismatch` |
| `auth`、`auth-session`、`auth-sqlite/postgres/mysql` | `AuthPlugin::new().with_database(validator)`、`AuthPlugin::new().with_store(store, validator)` | `auth` | 服务端可撤销 token 与 session、可选 JWT、`RequestContext` identity、有界 Argon2。`with_database` 把认证记录存进 `SeaOrmPlugin` 连接的库，经 facade 需要 `auth` 加任一 `seaorm-*`（`auth-sqlite/postgres/mysql` 只编入交给 `with_store` 的 `SqlAuthStore`，不导出 `kxed::plugins::seaorm`），没注册 `SeaOrmPlugin` 时预检与启动报出要开的 feature，start 时建表，guard 名作为 namespace；`with_store` 接自建的 `AuthStore`（如 `SqlAuthStore`），实现方把方法写成 `async fn`，装箱传递用 `SharedAuthStore`；`with_sessions()` 启用 cookie 登录；`with_accounts()` 在 `with_database` 之外另建账户表 `kxed_users`，handler 经 `ctx.accounts()?` 取 `SeaOrmAccounts`，账户表同时作缺省 guard 的 validator，没配 `app.key` 时预检与启动报同一条配置错误，见 [auth README 的 SeaORM 账户表](../plugins/auth/README.md#seaorm-账户表)。存储与撤销见 [认证合同](AUTH.md#存储与生命周期) |
| `authz` | `AuthorizationPlugin` | `authorization` | 依赖 `AuthCapability`，按 guard 索引的 domain RBAC、deny override、default deny 和 uppercase HTTP action 校验 |
| `cache`、`cache-redis` | `CachePlugin::new()` | `cache` | 发布 `Cache` 句柄，方法返回 `Result<_, CacheError>`，key 上限 1024 字节。后端由 `cache.backend`（`memory` 缺省、`redis`）选择：Moka 后端按 byte 与 entry 两维有界，TTL/TTI、逐 key 期限与 shutdown cleanup；Redis 后端经 `RedisPlugin` 连接池全集群共享，要求 `time_to_live` 或 `time_to_idle` 至少一项，超限写入返回 `ValueTooLarge` 并让该 key 的旧值失效。后端对照见 [扩容指南](SCALING.md#cache-后端对照) |
| `redis*`、`cluster-backends` | `RedisPlugin` | `redis` | Fred URL parser、pool、startup/command/health timeout、bounded command buffer、reconnect 与可选 TLS/Sentinel/replica/unix socket。`redis.url` 为空串表示不使用 Redis：start 与 ready 直接返回，不提供 `RedisPool`。handler 经 `AppCtxRedis::redis()` 取连接池，未提供时返回 500；命令返回的 Fred 错误写 `.map_err(redis_error_of)?` 转成 `AppErr`，分类见 [redis README 的在 handler 里执行命令](../plugins/redis/README.md#在-handler-里执行命令)。`cluster-backends` 编入 `redis` 与 `task-redis`，并为已选入的 session、cache、security 打开 Redis 后端 |
| `object-store`、`livecell-object-store` | `ObjectStorePlugin::new()`、`ObjectStorePlugin::with_stores(stores)` | `object_store`（`read_buffer_bytes`、`write_buffer_bytes`、`default`、`disks`）、`object_store.s3`、`object_store.local` | 提供 `ObjectStoreClient` 与 capability `ObjectStoreCapability`，具名 disk 见表下；写了 `object_store.local.root` 时用本机目录（与 `object_store.s3` 同配则失败），否则连接 S3 兼容存储的 bucket、region、endpoint 与 `SecretString` 凭据（`bucket`、`region`、`endpoint` 集群内必须一致），单次请求上限 `timeout`（默认 10s，含客户端重试，超时按存储不可用处理）；ready 时做一次有界的根目录列举，失败则启动回滚；`object_store.local.root` 建不成目录或 S3 客户端建不成时 start 以配置错误失败（`ObjectStoreClient::local` 与 `ObjectStoreClient::s3` 返回 `ConfigError`）；`with_stores` 使用调用方构造的存储，不读 `object_store.s3` 与 `object_store.local`；读、写缓冲额度三个构造器都取 `object_store.read_buffer_bytes` 与 `object_store.write_buffer_bytes`，`with_read_buffer_bytes` 与 `with_write_buffer_bytes` 覆盖。handler 经 `AppCtxObjectStore::object_store()` 取句柄，未注册时返回 500；对象 key 是再导出的 `ObjectPath`；句柄提供 `get`、`put`、`delete`、`head`、`get_range`、`exists`、`copy`、`rename`（覆盖已有目标）、`list(prefix, after, limit)`（按 key 字典序一页至多 `MAX_LIST_PAGE` 即 1000 个，返回 `ObjectPage { objects, next }`，`next` 作下一页的 `after`）、`download(path, filename, &headers)` 与 `inline(path, content_type, &headers)`（单段 `Range` 得 206，起点越界得 416，多段与 `If-Range` 不匹配时整段 200；`inline` 只对图片、PDF、音视频白名单类型内联，其余退回附件；都带 `nosniff`）、`signed_url`（无签名器时 `ObjectStoreError::Unsigned`，500 `object_store_failed`）与分段读写 `reader`、`writer`；同开 `multipart` feature 时另有 `FilePartStore::store` 与 `StoredFile`，见 [object-store README](../plugins/object-store/README.md) |
| `http-client` | `HttpClientPlugin::new()` | `http_client` | 提供 `HttpClient` 与 capability `HttpClientCapability`：一个共享连接池。每次尝试的期限 `timeout` 默认 10s、范围 10ms 到 300s，建连期限 `connect_timeout` 默认 3s，另有 `user_agent`。没有外部端点可探，start 成功即就绪，两轮 drain 期间仍可发请求。`testing` feature 下 AppState 里有 `HttpFake` 时，请求先经过它，没有路由匹配的请求缺省失败，`allow_stray()` 才放行。handler 经 `AppCtxHttp::http()` 取绑定当前上下文的句柄，带上 `x-request-id` 与 `traceparent`，每次尝试受 `AppCtx::deadline()` 的剩余时间约束，未注册时返回 500，见 [http-client README](../plugins/http-client/README.md) |
| `templates`、`templates-autoreload` | `TemplatesPlugin` | `templates` | MiniJinja 模板目录 `templates.dir`（默认 `templates`，集群内必须一致）、`AppCtxTemplates::render_template`；`.html`、`.htm` 与 `.xml`（含 `.j2`、`.jinja`、`.jinja2` 后缀）按 HTML 转义，响应 `Content-Type` 按同一规则（html 为 `text/html`，xml 为 `application/xml`，其余为 `text/plain` 且不转义），`render_template` 返回 `Rendered`，模板错误返回 500，见 [templates README](../plugins/templates/README.md) |
| `openapi` | `OpenApiPlugin::new()` | `openapi` | 把经 `Router::api(routes!(..))` 登记的路由生成 OpenAPI 3.1 文档挂在 `openapi.path`，`openapi.docs_path` 设了才挂 API 参考页；`with_document` 并入 `#[derive(utoipa::OpenApi)]` 的安全方案、标签与其余路径；`AppErr` 总在 components 里，见 [openapi README](../plugins/openapi/README.md) |
| `inspect` | `InspectPlugin::new()` | `inspect` | 最近的业务请求摘要记在进程内环形缓冲，运维端口提供 `GET /inspect/requests`；`Logging::init` 自动装上它的 tracing Layer，自装 subscriber 时加 `kxed::plugins::inspect::layer()`；release 构建只在 `inspect.enabled = true` 时记录，见 [inspect README](../plugins/inspect/README.md) |
| `notify` | `NotifyPlugin::new()`，应用通道用 `.with_channel(name, channel)` 登记 | `notify` | 依赖 `SeaOrmPlugin`：`Notification` 类型按 `via` 选站内信、在线推送与应用通道（`Channels::custom(name)`），`ctx.notify(&to, n)` 发送，`.within(&txn)` 随业务事务落库；站内信经 `ctx.notifications(&to)` 分页、计未读、标已读；在线推送与应用通道经 outbox relay 按租约投递，失败退避后进死信，另有 `notify status` 与 `notify dead` 命令；通道名不合规或重复时 `config check` 与启动都以配置错误失败，`HttpChannel`（同时开 `http-client`）另依赖 `HttpClientPlugin`，见 [notify README](../plugins/notify/README.md) |
| `features` | `FeaturesPlugin::new().with_feature(name, rollout)` | `features` | 依赖 `SeaOrmPlugin`：代码里声明开关与缺省放量，`ctx.features()?.is_active(name, scope)` 按 scope 覆盖、全局覆盖、放量的顺序判定，`require_feature` 保护路由；覆盖表 `kxed_features` 由受管任务 `features-refresh` 定期重读，另有 `feature enable`、`feature disable` 与 `feature reset` 命令，见 [features README](../plugins/features/README.md) |
| `settings` | `SettingsPlugin::new()` | `settings` | 依赖 `SeaOrmPlugin`：`#[derive(SettingsGroup)]` 声明的设置组整组带版本存进 `kxed_settings`，`ctx.settings::<T>()` 读取，`ctx.save_settings(&value, version)` 以版本为条件保存；受管任务 `settings-refresh` 定期重读，再开 `livecell-fly` 时有 Fly 设置页 `SettingsPage`，见 [settings README](../plugins/settings/README.md) |
| `i18n` | `I18nPlugin::new()` | `i18n` | 加载 `i18n.dir` 下的 Fluent 目录并提供 `LanguageSetup`，handler 参数 `RequestLanguage` 按 `kxed_locale` cookie 与 `Accept-Language` 协商语言并取文案（只注册 `LivecellPlugin` 时由它提供 `LanguageSetup`），账户偏好经 `prefer` 加入，`switch_cookie` 写语言 cookie；`i18n.dir`、`i18n.default_locale`、`i18n.supported` 集群内必须一致，见 [i18n README](../plugins/i18n/README.md) |
| `seaorm-postgres/mysql/sqlite`、`seaorm-migration` | `SeaOrmPlugin` | `database` | 有界 URL、SeaORM connection pool、startup/periodic health probe、timeout 和 close；`DatabaseConfig::connect()` 让应用在注册 plugin 前按同一配置建池；`seaorm-migration` 再导出 `sea_orm_migration`，并提供 `SeaOrmPlugin::migrate::<Migrator>(lock)` 在发布连接前串行迁移；handler 参数 `Found<E>` 按路径参数取一行，查不到 404，多参数路由按 `RouteBinding::PARAM` 取参数、没有指明时 500 `invalid_path`；实体须实现 `RouteBinding`（`#[tenant]` 实体由宏实现并带租户条件，`#[audit]` 实体由宏实现并排除软删除行，`FoundWithTrashed<E>` 连软删除行一起取）；绑定不做授权，也不按父资源约束 |
| `search` | `SearchPlugin` | `search` | 依赖 `SeaOrmPlugin`，提供 `Search` 句柄：必填 scope 的检索与回表、分组聚合与 UTC 时间分桶、只读原生 SQL、带版本的索引写入；外部引擎与分析库不可达不影响 readiness |

`ObjectStorePlugin` 的具名 disk：`object_store.disks.<name>.*` 每项另有一个句柄，`prefix` 把 key 放进前缀，`read_only` 拒绝写入；全部 disk 打开后才与缺省存储一起发布，任一个打不开时 start 以配置错误失败、已打开的不发布；`object_store.default` 指定 disk 时缺省存储就是它。handler 用 `object_store_of(name)` 取，没有这个 disk 时 500 `state_not_registered`。`mirror_to` 让 `put`、`delete`、`copy`、`rename`、`writer` 与 `FilePart::store` 在主存储成功后同步写镜像 disk（镜像必须可写、不再镜像到别处，不串联）；主存储失败时不碰镜像，镜像失败时主存储不回滚，`mirror_policy = "fail"` 返回 `ObjectStoreError::Mirror`，`"warn"` 返回成功。

handler 会直接 `?` 的官方 plugin 错误都实现 `CallFailure` 与到 `AppErr` 的转换，规则与第 12 节一致：可重试的一律 503（`NotExecuted`，`CallRetry` 会重发），确定结论用固定状态码（`Settled`）。

- `ObjectStoreError`：超时与存储 5xx、连接失败、本机目录所在卷写满 503 `object_store_unavailable`，读缓冲额度（`object_store.read_buffer_bytes`）不够一个完整段或后续段等不到、分片上传等不到写缓冲额度（`object_store.write_buffer_bytes`）时 503 `object_store_busy`（两者 `NotExecuted`），分片上传的合并请求发出后超时 504 `object_store_commit_unknown`（`Indeterminate`，对象可能已出现），对象不存在 404 `object_store_not_found`，写到 `read_only` 的 disk 上 500 `object_store_write_forbidden`，主存储已写入而镜像写失败（`mirror_policy = "fail"`）500 `object_store_mirror_failed`，`variant` 原图不是支持的图片 422 `object_store_invalid_image`，本机目录没有写权限与其余错误 500 `object_store_failed`（这些 `Settled`），响应体固定，存储原文只进日志。
- `HttpClientError`：分类与状态码见第 1.1 节出站 HTTP 一行，`response()` 取回上游 4xx、5xx 的回包，`HttpResponse::retry_after()` 读上游的 `Retry-After`。
- `CsrfError` 见上表 session 行。
- Livecell 的 `RuntimeError` 属于不依赖 `kxed-core` 的 engine，孤儿规则不允许 `From`：`ctx.livecell()?` 句柄的 `notify`、`broadcast`、`broadcast_all` 与 `publish` 直接返回 `AppErr`，直接调 `LivecellRuntime` 时写 `.map_err(runtime_error_of)?`，状态码与浏览器拿到的 Livecell 响应相同，结局未知的 409 是 `Indeterminate`，暂时状态的 503 是 `NotExecuted` 并带 `Retry-After`，见 [LIVECELL 的运行期错误](LIVECELL.md#运行期错误转成-apperr-与-liveerror)。
- SeaORM 的 `DbErr` 直接 `?`：任一 seaorm facade feature 打开 `kxed-core` 的 `sea-orm` feature，core 实现 `From<sea_orm::DbErr> for AppErr`，按数据库返回的错误码分类，不随后端 feature 变化：连接类 503 `database_unavailable`，锁与超时类 503 `database_busy`（两者 `NotExecuted`），执行期断连 504 `database_connection_lost` 与未归类的库错误 500 `database_failed`（两者 `Indeterminate`），唯一与外键冲突 409 `database_unique_violation`、`database_foreign_key_violation`，记录缺失 404 `not_found`（与 `AppErr::not_found()` 相同），后端不支持的操作 `DbErr::BackendNotSupported` 在发出语句之前返回，是 500 `database_backend_unsupported`（四者 `Settled`）。
- SeaORM plugin 自己的错误：`ctx.db_of(name)` 的名字未配置时 500 `database_connection_missing`（接线错误，`Settled`）；`#[lock_version]` 生成的 `model.update_checked(db)` 遇到版本冲突或行已删除时 409 `database_version_conflict`，不写入；实体同时写了 `#[tenant]` 时这个方法是 `model.update_checked(&ctx, db)`，WHERE 另带租户条件，行不在当前租户内同样 409。泛型版本 `lock_version::update_checked` 不带租户条件，租户的泛型版本是 `tenant::update_checked_in`。
- session 用 `kxed::plugins::session::Session` extractor，方法直接返回 `SessionError`：backend 故障 503 `session_unavailable`，编解码失败 500 `session_invalid`。响应文本固定，原文不进响应。路由 layer `session_block` 在 `wait` 内取不到同一 session 的租约时 429 `session_busy`，带 `Retry-After: 1`，handler 不执行；取租约时 backend 故障同样 503 `session_unavailable`。
- 两步登录（`ctx.two_factor_login()?`）直接返回 `AppErr`：`TwoFactorLogin::open` 收到被改过、过期或属于其他 guard 的 challenge 时 401 `invalid_login_challenge`；`PendingLogin::verify` 发现账户当前的安全戳与 challenge 签发时不同（改过密码、停用或删除）时同样 401 `invalid_login_challenge`，本账户在 `TWO_FACTOR_QUOTA` 窗口内失败满额时 429 `rate_limited`，收到不符、重放的码或账户没启用 TOTP 时 401 `invalid_two_factor`。

| 错误 | 变体 | HTTP 状态 | code |
|---|---|---|---|
| `CacheError` | `Unavailable`：确定未执行（读与幂等写失败，或计数与条件写在发出前被拒绝；进程内锁表已满时新 key 的取锁），`NotExecuted` | 503 | `cache_unavailable` |
| `CacheError` | `Indeterminate`：Redis 后端的 `increment` 与 `insert_if_absent` 在命令发出后超时或断连，`Indeterminate`，不能原样重发 | 504 | `cache_indeterminate` |
| `CacheError` | `ValueTooLarge`、`KeyTooLarge`、`NotACounter` | 413、400、409 | `cache_value_too_large`、`cache_key_too_large`、`cache_type_mismatch` |
| `RedisError` | `Unavailable`：`redis_error_of` 转换的 Fred 命令错误里确定未执行的一类，`NotExecuted` | 503 | `redis_unavailable` |
| `RedisError` | `Indeterminate`：命令发出后超时、断连、被取消，或回包无法归类，`Indeterminate` | 504 | `redis_indeterminate` |
| `RedisError` | `Rejected`、`NotFound`（两者 `Settled`） | 500、404 | `redis_rejected`、`not_found` |
| `SearchError` | `Unavailable` | 503 | `search_unavailable` |
| `SearchError` | `InvalidRequest`（message 是给调用方的说明） | 400 | `search_invalid_request` |
| `SearchError` | `Unsupported`、`Engine`（`Engine` 响应体固定 `internal error`，原文只写日志） | 501、500 | `search_unsupported`、`search_failed` |
| `FeaturesError` | `Denied`：`require_feature` 判定开关对当前请求关闭，响应体带 code，能与未匹配路由的 404 区分 | 404 | `feature_denied` |
| `FeaturesError` | `InvalidScope`、`OverridesExhausted`（覆盖表已满，只能改写已有的行） | 400、409 | `feature_invalid_scope`、`feature_overrides_exhausted` |
| `FeaturesError` | `Unavailable`：覆盖表所在的库不可达，`NotExecuted` | 503 | `feature_unavailable` |
| `FeaturesError` | `UnknownFeature`（名字没有经 `with_feature` 声明）、`Storage`（响应体固定 `internal error`）、`NotRegistered` | 500 | `feature_not_registered`、`feature_failed`、`state_not_registered` |
| `SettingsError` | `VersionConflict`：保存时带的版本不是当前版本，存储不变，`Settled` | 409 | `settings_version_conflict` |
| `SettingsError` | `TooLarge`：整组序列化后超过 `MAX_SETTINGS_BYTES` | 422 | `settings_too_large` |
| `SettingsError` | `Unavailable`：取不到连接、读取时断连，或语句被锁等待、死锁、序列化冲突拒绝，语句没有生效，`NotExecuted` | 503 | `settings_unavailable` |
| `SettingsError` | `Indeterminate`：保存的语句发出后断连，可能已经写入，重读核对版本后再改，不原样重发，`Indeterminate` | 504 | `settings_indeterminate` |
| `SettingsError` | `Storage`（响应体固定 `internal error`） | 500 | `settings_failed` |
| `NotifyError` | `Unavailable` | 503 | `notify_unavailable` |
| `NotifyError` | `InvalidRequest`（message 是给调用方的说明） | 400 | `notify_invalid_request` |
| `NotifyError` | `Storage`（响应体固定 `internal error`，原文只写日志）、`NotRegistered` | 500 | `notify_failed`、`state_not_registered` |
| `AuthError` | `Invalid`、`Unauthorized`、`Capacity` | 400、401、429 | `auth_invalid_request`、`unauthorized`、`auth_capacity_exceeded` |
| `AuthError` | `Unavailable` | 503 | `auth_unavailable` |
| `PasswordVerifyError` | `InputTooLong`、`HashRejected`（响应体固定 `internal error`） | 400、500 | `password_too_long`、`password_hash_rejected` |
| `PasswordVerifyError` | `Busy`、`Unavailable` | 503 | `password_busy`、`password_unavailable` |
| `TotpError` | `InvalidSecret`（响应体固定 `internal error`）、`Unavailable`（取不到系统随机数，`NotExecuted`） | 500、503 | `totp_invalid_secret`、`random_unavailable` |
| `AuthorizationError` | `Forbidden`（只由 `authorize` 返回）、`InvalidRequest`、`GrantsUnavailable`、`GrantsInvalid` | 403、400、503、500 | `forbidden`、`authorization_invalid_request`、`authorization_unavailable`、`authorization_invalid_grants` |
| `CsrfError` | `Rejected`、`Unavailable` | 403、503 | `csrf_token_mismatch`、`csrf_unavailable` |
| `RateLimitError` | `Limited`：handler 内 `RateLimiter` 的 `check`、`hit` 超出额度或 `RateStatus::ensure_remaining` 时额度已用完，带 `Retry-After`（整秒向上取整），`Settled`，立即重发得到同样的拒绝 | 429 | `rate_limited` |
| `RateLimitError` | `Unavailable`：Redis 出错或超过 `security.rate_limit.backend_timeout`，或进程内计数表已满，带 `Retry-After: 1`，`NotExecuted`：调用方的业务没有执行，重发安全；Redis 超时时脚本可能已经执行，这次额度可能已扣，重发只会让限流更严，不会放出额外请求 | 503 | `rate_limit_unavailable` |

HTTP plugin 只在启动时向固定 pipeline stage 注册 transform：`ErrorPages -> Security -> Session -> Authentication -> Authorization -> ApplicationHooks`。ErrorPages、Security、Session、Authentication 和 Authorization 每个 stage 最多一个 provider；同一 custom plugin 的 ApplicationHooks 也只能注册一次。PluginManager 按 stage 和依赖 rank 生成 Axum/Tower graph；一个 ApplicationHooks plugin 的 layer 只在路由所在 plugin 依赖它时覆盖这些路由。seal 后拒绝新增 transform，因此请求热路径不取得 plugin registry lock。

维护 stage 不占 provider 位，固定套在 Security 外侧，只包公网业务 graph 与独立 WebSocket graph：`./app down` 之后，共用 Task 存储（没有打开 Task 存储时是同一 SQL 业务库，也没有业务库时是同一工作目录）的进程在一个 `tasks.storage.poll_interval`（缺省 100ms；状态在业务库时是 1s）内对业务路由、未匹配路径与 WebSocket upgrade 回 503、code `maintenance`，带 `Retry-After`（`--retry`，缺省 60），已建立的 WebSocket 不断开；`/healthz`、`/readyz`、`/metrics` 与 management 端口不经过它，`/readyz` 维护期间保持 200。状态来自 `TaskService::maintenance_updates()`，由队列控制的刷新循环读控制行时一并发布；`App::maintenance_page` 替换响应体，放行 cookie 与读取失败时的取舍见 [维护模式](../crates/kxed/src/protocol/http/maintenance/README.md)。

框架在公开 HTTP 和独立 WebSocket Router 上提供同一个 `RequestContext`，以共享 `Arc` state 携带 request id、开始时间、deadline（准入时刻加 `server.http.handler_timeout`，等待请求体时不顺延，所以不晚于 handler 期限）、cancellation、App state 和一次性设置的 `IdentitySet`（每个 guard 至多一个 `Identity`，`identity()` 取 primary guard）。身份字段与 metadata 有固定数量和长度上限；clone 共享 allocation。`Identity` 的序列化形状只含 guard、subject、tenant、scheme 与 metadata，认证会话、凭据标识（JWT 的 `jti`）与到期时刻不序列化；它不实现 `Deserialize`，Task payload 用 `identity.for_task()` 得到的 `TaskIdentity`，读回时按同一组上限校验并拒绝未知字段；`TaskIdentity` 只在框架解 Task 与 Resident payload 时能反序列化，请求体与 Event payload 里出现它时解码失败。

Auth plugin 按 percent-decode 后的路径使用最长 path rule 决定 anonymous/required 与 primary guard，无法唯一解码的路径返回 400。token 与 session 每次复查服务端认证记录，可选 JWT 的验证规则在启动期编译。业务 session 登出撤销认证记录，无状态 JWT 不受此撤销影响。Password verifier 用 semaphore 限制并发，并在 `spawn_blocking` 中执行 Argon2。

Authorization plugin 按 percent-decode 后的路径用最长 path rule 区分 public/protected，无法唯一解码的路径返回 400，缺失 identity 返回 401，auth 标记为认证存储不可用的缺失 identity 与 engine 不可用返回 503，策略拒绝返回 403，各自的 code 见第 5.1 节的认证与授权拒绝表；直接 service 调用也只接受大写 HTTP method，策略 wildcard 不能伪装成请求 action。

Security 的请求级合同如下，键名、默认值与 layer 顺序见 [`plugins/security/README.md`](../plugins/security/README.md)：

| 条件 | 行为 | 指标 |
|---|---|---|
| 请求体超过 `security.max_body_bytes`（默认 2MiB） | 413；同一上限装成 axum `DefaultBodyLimit`，`Json`、`Bytes`、`String`、`Form` extractor 跟随它 | `kxed_security_reject_total{reason="body_limit"}` |
| 来源 key 超出全局速率，或命中 `security.rate_limit.routes` 中最长前缀的一档后超出该档速率 | 429，带 `Retry-After`；进程内后端两档都按进程计数，N 个副本时整个部署的上限是 N 倍，Redis 后端全部进程扣 Redis 里的同一个计数 | `{reason="rate_limit"}` |
| Redis 限流后端出错或超过 `security.rate_limit.backend_timeout`；进程内分档计数表与溢出表都满时的新来源，或主表已满时 `with_rate_limit_key` 给出的新 key | 503，带 `Retry-After: 1`；不放行，否则每个进程各自不受限，或填满计数表的一方绕过分档额度 | `{reason="rate_backend"}` |
| `trusted_proxy.policy = unset`（默认）或 `peer` | 来源 key 取连接对端 IP；进程内全局限流把它 hash 到 `rate_key_buckets` 个 bucket，分档限流按来源的 64 位 hash 各自计数，每档最多 65536 个来源；主表满后新来源按所在网段（IPv6 /48、IPv4 /24）进同额度、同容量的溢出表计数，溢出表也满，或 key 来自 `with_rate_limit_key` 时返回 503（`rate_backend`）；host 没有注入 `ConnectInfo` 时共用一个 key。带 `X-Forwarded-For`、`X-Real-IP` 或 `Forwarded` 的请求另计一次，每进程每 60 秒至多一条 warn | `kxed_security_forwarded_header_ignore_total` |
| `trusted_proxy.policy = forwarded_headers` | `trusted_proxy.cidrs` 为空时只信任单层可信代理，取 `X-Forwarded-For` 的最右一项，缺失时取 `Forwarded` 最后一个元素的 `for=`，两者都缺才取 `X-Real-IP`；`cidrs` 非空时连接对端不在其中的请求按对端计（带转发头的计入 `kxed_security_forwarded_header_ignore_total`），对端在其中时从右向左跳过 `cidrs` 内的地址取第一个不可信地址，整条链都可信时取最左项；三个 header 合计超过 2048 bytes 或途经的一项无法解析时 503，不回落到连接对端。同一结论写进请求扩展，handler 的 `ClientIp` 与 `AppCtx::client_ip()` 读到同一个地址 | `{reason="forwarded_header"}` |
| `trusted_proxy.cidrs` 非空而 `policy` 不是 `forwarded_headers`、条目既不是 IP 也不是 CIDR，或超过 64 项 | 预检与启动都失败，错误给出下标，不回显条目原值 | 无 |
| 注册了 SecurityPlugin、业务端口绑定在回环之外且 `trusted_proxy.policy = unset` | 启动失败，错误写明键名与 `peer`、`forwarded_headers` 两种选法 | 无 |
| GET、HEAD、OPTIONS、TRACE 以外的方法（`security.csrf.enabled`，默认开）：带 `Sec-Fetch-Site` 但不是 `same-origin`、`none` 且 `Origin` 不在 allowlist；或无该头而 `Origin` 跨源且不在 allowlist；或两者都缺而请求带 `Cookie` 头 | 403；两者都缺且不带 `Cookie` 的请求放行 | `{reason="csrf"}` |
| WebSocket upgrade 缺 `Origin` 或 `Origin` 跨源且不在 allowlist（`security.cors.enforce_websocket_origin`，默认开） | 403；同源按 `Origin` 的 host 与端口等于 `Host` 判定，不比较 scheme，部署入口必须转发原始 `Host` | `{reason="websocket_origin"}` |
| `security.trusted_hosts` 非空，请求去掉端口后的主机名（`Host`，没有时取 URI authority）不在表里，或缺主机名、带多个 `Host` 头 | 400 `http_host_denied`，在 Security stage 最先判定，不消耗限流额度；运维端点不检查 | `{reason="host"}` |
| `security.trusted_hosts` 的条目不是主机名、IP 字面量或 `*.后缀`，或超过 64 项 | 预检与启动都失败，错误给出下标，不回显条目原值 | 无 |

`kxed_security_reject_total` 的 reason 只有上表七个，`SecurityRejectReason` 是 `#[non_exhaustive]`。整条 handler 的执行期限不属于 Security，由核心 `server.http.handler_timeout` 约束（第 5.1 节）。Cache 同时约束 weighted bytes 与低 payload entry 数，Redis 和 SeaORM 连接 URL 最多 8192 bytes 且错误不回显 secret。各官方 plugin 的全部 typed key、默认值和组合边界由其 package README 定义，并经过同一个 `ConfigRepository` fail-closed 校验。

进程内 store 在 N>1 下按进程分裂，框架按「启动时已在集群中则 fail-closed，运行期才进入集群则 warn 加指标」处理。`App::start()` 向 plugin state 注入 `ProcessTopology`，`is_clustered()` 为真表示 `fabric.seeds` 非空或运行期已在成员投影里观察到远端成员；它只升不降，对端离开后仍为真。`CachePlugin` 据此 provide `CacheScope`，`SessionPlugin` provide `SessionStoreScope`，两者的 `locality()` 按实际选中的后端取 `ProcessLocal`（进程内）或 `Shared`（Redis、共享数据库的 `SqlSessionStore`）；`SessionPlugin::backend()` 传入的自定义后端是 `CallerDefined`，框架不做判定。运行期不摘 readiness：集群刚组成时全部进程会同时变成 clustered，摘掉会让全部副本一起下线。

进程内实现的承认只有一个键 `fabric.allow_process_local`（`KXED__FABRIC__ALLOW_PROCESS_LOCAL`），取值是名字列表或逗号文本，合法名字为下表的 `session`、`cache`、`rate_limit`、`task_storage`、`search`、`auth` 与 `object_store`，未知名字启动失败并在报错里列出全部合法名。

下表「启动时已在集群中」一列由同一个判定产生：plugin 实现 `Plugin::process_local_surfaces`，按配置与注册清单（`ProcessLocalProbe`）报出会选用的进程内实现，框架在每个 plugin 的 build 之前把结果交给 `ProcessTopology::check_process_local`，plugin 自己不调用；`config check` 预检对本 App 注册的 plugin 调用同一组函数，带 `fabric.seeds` 时得出与启动相同的错误。Session、Cache 与限流的后端只由各自的 `backend` 配置决定，注册了 `RedisPlugin` 或 `SeaOrmPlugin` 不改变选择；显式选的共享后端缺依赖时预检与启动给出同一条错误。

| 存储 | 启动时已在集群中 | 运行期才进入集群 | 承认名 |
|---|---|---|---|
| Cache 的进程内后端 | plugin start 失败 | warn 一次，`is_degraded()` 为真，`kxed_cache_degraded` 置 1 | `cache` |
| Session 的进程内后端或内存 SQLite | plugin start 失败；`sql` 传入内存 SQLite 时 build 失败 | warn 一次，`is_degraded()` 为真，`kxed_session_store_degraded` 置 1 | `session` |
| 限流计数的进程内后端 | plugin start 失败 | warn 一次；`kxed_security_rate_limit_process_local_clustered` 在进程内后端处于集群中时为 1，承认不清零它 | `rate_limit` |
| Task 存储（`TaskStoreScope`，经 `kxed::task::storage` 读取）：`SqliteInMemory` 或 `SqliteRelativePath` | `TaskPlugin` 在 build 阶段拒绝启动，此时尚未连接存储 | warn 一次，`kxed_task_storage_degraded` 置 1 | `task_storage` |
| Search 的 `search.engine = memory` | plugin start 失败 | 写一条告警，见 [`plugins/search/README.md`](../plugins/search/README.md) | `search` |
| 认证存储：`MemoryAuthStore` 或内存 SQLite 的 `SqlAuthStore`，按 `AuthStore::is_process_local()` 判定 | `AuthPlugin` start 失败 | 写一次 warn，没有 gauge | `auth` |
| 对象存储：`ObjectStorePlugin::memory()`、`with_stores(ObjectStoreClient::memory())`，或 `ObjectStorePlugin::new()` 读到 `object_store.local.root` | `ObjectStorePlugin` build 失败 | 写一次 warn，没有 gauge | `object_store` |
| Livecell `UploadHandler` 声明 `ProcessLocal` | 启动失败 | 声明不是 `Shared` 时写日志，`kxed_livecell_upload_store_degraded` 置 1，见 [`LIVECELL.md`](LIVECELL.md) | 无，改为写共享存储 |

Task 存储的 `Memory`（显式内存模式）经 Fabric 路由与 owner 查询，结果跨进程可见，不判为分裂；`SqliteAbsolutePath` 与 `Shared` 不判定为分裂，`CallerDefined` 不判定。Task 存储的故障或分裂只体现在 Task 自己的错误、指标与告警上，不摘 `/readyz`：摘掉会让与 Task 无关的 HTTP 与 WebSocket 在全部副本上一起下线，而存储恢复后已接纳的任务按租约继续执行。

分裂有两条出路，后果不同。换成全集群可读的 store（注册带 `redis.url` 的 `RedisPlugin` 并把对应的 `backend` 写成 `redis`、共享数据库上的 `session.backend = "database"`、自带共享后端的 `backend`、共享的 Task 数据源）之后语义在任意进程上一致，代价是每次读写都变成一次外部调用。在 `fabric.allow_process_local` 里列名只表示显式承认这是有意为之：集群中启动不再失败，运行期进入集群也不写 warn、不置 gauge（限流 gauge 除外），行为不变。cache 的命中率仍按进程数摊薄且一个进程上的失效到不了其他进程，session 仍会在请求落到另一个进程时返回空会话、并在进程重启时丢光该进程持有的全部会话，限流上限仍是配置值乘以进程数。

CSRF 有两层：SecurityPlugin 的无状态判定（上表）覆盖全部非安全方法；SessionPlugin 的同步器令牌由路由按需用 extractor 或 `verify_csrf` 校验，token 存在 session 里，登录轮换 session 时作废，用法见 [Session README](../plugins/session/README.md#csrf-token)。Livecell 协议与 Fly 账户表单另有自己的 token 校验。框架不提供 OIDC redirect/callback/PKCE/state/JWKS discovery，需要时由独立 Plugin 在固定 request pipeline 中完整实现。

`testing` feature 从 facade 公开 `kxed::testing::PluginHarness`。测试可以注入 typed config、initial typed state、plugin registry 与 shutdown timeout，启动真实 `build/start/ready`，并与 facade 一样在 `start` 与 `ready` 之间 seal WebSocket 路由表，读取 state、health 和 status，通过 harness 取得完成 pipeline 的 HTTP/WebSocket Router，再走完整 drain/shutdown。测试必须验证公开行为、生命周期和错误结果，不以读取源代码文本或注释作为产品正确性证据。

同一 feature 下的 `kxed::testing::HOSTILE_RETURN_PATHS` 是框架自测用的恶意回跳样本：百分号编码的站外绝对地址、协议相对地址、反斜杠与带 TAB、LF、CR 的写法，解码后都应被 `local_return_path` 拒绝。自写登录 handler 或 plugin 的 `after_login` 把每一条放进 `return_to` 请求，断言跳回站内缺省页，样本随框架更新。

整个应用用 `kxed::testing::TestApp::start(app)` 启动。`kxed::testing::config()` 返回测试配置：Fabric、HTTP、TCP、UDP 绑 `127.0.0.1:0`，不读配置文件与环境变量；Task 存储与部署同一规则，只把 `tasks.storage.url` 与业务库都没写时的缺省文件换成内存 SQLite，所以应用有 Task 声明或 durable 订阅者时，只覆盖 `database.url`（不是 `sqlite::memory:`）的测试沿用业务库，`.within(&txn)` 直接可用；条件见第 7.9 节的「存储何时打开」。`.within(&txn)` 的提交与发布异步进入 `submissions`、`emitted` 记录，`TestApp::wait_until(what, f)` 以 `EVENT_LIMIT` 为上限等到 `f` 成立，超时 panic 并写出 `what`。没有调用 `App::config` 时 `TestApp` 使用它；测试要给某个键赋值时在它上面 `with_override` 再交给 `App::config`，传入的 loader 原样生效。`kxed::testing::ephemeral(loader)` 在任意 loader 上叠加同一组绑定覆盖与 Task 存储缺省值，读配置目录的测试用它保留目录里的键；`config()` 等于 `ephemeral(ConfigLoader::testing())`。

`TestApp` 的 `get`、`post`、`put`、`patch`、`delete`、`request` 与 `get_json`、`post_json`、`put_json`、`patch_json`、`delete_json` 返回 `TestRequest`，`.await` 后得到读完响应体的 `TestResponse`；`TestRequest::send()` 返回未读响应体的 `reqwest::Response`。`TestResponse` 的断言是同步方法，失败时 panic，消息带状态码与截断到 2048 字节的响应体：`assert_status`、`assert_json`（子集匹配，数组按位置且长度相同）、`assert_json_path`（RFC 6901 pointer）、`assert_error_code`（响应体 `error` 字段）、`assert_header`、`assert_see` 与 `assert_dont_see`（响应体文本）、`assert_redirect`（3xx 且 `Location` 相等）；测试客户端不跟随重定向。`TestRequest` 的 `with_token` 与 `json` 和出站 `HttpRequest` 同名。以下四者都返回 `TestClient`：

- `client()`：匿名客户端；`TestClient::with_token(token)` 给它带上给定 bearer，写 `app.client().with_token(token)`。
- `acting_as(principal)`、`acting_as_on(guard, principal)` 与 `acting_as_from(principal, ip, user_agent)`（feature `auth`）：经 `AuthSessions::issue_token` 签发真实 token，被拒时 panic。
- `session_client()`：保存 cookie，并给每个请求补同源 `Origin`。

`submissions::<T>()` 返回带 `priority`、`run_at`、`key`、`deadline`、`exclusive`、`unique` 的 `Submission<T>`，其中 `run_at` 按应用时间记录。`assert_submitted`、`assert_submitted_times`、`assert_nothing_submitted` 失败时按 JSON 列出实际记录。`tasks()?` 返回本进程的 `TaskService`，与 handler 里的 `ctx.tasks()?` 是同一个方法。`drain_tasks()` 等到积压里没有排队与执行中的记录；`perform(task)` 提交一个 Task 并返回结局，两者上限都是 `EVENT_LIMIT`。

`broadcasts::<E>(topic)` 与 `pushes::<E>(uid)` 返回 `start` 之后本进程 `ctx.broadcast`、`ctx.push` 返回 `Ok` 的 `E`，按投递顺序；没有连接加入 topic、对方离线（`Ok(false)`）也算，返回错误的不在内。Event、broadcast 与 push 各有三个断言，与 Task 的三个一一对应：`assert_emitted`、`assert_broadcast`、`assert_pushed` 要求至少一条记录满足条件，`assert_emitted_times`、`assert_broadcast_times`、`assert_pushed_times` 核对同一目标上的条数，`assert_nothing_emitted`、`assert_nothing_broadcast`、`assert_nothing_pushed` 要求全部类型与目标上都没有记录；失败时按 JSON 列出实际记录。`clock()` 返回 `TestClock`。

`TestClock` 控制 `kxed_core::clock::now()`（handler 里是 `ctx.now()`）：

- 按它判断：签名过期，认证记录与身份过期，进程内限流（handler 的 `RateLimiter` 与分档限流），Task 提交的 `.at`/`.deadline` 换算。
- 仍按各自时钟判断：Task 存储的到期，Cron occurrence，Redis 与全局限流，JWT `exp`，`SessionPlugin` 会话过期，tokio 定时器。
- Task 与 Cron 不跟随 `TestClock`：SQL 存储在同一个 SQL 时间表达式（SQLite 的 `unixepoch('subsec')`）上同时判断到期、租约与保留期，让它跟随前移会把执行中记录的租约一起判为过期，测试里的接管与部署不同。Cron 用 `tasks()?.trigger_cron(id)` 立即触发，延迟 Task 用 `perform(task)` 执行逻辑、用 `Submission::run_at` 断言执行时刻。

`TestWs` 有 `send_json`、`recv_json`、`assert_receive_json`、`assert_no_frame`。

Fly 的 `AccountError` 不实现到 `AppErr` 的转换：`kxed-livecell-fly` 不依赖 `kxed-core`，两个 crate 之间写不出这个 `From`；host adapter 的 `FlyAccounts` 与 `FlyAdmin` 的方法因此直接返回 `AppErr`，用同一张表，Store 里写 `.map_err(into_resource_error)?`。host adapter 的 `FlyAccounts` 给出两种 `FlyAdmin`：handler 代登录者写入用 `ctx.fly_accounts()?.admin_of(&viewer).await?`，等价于 `admin_for(actor)?` 加上 `actor` 由 `actor_of(&viewer).await?` 取得，按调用者的授予上限与运维范围判定，越权是 403；命令、Seeder 与没有登录者的 handler（自助注册）用不带调用者的 `admin()?`。两者都不判定调用者能不能用这个入口，那由 Resource 的 `access` 或 `require_role` 先判定；`FlyAdmin` 的方法已经返回带状态码的 `AppErr`，状态码表见 [Fly 的账户运维命令](FLY.md#账户运维命令)。

框架保留以下 HTTP 路径：

- `GET /healthz` 返回进程存活状态。
- `GET /readyz` 在 listener 和内部运行时可接流量、且（对发布 `resident_hosting` 的进程）放置面没有连续 degraded 超过 30 秒时返回 200，否则返回 503。30 秒抖动窗口只在放置面曾经收敛过之后才生效，冷启动到第一次非 degraded 判定之前直接返回 503。活节点数超过产品上限不影响这个判定。
  - 503 的正文首行是 `not ready`，其后每行一条 `reason: <原因>`，原因取 `starting`、`draining`、`fabric not accepting`、`plugin <name>`、`plugin admission closed`、`health check <name>`、`placement degraded`、`resident takeover pending`、`runtime task failed`、`transport task exited`；plugin 与检查的原因只给名字，不带错误原文。
  - `App::health_check(name, check)` 登记的检查在全图 Active 后每隔 `health_checks.interval` 运行一次，单次受 `health_checks.timeout` 约束，返回 `Err`、超时或 panic 都算失败；连续 `health_checks.failure_threshold` 次失败后按 `not_ready_soft` 摘 readiness 并给出 `health check <name>`，一次成功恢复，不关闭 admission；停机时随 plugin 的 service task 停止。
  - 承载 Resident 的进程（`fabric.is_resident_hosting()` 为真）在接管门控（`kxed_placement_takeover_settled`）第一次放行前返回 503，原因是 `resident takeover pending`；放行后锁存，租约恢复不再摘 readiness，因此 200 之后本进程名下的冷激活已经放行。单进程（seeds 为空且没见过远端成员）与不承载 Resident 的进程恒满足这一条。接管跨度与理由见 [`RESIDENT.md` 第 5.3 节](RESIDENT.md#53-租约与-degraded)。配置了 `server.management.bind` 时三个运维路径只在 management 端口应答。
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
- 连接所在进程退出时客户端负责重连，kxed 不热迁移 socket。
- 没有用 `App::tcp` 或 `App::udp` 注册的名字不绑定 listener，`Running::tcp_addr(name)` 或 `udp_addr(name)` 返回 `None`。

handler panic 的隔离以 unwind 为前提：HTTP 返回 500、计入 `kxed_handler_panic_total`、连接继续服务，WebSocket、TCP、UDP、Event、Task、Resident 与 dispatch 的 panic 边界同样依赖 `catch_unwind`。应用 profile 设 `panic = "abort"` 时任一 handler panic 都会结束整个进程，readiness 与第 13 节的停机合同不再成立，kxed 应用不得使用 abort；这样构建的 binary 启动时写一条 target 为 `kxed::runtime` 的 warn（`the binary is built with panic = "abort": a panic in any handler terminates the whole process instead of failing one request`）。被兜住的 panic 以 `ErrorOrigin::Panic` 交给 `App::report_errors` 注册的 reporter，只带 surface 与源码位置。

N>1 的外部入口由 NGINX、Caddy、AWS Load Balancer、Kubernetes Service、Gateway API 或 Ingress 等部署设施提供。外部 LB 是部署选择，不是 N=1 启动前提。

## 5. HTTP 和 WebSocket

### 5.1 HTTP

HTTP 表面直接复用 axum。

- `Router` 支持 `route`、`get`、`post`、`put`、`patch`、`delete`、`any`、`group`、`layer`、`ws`、`ws_with_protocols`（WebSocket 路由，见第 5.2 节）、`fallback`、`from_axum`、`into_axum`、`map_axum`、`merge_axum` 和 `nest_axum`；`Router::into_axum` 返回 `Result<kxed::axum::Router, String>`。
- `group(prefix, |group| ..)` 的闭包拿到 `RouteGroup`（`Router<Grouped>`，顶层是缺省的 `Router<TopLevel>`），路径接在前缀之后，组内路由逐条进 `routes` 命令的路由表。

中间件在顶层、组与单条路由上都写 `layer`，规则只有一条：包住所在的整个范围，与书写位置无关，同一范围的多个 `layer` 按书写顺序执行，外层范围先执行；都以 `route_layer` 语义套上，未匹配的请求与 `fallback` 不经过它，中间件可以直接取 `AppCtx`。组的 `layer` 在闭包返回后套在整组的 HTTP 路由上；顶层的 `layer` 在运行时组装（与 `into_axum`）时套在全部业务 HTTP 路由上，含 `map_axum`、`merge_axum`、`nest_axum` 合入的路由，不含静态目录、WebSocket 路由与 plugin 路由。

`map_axum`、`merge_axum`、`fallback` 改写整张 axum graph，只在顶层，写进组里是编译错误；写了 `layer` 的范围里不能登记 WebSocket 路由，没有 HTTP 路由的范围不能写 `layer`，顶层与组同一条规则，都是启动错误；同时要 WebSocket 与全局中间件时把 HTTP 路由和 `layer` 放进 `group("", ..)`。`route` 的第二个参数是 `impl IntoMethodRoute`，只有 `MethodRoute` 实现它，传入 axum `MethodRouter` 时编译报错写出改法。按角色或权限保护路由用 `kxed::access::require_role(role)` 与 `require_permission(permission)` 这两个 layer，判定与 `ctx.require_role` 相同。

`MethodRoute::layer` 与组的 `layer` 同一语义：包住这条路由的全部方法，与写在链上的位置无关，`get(a).layer(x).post(b)` 的 GET 与 POST 都经过 `x`；多个 `layer` 按书写顺序执行；未登记的方法不经过它，405 不变。`any(..)` 与 `MethodRoute::from_axum(..)` 的路由没有方法表，中间件包住整条路由。

prelude 重导出 `Path`、`Query`、`Json`、`Form`、`PageQuery`、`CursorQuery`、`ClientIp`、`Collection`、`StatusCode` 及常用 method routing function，`ClientIp` 是客户端 IP（SecurityPlugin 按可信代理还原，否则为连接对端），`AppCtx::client_ip()` 返回 `Option<IpAddr>`：HTTP 请求里与 `ClientIp` 同值，WebSocket 连接上是握手请求的地址（同 `Ws::client_ip()`），Task、Cron、Event 与业务 TCP/UDP 上为 `None`，`kxed::http::extract` 再导出同一组 extractor 与读 `Idempotency-Key` 请求头的 `IdempotencyKeyHeader`（按调用方加作用域前缀，见第 7.4 节），解析失败的响应见下文的拒绝表；直接写 `kxed::axum::Json` 等 axum 原生 extractor 时得到 axum 的 text/plain 拒绝；打开 `multipart` feature 时另有 `Multipart`、`FileRule`、`FormPart`、`FilePart` 与 `MultipartError`。

`App::routes` 的路由表不带 axum state，两处都不导出 axum 的 `State`：业务依赖用 `App::provide` 放入，handler 用 `ctx.state::<T>()` 或 `ctx.require_state::<T>()?` 读取；自带 `with_state` 的 axum Router 经 `merge_axum` 挂进来时，在自己的模块里写 `kxed::axum::extract::State`。

HTTP handler 需要运行时通知能力时提取 `AppCtx`；因为 axum 的 body extractor 必须最后出现，`AppCtx` 应放在 `Json` 等 body extractor 之前。WebSocket handler 收到 `Ws`，业务 TCP handler 收到 `Tcp`，业务 UDP handler 收到 `Udp`（见第 6 节）。

#### 业务上下文

下面全部上下文都实现 `AsRef<AppCtx>`，`use kxed::prelude::*` 之后写法相同：

- 读依赖与配置：`app()`、`state::<T>()`、`require_state::<T>()?`、`config::<C>()?`、`environment()?`。
- 按身份放行：`require_identity()`、`require_identity_of(guard)`、`grants()`、`grants_of(guard)`、`require_role(role)`、`require_permission(permission)`，都来自匿名引入的 `kxed::app::AppCtxAccess`，`Ws`、`TaskCtx`、`ResidentCtx` 上同样可调用，没有请求的上下文返回 401。身份与权限方法在全部上下文都是 async，写 `.await?`；HTTP 请求上直接用准入时认证的身份，`Ws` 连接上的身份与权限方法会复查认证记录，见 [AUTH 撤销与活动](AUTH.md#撤销与活动)。
- 出站调用：直接写 `submit`、`emit`、`resident`、`push`、`broadcast` 与 `#[dispatch]` 函数（第 12.1 节）。
- 辅助函数：只收 `&AppCtx` 的业务辅助函数一律传 `ctx.app()`，对任何上下文都成立；经 `ws.app()` 传入的 `&AppCtx` 是同一个连接上下文，身份检查同样复查。

| 上下文 | 传入方式 | 请求身份 |
|---|---|---|
| `AppCtx` | HTTP extractor、`#[on]` 与 `#[dispatch]` 的首参 | 带当前请求的 `RequestContext`；`#[on]` 与 `#[dispatch]` 函数体内没有请求 |
| `Ws` | WebSocket handler 参数 | `identity()` 来自 upgrade 请求 |
| `ChannelCtx` | 频道规则 `.channel(..)` 与 `.presence_info(..)` 回调的首参 | 订阅方连接或请求上的身份，长连接的复查见 [AUTH 的撤销与活动](AUTH.md#撤销与活动) |
| `Tcp`、`Udp` | 业务 TCP、UDP handler 参数 | 无，身份由业务协议建立 |
| `ResidentCtx` | `activate`、`handle`、`tick`、`deactivate` 的 `&ResidentCtx` | 无 |
| `TaskCtx`、`MapCtx`、`ReduceCtx` | Task handler 的引用参数，`#[on(E, durable)]` 订阅者可以写 `&TaskCtx` 首参 | 无，审计操作者随任务传递 |
| `Running` | `App::start()` 的返回值 | 无 |

读取 state 的两种写法：

- `require_state::<T>()` 返回 `Result<Arc<T>, AppErr>`，直接 `?`：缺失是装配错误，返回 500、code `state_not_registered`、响应体固定 `internal error`，日志写出类型名、业务调用行与改法（`App::new().provide(value)` 或在 Plugin 里 `PluginRun::provide`）。
- `state::<T>()` 返回 `Option<Arc<T>>`，用于可选依赖。

`AppCtx` 自己的 `state`、`require_state` 与 `config` 是固有方法，只依赖 `kxed-core` 的 plugin 不 import trait 也能调用。上下文不实现 `Deref<Target = AppCtx>`：Task 与 Resident 上下文没有请求，`identity()` 这类请求方法在它们上面不存在，不会静默返回空。

Livecell 页面上下文与 Plugin 生命周期上下文不在此列，各自的取法见 [`LIVECELL.md`](LIVECELL.md#页面动作调用-kxed-能力) 与第 3.1 节；Livecell 页面动作用 `LivecellAppCtx::call` 调用 kxed 能力，结果在页面 `event` 里直接 `?` 成 `LiveError`，在 Fly Resource service 里直接 `?` 成 `ResourceError`。

`MapCtx` 的固有方法 `emit_child(key, child)` 与 `emit_children` 产出 child，`emit` 始终是发布 Event。没有升级请求的 `Ws` 的 `app()` 是空 state。

#### AppErr 与错误响应

`AppErr` 实现 `IntoResponse`、`Display` 与 `std::error::Error`，wire 上是 `(status, message, code, retry_after_secs, details, fields, failure)` 七元组，`fields` 是字段级错误，`failure` 是转换时记下的 `(FailureClass, may_have_executed)`。公开面：

- 构造 `new(status, message)`、`internal(detail)`（500，响应体固定为 `internal error`，`detail` 只写 `error` 级日志 `handler internal error`，按调用位置每 10 秒至多一条，字段 `suppressed` 是省略条数；`From<String>` 与 `From<&str>` 行为相同，`?` 的位置就是限频 key）
- builder `with_code(&'static str)`、`with_retry_after(Duration)`、`with_detail(&'static str, impl Into<String>)`、`with_field_error(field, message)`、`with_violation(FieldViolation)`、`with_failure(&dyn CallFailure)`；`with_field_error` 只写 `fields`，不带 `violations`、不本地化。handler 自己判定的字段错误（数据库唯一性、存在性）写 `ValidationRejection::new_localized(&ctx, &headers, [FieldViolation::new(field, rule, message)])`（feature `validate`，规则参数用 `.with_param(name, value)` 加）：响应与 `Valid` 的 422 同形，装了 `I18nPlugin` 时文案按请求语言查 `validation-<rule>`，写法见 [HTTP 教程](guide/02-http.md#返回错误)
- 常用状态码的快捷构造 `bad_request(message)`（400）、`conflict(message)`（409）、`unprocessable(message)`（422）与 `new` 同状态码时完全相同；`not_found()`（404）固定为 code `not_found`、message `not found`，与 `Decision::NotFound` 和 `DbErr::RecordNotFound` 逐字节相同
- 认证与授权拒绝的构造 `unauthorized()`、`forbidden()`、`authentication_unavailable()`、`authorization_unavailable()`
- getter `status()`、`code()`、`retry_after()`、`detail(key)`、`details()`（按添加顺序的全部 detail）、`field_errors()`
- `kxed_core::StatusCode` 再导出 http 的状态码类型，第三方 plugin 不必另加 http 依赖

响应规则：

| 条件 | 响应体 | 响应头 |
|---|---|---|
| 没有 code、detail 与字段错误 | `text/plain`，内容是 message 原文 | 无 |
| 有 code、detail 或字段错误 | `application/json` 平铺对象 `{"error": code, "message": ..., <detail 键>: ..., "fields": {<字段>: [<消息>, ..]}}`；code 缺省时不写 `error`，没有字段错误时不写 `fields`；detail 键 `error`、`message` 与 `fields` 保留，同 key 再次设置时覆盖 | 无 |
| 设置了 `with_retry_after` | 同上 | `Retry-After` 取设置值，按秒向上取整、最小 1，任何状态码都输出 |
| 没有设置 `with_retry_after` 且状态为 503 | 同上 | `Retry-After: 1` |
| 状态为 401 | 同上 | `WWW-Authenticate: Bearer realm="kxed"` |

code 只用 `[a-z0-9_]`，是给程序判断的稳定机器码；message 给人读。框架产生的错误一律带 code，业务 `AppErr` 不带 code 或自带 code，调用方据此区分两者。唯一的例外是响应体固定为 `internal error` 的 500：`AppErr::internal`、`From<String>`、`From<&str>`、`From<io::Error>` 与 `From<ConfigError>` 不带 code，`CallFailure::code()` 返回 `app_error`；它们的原文只进日志，客户端拿到的信息只有「服务端内部错误」。

认证与授权的拒绝在各条路径上是同一个 `AppErr`，响应体都是 JSON，401 都带上表的 `WWW-Authenticate`：

| 情形 | HTTP 状态 | code | 产生位置 |
|---|---|---|---|
| 请求没有所需 guard 的身份 | 401 | `unauthorized` | `Authenticated<G>`、`ctx.require_identity().await` 与 `require_identity_of(guard)`、`ctx.grants()` 与 `require_*`、`AuthPlugin` 与 `AuthorizationPlugin` 的中间件、Livecell WebSocket 与 WebSocket handler 内的身份复查（过期或 session 已撤销） |
| 有身份但缺少角色、权限或策略不允许 | 403 | `forbidden` | `Grants::require_role`、`require_permission`、`AuthorizationPlugin` 中间件、`AuthorizationService::authorize_path`（`allows_path` 拒绝时返回 `Ok(false)`，不产生 403；非法路径与 grants 故障仍返回错误）、`ctx.authorize` 的 `Decision::Deny` |
| Policy 判定对象对当前身份不可见（`Decision::NotFound`），与记录不存在的 `AppErr::not_found()` 逐字节相同 | 404 | `not_found` | `ctx.authorize`、`ctx.authorize_as` |
| 身份因认证存储故障缺席 | 503 | `authentication_unavailable` | 同 401 行，另有 `IdempotencyKeyHeader` |
| 取角色与权限的依赖故障或超时 | 503 | `authorization_unavailable` | `ctx.grants()` 与 `require_*`、`AuthorizationPlugin` 中间件、`ctx.authorize` 的 `Decision::Unavailable` |
| `GuardAccess` 返回的角色或权限不合规（`AccessError::InvalidGrants`），`Settled`，不带 `Retry-After` | 500 | `authorization_invalid_grants` | `ctx.grants()` 与 `require_*`、`AuthorizationPlugin` 中间件 |
| 资源类型没有用 `App::policy` 登记 Policy，接线错误，`Settled`，before 规则也不能放行，响应体固定 `internal error`，日志写类型名与业务调用行 | 500 | `policy_not_registered` | `ctx.authorize`、`ctx.can`、`ctx.inspect` 与对应的 `*_as` |
| 请求没有经过框架 pipeline，拿不到 `RequestContext`，或没有连接信息而取不到客户端地址 | 503 | `request_context_unavailable` | `AppCtx`、`Authenticated<G>` 与 `ClientIp` 提取器 |
| `Guard::NAME` 不合 guard 名规则 | 500 | `authentication_invalid_guard` | `Authenticated<G>` 提取器 |
| 身份不属于任何租户，或它的租户不是租户列的规范写法 | 403 | `tenant_required` | `CurrentTenant`、`tenant_route`、`TenantSource::tenant_id` 与 `kxed::tenant` 的读写函数 |
| 路径参数里的租户与身份的租户不一致 | 403 | `tenant_mismatch` | `tenant_route` |
| `tenant_route` 所在路由的模板里没有它声明的路径参数 | 500 | `tenant_invalid_route` | `tenant_route` |
| 构造身份或租户的值为空或超长（`IdentityError`），`Settled`；`?` 按值来自调用方（命令参数、路径与请求体）归因为 400，值来自数据库、Cron 读出的租户或认证方给出的 subject 时是服务端的错，改写 `.map_err(AppErr::invariant)?` 得到响应体固定为 `internal error`、仍为 `Settled` 的 500 | 400 | `invalid_identity` | handler、命令与 Task 里 `TenantId::trusted(value)?`、`Identity::new(..)?` 与 `with_*` |
| 自写认证中间件设置身份时重复设置、同一 guard 两个身份或超过 `MAX_REQUEST_GUARDS` 个 guard（`IdentitySetError`），接线错误，`Settled`，响应体固定为 `internal error` | 500 | `authentication_internal` | `RequestContext::set_identity(..)?`、`set_identities(..)?` |
| 构造 actor 的类型或 id 不合规则（`AuditError`），`Settled` | 400 | `invalid_actor` | handler、命令与 Task 里 `Actor::new(..)?`、`Actor::anonymous(..)?` |
| `AuthPlugin` 收到无法规范化的路径、多个 Bearer 凭据或已带身份的请求 | 400 | `invalid_request_path`、`auth_credentials_conflict` | `AuthPlugin` 中间件 |
| `AuthorizationPlugin` 收到无法规范化的路径 | 400 | `invalid_request_path` | `AuthorizationPlugin` 中间件 |

`AuthPlugin` 中间件对无效、过期或已撤销的凭据同样回 `unauthorized`。handler 自己调用认证 service 并 `?` 得到的 `AuthError::Unauthorized` 同样转成 401 `unauthorized`，调用方不必为同一情形判断两个 code，响应格式与 401 响应头和上表一致。

prelude 与 `kxed::http::extract` 的 `Json<T>`、`Form<T>`、`Query<T>`、`Path<T>` 与 feature `multipart` 下的 `Multipart` 是 kxed 自己的 extractor（定义在 `kxed-core`，只依赖 core 的 plugin 写 `kxed_core::Json`），解析失败返回带 code 的 JSON 响应，不是 axum 原生的 text/plain 拒绝。facade feature `validate` 的 `kxed::http::extract::Valid<Json<T>>`、`Valid<Form<T>>` 与 `Valid<Query<T>>` 先按同一个 extractor 解析，再用 `kxed::garde` 校验 `T`，解析失败的结局与不带 `Valid` 时相同：

| 情形 | HTTP 状态 | code |
|---|---|---|
| `Json<T>` 缺 `Content-Type: application/json`，或 `Form<T>` 的 POST 请求缺 `Content-Type: application/x-www-form-urlencoded` | 415 | `unsupported_media_type` |
| JSON 语法错误或与 `T` 的字段不符 | 400 | `invalid_json` |
| 表单无法反序列化为 `T` | 400 | `invalid_form` |
| 查询串无法反序列化为 `T` | 400 | `invalid_query` |
| 路径参数无法反序列化为 `T`，或 `Found<E>` 的参数不能解析成主键类型 | 400 | `invalid_path` |
| 路由模板与 `Path<T>` 的参数个数不符，`T` 不是可按路径解析的类型，或 `Found<E>` 在多参数路由上没有用 `RouteBinding::PARAM` 指明参数、指明的参数不在其中（单参数路由取唯一参数） | 500，响应体与其余 500 一样固定为 `internal error`，axum 原文只写 error 日志 | `invalid_path` |
| `Multipart`（feature `multipart`）缺 boundary、`Content-Type` 不是 `multipart/form-data`，或 `next_field`、`chunk` 读到格式错误（`MultipartError` 经 `?`） | 400 | `invalid_multipart` |
| 读请求体失败：超过请求体上限（含 `MultipartError` 经 `?`） | 413 | `invalid_body` |
| 读请求体的其他失败，如客户端中途断连（含 `MultipartError` 经 `?`） | 400 | `invalid_body` |
| `PageQuery`、`CursorQuery` 的 `page`、`per_page`、`limit` 越界或不是整数，查询串有重复键，或 `after` 游标不是 base64url 的 JSON 数组、超过 2048 字节、列值与排序列类型不符；响应带 `parameter` 字段 | 400 | `invalid_page` |
| `Multipart::next_part` 读到的单个 part 超过 `FileRule::max_bytes`；响应带 `field`、`max_bytes` | 413 | `file_too_large` |
| `Multipart::next_part` 读到的 part 个数超过 `FileRule::max_fields`（文本字段也计入）；响应带 `max_fields` | 413 | `too_many_fields` |
| `Multipart::next_part` 读到的文件按内容判定的类型不在 `FileRule::mime` 白名单；`violations` 的规则 code 是 `file_type`，参数 `mime`、`allowed`，文案按请求语言改写 | 422 | `validation_failed` |
| 解析成功但 `garde` 规则不通过，每条失败写进 `fields`，同一批错误另在 `violations` 里带规则 code 与参数 | 422 | `validation_failed` |

#### 框架错误到 AppErr 的映射

`AppErr::from(Reject)` 的映射为：

| Reject | HTTP 状态 | code | message |
|---|---|---|---|
| `Busy` | 503，`Retry-After: 1` | `busy` | `delivery capacity is exhausted` |
| `Closed` | 503，`Retry-After: 1` | `closed` | `delivery path is closed` |
| `PeerDead` | 503，`Retry-After: 1` | `peer_dead` | `target process is unavailable` |
| `NoRoute` | 404 | `no_route` | `no delivery route to the target` |
| `TooLarge` | 413 | `too_large` | `payload exceeds the delivery size limit` |
| `Encode` | 500 | `encode_failed` | `payload could not be encoded` |

`#[dispatch]` 的框架错误是 `kxed::dispatch::DispatchError`，转换为带 code 的 `AppErr`，分类由 `CallFailure::class()` 给出；业务函数返回的 `E` 不经过这张表：

| `DispatchError` | 结局 | HTTP 状态 | code | `FailureClass` |
|---|---|---|---|---|
| `Unavailable` | Busy、Overloaded、Closed、PeerDead，或对端不认识这个函数名且候选用尽；message 统一为 `dispatch unavailable` | 503 | `dispatch_unavailable` | `NotExecuted` |
| `NoExecutor` | 此刻没有接纳新工作的执行进程（执行进程尚未加入、全部离开或在 drain，或改投候选用尽仍是 NoRoute）；message 为 `no process accepts dispatch work`，执行进程加入后重发可成功 | 503 | `dispatch_no_executor` | `NotExecuted` |
| `TooLarge` | 请求信封超出帧上限 | 413 | `dispatch_too_large` | `Settled` |
| `Encode` | 参数无法编码（serializer 报错） | 500 | `dispatch_encode_failed` | `Settled` |
| `Decode` | 执行侧解不开参数 | 500 | `dispatch_decode_failed` | `Settled` |
| `NotRegistered` | 本机执行时找不到该函数的注册，属于装配错误；远端执行进程缺注册（如滚动升级中的旧版本）按名字不符拒绝，调用方得到 `Unavailable` | 500 | `dispatch_not_registered` | `Settled` |
| `Timeout` | 调用方期限或接收侧 `dispatch.timeout` 到期 | 504 | `dispatch_timeout` | `Indeterminate` |
| `Interrupted` | 请求已交出，应答到达前 session 断开 | 502 | `dispatch_interrupted` | `Indeterminate` |
| `ReplyUndeliverable` | 应答超出帧上限 | 502 | `dispatch_reply_undeliverable` | `Indeterminate` |
| `ReplyUndecodable` | 应答已返回但解不开，本机与远端相同 | 502 | `dispatch_reply_undecodable` | `Indeterminate` |
| `ReplyEncode` | 应答无法编码 | 500 | `dispatch_reply_encode_failed` | `Indeterminate` |
| `Panic` | handler panic | 500 | `dispatch_panic` | `Indeterminate` |
| `Failed` | 其他执行侧基础设施错误 | 500 | `dispatch_failed` | `Indeterminate` |

按分类重发用 `CallRetry`（第 7.8 节），写法见 [result-dispatch 示例](../examples/result-dispatch/README.md)。框架自己生成的过载 503（HTTP 与 WebSocket admission、探针预留连接上的非探针请求）与任何经 `AppErr` 转出的 503 一样带 `Retry-After: 1`。dispatch 只在远端确定未送达（Closed、PeerDead、NoRoute）时改投其他候选或本机；Busy 与 Overloaded 只回落本机执行，不再压给其他远端节点，本机不能执行时以 503 返回。对端以名字不符拒绝（滚动升级期还不认识这个函数的进程）说明调用未执行：本机能执行时回落本机，否则改投其他候选。

业务 `AppErr` 的状态码是 handler 自己的断言，框架原样透传，不改写：Resident 的业务错误、Task 的业务错误与 dispatch 函数返回的业务 `E` 都如此。

handler 提交副作用之后再用 `?` 转出可重试的框架错误（例如 `Reject::Busy`，映射为 503）时，调用方会按「确定未执行」重发；这种位置写 `.after_side_effect()?`（prelude 引入的 `AfterSideEffect`，或对 `AppErr` 调用 `AppErr::after_side_effect`），它把 `NotExecuted` 的 503 改成 500 `Indeterminate`、去掉 `Retry-After`，保留文案、code 与 detail，其他分类原样返回。`Result` 上的 `.after_side_effect()` 返回 `Result<T, SideEffectFailure>`：`SideEffectFailure` 包着改写后的 `AppErr`，经 `?` 转回 `AppErr`；错误类型是 `#[derive(CallFailure)]` 枚举时，给一个 `class = indeterminate` 的变体加 `after_side_effect` 标注（第 7.8 节），`?` 同样转成它。

`AppErr` 自身也实现 `CallFailure`，分类的来源有两种：

- 由框架与官方 plugin 错误转来的 `AppErr`（`call_failure_error_of` 与各 `From<..> for AppErr` 都经 `with_failure`）保留来源的 `class()` 与 `may_have_executed()`，跨进程传输也不丢：`dispatch_panic`、`resident_panic` 这类 500 是 `Indeterminate`，`CallRetry` 写了 `.idempotent()` 时重发，`may_have_executed()` 为真；`search_failed`、`object_store_failed`、`session_invalid`、`password_hash_rejected`、`task_internal` 这类数据或配置问题的 500 记下 `Settled`，`?` 之后持久重试同样不重发。
- 没有记录分类的 `AppErr`（`AppErr::new`、`AppErr::internal`、`From<String>`、`From<std::io::Error>`）按 `FailureClass::of_status` 分类：503 为 `NotExecuted`，其余 5xx 为 `Indeterminate`（`may_have_executed()` 为真，幂等重试与 durable 投递会重发），4xx 为 `Settled` 且 `may_have_executed()` 为假。确定不可恢复的 500 直接写下面两个构造，或用自定义错误枚举加 `#[derive(CallFailure)]` 声明 `Settled` 变体（第 7.8 节）。
- 接线错误与开发期用法错误写 `AppErr::wiring(detail)`。重试同一份代码结果不变，响应同 `AppErr::internal`，分类是 `Settled` 且 `may_have_executed()` 为假。用到它的场景：
  - 应用接线：缺 plugin、缺登记、缺 `app.key`、缺 layer，模板名或模板语法写错，路由模板与提取器或 `tenant_route` 参数不符，命令输出无法序列化。
  - SeaORM 写法：`update_checked` 的模型缺版本值，`update_many_in` 给租户列赋值，`on_conflict_update` 更新租户列。
  - 没有 RETURNING 的 MySQL 与 TiDB 上要回读写入行的调用，不发出语句：带冲突处理的 `TenantInsert::exec_with_returning`，以及 `TenantInsertMany::exec_with_returning` 与 `TenantUpdateMany::exec_with_returning`；带冲突处理的两个 `exec_with_returning` 在打开 RETURNING 的 MySql 连接上同样拒绝。三处的码都是 `database_backend_unsupported`，与 `DbErr::BackendNotSupported` 相同，见 [seaorm 的冲突结局](../plugins/seaorm/README.md#冲突结局)。

  框架里用它的码是 `state_not_registered`、`auth_store_not_registered`、`policy_not_registered`、`database_connection_missing`、`database_backend_unsupported`、`app_key_missing`、`cookies_unavailable`、`tenant_invalid_route`、`authentication_invalid_guard`、`auth_password_confirmation_unsupported`、500 的 `invalid_path`、`account_transaction_database_mismatch`、`fly_roles_not_registered`、`fly_admin_unsupported`、`fly_account_service_mismatch`、`http_after_response_exceeded` 与 `http_after_response_unsupported`，`IdentitySetError` 的 `authentication_internal` 同样如此。
- 经 `?` 转来的 `ConfigError`（`From<ConfigError>`，含 `WebhookConfigError::Config`）也是未执行的 `Settled`：配置在启动期一次装入、运行期不重载，重试读到同一份配置；它不带 code，响应同 `AppErr::internal`，命令进程的退出码见 [CONFIGURATION](CONFIGURATION.md#配置预检)。
- 服务端自己持有的数据违反不变量（库里读出的租户为空或超长、认证方给出的 subject 不合规则、乐观锁版本号溢出、写入后的行被触发器移出当前租户）写 `AppErr::invariant(detail)`：响应同 `AppErr::internal`，重试读到同一份数据，所以是 `Settled`，之前的写入可能已经提交，`may_have_executed()` 为真。用法错误在业务代码已经执行之后才发现时同样写它，例如事务句柄被闭包留住：闭包的副作用已经发生，留住的句柄之后还能提交。

`with_failure` 记下的分类与状态码矛盾（`NotExecuted` 却不是 503，或其他分类却是 503）时不记录，debug 构建 panic，wire 解码遇到这种组合直接拒绝。没有设 code 或从 wire 解码得到的 `AppErr`，`CallFailure::code()` 返回 `app_error`。

`ctx.emit(event).await` 的错误 `EmitError` 实现 `CallFailure`：`Encode`、`Emit` 与 `Submit` 沿用内层 `Reject` 与 `TaskSubmitError` 的 code 和分类；`DurableStorageRequired` 与 `TransactionUnsupported` 是 `Settled`，转为 500，code 分别为 `event_durable_storage_required` 与 `event_transaction_unsupported`。`PartiallyAdmitted { admitted, error }` 表示一次 `emit` 中前面的 durable 订阅者已接纳、后面的订阅者接纳失败。它的分类是 `Indeterminate`，转为 504，code 为 `event_partially_admitted`，detail 的 `admitted` 是逗号分隔的已接纳 handler 名；不带 key 重发会让已接纳的订阅者再执行一次，带同一个 `.key(k)` 重发只补投其余订阅者（第 7.9 节）。

HTTP handler 或其 pipeline middleware panic 时返回 500，同一连接继续服务；handler 返回的流式响应体在响应头发出之后 panic 时，body 以错误结束并断开该连接。两者都增加 `kxed_handler_panic_total` 并写一条带 panic 源码位置的 `protocol="http"` error 日志，panic payload 不写 stderr（见第 14 节的错误分级表）。

#### HTTP 请求准入

每个 HTTP request 在进入 route graph 时获得内部短期 `ConnId`，response、错误或 future cancel 时由 request guard 释放。该活动期计入 `conn_count` 和 `kxed_connection_registry_entries`。`AppCtx` extractor 绑定 request 自己的 Runtime，不会在进程内下一次 App 启动后串到另一生命周期。

HTTP 请求按三个 semaphore 准入，都在最外层同步 `try_acquire`，满载时固定返回 503，不创建等待 future、queue、per-request task 或 monitor：

| semaphore | 容量 | 覆盖 | 满载时 |
|---|---|---|---|
| request | `server.http.max_in_flight`，默认 4096，范围 1..=`kxed::limits::MAX_HTTP_IN_FLIGHT_LIMIT`（65536） | 业务 HTTP 与 WebSocket upgrade，独立于 WS/TCP connection slot；admission 已关闭时同样拒绝 | 503 |
| operations | 固定 64 | `/healthz`、`/readyz`、`/metrics`，以及分离运维端口上的每个路径；业务满载不遮蔽运维面，drain 关闭 request 准入后照常放行 | 503 |
| scrape | 固定 48 | `/metrics` 与分离运维端口上探针以外的路径（`/stat`、`/inspect/requests` 等 plugin 端点、未匹配的路径）另外持有，与 operations 一起原子获取，因此它们并发至多占 48 个 operations slot，其余 16 个始终留给 `/healthz` 与 `/readyz` | 在取得 operations permit 前返回 503 |

request id 在取得 permit 之后才随 request context 分配，所以取得 permit 前的拒绝（三个 semaphore 满载，以及下文探针预留连接上的非探针路径）返回的 503 不带 `x-request-id`，这些请求也没有可关联的请求日志；取得 permit 后因 readiness false 返回的 503 带 `x-request-id`。permit 移入 request guard，再随最终 response body 持有到完整 body、streaming body 或 upgrade response drop；handler 返回不等于 request 完成，body drop 同步归还 permit。

#### 运维端口与公网暴露检查

配置 `server.management.bind` 后三个运维路径在独立运维端口提供；`server.public.enabled = true` 时同时从业务端口移除，`false` 时业务 listener 本身就是运维面，两个端口都提供。运维端口的请求仍然建立 request context、带 `x-request-id`、计入 `kxed_connection_registry_entries` 并持有同一个 operations permit，不绕过计量；分离运维端口上的请求不论路径都不占业务请求名额，drain 期间照常回答。plugin 在 `start` 里经 framework state `ManagementRoutes` 登记的端点（如 `kxed-plugin-inspect` 的 `GET /inspect/requests`）只挂在分离的运维端口，不经 Security、Session、Auth 与 Authz；与 `/healthz`、`/readyz`、`/metrics`、`/stat` 或已登记的路径重复时 start 失败；没有配置 `server.management.bind` 时它们不挂到任何端口，启动写一条 warn，`./app routes` 也不列出。

公开连接进程的 `server.http.bind` 或 `server.websocket.bind` 不是回环地址（`0.0.0.0`、`[::]` 同样算非回环）时，绑定前检查以下各条，任一不满足即启动失败，错误原文与部署要求见 [`SECURITY.md`](../SECURITY.md)：

- 注册了 `SecurityPlugin`，或设了 `server.http.allow_without_security = true`。
- 设了 `server.management.bind`，这一条没有承认键。
- 注册了 `SecurityPlugin` 时 `security.trusted_proxy.policy` 不是 `unset`，要显式写 `peer` 或 `forwarded_headers`。
- 没设 `KXED_ENV` 时缺省环境没有读到 overlay（`environments/<环境>` 目录或 `.env.<环境>`），否则要设 `KXED_ENV`；release 构建的公开连接进程绑在回环（同机反向代理对外）时同样检查这一条，debug 构建不检查。

#### 停机与 handler 内部等待

shutdown 先关闭业务 semaphore，再停止 accept 并释放 listener，然后在第 13 节第 3 步的 HTTP drain 切片内等待已接纳 response 写完；切片到期时取消连接 owner，socket、handler、streaming body 与 permit 一起释放，shutdown 返回前这些 future 与 socket 一定已经不存在。operations semaphore 在连接 drain 结束后关闭，不因 readiness false 提前关闭。

request permit 覆盖 handler 内部的全部等待：Task 提交在 ready 或 scheduled 队列满时等待 `tasks.admission_timeout`、SeaORM 从连接池取连接最多等待 `database.acquire_timeout`、Resident 调用按 `residents.call_retry.*` 退避，这些等待期间请求一直占着 permit。依赖变慢时 permit 被这类等待占满，新请求在最外层直接得到 503，而不是在内部排起无界的队。等待的上界由 `server.http.handler_timeout` 收口；需要更快失败的路由应把内部等待调得比它短，否则请求先撞上 504。

#### request id 与 handler 期限

每个请求有一个 request id，取得 permit 后写进 `RequestContext`、响应头 `x-request-id` 与 `http.request` tracing span：

| 条件 | request id | span 字段 |
|---|---|---|
| 入站 `x-request-id` 为 1..=128 字节且只含 `[A-Za-z0-9._:/+=@-]` | 原样沿用 | 无 |
| 其他情况 | `<node_id 前 8 位 hex>-<generation 低 32 位 08x>-<序号 016x>`，跨副本唯一 | 无 |
| 入站 `traceparent` 是合法的 W3C version 00（全零 id 无效） | 不变 | `trace_id`、`parent_id`；trace-flags 保留，`otel` 构建下它是导出 span 的远端父节点 |
| 任何请求 | 不变 | `otel.name`（`METHOD route`）、`otel.kind=server`、`http.request.method`、`http.route`、`http.response.status_code`；`otel` 开启时没有入站 `traceparent` 的请求日志里也有 `trace_id`，等于导出的 traceId |

handler 从准入到返回响应头受 `server.http.handler_timeout`（默认 30s，大于 0 且不超过 1h）约束。等待请求体的时间由 body 时限管，不计入这个期限；SSE、streaming body 与 upgrade 之后的连接也不受它约束：

| 条件 | 行为 | 指标与日志 |
|---|---|---|
| handler 在期限内没有返回响应头 | 返回 504（`text/plain`，message 为 `HTTP handler did not finish before server.http.handler_timeout`），带 `connection: close`，不再读取残留请求体；经 `kxed_core::DeadlineSetCookie` 登记的 `Set-Cookie`（如登录轮换出的新 session ID）随 504 下发。handler 可能已经执行 | `kxed_http_handler_timeout_total`；warn 每 10 秒至多一条，其余计入下一条的 `suppressed` |
| handler 返回任何 5xx | 按状态码返回 | `kxed_http_responses_total{class="5xx"}`；warn 每个路由模板每 10 秒至多一条，字段为 `request_id`、`route`、`method`、`status`、`code`（`AppErr` 的 code，没有时为 `none`）与 `suppressed`，不写 message；注册了 `ErrorReporter` 时另产生一条 `ErrorOrigin::Http` 事件（handler panic 的 500 只产生 `Panic` 事件） |

#### 请求体与连接边界

请求体字节上限是 `server.http.max_body_bytes`（默认 2097152，即 2MiB，范围 1..=`kxed::limits::MAX_HTTP_BODY_LIMIT`），对全部 HTTP 路由生效，包括直接读 `Body` 流的 handler 与 plugin 路由。注册 `SecurityPlugin` 后 `security.max_body_bytes`（第 3.2 节）在内层再约束一次，生效上限取两者较小值。Livecell 等需要更大请求体的路由要求运维同时调大这两个值。`App::start()` 把校验后的值以 framework state `kxed_core::HttpBodyLimit` 注入 plugin state，plugin 经 `ProcessLocalProbe::http_body_limit` 读取它，预检由 `App::check_config` 注入同一值；Livecell 的 `max_upload_bytes` 大于它时 build 失败，注册了 `LivecellPlugin` 实例时预检同样拒绝（见 [`LIVECELL.md`](LIVECELL.md)）。

全进程在途请求体另有字节预算 `server.http.max_in_flight_body_bytes`：handler 读入的字节按 1KiB 向上取整计入，持有到请求体与 handler future 都已释放（handler 返回之后、extractor 缓冲的 `Bytes` 随之析构），读到超出预算的那一帧时返回下表的 503。未设置时取 `max(64MiB, server.http.max_body_bytes, server.http.grpc.max_message_bytes)`；显式设置时范围 1..=64GiB，且不得小于后两者，否则启动与预检失败。开启 `server.http.grpc.streaming` 的流式 gRPC 不计入，它只受单条消息上限约束。没有这项预算时合计上界是 `max_in_flight × max_body_bytes`（默认 8GiB），超过常见的容器内存上限。

request permit 在请求头解析完成后才获取，连接本身另有几道边界。每个 HTTP listener（业务端口、独立 WebSocket 端口、运维端口）各自限制并发连接数，上限是该 listener 请求容量的 2 倍：业务端口与独立 WebSocket 端口为 `2 × server.http.max_in_flight`，运维端口为 128。WebSocket upgrade 成交后 HTTP 连接名额立即释放，升级后的连接改由 WS connection slot 计数。

| 条件 | 行为 | 指标 |
|---|---|---|
| listener 的连接名额已满 | 新连接 accept 后立即关闭，客户端或负载均衡器马上看到失败，不在 backlog 里等到超时 | `kxed_connection_admission_reject_total{protocol="http",reason="busy"}` |
| 业务端口同时提供 `/healthz`、`/readyz`（未配置 `server.management.bind`，或 `server.public.enabled = false`），普通名额已满 | 另有 16 条探针预留连接，只服务这两个路径；其他路径返回 503，一次响应后关闭连接。预留连接同样受 30s 读头时限约束，持续的慢速请求头攻击仍可能占满它，需要探针完全不受业务连接影响时把探针指向运维端口 | 同上 |
| 请求头 30s 内没有读完（keep-alive 连接等待下一个请求的空闲期同样计入） | 关闭连接 | 无 |
| 请求行加全部请求头超过 16384 字节（每条 HTTP/1 连接读写缓冲上限 16 KiB） | 返回 431 并关闭连接；已接纳的连接在拿到 permit 之前因此各自最多保留 16 KiB 请求头 | 无 |
| handler 读请求体时相邻两帧的等待超过 `server.http.body_idle_timeout`，或从第一次读取起超过 `server.http.body_timeout` | 读取返回错误，response 固定改为 408 并带 `Connection: close`，不再读取剩余请求体 | 无 |
| handler 读取的请求体累计超过 `server.http.max_body_bytes`（无论有无 `Content-Length`，至多读入这么多字节） | 读取返回错误，response 改为 413 并带 `Connection: close`，不再读取剩余请求体；handler 自己已返回 413 时保留它的响应（例如路由为超限渲染的页面）；`Json`、`Bytes` 等 extractor 同样回 413 | `kxed_http_responses_total{class="4xx"}` |
| 全进程在途请求体合计达到 `server.http.max_in_flight_body_bytes` | 读取返回错误，response 改为 503、code `http_request_body_budget_exhausted`、`Retry-After: 1` 并带 `Connection: close`，不再读取剩余请求体；没有请求体的请求不受影响 | `kxed_http_responses_total{class="5xx"}` 与 5xx warn 日志的 `code` |
| 连接上的一次写（响应头、响应体、升级后的 WebSocket 帧）持续无进展超过 `server.http.write_idle_timeout` | 关闭连接，停止读取响应的对端不能让 response body 与 request permit 一直存活 | `kxed_connection_write_timeout_total{phase="write"}` |
| 服务端先结束连接（handler 未读完请求体就应答、`Connection: close` 或上述超时） | 写端关闭后仍在 1s、1 MiB 以内读掉对端已在路上的数据再释放 socket（RFC 9112 §9.6），迟到的请求体不会触发 RST 让对端丢弃已写出的响应；这段读取不占连接名额 | `kxed_http_linger_connections` 报告收尾 task 占用 |
| 收尾 task 的进程级 256 个名额用尽 | 直接关闭 socket，不再读取；业务 TCP 连接的收尾（第 5.2 节）共用这 256 个名额 | `kxed_http_linger_skip_total` |

收尾 task 计入 HTTP 连接 drain：停机在 HTTP drain 切片内等它结束，切片到期时与连接一同取消并立即关闭 socket，shutdown 返回前它一定已经不存在。它对应的响应已经写完，被取消不计入「cancelled N open connection(s)」，不让停机报错。

#### TLS、HTTP/2 与 HTTP 层可选能力

下列能力都由 facade feature 选入，默认关闭；未编入 feature 却在配置里打开时启动失败。键与取值范围见 [配置参考](CONFIGURATION.md)。

进程内 TLS（feature `tls` 用 aws-lc-rs，`tls-ring` 用 ring，两者同开时固定 aws-lc-rs，不依赖进程默认 provider）由 `server.tls.*` 打开，`server.tls.listeners` 选择 HTTP、独立 WebSocket 与业务 TCP 端口，management 端口始终明文，`server.public.enabled = false` 的进程不加载证书。证书在 Transport start 绑定监听的同一阶段加载：读不到、不是 PEM、私钥与证书不匹配时启动失败，错误只含键名与路径。运行期按 `reload_interval` 轮询两个文件的内容，变化且有效时只有新连接使用新证书，无效时继续用旧证书并写 warn。握手在连接 task 内完成，占用已准入的连接槽；业务 TCP 的握手超时取 `min(handshake_timeout, server.tcp.first_frame_timeout)`，握手成功后才构建用户 decoder。不做 ACME、UDP 的 DTLS 与客户端证书。

HTTP/2（feature `http2`）由 `server.http.h2.enabled` 打开，只作用于公网 HTTP 端口。`max_body_bytes`、`handler_timeout` 与准入在请求层对 h2 同样生效。

- 端口与协议：独立 WebSocket 端口与 management 保持 HTTP/1，WebSocket 不启用 extended CONNECT，仍走 HTTP/1 upgrade，探针预留连接强制 HTTP/1。
- 协商：TLS 下按 ALPN 协商 h2；明文下 `h2c = true` 时只支持 prior knowledge（客户端先发 HTTP/2 前言），不支持 `Upgrade: h2c`，前言等待受 30s 读头时限约束。
- 停机：hyper 另行 spawn 的 h2 stream 进入同一个连接 tracker 并监听连接取消，drain 截止时与 HTTP/1 在途请求一起取消，并计入停机错误 `HTTP connection drain slice elapsed; cancelled N open connection(s)`。在途 stream 归零并持续 `idle_timeout` 后发 GOAWAY。
- 固定防护：`max_pending_accept_reset_streams = 20` 与 `max_local_error_reset_streams = 64` 是固定值，用于防御 CVE-2023-44487 与 CVE-2025-8671。

普通 HTTP 请求不按来源计数，HTTP/1 与 HTTP/2 相同：HTTP/1 下一个来源可以开多条连接，HTTP/2 下单条连接可以并发 `max_concurrent_streams` 个请求，并发由 `server.http.max_in_flight` 与 SecurityPlugin 限流约束，handler、请求体与响应写出各有期限。长期占用 request permit 的 SSE 与流式 gRPC 另按来源计数，见下文「Server-Sent Events 与长响应」。

| 能力 | feature | 位置与范围 |
|---|---|---|
| 静态文件 `static_files.mounts[]` | `static-files` | 在 HTTP pipeline（SecurityPlugin、Auth）之前进入应用 graph，与业务路由经过同一组层；带强 ETag 与条件请求；路径穿越与指向根目录外的符号链接返回 404，非 GET/HEAD 返回 405；目录不存在或与 App 直接登记的路由冲突时，`config check` 预检与启动以同一判定失败 |
| 响应压缩 `server.http.compression.*` | `compression` | 在 pipeline 之外、请求准入计数之内，只作用于业务 graph；运维端点与独立 WebSocket 端口不压缩；长度未知的流式响应、`text/event-stream`、`application/grpc` 与不在 `content_types` 前缀表里的类型不压缩；不解压请求体；客户端用 `identity;q=0` 拒绝未压缩且没有可用编码时回 406 |
| multipart `kxed::http::extract::Multipart` | `multipart` | 总量受 `max_body_bytes` 约束，超限 413 并关闭连接；上传节奏受 `body_idle_timeout` 与 `body_timeout` 约束，等待请求体期间 `handler_timeout` 暂停计时 |
| OpenTelemetry `telemetry.*` | `otel` | 经 OTLP/HTTP 导出 traces、logs、`http.server.request.duration`、`http.server.active_requests` 与 `/metrics` 上的全部指标（`kxed_*` 与应用指标，名字与标签不变）；Event、Resident 与 Task 跨进程传播 trace context，见第 14 节 |
| 请求体校验 `kxed::http::extract::Valid` | `validate` | 校验失败 422，code `validation_failed`，字段错误在 `fields`，规则 code 与参数在 `violations`，Rejection 是 `ValidationRejection`；应用直接依赖同版本 `garde` |

#### 加密与签名

`ctx.crypto()?` 返回 `Crypto`（AES-256-GCM，`encrypt`、`encrypt_string`、`encrypt_json` 与对应的 `decrypt*`，第一个参数是进认证数据的 `purpose`，用途不同解不开，输出 base64url）。`ctx.signer()?` 返回 `Signer`：

- `sign_url(path_and_query, Option<Duration>)` 签发 URL，`verify_url(path, query)` 校验。
- `sign_token(purpose, &payload, ttl)` 签发 token，`verify_token::<T>(purpose, token)` 校验。

签名只防篡改不保密。签发与加密只用 `app.key`；验签与解密同时接受 `app.previous_keys`。`sign_url` 把 path 里的空格与非 ASCII 字符按浏览器的规则百分号编码后签名，返回编码后的地址；URL 签名覆盖这段 path、按参数名稳定排序的解码 query 与 `expires`，不覆盖 Host；不同名参数换序后签名仍有效，同名参数的相对顺序在签名范围内，绝对地址按 `app.url` 拼接。过期时间精确到秒，`ttl` 不足一秒的部分向上取整。

`require_signature()` 是路由 layer，校验请求的原始 URI。`Cookies` extractor 提供 `add`、`remove`、`get` 及其 signed、private 变体，未写的属性缺省为 `Path=/`、`HttpOnly`、`SameSite=Lax`；写入由框架 HTTP pipeline 的 `CookieLayer` 转成 `Set-Cookie`。格式、密钥派生与轮换见 [crypto README](../crates/core/src/crypto/README.md)。

入站 webhook 用 handler 参数 `VerifiedWebhook<S>` 验签，`S` 是实现 `WebhookSource` 的类型，`S::NAME` 选配置 `webhooks.<name>`，`S::SCHEME` 声明签名格式：

- 格式：`S::SCHEME` 取 `WebhookScheme`，缺省 `kxed`，这是声明格式的唯一位置，配置只给密钥。MAC 都是 HMAC-SHA256：

  | `scheme` | 头 | MAC 输入 | 密钥 |
  |---|---|---|---|
  | `kxed`（缺省） | `Kxed-Signature: sha256=<hex>`、`Kxed-Timestamp` | `{timestamp}.{body}` | `secret` 原文，或 `app.key` 派生 |
  | `stripe` | `Stripe-Signature: t=<ts>,v1=<hex>`，`v1` 可有多个，`v0` 等其他项忽略 | `{t}.{body}` | `secret` 原文（`whsec_...`） |
  | `github` | `X-Hub-Signature-256: sha256=<hex>`，没有时间戳 | `{body}` | `secret` 原文 |
  | `standard_webhooks` | `webhook-id`、`webhook-timestamp`、`webhook-signature: v1,<base64>`（空格分隔多个），`webhook-signature` 缺失时读 `svix-` 前缀的三个头 | `{id}.{timestamp}.{body}` | `secret` 去掉 `whsec_` 后按 base64 解码 |
- 校验：常量时间比较，先验签名再看时间；带时间戳的格式与本机相差超过 `WEBHOOK_TOLERANCE`（5 分钟）按过期拒绝，前后两个方向都算，同名头出现多次也拒绝。窗口内的重放不拦截。
- 去重：`replay_key()` 是 `webhook:<NAME>:` 加 SHA-256 十六进制，`standard_webhooks` 摘要已签的 `webhook-id`，其余格式摘要 MAC 输入（签名前缀与 body），未签名的头不参与；`replay_window()` 是它要保留的时长，带时间戳的格式 600 秒，`github` 为 `UNTIMED_REPLAY_RETENTION`（72 小时）。kxed-plugin-cache 的 `Cache::once(&hook, future)` 首次见到时运行 `future`，成功返回 `Ok(Some(..))` 并保留键；重放返回 `Ok(None)`，处理中到达的同一份投递也按重放返回。`standard_webhooks` 与 `github` 的重投与首次投递是同一个键，`kxed` 与 `stripe` 重投时带新时间戳，键随之变化。N>1 要用 Redis 后端的 cache 才是全集群去重；Redis 主节点故障切换期间写入的键可能丢失，业务仍按事件 id 幂等。
- 处理中标记：`Cache::once` 先写 `WEBHOOK_PROCESSING_TTL`（60 秒）的处理中标记再运行 `future`，成功后把键改为保留 `replay_window()`。`future` 返回 `Err`、panic 或请求被取消时撤销标记，对方原样重投会再处理；进程在处理途中崩溃时标记留到 `WEBHOOK_PROCESSING_TTL` 结束，这段时间内的重投按重放返回，之后再处理。处理超过 `WEBHOOK_PROCESSING_TTL` 时，之后到达的重投会再处理一次。
- 密钥：`webhooks.<name>.secret` 签发，它与 `previous_secrets` 都用来验证。`kxed` 以外的格式必须写 `secret`，`standard_webhooks` 的密钥必须能解码：`App::webhook::<S>()` 登记过的来源在 `config check` 与启动时按 `S::SCHEME` 检查，缺 `secret`、解不开或 `kxed` 格式两种密钥都没有时报同一条以 `App::webhook at <位置> failed: webhooks.<name> uses scheme` 开头的错误；没登记的来源到请求时才返回 500 `webhook_invalid_secret` 或 `app_key_missing`，错误都不含密钥原文。`kxed` 格式没写时从 `app.key` 按用途 `webhook <name>` 派生，`app.previous_keys` 的派生结果也接受；派生只用于同一应用的进程之间，跨应用配显式 `secret`，不共用 `app.key`。
- 登记：`start` 把 `App::webhook::<S>()` 登记的来源名作为框架 state `WebhookSources` 注入。`VerifiedWebhook<S>` 或 `ctx.webhook::<S>()` 用到没登记的来源时照常工作，每个来源每进程写一条 target 为 `kxed::webhook` 的 warn，提示补上 `.webhook::<S>()`；没有这份 state 的上下文（`PluginHarness`）不提示。`config check` 对 `webhooks` 下没有对应登记来源的名字写一条 target 为 `kxed::config` 的 warn，多半是来源名拼错，不让预检失败。
- 取用：验过之后用 `body()`、`into_body()` 或 `json::<T>()` 取内容，`json` 解码失败是 400 `invalid_json`。`ctx.webhook::<S>()?` 返回同一份 `Webhook`，`sign(body)` 按本格式为出站请求生成签名头（`standard_webhooks` 另生成随机 `webhook-id`），`verify(headers, body)` 与 extractor 是同一个校验；`Webhook::new(scheme, secret)` 在测试里模拟对方投递，密钥为空或解不开时返回 `WebhookSecretError`，`?` 把它转成 500 `webhook_invalid_secret`；`Webhook::configured::<S>(&config)` 按已加载的配置建句柄，失败是 `WebhookConfigError`（`Config`、`Secret`、`AppKeyMissing`），`?` 转成 500 与同一组 code。`WebhookScheme` 是 `#[non_exhaustive]`，与 `VerifiedWebhook`、`WebhookSource` 一起在 prelude 里。

| 来源 | HTTP 状态 | code |
|---|---|---|
| `SignatureError` 的 `Invalid`、`Expired`、`Payload`，`require_signature()` 拒绝，以及 `VerifiedWebhook` 缺头、签名不符或时间戳超出窗口；不区分是哪一种 | 403 | `signature_invalid` |
| `CryptoError` 的 `Malformed`、`Invalid`、`Decode` | 400 | `decrypt_failed` |
| `SignatureError::Unsignable`：签发的 URL 或载荷不能签名 | 500 | `signature_unsignable` |
| `CryptoError::Encode`：明文不能序列化 | 500 | `encrypt_failed` |
| `CryptoError::Random`：取不到系统随机数，`NotExecuted` 可重试 | 503 | `random_unavailable` |
| `WebhookSecretError`：`Webhook::new` 的密钥为空或解不开，或 `kxed` 以外格式的来源没配置 `secret`、`secret` 解不开，响应不回显密钥 | 500 | `webhook_invalid_secret` |
| 未配置 `app.key` 时调用 `ctx.crypto()`、`ctx.signer()`、`add_signed`、`add_private`，请求经过 `require_signature()`，或 webhook 来源既没有 `secret` 也没有 `app.key`；接线错误，`Settled` | 500 | `app_key_missing` |
| `Cookies` 所在的 Router 没有经过 `CookieLayer` | 500 | `cookies_unavailable` |

`SignatureError`、`CryptoError` 与 `WebhookSecretError` 实现 `CallFailure`，code 同上表；除 `random_unavailable` 是 `NotExecuted` 外都是 `Settled`。

#### gRPC

facade feature `grpc` 隐含 `http2`，提供 `kxed::grpc::GrpcRoutes`、`kxed::grpc::ctx` 与 `kxed::grpc::status`，框架负责流式限额与停机收尾；service 定义由应用接入。可运行示例见 [grpc](../examples/grpc/README.md)（protox 加 `tonic-prost-build`，构建不需要 protoc），三种流式调用与限额的写法见 [`grpc_calls.rs`](../crates/kxed/tests/integration/grpc_calls.rs)。

- 挂入：打开 `http2`（TLS 或 h2c）后，handler 调用 tonic 0.14 `server::Grpc` 的 `unary`、`client_streaming`、`server_streaming` 或 `streaming`，路由放进 `kxed::axum::Router` 或由 tonic `Routes::into_axum_router()` 生成后经 `App::axum_router` 挂入，或写在 `routes` 里，与业务路由共用同一端口；`App::axum_router` 丢弃 tonic `Routes::new` 自带的兜底路由，其余未匹配的 HTTP 路径照常 404，不回 200 加 `grpc-status: 12`。用 `.proto` 生成的 service 写 `App::axum_router(GrpcRoutes::new(server).add_service(..))`：写法与 tonic `Routes` 相同，另记下每个 service 的 `NamedService::NAME`，`./app routes` 为每个 service 列出一行 `/<package.Service>/*`（method `POST`，kind `grpc`）；它不带 tonic `Routes::new` 的兜底路由，未登记的 service 回 HTTP 404，tonic 客户端收到 `UNIMPLEMENTED`，其余未匹配的 HTTP 路径照常 404。
- 上下文：方法里写 `let ctx = kxed::grpc::ctx(&request)?;` 取得与 HTTP handler 相同的 `AppCtx`。
- 错误：经 `kxed::grpc::status` 转成 `tonic::Status`，可重发（`NotExecuted`）为 `UNAVAILABLE`，结果未知（`Indeterminate`，含 `AppErr::internal`）为 `UNKNOWN`，其余按 HTTP 状态映射，code、`Retry-After` 与 detail 写进元数据，映射表见 [gRPC 教程](guide/15-tls-grpc.md#grpc)。
- 压缩：压缩不作用于 `application/grpc`。

请求体上限与期限由 `server.http.grpc.streaming` 决定，一个流仍占一个 `max_in_flight` 名额，停机收尾见第 13 节：

| `server.http.grpc.streaming` | 上限与期限 | 超限 |
|---|---|---|
| `false`（默认） | 整个 gRPC 请求体不超过 `server.http.grpc.max_message_bytes`，`handler_timeout` 照常计时 | HTTP 413，响应不带 `grpc-status` |
| `true`（要求 `server.http.h2.enabled`） | 不计累计 `max_body_bytes` 与 `handler_timeout`，只保留 `body_idle_timeout`；按 5 字节帧头逐条检查单条消息不超过 `server.http.grpc.max_message_bytes`（默认 4 MiB） | `grpc-status: 8`（RESOURCE_EXHAUSTED） |

#### Server-Sent Events 与长响应

`kxed::http::sse::Sse::new(&ctx, stream)` 把一个 `Stream<Item = Result<Event, E>>` 包成 SSE 响应，keep-alive 默认 15s（`DEFAULT_KEEP_ALIVE`），可用 `.keep_alive(KeepAlive)` 覆盖。Transport 进入 drain 时它先发一帧 `event: kxed.drain`、`retry: 1000`、`data: draining`，再正常结束响应，客户端按 `retry` 重连到其他进程；停机不把它记为退出错误。

`Sse::from_topic(&ctx, topic).await` 先按 `App::channel` 的规则判定，没有规则匹配返回 403 `channel_denied`，结论表见 5.2 节「频道规则」；放行后订阅 topic 广播，`data` 与 WebSocket 帧的 JSON 相同；进程内缓冲 64 条（`TOPIC_QUEUE_CAPACITY`），满时丢新帧并计 `kxed_http_sse_drop_total`。请求带身份时，`Sse::new` 与 `Sse::from_topic` 发出每个事件前复查 primary guard 的身份，不延长闲置期限，同一条流至多每秒查一次认证存储，间隔内只查凭据本地过期；身份已登出、被撤销或过期时发一帧 `event: kxed.unauthorized`、`data: unauthorized`（常量 `UNAUTHORIZED_EVENT`）后结束流，认证存储连续 3 次复查不可用才结束流（不足 3 次照常推送，复查成功即清零），匿名流不复查。流式 gRPC 只在建立时认证，撤销不终止已建立的流，长流在 service 里用 `AppCtx::from_extensions(request.extensions())?.on_connection()` 按间隔调用 `require_identity().await`。

SSE 与流式 gRPC 不受 `handler_timeout` 约束，request permit 一直持有到流结束，所以它们与 WebSocket、业务 TCP 一样占 `server.connections.max` 的全局名额和 `server.connections.max_per_source` 的来源名额（IPv4 单个地址、IPv6 的 /64，`server.connections.exempt_sources` 里的网段不计来源名额）。单个来源因此至多持有 `max_per_source` 条长响应，占不满 `server.http.max_in_flight`。响应头 `Content-Type` 以 `text/event-stream` 开头的业务响应（`Sse::new`、`Sse::from_topic` 与直接使用 axum `Sse` 的路由）在 handler 返回后取名额；开启 `server.http.grpc.streaming` 时 `application/grpc*` 请求在进入 handler 前取名额。名额随响应体释放：流结束、客户端断开或停机取消。

| 条件 | SSE | 流式 gRPC | 指标 |
|---|---|---|---|
| 同一来源已占满 `max_per_source` | 429，code `source_busy`，`Retry-After: 1`；handler 已建立的流随响应丢弃 | `grpc-status: 8`（RESOURCE_EXHAUSTED） | `kxed_connection_admission_reject_total{protocol="sse"\|"grpc_stream",reason="source_busy"}` |
| `server.connections.max` 已满 | 503，code `busy` | `grpc-status: 14`（UNAVAILABLE） | 同上，`reason="busy"` |
| admission 已关闭 | 503，code `closed` | `grpc-status: 14` | 同上，`reason="closed"` |

其他长响应用框架 state `kxed::http::HttpDrainSignal`（`ctx.http_drain_signal()?`）：`is_draining()` 读当前状态，`draining()` 在 Transport drain 开始时完成。不响应它的自定义长响应在 HTTP drain 切片到期后被取消，并记为退出错误（第 13 节）。

### 5.2 WebSocket

WebSocket 默认从 HTTP listener upgrade。设置 `server.websocket.bind` 或 `App::ws_bind` 后，已注册的 WebSocket route 使用独立 HTTP listener。

upgrade 请求的 `RequestContext` 在 101 response body drop 时取消。升级后的连接另建一个 `RequestContext`：request id、App state 与 `IdentitySet` 取自 upgrade 请求，cancellation 在连接清理时才取消，所以 `Ws::request_context()` 的 cancellation 表示连接结束。

`App::ws_with_protocols(path, protocols, handler)` 在握手时回显客户端 `Sec-WebSocket-Protocol` 里第一个出现在 `protocols` 中的子协议，handler 经 `Ws::protocol()` 读到它；没有匹配时不回显，`Ws::protocol()` 为 `None`。

经 `App::axum_router` 挂载、自己使用 axum `WebSocketUpgrade` 的路由不经过框架的 upgrade 路径，HTTP driver 照样放行升级：这类连接不占 `server.connections.max` 的槽位（槽位全满时请求入口仍按 503 拒绝升级请求），不计 `kxed_connection_in_flight`，沿用 axum 默认的 64MiB message 与 16MiB frame 上限，Transport drain 也不关闭它，应用要自己设上限并在停机时收尾。

handler 签名是 `async fn(Ws) -> Result<(), AppErr>`，facade 的 `App::ws` 与只依赖 `kxed-core` 的 `WsRoutes::ws` 相同。handler 返回（`Ok` 或 `Err`）即结束这条连接：框架发出不带关闭码与原因的 close 帧，`Err` 只按第 14 节的协议错误分级表写日志与计数，客户端看到的与正常关闭相同。单条消息解析失败不该断开连接时，handler 自己 `match` 结果并用 `send_text` 回报，不用 `?` 传出。`Ws` 提供：

- `recv()`：读取下一条文本或二进制 frame。对端离开返回 `None`：发 close 帧、不发 close 帧直接断开、RST，以及读侧报 `TimedOut`（keepalive 或 `TCP_USER_TIMEOUT` 断开静默消失的客户端）、`HostUnreachable`、`NetworkUnreachable`、`NetworkDown`、`NotConnected`、`ConnectionAborted`、`BrokenPipe`、`UnexpectedEof` 都属此类；超限、协议违规与非法 UTF-8 返回状态码 400 的 `Err`，其余本端 I/O 错误返回 500 的 `Err`。
- `send(event)`：发送 typed Event。
- `send_bytes(bytes)`：发送二进制 frame。
- `send_text(text)`：发送 `impl Into<Utf8Bytes>` 文本 frame，UTF-8 由类型保证，只判 65536 bytes 帧长上限，非 WebSocket wire 返回 `NoRoute`。`ConnectionSink` 的两个文本方法同样接收 `Utf8Bytes`；typed Event 的 `WsExt::send` 在 JSON 编码后只做一次 UTF-8 校验。
- `send_text_wait(text).await`：唯一的等待型发送路径，最多等待 1 秒，超时返回 `Busy`，连接进入 termination 时立即返回 `Closed`。
- `bind(uid)`、`unbind()`：维护 Presence。
- `join(topic)`、`leave(topic)`：维护本机 topic membership，`join` 不经频道规则。
- `subscribe(topic).await`：按 `App::channel` 的规则判定后 `join`，结论见下文「频道规则」。
- `filter_outbound(filter)`：topic 广播的 Event 帧写进这条连接的出站队列之前，在扇出线程上同步调用 `filter(topic, frame)`，`frame` 是 `WsFrame::Text` 的带 `topic` 信封。返回 `Some` 时写出返回的帧（文本或二进制，超过 65536 bytes 时跳过并计 `kxed_topic_wire_drop_total`），`None` 丢弃，丢弃的帧不计为送达。回调 panic 按丢弃处理并计 `kxed_topic_outbound_filter_panic_total`。再次调用替换上一个回调；本机广播与经 Fabric 转来的广播走同一扇出，N>1 时结论不变。presence channel 的成员帧、`send*` 与 `push` 不经过它；`ConnectionSink` 的缺省实现返回 `NoRoute`。
- `connection_id()`：本进程内的 `ConnectionId`，供 `broadcast(..).except(..)` 使用，不发给客户端；host 没有登记时为 `None`。
- `client_ip()`：握手请求的 `ClientIp`，连接上的 `AppCtx::client_ip()` 返回同一个值；按来源的连接配额也按它计，host 没有连接信息时为 `None`。
- `close()`：幂等请求关闭；不占 outbound data queue 槽，uid 与 topic 在有界物理 drain 结束后清理。
- `sink()`：可 clone、可跨 task 持有的 `ConnectionSink` 写入面。
- `identity()`、`identity_of(guard)`、`request_context()`：upgrade 请求上的身份与上下文，`identity()` 在连接上不复查。`require_identity().await`、`require_identity_of(guard).await`、`grants()`、`require_role`、`require_permission` 来自 `AppCtxAccess`，与其他上下文同一判定，连接上的身份与权限方法会复查认证记录，复查间隔由 `Ws::revalidate_every(interval)` 设置，见 [AUTH 撤销与活动](AUTH.md#撤销与活动)。`is_identity_unavailable()` 是 `Ws` 的固有方法。`Ws` 实现 `AsRef<AppCtx>`，`app()`、`state()`、`config()` 与 `push`、`broadcast`、`emit`、`submit` 直接在它上面调用（第 5.1 节）。

框架在连接 owner 里读 socket，与 handler 是否停在 `recv` 无关：读到的 Ping 得到 Pong，close 帧得到 close 回复，只推送、从不 `recv` 的 handler 同样如此。前提是没有未取走的预读数据帧：读泵最多预读 1 条数据帧交给 `recv`，该帧占住预读位期间框架停止读 socket，由 TCP 窗口把背压传回客户端，排在它后面的 Ping 与 close 要等 handler 用 `recv` 取走该帧后才被读到并应答。收到数据帧后从不 `recv` 的 handler 因此不会应答其后的 Ping，客户端的心跳超时会先断开连接；需要持续应答的 handler 必须 `recv` 并丢弃不关心的帧。帧与 message 上限、错误状态码和终止语义与直接读 socket 相同。读侧结束（close 握手完成或对端离开）本身不终止连接，预读的帧与离开信号仍留给 `recv`；只推送的 handler 由 writer 下一次推送或 Ping 写失败结束连接。

服务端按固定节奏发 Ping，间隔是 `min(15s, server.websocket.read_idle_timeout / 4)`，有出站流量时也不停。`server.websocket.read_idle_timeout`（默认 60s，1s..=24h）内没有任何入站帧（含 Pong）时读泵结束，连接关闭并计入 `kxed_connection_read_timeout_total{protocol="websocket",reason="read_idle"}`；任何入站帧都重新计时，只在读泵等待 socket 时计时。只依赖 `kxed-core` 的自定义 host 用 `Ws::with_read_pump(..., read_idle_timeout)` 取得同一读泵并在连接存活期间驱动它，读泵 future 返回 `ReadPumpExit::{Ended, IdleTimeout}`，stream 参数接受任意 `Stream<Item = Result<Message, axum::Error>>`；`Ws::new` 由 `recv` 直接读 socket，控制帧只在 handler 位于 `recv` 期间得到应答。

主 Router、独立 WebSocket Router 和框架共享 upgrade helper 都在发送 upgrade response 前把 WebSocket message 与 frame 上限固定为 65536 bytes。fragmented message 按重组后的总长度受同一 message 上限约束；超限数据不会成为 `WsFrame`，WebSocket stack 的 receive error 进入连接 termination，连接以 close code 1009（reason `message_too_big`）关闭；handler 的 `recv` 不再返回这条消息，可能随连接结束被取消而拿不到 400 的 `Err`，连接结束日志（`lifecycle=finished`）仍按 400 在 DEBUG 记一条。`WsFrame::Text` 直接持有 Axum 的 `Utf8Bytes`，从 socket message 转移所有权，不把 UTF-8 payload 深复制成 `String`；需要 `&str` 时使用该值的 `as_str()` 或 deref。

每条 WebSocket/TCP 连接的 outbound 同时受 256 queued items 和 1MiB queued 加 writer-in-flight retained bytes 约束；portable WebSocket Event 的每个 queue entry 同时计 CBOR body 与共享 JSON cache，不得只按较小的 wire JSON 计费。全部 WS/TCP/UDP outbound 另共享每 Runtime 64MiB process budget；同一 portable Event fan-out 的 CBOR body 与 JSON allocation 通过共享 lease 只计一次，不按 sink 数重复深计费。WS/TCP byte permit 和共享 Event lease 随 frame 跨 dequeue 持有到对应 socket write 成功或 frame drop，不能把 writer-local batch 移出预算。

同步发送只做有界 `try_send`，`Ws::send_text_wait` 是唯一例外。进程预算按连接公平分配：

| 条件 | 行为 |
|---|---|
| `try_send` 时任一容量不足 | 返回 `Reject::Busy` |
| 连接关闭后发送 | 返回 `Reject::Closed` |
| process budget 余量低于 16MiB（总量的 1/4），且 WS/TCP 连接已保留不少于 256KiB（连接上限的 1/4） | 该连接再 `try_send` 返回 `Reject::Busy`，余量只供积压少的连接入队；`Ws::send_text_wait` 不受此限，它本身有 1 秒上限 |
| `Ws::send_text_wait` 容量不足 | 在同一预算上等待最多 1 秒，超时仍返回 `Reject::Busy` |

`Ws::send_text_wait` 等待期间不截留其他连接释放的 process budget：每次有 process budget 释放时唤醒一个等待者重试整帧额度（另每 100ms 复查一次），其间空出的余量照常供其他发送方 `try_send`，预算接近耗尽时等待者因此可能等满 1 秒仍返回 `Reject::Busy`。

单次写期限管不到逐帧都能写完的慢读对端。出现以下任一情况即判为慢读并驱逐，计入 `kxed_connection_stall_evict_total`：

- 队首帧从入队到被 writer 取出超过 120 秒（写期限的两倍）。
- writer 每次取帧时队列仍非空且该连接保留字节不低于 256KiB，这种状态持续超过 120 秒（取帧时队列已空或保留字节降到 256KiB 以下即重新计时）。

驱逐时接收端同步丢弃队列中剩余的帧并归还其 byte permit 与共享 lease，不等 writer 写完 close；此后接收端只返回结束，writer 收尾、连接关闭。

每条 WebSocket/TCP 连接有独立于 data queue 的 one-bit termination signal。`Ws::close`、`Tcp::close`、handler 正常返回、peer EOF、fatal receive validation、writer 退出和 Runtime shutdown 都进入同一终止路径。

`recv` 读到对端 FIN 或 close 即终止连接，不保留半关闭连接：此后 handler 再发送返回 `Closed`，延后产生的回复被丢弃。只有从不 `recv` 的只推送 handler 看不到 FIN，业务 TCP 连接因而以半关闭状态继续向对端输出。handler 不 `recv` 时对端离开由 writer 的探活发现：WebSocket 按上文节奏写 Ping，业务 TCP 空闲满 15 秒时读取 socket 待取错误，写失败或有错误即 writer 退出。

信号先使 direct、Presence 和 topic sender 返回 `Closed`，owner 随即停止 handler；writer 关闭 receiver admission，并在固定 1 秒 per-connection deadline 内按 FIFO 写信号前已接纳的 outbound frame，再发送 WebSocket close frame 或执行 TCP write shutdown。超时 drop writer 以物理关闭 socket，并写不含业务数据的稳定 warn。即使 256-item queue 已满，close 仍返回 `Ok(())`。

业务 TCP 的 write shutdown 成功且 handler 已交还 `Tcp`（返回或被停止时随 handler 丢弃；被移进别的 task 时不交还，该 task 里的 `recv` 随终止返回 `None`，`Tcp` 被 drop 后 socket 关闭）后，连接与 HTTP 一样做 lingering close：再用至多 1s、1 MiB 读掉对端在途数据才关闭 socket，对端在关闭前后继续发送也不会让 RST 冲掉已写出的尾帧；这段收尾不占 connection slot，名额、停机 drain 与取消规则同 5.1 节 HTTP 连接。

Presence unbind、topic leave、Runtime connection removal、`kxed_connection_registry_entries` 计数和 connection slot 都保留到 writer 完成或被 drop，再由独立 once guard 只清理一次；Runtime shutdown 同时受更早的全局绝对 deadline 约束。

每个 Runtime 同时接纳的业务 WebSocket/TCP 连接数由 `server.connections.max`（默认 4096，1..=262144）决定，两种协议共用；`kxed_connection_limit` 输出上限，`kxed_connection_in_flight` 输出占用数。WebSocket 在产生 upgrade response 前、TCP 在 accept 后但在 split、connection queue、ConnMap 和 handler task 创建前执行 `try_acquire`：

| 条件 | WebSocket | 业务 TCP | 指标 |
|---|---|---|---|
| 全局容量用尽或 admission 已关闭 | upgrade 返回 503 | 立即关闭刚 accept 的 socket | `kxed_connection_admission_reject_total{reason="busy"}` |
| 同一来源（IPv4 单个地址、IPv6 的 /64）已占 `server.connections.max_per_source` 条（未配置时取 `min(256, server.connections.max)`） | upgrade 返回 429 | 立即关闭 socket | `kxed_connection_admission_reject_total{reason="source_busy"}` |
| 来源落在 `server.connections.exempt_sources`（默认 `127.0.0.0/8` 与 `::1/128`） | 不受按来源配额约束 | 同左 | 无 |

WebSocket、SSE 与流式 gRPC 的来源与请求的 `ClientIp` 相同（SecurityPlugin 按 `security.trusted_proxy` 还原，否则为连接对端）：SSE 与流式 gRPC 由 host 准入层在 Security 之前按同一规则还原，业务 TCP 的来源是连接对端。代理后接入时 `exempt_sources` 的写法与缺口见 [SECURITY 的连接与 UDP](../SECURITY.md#连接与-udp)。

带 `Upgrade: websocket` 的请求在最外层取得 request permit 后、进入 custom middleware 与 Session/Auth 之前先看 slot 余量，余量为 0 时直接返回同一个 503 并计入 `kxed_connection_admission_reject_total{protocol="websocket",reason="busy"}`，不为注定被拒的 upgrade 跑认证存储往返；余量非零时仍以 upgrade response 前的 `try_acquire` 为准。

permit 覆盖完整 connection owner future，直到 completed handle 被回收或 shutdown join。owner 在返回 permit 前发布 atomic completion hint；slot 不足时只有 hint 非零才锁 registry、回收 finished handle 并重试一次，锁内重查阻止并发 Busy 请求重复扫描。没有完成提示的稳定满载路径不得扫描最多 4096 项的 registry。hint 先于 handle finished 的竞态保留 hint 供下一次重试。owned task registry 达到 4096 项时先清除已完成 handle 再判断容量，连续短连接不会把历史完成项变成永久拒绝。

每条连接只有一个 Runtime owned Tokio task，handler 和 writer 作为同一 task 内的并发 future 运行，不创建 per-connection monitor 或 writer task。

typed Event 在 WebSocket 上编码为 JSON text，`kind` 是 Event 的 `name`（第 7.12 节）：

```json
{"kind":"TypeName","body":{}}
```

经 topic 广播送达 WebSocket 与 `Sse::from_topic` 成员的信封在末尾多一个 `topic` 字段，`send` 与 `push` 的信封没有它：

```json
{"kind":"TypeName","body":{},"topic":"orders.42"}
```

最终 JSON text 必须不超过 65536 bytes，JSON escaping 和 envelope 字段（含 `topic`）都计入。

当前 WebSocket 的 direct `send` 已知唯一 wire，只执行一次 bounded JSON serialization 和 UTF-8 validation，并把已验证的 `Utf8Bytes` 放入只供本机 writer 使用的 `LocalWebSocketText` frame；该路径不生成 CBOR body。`push`、跨节点投递和 mixed topic fan-out 保留 portable `ClientFrame` 的 CBOR body，共享的 JSON cache 最多计算一次；本机 topic 已持有原始 Event 时直接预填 cache，远程收到 CBOR body 后才 lazy decode。portable frame 还共享成功的 `Utf8Bytes` 或确定性 validation error，同一 frame 的 N 个 WebSocket sink 只执行一次 UTF-8 validation 和 `Utf8Bytes` conversion，writer 只做 O(1) clone。

所有路径都在任何连接 queue 接纳前完成对应 wire 校验。bounded JSON writer 明确区分 codec 未注册、CBOR decode 失败、JSON encode 失败和超过上限，结果都不会被折叠为 `NoRoute`：

| 条件 | 行为 |
|---|---|
| 最终 text 超限 | 只有这种情况返回 `Reject::TooLarge` |
| JSON encode 失败 | 返回 `Reject::Encode` |
| codec 不可用、UTF-8 无效或内容无效 | 内部结果不会产生部分 enqueue，也不会删除仍有连接的 Presence owner |
| 成功 | JSON 使用共享 `Bytes` |

`send_bytes` 保持 binary frame。框架不强制客户端使用 channels 协议。

#### 频道规则

`App::channel(pattern, rule)` 登记规则，`Ws::subscribe`、`kxed::net::channels()` 与 `Sse::from_topic` 共用同一张表，应用没有给 `TopicAuthorizer` 时 Livecell 页面订阅的 topic 也按它判定（见 [LIVECELL 的 topic 授权](LIVECELL.md#topic-授权)）。topic 以 `.` 分段，`{name}` 匹配一段，`{*rest}` 匹配其后全部；含 `/` 的 topic 不匹配任何规则。模式非法时 `App::channel` 登记即记入启动错误，与已有模式冲突时 `start` 失败。结论如下，内部错误文本只写 warn，不回给客户端：

| 条件 | 结论 |
|---|---|
| 没有规则匹配 | 403 `channel_denied` |
| 规则返回 `Ok(false)` 或 4xx（参数解析失败、找不到记录） | 403 `channel_denied` |
| 规则返回 401（身份缺失或已撤销） | 401 原样透出 |
| 规则返回 5xx | 503 `channel_unavailable`，不放行 |
| 规则放行但连接已加入 256 个 topic | 429 `topic_limit_exceeded` |

`kxed::net::channels()` 是只做订阅、退订与 whisper 转发的 WebSocket handler，帧都是 JSON text，`kxed::net::channels_script` 提供浏览器客户端 `KxedChannels`：

| 方向 | 帧 |
|---|---|
| 客户端 -> 服务端 | `{"type":"subscribe","topic":..}`，重连后加 `"resume":true`；`{"type":"unsubscribe","topic":..}` |
| 客户端 -> 服务端 | `{"type":"whisper","topic":..,"event":..,"data":..}`：`event` 1 到 256 字节，`data` 是任意 JSON，缺省 `null`；成功时没有应答 |
| 服务端 -> 客户端 | `subscribed`、`unsubscribed`（带 `topic`）；`resumed`（带 `topic` 与 `lagged`）；`denied`（带 `topic`、`status`、`error`，whisper 被拒时另带 `event`） |
| 服务端 -> 客户端 | 同 topic 其他连接的 whisper：`{"kind":"kxed.whisper","body":{"event":..,"data":..},"topic":..}` |
| 服务端 -> 客户端 | 解析失败回 `{"type":"error","error":"bad_frame"}`，连接保持打开 |
| 服务端 -> 客户端 | 已订阅 topic 上的 Event 是上文带 `topic` 的 `{"kind","body","topic"}` 信封 |

连接带 primary guard 身份时，handler 在读第一帧之前按 `Identity::uid()`（`<guard>:<subject>`）`bind`，登记失败（uid 表满或超长）就结束连接：这个 handler 不做身份检查，撤销全部凭据与 `disconnect_user` 靠 uid 才能关掉它，两个 guard 的同名 subject 是两个 uid。presence 成员的 `id` 同样是这个 uid。`Sse::from_topic` 的连接同样按它登记，因 `Unauthorized` 被断开时先发 `kxed.unauthorized` 再结束流。

一条 whisper 会被放大成订阅者数份，所以按下表逐项判定，任一项不通过就回 `denied`（带 `event`），连接保持打开：

| 条件 | 拒绝 |
|---|---|
| 这条连接没有经 channels 订阅成功这个 topic，或已退订 | 403 `channel_not_subscribed` |
| topic 不匹配任何 `App::allow_whisper(pattern)` 模式（缺省没有模式，whisper 一律关闭） | 403 `topic_whisper_denied` |
| `data` 序列化后超过 4 KiB | 413 `topic_whisper_too_large` |
| 这条连接最近 1 秒（滑动窗口）已转发 10 帧，或这个 topic 在本进程当前 1 秒（固定窗口）已转发 50 帧 | 429 `rate_limited` |

按 topic 的计数只在本进程，N 个进程上的发送者合计至多 N × 50 帧每秒。转发是排除发送者的 `broadcast`，信封的 `kind` 是保留的 Event 名 `kxed.whisper`，N>1 时与普通广播同样经 Fabric 送到其他进程上的成员，`Ws::filter_outbound` 与 `subscribe_topic` 也看得到它；广播被拒时回 `denied`，`status` 与 `error` 取自 `BroadcastError`。滚动升级期间不认识这个 Event 的旧版本进程跳过它，其上的连接收不到 whisper。

topic 广播没有回放缓冲，`resumed` 的 `lagged` 恒为 `true`。应答排不进出站队列（`send_text_wait` 返回 `Busy`）时 handler 以错误结束连接，客户端重连后重新订阅。客户端控制帧的解码登记为 fuzz target `channel_request`。

## 6. 业务 TCP 和业务 UDP

### 6.1 业务 TCP

业务 TCP 与内部 Fabric TCP 是两套独立协议和端口。一个进程可以有多个业务 TCP 监听，每个用 `App::tcp(name, TcpService::new(handler))` 注册，handler 签名是 `async fn(Tcp) -> Result<(), AppErr>`，每条连接使用独立 handler task 和 outbound queue。监听地址按以下顺序取第一个给出的值：`TcpService::with_bind_addr(addr)`、`server.tcp.listeners.<name>.bind`、`server.tcp.bind`（默认 `127.0.0.1:9443`）。名字只能用 `[a-z0-9_]`，长度 1..=64；配置了 `server.tcp.listeners.<name>` 却没有同名注册时启动失败，同名注册两次在绑定之前失败。

连接的 `Tcp` 带一个 `RequestContext`，request id 与 HTTP 同格式（`<node8>-<gen8>-<seq016x>`），连接任务运行在带 `protocol`、`request_id` 与 `handler`（取值 `codec`）字段的 `connection.serve` span 内；`Tcp` 实现 `AsRef<AppCtx>`，上下文方法与出站调用同第 5.1 节；`sink()` 是可跨 task 持有的写入面；业务 TCP 没有认证层，身份由业务协议自己建立。

框架为业务 TCP 提供两道读期限，handler 不必自己实现。两者都只在 handler 调用 `Tcp::recv` 等待入站数据时计时，handler 自己处理数据的时间不算：

| 条件 | 行为 | 指标 |
|---|---|---|
| 连接建立后 `server.tcp.first_frame_timeout`（默认 10s，100ms..=10m）内没有读到第一帧 | 关闭连接，`recv` 返回 `None` | `kxed_connection_read_timeout_total{protocol="tcp",reason="first_frame"}` |
| 此后相邻两帧之间超过 `server.tcp.read_idle_timeout`（默认 5m，1s..=24h） | 关闭连接，`recv` 返回 `None` | `kxed_connection_read_timeout_total{protocol="tcp",reason="read_idle"}` |

默认 frame：

```text
u32 little-endian payload length | payload
```

payload 上限为 65536 bytes，空 frame 有效。超长入站 frame 关闭该业务连接，超长出站返回 `Reject::TooLarge`。bind、topic、每连接 256 items 加 1MiB queued wire bytes 和 close 语义与 WebSocket 相同。

`Tcp::recv()` 返回一帧 `Bytes`，`recv` 读到 FIN 即终止连接，不支持半关闭后再回复：

| 条件 | `recv` 返回 |
|---|---|
| 对端离开（FIN、RST，以及读侧报 `TimedOut`、`HostUnreachable`、`NetworkUnreachable`、`NetworkDown`、`NotConnected`、`ConnectionAborted`、`BrokenPipe`、`UnexpectedEof`）且缓冲区没有残留半帧 | `None` |
| 缓冲区残留半帧，不论哪种离开 | 400 的不完整帧 `Err` |
| 其余本端读错误 | 500 的 `Err` |

`send(event)` 发送 CBOR 编码的 Event payload；`send_bytes` 原样成帧。默认 writer 以 4-byte header 加原始 `Bytes` 分段发送，不复制 payload；最多 32 帧组成一次固定大小 vectored-write batch，并正确延续跨 header、payload 和 frame 的 partial write。

应用可用 `TcpService::with_codec(factory)` 换成 tokio-util 编解码器，名字从 `kxed::net::codec` 引入（`LengthDelimitedCodec`、`LinesCodec`、`AnyDelimiterCodec`、`BytesCodec`，以及 `Decoder`、`Encoder` trait）。`factory` 在每条连接通过 connection admission 之后调用两次，读写各持一个实例（被准入拒绝的连接不执行它）；factory panic 时只关闭这条连接并计入 `kxed_handler_panic_total`，accept 循环继续接纳新连接。

codec 的 `decode` 返回 `Ok(None)` 之后缓冲区只在尾部追加，解码器可以保存扫描进度而不必从头重扫；`encode` 追加一个完整 wire frame。`TcpService::with_max_frame_len(len)` 限制单帧 wire 长度（含分帧开销，缺省 `MAX_TCP_PAYLOAD + 4`），读缓冲与编码输出都受它约束。

partial read、一次 read 中的多个 frame、codec error、超长 payload、wire buffer 到达上限、socket read error、EOF 半帧和 shutdown 都由运行时统一处理；fatal receive result 在返回 `Err` 前先触发连接 termination，因此业务即使捕获错误也不能继续持有活动连接。无论 wire codec 如何，解码后的 payload 仍不得超过 65536 bytes（`kxed::limits::MAX_TCP_PAYLOAD`）。不调用 `with_codec` 时使用默认分帧并走批量写路径。

### 6.2 业务 UDP

业务 UDP 与成员 gossip UDP 是两套独立协议和端口。一个进程可以有多个业务 UDP 监听，每个用 `App::udp(name, UdpService::new(handler))` 注册，handler 签名是 `async fn(Udp) -> Result<(), AppErr>`。地址顺序与名字规则同业务 TCP：`UdpService::with_bind_addr(addr)`、`server.udp.listeners.<name>.bind`、`server.udp.bind`（默认 `127.0.0.1:9444`）。一个数据报触发一次 handler，同时在途超过 256 个时新数据报被丢弃并计入 `kxed_udp_drop_total{reason="handler_capacity"}`，入站不跨进程转发。

`Udp` 是一个入站数据报与它的回复面：

- `peer_addr()`、`bytes()`、`into_bytes()`：来源地址与原始数据。
- `reply(event)`：向当前数据报的来源发送 CBOR 编码的 Event payload，经同一个监听发出。
- `reply_bytes(bytes)`：向当前数据报的来源发送原始数据报。
- `bind(uid)`：把当前数据报的来源地址纳入 Presence，绑定按（监听，来源）区分。
- `Udp` 实现 `AsRef<AppCtx>`：`app()`、`state()`、`config()` 与 `push(uid, event)`、`broadcast(topic, event)` 等跨能力调用直接在它上面调用（第 5.1 节）。

回复目标只能是本数据报的来源，handler 不能把回复发往任意地址。UDP 来源可以伪造，未认证来源的回复因此受放大预算约束：

| 条件 | 行为 | 指标 |
|---|---|---|
| 来源尚未 `bind`，本数据报的 `reply` 与 `reply_bytes` 累计字节超过入站数据报的 3 倍 | 超出的那次回复返回 `Reject::TooLarge`，不发送 | `kxed_udp_reply_reject_total{reason="amplification"}` |
| 来源已经 `bind(uid)` | 视为已认证，不受 3 倍预算约束 | 无 |

UDP 不保证交付、顺序或不重复；需要确认和重试的业务在 payload 层定义协议与幂等键。出站的边界：

| 项 | 上限 |
|---|---|
| outbound writer queue | 256 |
| direct reply path | 1MiB byte budget |
| 每个 Presence 地址绑定 | 独立 1MiB byte budget |
| Runtime process outbound budget | 64MiB，direct reply 与地址绑定共同计入 |
| 框架发送 payload | 65507 bytes，即 IPv4 UDP 的可移植 payload 上限；65507 bytes 可接纳，65508 bytes 同步返回 `Reject::TooLarge` |

- sender 发布：Runtime 的 datagram sender 使用 `ArcSwapOption` 发布；direct reply 与 Presence push 每次只取得 O(1) `Arc` snapshot，不取得全局 sender mutex。
- 停机：shutdown 在 binding cleanup 前原子 swap 为 `None`，之后的新 snapshot 同步返回 `Reject::Closed`；swap 前已取得的 snapshot 仍服从相同 queue 和 byte admission。
- permit：byte permit 从 queue 跨 dequeue 持有到 `send_to` 完成或 datagram drop。Presence push 直接进入同一个 datagram queue，不创建每地址中间 channel 或 writer task。

每个 Runtime 保留的 UDP 地址绑定数由 `server.udp.max_bindings`（默认 4096，1..=262144）决定，`kxed_udp_bindings` 输出当前数量，`kxed_udp_binding_limit` 输出上限，按 64 个 shard 存储；新地址容量用尽时 `bind` 返回 `Reject::Busy`，不会创建 Presence entry 或 per-address byte budget；被拒的 bind 按 `reason="capacity|closed|too_large"` 计入 `kxed_udp_binding_admission_reject_total`。同一地址 rebind 不额外占用容量：uid 不变且映射未被单登录抢占时只刷新活动时间，不分配新 `ConnId`，也不广播 Presence Put；uid 变化或旧映射已被抢占时用新 `ConnId` 替换旧映射。被单登录抢占的映射在该地址下一个入站数据报到达时解除，不再续期。地址默认 30 秒无新入站数据报后解除绑定。反向代理或 Load Balancer 的 UDP association timeout 必须覆盖该活动期，否则 server push 无法回到客户端。

每个入站数据报只锁定它所在的 binding shard 来刷新 `last_seen`，不争用全局 binding mutex。expiry task 每 tick 最多从一个 shard 取出 64 个到期映射，复用回收 buffer，并在锁外执行 Presence unbind；满批时继续同一 shard，否则推进到下一 shard。因此清理成本有固定单次上限，不每秒扫描或复制整张表。

## 7. Task、result dispatch 和 Event

Task 是唯一后台任务 capability。它与 result dispatch 和 Event 具有不同等待点，不合并成万能消息抽象：Task 返回可查询、可取消的生命周期 handle；result dispatch 等待一次函数结果；Event 只做有界通知。

默认 assembly 为 Normal、Map、MapReduce 的 Now、At、After、Cron 安装持久执行。`tasks.storage` 选择数据源，`App::task_store` 可注入应用管理的存储，选择规则与进程数量无关。共享数据库与 namespace 的实例自动分担任务。`TaskService::new` 和未安装存储的独立 TaskPlugin 提供显式内存执行。两种模式使用相同业务声明、提交与句柄 API；存储配置、数据库确认、租约恢复及容量见 [Task 存储协议](../capabilities/task/STORAGE.md)。

### 7.1 封闭类型和声明

`TaskMode` 恰好包含 `Normal`、`Map`、`MapReduce`，trigger family 恰好包含 `Now`、`At`、`After`、`Cron`。一次性 trigger 与 Cron schedule 使用不同 public 类型。不得增加隐藏 mode、把 reduce 表示为第四种 mode，或用 plugin 类型表达这些差异。

<!-- 不编译：封闭类型的形状摘要，CronSchedule 的私有字段省略 -->
```rust,ignore
pub enum TaskMode { Normal, Map, MapReduce }
pub enum InstanceTrigger { Now, At(SystemTime), After(Duration) }
pub struct CronSchedule { /* validated expression, UTC or CRON_TZ=<IANA name> */ }
```

#### Task 声明的写法

`#[task]` 写在 `impl NormalTask for T`、`impl MapTask for T` 或 `impl MapReduceTask for T` 块上，`T` 自己写 `#[derive(Serialize, Deserialize)]`。

- 类型来源：mode 取自 trait 名，output 与 error 取自 `run`、`map` 或 `reduce` 返回的 `Result<O, E>`，Map 与 MapReduce 的 child 取自 `type Child`；在属性里写 `mode`、`output`、`error` 或 `child` 编译失败，报错写明它们来自 impl 块。
- handler 签名：上下文按引用传入，`NormalTask::run(self, &TaskCtx)`、`MapTask::map(self, &MapCtx<Self::Child>)`、`MapReduceTask::map(&mut self, &MapCtx<Self::Child>)` 与 `MapReduceTask::reduce(self, &ReduceCtx<..>)`，都是 `async fn`。MapReduce 的 `map` 取 `&mut self`，因为 map 改过的 root 值在 seal 后作为检查点持久化，恢复后的 `reduce` 从它重建。
- 失败钩子：`impl NormalTask` 块里写 `async fn failed(self, ctx: &TaskCtx, failure: TaskFailure<E>)` 时 `#[task]` 登记钩子（生成 `TaskSpec::FAILED_HOOK = true`，手写 `TaskSpec` 自己设置）。Task 结算为 `Failed`（含进入死信）时，钩子记录与终态在同一次存储写入里接纳，之后至少执行一次，执行中途崩溃时会再执行，外部副作用要幂等，用 `ctx.delivery_key()` 去重，`ctx.origin()` 是 `TaskOrigin::Failed(原 TaskId)`；`Cancelled`、`DeadlineExceeded`、`Lost` 不触发，钩子记录不重试，它自己失败时不再触发钩子。需要持久存储，显式内存模式注册时返回 `TaskRegisterError::FailedHookRequiresDurable`。

声明参数都可以省略：

| 参数 | 约束 | 缺省 |
|---|---|---|
| `name = ".."` | 跨进程名字，1..=256 个可见 ASCII 字符，规则见第 7.12 节 | 类型名 |
| `aliases = [".."]` | 旧名字列表，新声明领取这些名字下的未结束记录；两个声明认领同一个别名，或别名等于自己的名字，启动前报错 | 无 |
| `max_input`、`max_result` | 输入与结果编码后的字节上限，只用来收紧；越界时注册报错 `TaskRegisterError::InvalidInputLimit` 或 `InvalidResultLimit`，带名字、声明值与上下限 | 协议上限 `kxed::limits::MAX_TASK_INPUT_BYTES` 与 `MAX_TASK_RESULT_BYTES` |
| `dead_letter` | 只接受 normal；需要持久存储，内存模式与图 child 注册时 fail-closed（`DeadLetterRequiresDurable`、`DeadLetterNotNormal`） | 不进死信 |
| `encrypted` | 任何模式；输入与 `ctx.checkpoint` 的进度写进持久存储前用 `app.key` 派生的 `Crypto` 加密，purpose 是声明名，记录、Cron 模板、后继与 Map child 里都是密文（首字节 0xFF 加 base64url），领取后在 runner 里解开，密文按声明的 `max_input` 计；改名后按 `aliases` 里的旧名也能解开；缺 `app.key` 时 `config check` 与启动都失败并列出声明名。轮换时旧 key 留在 `app.previous_keys` 直到旧记录结束，否则旧记录按输入不可读处理。读方按首字节分辨密文与明文，加上或去掉 `encrypted` 前后写下的记录都能执行；显式内存模式不落盘，不加密 | 明文 CBOR |
| `priority = "high" \| "normal" \| "low"` | 任何模式 | `normal` |
| `queue = "name"` | 只接受 normal（`QueueNotNormal`）；名字为 1..=64 字节的 ASCII 字母、数字、`-`、`_` 或 `.`；声明过的队列自动存在，并发取 `tasks.queues.default_concurrency`，`default` 队列除外（第 7.11 节） | `default` |
| `retry = "at_least_once" \| "none"` | 设置 `TaskSpec::RETRY`，其他策略在提交点写 `.retry(RetryPolicy::..)`；`at_least_once` 要求错误类型实现 `CallFailure`（第 7.4 节） | `none` |
| `exclusive = "account:{account_id}"` | 互斥键模板：非空可见 ASCII、不含空白，`{field}` 取 Task 自己的字段，`{{`、`}}` 是字面括号；模板写错时编译失败并给出改法，引用不存在的字段由 rustc 报错；提交处 `.exclusive(..)`、`.exclusive_or_skip(..)` 与 `.exclusive_or_queue(..)` 覆盖这个键，需要持久存储，语义见第 7.11 节 | 无 |
| `exclusive_policy = "queue" \| "skip"` | 声明的互斥键被占用时后到的怎么处置，设置 `TaskSpec::EXCLUSIVE_POLICY`；`skip` 让后到的在轮到执行时以 `Cancelled` 结束；必须与 `exclusive` 一起写，提交处 `.exclusive(..)` 换键时沿用它 | `queue`（`ExclusivePolicy::Queue`） |
| `unique = "order:{order_id}"` | 唯一键模板，写法与 `exclusive` 相同，生成 `TaskSpec::unique_key`；提交处 `.unique(..)`、`.unique_until_started(..)` 与 `.unique_until_finished(..)` 覆盖这个键，需要持久存储，语义见第 7.11 节 | 无 |
| `unique_until = "started" \| "finished"` | 声明的唯一键挡到哪个阶段，设置 `TaskSpec::UNIQUE_POLICY`；必须与 `unique` 一起写，提交处 `.unique(..)` 换键时沿用它 | `finished`（`UniquePolicy::UntilFinished`） |
| `rate = "60/1m"` | 只接受 normal；`条数/窗口`，条数至少 1，窗口 1ms..=24h 的整毫秒，只写单位时按 1 个单位（`"10/s"`）；写错时编译失败并给出改法；设置 `TaskSpec::RATE`，需要持久存储，语义见第 7.11 节 | 不限速 |
| `global_concurrency = 2` | 只接受 normal；1..=1024（`MAX_GLOBAL_CONCURRENCY`），设置 `TaskSpec::GLOBAL_CONCURRENCY`，需要持久存储，语义见第 7.11 节 | 只受本进程并发约束 |
| `slow = "5s"` | 只接受 normal；`0s` 或 `1ms`..=`24h` 的整毫秒，写错时编译失败并给出改法；单次 attempt 超过它时写一条 WARN，覆盖 `tasks.slow_threshold`，`0s` 对本声明关闭（第 1 节的慢请求与慢 Task 行） | 取 `tasks.slow_threshold` |

`encrypted` 只加密输入、`ctx.checkpoint` 的业务进度与 MapReduce 写进检查点的 reducer 状态。结果、错误与互斥键照常是明文（唯一键存的是无钥摘要），键模板不要引用敏感字段；匿名 Cron 计划的 id 由明文输入派生，同一份输入重复 `schedule_cron` 得到同一个计划。幂等指纹不能按密文算（每次不同），也不能用明文的无钥哈希（低熵输入可被枚举），改为 `app.key` 按声明名派生的子密钥对明文做 keyed hash，所以同键重提照常收敛，轮换 `app.key` 之后的同键重提按新输入对待。

`TaskPlugin` 启动时普查一次存储（`TaskStore::name_census()`），没有声明或别名认领的未结束记录按（键, 名字）逐组写 warn，条数写入 `kxed_task_unregistered_name_records`；普查失败或超过 `storage_startup_timeout` 只写 warn，不拒绝启动。

#### 提交与计划注册

Task trigger family 恰好包含 Now、At、After 和 Cron，但 public 类型按 cardinality 分开。不存在同时表示一次 Task 和无限 occurrence schedule 的 public `Trigger` enum。

- 声明集合：`#[task]` 把可序列化输入、静态名字、mode、handler bridge 和结果上限注册到进程级 `Tasks` declaration set；`TaskPlugin` 和 direct `TaskService` 创建时校验并安装同一集合。Cron 不作为类型级 declaration，因为带字段 Task 必须由调用方提供具体实例；调用方以同一个 Task 类型和实例调用 `schedule_cron`。
- 一次 Task：`ctx.submit(task)` 每次接纳一个 Task instance 并返回 `TaskHandle<T>`。
- 计划：`schedule_cron(schedule, task)` 接受表达式字符串或 `CronSchedule`（`IntoCronSchedule`），注册一个 schedule 并返回 `CronHandle<T>`。同内容重复注册复用已有计划；`declare_cron` 按名字对账，同名计划内容变化时替换旧计划（第 7.5 节）。`CronHandle<T>` 本身没有 Task result，每个 accepted occurrence 才创建一个独立 `TaskId` 和 `TaskHandle<T>`。

`ctx.submit(task)` 返回 `Submit<'_, T>`，`.await` 时才接纳，返回 `Result<TaskHandle<T>, TaskSubmitError>`。`T: TaskSpec` 约束写在 `submit` 上，缺 `#[task]` 时报错落在提交处，不附带去掉 `.await` 的误导建议。链式方法都可省略，取值在 admission 时冻结：

| 方法 | 作用 |
|---|---|
| `.at(SystemTime)`、`.after(Duration)` | 延迟触发，缺省立即（Now） |
| `.key(impl Into<String>)` | 幂等键，合法性在 `.await` 时判定（第 7.4 节） |
| `.unique(key)`、`.unique_until_started(key)`、`.unique_until_finished(key)` | 唯一键：同名 Task 同键的记录在声明的阶段内（后两者分别固定到开始执行前与结束前）不入队，`.await` 返回那一条的 handle（第 7.11 节） |
| `.retry(RetryPolicy)` | 覆盖声明的重试策略，`RetryPolicy::none()` 关闭 |
| `.timeout(Duration)`、`.deadline(SystemTime)` | 相对执行时限或绝对 deadline，二选一；相对时限与单 attempt 期限的上限都是 24h |
| `.priority(TaskPriority)` | 覆盖声明的优先级，不进入幂等指纹 |
| `.affinity(TaskAffinity)` | 放置亲和（第 7.7 节） |
| `.cancellation(CancellationToken)` | 显式 cancellation linkage |
| `.max_result(bytes)` | 把这次的结果上限收得比声明更紧，不能放宽 |
| `.within(&txn)` | 在调用方的 sea-orm `DatabaseTransaction` 里接纳，非事务连接编译不过；事务用 `db.begin_write()` 开（第 7.4 节） |
| `.then(next)` | 这一条 `Succeeded` 后提交 `next`，多次 `.then` 依次串成链；每一环与前一环的终态在同一次存储写入里接纳 |
| `.catch(fallback)` | 链上任一环结算为 `Failed`（含死信）时提交 `fallback`，后面的环不再提交；`Cancelled`、`DeadlineExceeded`、`Lost` 不触发。`.then` 与 `.catch` 需要持久存储，显式内存模式返回 `TaskOptionsError::ChainNeedsStorage`；Map 与 MapReduce root 同样接受，作为整批子任务的完成回调 |

选项违规在 `.await` 时以 `TaskSubmitError::InvalidOptions(TaskOptionsError)` 返回。默认一次 attempt。handle Drop 不取消 Task。调用方只有显式 `cancel()` 或 `.cancellation(token)` 才传播取消；token 在 admission 前已经 cancelled 时同步拒绝且不创建 TaskId。Map/MapReduce child 总是链接 root cancellation，不能覆盖为 detached。Cron occurrence 没有单次选项：重试与优先级取声明值，每个 occurrence 被接纳时才得到自己的 deadline。

持久模式由提交进程的 runtime 持有关联，提交 future 或句柄被丢弃不影响已登记的 token。取消写入共享存储并对其他执行进程生效；提交进程退出后 token 不再被观察，持久任务本身仍可恢复。每进程关联数受 `result_items` 限制，待提交输入受 `ready_bytes` 限制，容量等待受 `admission_timeout` 限制。关闭前需要确认取消时使用 `TaskHandle::cancel().await`。

#### 输入与结果上限

声明的输入与结果编码上限如下，三个常量经 `kxed::limits` 导出，同一声明在 N=1 与 N>1 下使用相同边界：

| 声明常量 | 上限 | 下限 |
|---|---|---|
| `MAX_ENCODED_INPUT_BYTES` | `MAX_TASK_INPUT_BYTES`（`MAX_REMOTE_ENCODED_BYTES - REQUEST_ENVELOPE_OVERHEAD`，63,000 bytes） | 1 |
| `MAX_ENCODED_RESULT_BYTES` | `MAX_TASK_RESULT_BYTES`（`MAX_REMOTE_ENCODED_BYTES - REPLY_ENVELOPE_OVERHEAD`，64,504 bytes） | `MIN_ENCODED_RESULT_BYTES`（64 bytes） |

- 帧预留：`MAX_REMOTE_ENCODED_BYTES` 是 64KiB 减去 1KiB wire 头预留，请求还需容纳声明名字、上下文、亲和 key、审计操作者、attempt 期限与完整持久租约，应答需容纳结果 envelope。
- 缺省与大数据：声明参数缺省就取这两个上限，更大的数据写进对象存储或数据库，Task 只传引用。
- 结果下限：保证容量错误和 `Lost` 也能发布为终态。
- 帧 kind 0：远端执行请求帧的 kind 0 只属于带租约（fenced）的帧，规范编码首字节是 0；无租约而 kind 为 0 的帧一律按 `Serialization` 拒收。

入站远端执行在取得容量和调用 handler 前，按接收端的 Task 声明验证 payload 不超过 `MAX_ENCODED_INPUT_BYTES`，result 上限落在 `MIN_ENCODED_RESULT_BYTES..=MAX_ENCODED_RESULT_BYTES`。不符时返回内部 `RemoteRejection::SchemaMismatch`，该次执行不会进入 handler。

#### TaskPlugin 与执行上下文

`TaskPlugin` 是唯一 provider。facade 私有 assembly 自动注册它；直接 package assembly 可以注册 `kxed_task::TaskPlugin` 并提供同一 `kxed-core` capability。两条入口公开相同 `TaskService`、`TaskHandle`、状态机和错误类型，不创建 wrapper 或第二份运行时状态。

`TaskCtx`、`MapCtx` 与 `ReduceCtx` 的 `app()`、`state()`、`config()` 读实际执行进程的 `AppCtx`（第 5.1 节）。Normal handler、Cron occurrence、Map mapper、Normal child 和 MapReduce reducer 都这样读取该进程的 typed state 与 config。状态来自同一 App 的 plugin graph，包括在 TaskPlugin 之后启动的业务 plugin。远端执行只传输任务声明、输入和执行元数据，接收端注入自己的 AppState；数据库连接、service 实例、request scope 和 HTTP identity 不跨进程传输。

执行元数据包含审计操作者 `TaskCtx::actor()`：`submit` 在接纳时取提交方的 `current_actor()`，没有作用域时为 `system`；Cron occurrence 一律为 `cron`，不沿用注册者；Map child 与 reducer 继承 root 的操作者。handler、mapper 与 reducer 在该操作者的 `within_actor` 作用域内运行，N=1、跨进程执行与持久领取后看到同一个操作者；审计操作者只用于记录谁发起了写入，不是授权凭据。需要用户或租户身份的任务必须在输入中显式携带经过授权的业务标识，并在执行时按业务策略校验。standalone `TaskService::with_app_state` 接受调用方的 AppState；其他 standalone constructor 使用空 AppState。

#### TaskSettings 与 scheduler 存活

`TaskSettings` 的全部 duration 必须非零，且在创建服务时能转换为当前平台可表示的 `Instant` deadline；超出范围返回 `TaskSettingsError`，其中 `field` 是违规的 `TaskSettings` 字段，`rule` 是 `TaskSettingRule`（自身范围，或不超过、不低于、不超过另一字段三分之一），不启动 scheduler。`validate` 只检查运行期自洽；`validate_durable` 再要求 `control_timeout` 不超过 `storage_lease_duration` 的三分之一，带持久存储的构造路径都用它。facade 的 typed config 继续执行其公开上限，并把两者的错误映射为 `tasks.*` 配置键。显式 `drain_for` 和 `shutdown_for` 的调用窗口沿用 Tokio duration timer 的溢出处理，无法表示的远期时刻使用 Tokio 的未来 deadline，不因时间加法 panic 而跳过准入关闭或任务清理。

`TaskPlugin` 通过 managed supervisor 检查 scheduler 的存活状态。Active 期间 scheduler 退出会立即唤醒检查，持久 dispatcher 每 50ms 检查一次。

| 条件 | 行为 |
|---|---|
| 首次受控 poll 发现 scheduler 已停止 | App 启动失败 |
| 在 plugin drain 之外停止 TaskService，或 scheduler 异常退出 | 关闭 Task external 与 Cron admission，并通过 PluginHealth 使 readiness 失败，App shutdown 返回相应错误 |
| 持久 dispatcher 在领取或清理遇到非暂时存储错误，或 panic | 永久停止并写 error 日志，收尾见下文 |
| Cron 扫描遇到可按 `(id, incarnation)` 定位的损坏行 | 只排除该行一个存储租期，其余计划照常推进 |
| Cron 扫描错误定位不到单行 | 暂停本机 Cron 一个存储租期，见 `capabilities/task/STORAGE.md` |
| 正常 plugin drain | 先发出 supervisor 的 stop 信号，再执行 Task 的 drain 和 shutdown，不把正常退出报告为故障 |

持久 dispatcher 永久停止前放弃本机在飞执行，并发 release 其领到的租约，每次 release 受 `control_timeout` 约束，其他进程不必等租约到期。关联取消按停机规则收尾，尚未取出的关联接纳返回 `Closed`，已触发的 token 在 `control_timeout` 内继续提交取消。

health failure 写明是存储错误（附错误文本）、panic 还是无错误退出；此后 `submit` 与 Cron 注册返回 `Closed`，不返回可重试的 `Storage(Unavailable)`。`TaskService::with_storage` 直接 assembly 没有 supervisor，调用方据 `Closed` 与这条日志判定服务已不可用，需要重建 TaskService。

TaskService 在 spawn scheduler 前建立退出 guard。scheduler 正常返回、panic 或首次 poll 前被取消时，都关闭 root、Cron、child 和 remote admission，并发布 owner 完成通知。持久任务未提交的终态继续由存储租约保护，后续进程可接管，不因本机执行器退出写成 `Lost`。显式内存模式在非 shutdown 退出时把未完成任务结算为 `Lost`，已发布结果保留到 TTL，并由 janitor 释放配额。shutdown 等待实际 JoinHandle、janitor 和远端 owned future，超时返回 `Timeout`，scheduler 异常退出返回 `OwnerUnavailable`。

`TaskPlugin` 在 start 把 plugin 图的 activation 信号绑定到 TaskService。不经 plugin 图创建的 `TaskService` 没有绑定 activation，视为已激活。

| 条件 | 行为 |
|---|---|
| 全图 Active 之前 | `submit` 与 `schedule_cron` 在 encode 与 TaskId 分配之前返回 `TaskSubmitError::Closed` / `CronScheduleError::Closed`，入站远端执行返回 `RemoteRejection::Closed` |
| `TaskService::drain_for` 开始后 | 关闭 external 与 Cron admission，不关闭 activation gate；新的入站远端执行返回 `RemoteRejection::Closed`，已接纳的执行照常完成，已接纳 graph 的 child 与 settlement 经 internal gate 继续 |

`TaskPlugin` 的 drain 是 completion barrier：先按剩余窗口等待工作，再停止 scheduler、janitor 和入站远端任务；等待超时也必须执行 abort 和 join。全部 plugin 进入 shutdown、关闭业务资源之前完成这轮清理；超时或 owner 故障如实汇总到 cleanup error。

`drain_for` 超时返回 `TaskControlError::Timeout`，同时写一条 warn 日志，列出 `inflight` 总数与 `ready`、`scheduled`、`retry`、`running`、`remote_running`、`linked`、`graphs` 各自的数量；`inflight` 超出这些数量的部分是持久领取、Cron 推进与关联接纳这类不建 Entry 的在途工作。

### 7.2 TaskId、handle、状态和结果

`TaskId` 是 opaque、可复制、可序列化的 16 字节逻辑 identity。所有 wire frame、cancel、settlement 和 result lookup 都携带完整 identity、coordinator generation 与 attempt，旧 generation、旧 attempt 和 duplicate settlement 不能命中当前执行。

- 文本与序列化：文本形式是 32 位小写十六进制（`Display`/`FromStr`）；serde 在人读格式（`is_human_readable()` 为真：JSON、`Path`、`Query`、`Form`）下用同一段文本，在二进制格式（postcard 帧与持久信封、CBOR）下保持 16 字节的 derive 形态，wire 与已落库的字节不随之变化。`CronScheduleId` 与 `CronOccurrenceId`（文本 `<schedule id>:<到期毫秒>:<序号>`）同样如此。
- 生成：runtime 用 UUID v4 生成一次性 root id，不把进程身份或本机时钟编码进 id。Cron occurrence 使用 schedule identity 与 `CronOccurrenceId` 稳定派生 TaskId。Map child 使用稳定内部键 `MapChildKey { root_id, ordinal }`；attempt 是独立且单调递增的 execution generation。

handler 里回查写 `ctx.lookup_task::<T>(id).await?`，`id` 是 `TaskId`（例如 `Path<TaskId>` 取出的值）或它的文本（`&str`、`&String`，经 `IntoTaskId`），文本不合法返回 `TaskLookupError::InvalidId`（400 `task_invalid_id`）；不经上下文时用 `TaskService::lookup_task::<T>(id)`，收同样的 id。两者返回 `Result<TaskHandle<T>, TaskLookupError>`，在所有进程上写法相同；没有安装 `TaskPlugin` 时 `lookup_task` 返回 `OwnerUnavailable`（503 `task_owner_unavailable`）。

持久模式直接读取共享存储，数据库确认不存在才返回 `NotFound`，查询失败返回 `Storage` 错误。显式内存模式先查本机，再向其他成员查询；任一成员确认持有即返回，取消其余未应答的查询，全部确认没有才返回 `NotFound`，无法得到结论返回 `OwnerUnavailable`。两种模式都校验记录的声明名字，以 `TypeMismatch` 或 `SchemaMismatch` 拒绝不匹配类型，HTTP 与不存在同为 404。

Cron 在 handler 里同样写 `ctx.lookup_cron::<T>(id).await?`，`id` 是 `CronScheduleId` 或它的文本（经 `IntoCronScheduleId`），文本不合法返回 `CronLookupError::InvalidId`（400 `task_invalid_id`）；不经上下文时用 `TaskService::lookup_cron::<T>(id)`，收同样的 id，`trigger_cron(id)` 也一样。`occurrences(CronOccurrenceCursor, limit)` 返回 retained window 内的 typed occurrence，`limit` 只能为 1..=32。

`TaskHandle<T>` 可 clone，提供 `id()`、`status()`、`cancel()`、`progress()`、`output().await` 与 `outcome().await`；`progress()` 是 Map 与 MapReduce root 的批次进度，见第 7.3 节。常见写法是 `ctx.submit(task).await?.output().await?`：`output()` 等到终态，成功时返回 `T::Output`，否则返回 `TaskOutputError<T::Error>`，转成 `AppErr` 的规则如下：

| `TaskOutputError` | 含义 | 转成的 `AppErr` |
|---|---|---|
| `Business(e)` | handler 自己返回的错误，含 Map、Reduce 阶段与重试用尽的最后一次 | `e.into()`，状态码由业务错误决定 |
| `Cancelled` | Task 被取消 | 409 `task_cancelled`，`Settled` |
| `DeadlineExceeded` | 执行 deadline 到期 | 504 `task_deadline_exceeded`，`Indeterminate` |
| `Lost` | 执行者丢失且无法接管 | 502 `task_lost`，`Indeterminate` |
| `Failed(TaskFailure)` | panic、编解码、超限、未执行、结果未知等框架结局 | 按下文 `TaskFailure` 的分类 |
| `Read(ResultReadError)` | 结果读不到（过期、存储错误） | 按 `ResultReadError` 的分类 |

`T::Error` 实现 `CallFailure` 时，`TaskOutputError<T::Error>` 也实现它，code、`class()` 与 `may_have_executed()` 和上表转成的 `AppErr` 一致，`CallRetry` 可以直接按它判定。

`outcome()` 返回完整终态 `Result<Arc<TaskOutcome<T::Output, T::Error>>, ResultReadError>`，同一句柄的多个 waiter 共享已解码的 `Arc`，只在需要区分全部终态时使用。`TaskOutcome` 恰好是 `Succeeded(T)`、`Failed(TaskFailure)`、`Cancelled`、`DeadlineExceeded` 或 `Lost`。持久终态记录过了 `tasks.results.ttl` 之后，在一个宽限期（等于 result_ttl）内读成「已过期」：`status` 与 `lookup_task` 返回 `Expired`，`output` 与 `outcome` 返回 `ResultExpired`，HTTP 均为 410 `task_result_expired`，`cancel` 返回 `NotFound`。宽限期结束后记录被物理回收，读成不存在。`NotFound`（404 `task_not_found`）只表示从未存在、已回收或类型不符；存储错误返回各自的 `Storage`。显式内存模式的本机结果过期同样返回 `ResultExpired`，另有无法访问 owner 的 `OwnerUnavailable`。读取或控制失败不产生 Task outcome。

可观察 `TaskStatus` 为 `Scheduled`、`Queued`、`Running`、`Mapping`、`WaitingChildren`、`Reducing`、`Succeeded`、`Failed`、`Cancelled`、`DeadlineExceeded`、`Lost`、`Dead`。后六项是不可覆盖的终态，只能由一次 compare-and-set 提交。`TaskStatus` 实现 snake_case 的 `Serialize` 与 `Display`（`waiting_children`、`deadline_exceeded` 等），handler 直接写进 JSON 响应。

`Dead`（状态码 11）只出现在 `dead_letter` 声明上：重试用尽、不可重试的业务错误、panic、attempt 超时、编解码失败、无法解释或接管用尽丢失时进入，结果与 `Failed` 相同（`TaskOutcome::Failed`），`TaskHandle::status()` 读到 `Dead`；`Cancelled` 与 `DeadlineExceeded` 不进入死信，规则见第 7.11 节。

持久模式的进程失效使租约到期，新的执行者接管未完成记录；接管已开始的 attempt 受 7.4 的接管上限约束，超出后结算为 `Lost`。显式内存模式由仍存活的 coordinator 在执行器异常或不可恢复时提交 `Lost`；进程整体消失时没有其他进程替它提交。瞬时存储或传输错误不产生公开 `Unavailable` status。panic、codec、transport、capacity、handler、mapper 和 reducer 错误由 typed `TaskFailure` 区分。远端执行的结局按 handler 是否可能已运行分开：确定没运行的是 `TaskFailure::NotExecuted { attempt }`，请求已交出而结果未知的是 `Indeterminate { attempt }`，`AttemptTimeout { attempt }` 只表示本机 attempt 期限到期，存储里无法被当前版本解释的记录结算为 `Unreadable`（见 7.4 与 7.7）。`TaskFailure::business_error()` 对 `Business`、`RetryExhausted`、`Map` 与 `Reduce` 都返回 handler 的业务错误。

`cancel()` 幂等：已有 `Cancelled` 终态返回 `Cancelled`，其他终态返回 `TooLate { status }`。持久取消在数据库事务中提交 root 终态并取消未完成 child，使旧租约失效；完成与取消只有一个胜者。存储错误返回 `TaskControlError::Storage`，不推断取消成功。显式内存模式通过 owner 提交终态，无法访问时返回 `OwnerUnavailable`。状态和编码结果从终态提交时保留到 `tasks.results.ttl`，clone 与读取不延长 TTL，已返回的 `Arc` 仍由调用方拥有。

本机 Normal、mapper、child 和 reducer 在执行选择时优先处理已经成立的取消信号，不能随机选择同样就绪的业务 future。所有 Task 执行入口在每次 poll 业务 future 前检查执行 deadline，已经过期时不开始或恢复业务执行。该边界不抢占已经进入的同步 poll，也不能撤回此前提交的外部副作用。

持久 admission 在返回 handle 前确认数据库提交；Normal 记录在领取后预留本机 input/result 配额，图协调器在领取前预留图内存。完成提交后释放本机结果配额，数据库继续按 TTL 保留结果。子结果至少保留到 root 不再需要，reducer 重放不会缺少已经读取的输入。显式内存 admission 在返回 handle 前预留 input、coordinator、幂等与最大 result 配额，完成时缩减为实际编码大小，TTL 到期归还。超过结果声明上限产生 `TaskFailure::ResultTooLarge`。

#### admission 期限

同一次 admission 的幂等等待和各项配额预留共享一个绝对准入期限。root、Cron template 与 child 在每次恢复 poll 前检查该期限；配额在期限后变为可用不能使过期请求获得接纳。发布新记录前再次检查期限，失败时释放本次已取得的所有配额和未发布的幂等 reservation。这些检查不抢占已经进入的同步 poll。容量不足时的结局：

| 条件 | 结局 |
|---|---|
| ready 或 scheduled 队列满 | 提交等到 `tasks.admission_timeout`，仍没有空位返回 `AdmissionTimeout`（`Task admission timed out waiting for queue capacity`） |
| 结果保留区占满（只在 retention 到期时腾出） | 不等待，立即返回 `ResultsFull`，文案指向 `tasks.results.items`、`tasks.results.bytes` 与 `tasks.results.ttl`，计入 `kxed_task_reject_total{reason="results_full"}`；Cron occurrence 遇到 `ResultsFull` 按容量类推迟 |
| 远端执行额度不足 | 准入不等待，立即返回 `Busy` |
| child 的 root execution deadline 更早到期 | 返回 `DeadlineExceeded` |

#### Task 状态机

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

Normal 执行一个 handler 并产生 bounded encoded result。Map mapper 通过有界 async emitter 产生 Normal child：`MapCtx::emit_child(key, child)` 接纳一个，`MapCtx::emit_children` 按顺序接纳一批，结果等同逐个 `emit_child`。`emit_children` 在写入任何 child 前校验整批：批内或与已接纳 key 重复返回第一个重复 key 的 `DuplicateKey`，累计数量超过每 root 上限返回 `Capacity`，任一 child 编码失败同样整批拒绝；空批直接成功。

持久模式把一批按 `GRAPH_APPEND_BATCH` 个 child 和 `GRAPH_APPEND_BATCH_BYTES` 字节分块，每块一次存储往返原子接纳；后续块失败时前面的块已持久接纳，map 重放产生相同 ordinal 与 TaskId，重新提交时复用已有记录。

持久模式约束 child 数量、单项及图总字节，并在数据库中按整张图的并发数与重排窗口领取；显式内存模式在 item、byte 与执行配额不足时等待或返回容量错误；mapper 等待 child 容量期间交还自己的执行位，返回 mapper 代码前再取回，调度器先发已接纳的 child 再发新 root（连续发出 `concurrency` 个 child 后让 ready 先走一次），因此 `concurrency` 为 1 或多个 Map 同时 emit 时，已接纳的 child 仍能运行并腾出容量。

mapper 必须显式 seal，成功检查点提交前不能进入 `WaitingChildren`。每个已接纳 child 都必须有一个终态。

Map 不向业务返回 child result，也不执行 reduce。mapper seal 且全部 accepted child terminal 后形成固定大小 `MapReport`，其中五个 terminal 计数之和等于 accepted，并区分业务与传输失败及 attempts。全部 child 成功时返回 `Succeeded(report)`，否则返回 `Failed(TaskFailure::Children { report })`。mapper failure、root cancel、root deadline 或 root Lost 产生各自 outcome。持久存储保留 child 编码结果用于恢复计数，报告本身不包含 child list、key、result 或 error。

批次进度：`TaskHandle::progress().await` 返回 `Result<Option<BatchProgress>, TaskStatusError>`，按 root id 读共享存储，任一进程读到同一份。`BatchProgress` 带 `total`（已接纳的 child 数）、`sealed`（mapper 已 seal，总数不再变化）与 `succeeded`、`failed`（`Failed`、`DeadlineExceeded`、`Lost`）、`cancelled` 三个计数，派生 `pending()`、`is_finished()`（已 seal 且全部 child 已结束）与 `percent()`。Normal Task、root 还没开始 map、记录已回收或显式内存模式时为 `None`；读取以 `control_timeout` 为期限。计数是只读快照，不锁 root；SQL 存储每读一次聚合这一批全部 child，成本是 O(已接纳 child 数) 的索引读，Redis/Valkey 读结算时累加的计数，见 [Task 存储协议](../capabilities/task/STORAGE.md#graphstore-协议)。整批结束后的回调用 root 上的 `.then(next)` 与 `.catch(fallback)`：root 结算时与终态同一次写入接纳；后继在提交时就已编好，拿不到 root 的 TaskId，需要定位这一批时把业务批次号写进后继自己的字段。

MapReduce 复用 Map 的 mapping、Normal child、admission、routing、retry 和 settlement。mapper seal 且全部 child terminal 后进入 reduce，混合成功与失败的 child 不会跳过 reducer。reducer 按 ordinal 流式读取 `MapChildOutcome<T>`，每次只解码一条结果。持久模式保存 mapper 完成后的 Task 值；在 reducer 被中断后，接管者从该值及完整 child 序列重新执行 reduce，因此业务副作用必须幂等。root 取消、超时、Lost 或 mapper 失败时不进入 reduce，只有一个终态提交能够生效。

#### 后继与失败钩子的持久化

`.then`、`.catch` 的后继在提交时按各自声明校验并编码，随前一环的执行信封持久化（信封格式见 [Task 存储协议](../capabilities/task/STORAGE.md#终态取消与保留)）；失败钩子记录在结算时由本条的输入与失败结果编出。runtime 以 `TaskStore::finish_with(lease, status, result, retention, followers)` 提交终态，内置 SQL 存储在同一个事务、Redis/Valkey 在同一个 `finish` 脚本里写入终态与全部后继，结算没赢下时一条也不写，因此每次结算至多接纳一次后继、不会丢；后继本身按至少一次执行。自定义存储的缺省实现先 `finish` 再逐条 `admit`，两步之间崩溃会丢后继。N>1 时后继是共享存储里的普通记录，由任一有执行资格的进程领取。

### 7.4 Deadline、retry 和幂等

每个 root 在 admission 时把 absolute deadline 或 relative timeout 冻结为一个绝对 execution deadline。At 和 After 的等待时间由 schedule horizon 约束；Cron occurrence 不带执行时限，只受声明重试策略的单 attempt 期限约束。deadline 的起点取提交方的本机时钟，执行端按本机时钟换算成单调时刻，因此各进程之间仍需时钟同步。root deadline 覆盖排队、mapping、child admission、全部 attempt、result settlement 和 reduce，不为每个阶段重新获得完整 timeout。deadline 到期原子关闭 graph，停止新 child 和 retry，传播取消，等待已接纳 settlement 或在 lifecycle deadline 到达时丢弃观察，最终只提交 `DeadlineExceeded`。

一次 attempt 失败后先归入一个 `FailureClass`（第 12.1 节），再由 `class.can_retry(policy.is_idempotent())` 与剩余次数决定是否重试：

| attempt 结局 | 分类 | 不再重试时的终态 |
|---|---|---|
| 亲和目标在 handler 前拒绝（容量、声明、runner 不符）、停机、请求未送达，或领取后输入解码失败（handler 没运行） | `NotExecuted` | `TaskFailure::NotExecuted { attempt }`；输入解码失败重试用尽后仍解不开时为 `Codec`，声明了死信的进死信 |
| 请求已交出但结果未知：传输超时、应答解不开、接收端 `Aborted`、被停机打断（`Interrupted`） | `Indeterminate` | `TaskFailure::Indeterminate { attempt }` |
| 本机 attempt 期限到期 | `Indeterminate` | `TaskFailure::AttemptTimeout { attempt }` |
| handler panic | `Indeterminate` | `TaskFailure::Panic` |
| Task 中间件在 handler 运行前返回 `Err(AppErr)`，或返回 `Ok` 却没有调用 `next.run()` | 错误自己的 `CallFailure::class()`；没调用 `next` 时为 `NotExecuted` | `TaskFailure::NotExecuted { attempt }` |
| Task 中间件在 handler 跑完后返回 `Err(AppErr)` | 错误自己的分类，`NotExecuted` 按 `Indeterminate` 计；handler 的输出不保留 | `TaskFailure::Indeterminate { attempt }` |
| handler 返回 `Err(E)` | 错误自己的 `CallFailure::class()`；错误类型没有实现 `CallFailure` 时为 `Indeterminate` | 第一次就不重试时 `Business(E)`；被重试过且次数用尽时 `RetryExhausted { attempts, last }` |
| 结果编码失败、超出 `max_result` | `Settled`，不重试 | `TaskFailure::Codec`、`ResultTooLarge` |

什么都不写时策略是 `RetryPolicy::none()`，只有一次 attempt，不属于下面任何一档。`fixed` 与 `exponential` 构造的是普通档，加 `.idempotent()` 切到幂等档；两档都按上表的失败分类决定是否重试，不判断 handler 是否运行过。普通档只重试 `NotExecuted`：handler 自己返回的 503（含提交副作用之后经 `?` 转出的 `Reject::Busy`）同样是 `NotExecuted`，这种位置写 `.after_side_effect()?`（第 5.1 节）；错误类型是 `#[derive(CallFailure)]` 枚举时，给一个 `#[call_failure(code = "..", class = indeterminate, after_side_effect)]` 变体，写法相同（第 7.8 节）。幂等档再重试 `Indeterminate`：

| 构造 | 行为 |
|---|---|
| `RetryPolicy::none()` | 一次 attempt，不重试；声明与提交都不写时就是它 |
| `RetryPolicy::fixed(max_attempts, backoff)` | 固定退避，普通档 |
| `RetryPolicy::exponential(max_attempts, initial)` | 第 n 次重试前等待 `initial × 2^(n-1)`，封顶 1 小时，普通档 |
| `RetryPolicy::steps(max_attempts, &[..])` | 第 n 次重试前等待表的第 n 项，表用完后一直取最后一项；1 到 16 项，每项封顶 1 小时，普通档 |
| `.idempotent()` | 叠加在前三者上，切到幂等档；`is_idempotent()` 读出档位 |
| `RetryPolicy::at_least_once()` | `exponential(10, 500ms).idempotent()`，与 durable 投递同一策略 |
| `.with_attempt_timeout(d)` | 单 attempt 期限 |

构造不报错：次数超出 1..=16、退避超过 1 小时、单次时限为零或超过 24 小时在提交时以 `TaskOptionsError` 报出。`Settled` 的业务错误是确定性的永久失败，任何档位都不重试；`AppErr` 没有记录分类的 5xx 按 `FailureClass::of_status` 是 `Indeterminate`，幂等档会重试。

重试策略可以写在声明上：`#[task(retry = "at_least_once")]` 设置 `TaskSpec::RETRY`（缺省 `RetryPolicy::none()`），没有 `.retry(..)` 的提交与 Cron occurrence 用它，`.retry(..)` 覆盖它。改声明的 `retry` 会改变未命名 `schedule_cron` 的 `CronScheduleId`。声明 `retry = "at_least_once"` 时被重试的错误类型必须实现 `CallFailure`，否则编译失败：Normal 检查自己 `run` 的错误类型，守卫类型名是 `RetryNeedsCallFailure`；Map 与 MapReduce 根只运行一次，检查的是 `Child` 的错误类型，守卫类型名是 `RetryNeedsChildCallFailure`。只在提交点 `.retry(..)` 选幂等档时宏看不到策略，没有实现 `CallFailure` 的错误按 `Indeterminate` 处理。`#[task]` 经 `TaskSpec::call_failure` 交出分类，手写 `TaskSpec` 的实现覆写该方法才能得到同样的判定。

重试不要求幂等键：重试发生在同一条记录内，不会产生第二个 Task。handler 对外部副作用去重用 `TaskCtx::delivery_key()`：提交带了 `.key(..)` 时返回它，否则由 TaskId 派生，同一记录的每次 attempt 都相同，类型是 `IdempotencyKey`。

生效的重试策略来自 `.retry(..)` 或声明的 `TaskSpec::RETRY`，其 `max_attempts`、backoff 与 attempt deadline 都必须在 root deadline 内。它作用于 Normal root 和 Map/MapReduce 的 Normal child；child 沿用 root 生效的重试策略，不读 child 类型声明的 `retry`；mapper 与 reducer failure 不隐式重放，分别产生 typed Map 或 Reduce failure。

TaskId 和 child key 在 retry 间稳定，attempt 严格递增；每次重试前的等待是 backoff 加最多 25% 的延后抖动，熵源为 TaskId 与 attempt，可复现且不早于 backoff；只有当前 attempt 的第一次 terminal settlement 可以更新 ledger。旧 attempt、duplicate reply、cancel 后 reply 和 coordinator generation 不匹配的 reply 只增加固定低基数 ignored counter，不递减 pending、不覆盖 result、不触发 reduce。框架不把 unknown completion 静默重跑；启用 retry 表示业务明确接受 Normal handler 可能执行多次。

持久服务接管 owner 崩溃或租约丢失（包括存储持续变慢导致本地租期耗尽）留下的已开始 attempt 属于恢复执行，不是 retry：

| 条件 | 行为 | 指标或日志 |
|---|---|---|
| 接管 Normal 的已开始 attempt | attempt 加一，在 `max_attempts` 之外至多接管 2 次 | 无 |
| 接管次数超出 | 结算为 `Lost` | `kxed_task_terminal_total{state="lost"}`，带 `task_id` 的 warn 日志 |
| Map/MapReduce root 的 mapper 或 reducer 运行期间进程失效 | 同样记为已开始；root 不重试，只有一次 attempt，至多接管 2 次，mapper 或 reducer 反复让进程崩溃时 root 因此收敛到 `Lost` | 同上 |
| 等待 child 期间进程失效 | 不计接管 | 无 |
| 记录已开始的检查点确认丢失 | handler 不运行，交还租约前写回未开始，不计接管 | 无 |
| 存储在租约到期前始终无法写回 | 这次领取与运行后崩溃无法区分，仍计一次接管 | 无 |

`App::task_middleware(m)` 登记的 `TaskMiddleware` 按登记顺序由外向内包住每次 Normal Task attempt，含重试与接管后的 attempt；Map child、mapper、reducer 与框架自己的 Task（`#[on(E, durable)]` 的投递）不经过它。`handle(ctx, next)` 里 `next.run().await` 执行内层中间件与 handler，handler 跑完后返回 `Ok(())`，handler 的输出或业务错误照常结算；中间件返回的 `Err` 按上表计入这次 attempt，每次写一条带 `task_id`、`code` 与分类的 warn 日志。中间件在发起 attempt 的进程运行：持久模式下是领取记录的进程，带亲和转发到别的进程执行时它包住远端调用。

`TaskCtx` 提供 TaskId、mode、attempt、deadline、cancellation、提交时的幂等键 `idempotency_key()`、投递键 `delivery_key()`、`TaskOrigin` 和审计操作者 `actor()`。幂等 fingerprint 不包含操作者，同 key 的重复提交复用首个提交者的 Task。

业务检查点：`ctx.checkpoint(&state).await?` 把可序列化的进度写进这条记录，`ctx.last_checkpoint::<S>()?` 读回最近一次写下的进度，没写过时为 `None`。进度按 Task 载荷同样的编码写入，`encrypted` 声明在持久存储里写密文；编码后（加密声明按密文）超过声明的 `max_input` 返回 `TaskControlError::TooLarge`（413 `task_too_large`），记录与 attempt 不受影响；读回的字节解不开或解不成 `S` 返回 `Codec`。

| 条件 | 行为 |
|---|---|
| 持久存储，handler 在领取记录的进程里运行 | 进度随执行信封在租约下写回，记录保持 `Running` 与这次 attempt；之后的重试、交还、停机写回与接管后的 attempt 都读回它，进程被 SIGKILL 后下一个 owner 从最后一次确认的检查点继续 |
| 持久存储，写入时这次 attempt 已失去租约 | 返回 `LeaseLost`（503 `task_lease_lost`，`NotExecuted`），记录不变，attempt 随之撤销；存储故障返回 `Storage(..)` |
| 显式内存模式 | 进度留在本进程，随重试带到下一次 attempt，进程退出即丢失 |
| 转发到别的进程执行的 attempt：带 `.affinity(..)` 的 Task 落在另一进程，或显式内存模式 N>1 按负载转发 | 进度经 `KIND_TASK_PROGRESS` 送回持有 attempt 的进程（领取记录或接纳内存 Task 的那个），由它按上两行写入；持有方回复后 `checkpoint` 才返回。持有方这次 attempt 已收尾（远端超时、取消或停机）时返回 `LeaseLost`，送不到持有方或应答丢失时返回 `OwnerUnavailable`（503 `task_owner_unavailable`），进度可能已写入也可能没有，重写同一份进度是安全的 |
| Map child、mapper、reducer | 返回 `Unsupported`（500 `task_internal`），文案写明原因 |

检查点与推迟在 N=1 与 N>1、持久与显式内存模式下行为一致，转发执行的 attempt 只多一次控制面往返：执行进程的 `last_checkpoint` 在 handler 开始前就有持有方的最新进度（持久模式从租约快照读回，显式内存模式随 `KIND_TASK_EXECUTE` 的 `progress` 字段带过去），推迟随应答 `Snoozed` 回到持有方，由持有方按下面的规则写回记录或排进重试队列。显式内存模式的执行帧要同时装下输入与进度，两者合计超过一帧（`MAX_REMOTE_ENCODED_BYTES`）时这次转发按编码失败处理：普通选路回落本机执行，亲和选路按 `NotExecuted` 交给 `RetryPolicy`。

检查点不做自动按段拆分：handler 决定在哪里写、写什么，进度编码后要放得进 `max_input`。成功的 attempt 不清除进度，结算后随记录一起回收。

推迟：`ctx.snooze_for(delay)?` 标记这次执行推迟，handler 随后返回 `Ok` 时不结算，输出丢弃；返回 `Err` 或 panic 时标记作废，按上表处理。持久模式经同一租约把记录写回 `Scheduled`、未开始的同一 attempt，due 推后 `delay`，再交还租约，`delay` 后由任一进程领取；不计重试也不计接管，唯一键与互斥键随记录保留，`UntilFinished` 的唯一键在推迟期间继续挡住同键提交，互斥键只在执行时占用；业务检查点照旧读回。显式内存模式在本进程以同一 attempt 排进重试队列。`delay` 超过 30 天返回 `TaskControlError::SnoozeTooLong`（400 `task_invalid_snooze`），推迟后的 due 不早于执行期限时两种模式都立即按 `DeadlineExceeded` 结算，不把记录与唯一键留到期限之后。可用的上下文与部署形态与业务检查点相同，其余上下文返回 `Unsupported`。推迟次数不设上限，条件长期不满足的 Task 由业务自己计数后返回错误。

经 `IdempotencyKeyHeader` 提取的键按调用方加作用域：primary guard 已认证的请求为 `<guard>:<subject 字节数>:<subject>:<客户端键>`，匿名请求（含只在其他 guard 上登录的请求）为 `-:<客户端键>`；guard 名以小写字母开头，两类键不相交，匿名请求拼不出任何用户的键。键按用户隔离、不按租户隔离。全部匿名请求共享 `-:` 作用域：两个匿名客户端发出相同的键命中同一条记录，内容相同时拿回对方的 handle，内容不同时得到 `IdempotencyConflict`，所以匿名接口的客户端键要用 UUID v4 这类不可猜的随机值，需要隔离时先建立身份。handler 自己拼键时用 `IdempotencyKeyHeader::scope(ctx.request_context(), key)?`，与 extractor 同一格式。空值在提取时返回 400 `task_invalid_idempotency_key`，加前缀后的总长受 `MAX_IDEMPOTENCY_KEY_BYTES` 约束；primary guard 的认证存储不可用时提取与 `scope` 都返回 503 `authentication_unavailable`，不退化成匿名作用域。

`TaskOrigin::Instance(InstanceTrigger)`、`TaskOrigin::Cron(CronOccurrenceId)` 以及失败钩子的 `TaskOrigin::Failed(TaskId)` 保留调度来源，但不暴露 owner、NodeId 或 Fabric route。`.key(..)` 只在客户端会重发同一请求时需要；非空 key 以 `(声明名字, key)` 为 scope，长度上限 `kxed::limits::MAX_IDEMPOTENCY_KEY_BYTES`，非法时 `.await` 返回 400 `task_invalid_idempotency_key`；retention内相同key、相同payload digest和等价frozen options返回已有typed handle，不创建第二个Task，内容不同返回`IdempotencyConflict`。fingerprint 对 cancellation 只区分 linked 或 detached，不包含 token identity；fresh admission 的首个 linked token 是 canonical linkage，重复提交不替换或合并 token。已经 cancelled 的 token 在payload encode和dedupe lookup前同步拒绝。

持久模式在同一数据库和 namespace 中共享幂等记录，跨进程或重启提交同一声明与 key 时复用尚在保留期内的 Task。显式内存模式仅在提交进程及 result TTL 内去重。两者都不能使数据库、HTTP 或其他外部副作用 exactly-once；handler 在业务存储中使用稳定 key 做条件写。

需要把业务事务与 Task 接纳联动时，SQL 存储下写 `ctx.submit(task).within(&txn).await?`，底层是 `SqlTaskStore::admit_within`；同成同败的语义、限制与独立 assembly 的接法见 [kxed-task 的事务内提交](../capabilities/task/README.md#事务内提交)。

| 条件 | 行为 |
|---|---|
| 连接与 Task 存储在同一数据库与 schema，sea-orm 版本与框架一致 | 接纳随调用方事务提交或回滚 |
| 事务开在另一个库上：方言不同，连接落在别的库或 schema 上（按 Task 表的[库身份](GLOSSARY.md#db-identity)判定；同一服务器上另一个库里残留同名 Task 表也判为异库；TiDB 没有集群标识，另一个 TiDB 集群上的同名库判不出来；经代理按连接分发到多台 MySQL 时随机判为异库），或语句因缺 Task 表、缺 schema、无权写入被拒 | 返回 `TaskSubmitError::Storage(TaskStoreError::TransactionWrongDatabase)`（500、`Settled`，code `task_transaction_database_mismatch`），记录确定没有写入，连接固定在同一台服务器时重试同一个库不会成功；判定依据见 [STORAGE.md 的事务内接纳](../capabilities/task/STORAGE.md#事务内接纳) |
| 调用方连接断开、传输失败，或语句因锁等待、死锁被拒 | 返回 `TaskStoreError::Unavailable`（503、`NotExecuted`），调用方事务随之回滚，整个请求可以重试 |
| Task 存储是 Redis，或显式内存模式 | 返回 `TaskSubmitError::TransactionUnsupported`（500、`Settled`，code `task_transaction_unsupported`，文案写明改法） |
| SQL 存储经 `App::task_store` 或 `TaskService::with_storage` 注入 | 与按 `tasks.storage.url` 自建相同，能加入事务；包装 `SqlTaskStore` 的自定义存储转发 `TaskStore::sql_store()` 才能加入 |
| 同时写了 `.cancellation(..)` | 返回 `InvalidOptions(TransactionLinkedCancellation)` |
| SQLite 下调用方事务持有写锁 | Task 存储自己的写入等待 `busy_timeout` |
| SQLite 下调用方事务用 deferred 的 `begin()` 开始 | 接纳先读库身份再写，Task 存储在两者之间提交过时升级写锁立即 BUSY，返回 503 `task_storage_unavailable`；用 `db.begin_write()`（`BeginWrite`）以 IMMEDIATE 开始，见第 7.9 节 |

handler 对外部系统的副作用仍要幂等，`.within(..)` 只保证「接纳」与业务写入同提交，不保证执行只发生一次。

### 7.5 Trigger 和 Cron occurrence

持久 Now 保存为可领取记录，At 和 After 保存绝对到期时间，到期后由合格执行者领取。过去或等于当前时刻的 At 等价于 Now，`After(Duration::ZERO)` 在 encode 和 TaskId 分配前拒绝，超过 horizon 或声明字节上限也拒绝。数据库排队总量受数据源配额约束。显式内存模式使用 scheduled/ready item 与 byte 配额，到期时转移原 `Bytes` 及 ownership，不重新编码。

#### Cron 表达式、时区与 day-of-week

`CronSchedule::parse` 接受 5、6 或 7 field expression：5 field 前置 seconds `0` 并追加 year `*`，6 field 追加 year `*`，7 field 原样规范化。默认按 UTC 解释；首个 token 写 `CRON_TZ=<IANA 名>` 时按该时区的本地墙钟解释，名称不区分大小写并规范化为 tzdb 规范名，`CronSchedule::time_zone()` 返回它；未知名称与 `TZ=` 写法拒绝。夏令时拨快跳过的本地时刻当天不触发，拨回重复的本地时刻只在较早的一次触发。occurrence 按 UTC 毫秒存储与派生 id。

day-of-week 的数字编号随字段数不同，crontab 的 1 是 Monday，6/7 field cron 的 1 是 Sunday：

- 5 field 按标准 crontab 解释 day-of-week：数字取 0-7，0 与 7 都是 Sunday，1 是 Monday，列表、区间和步长按这套编号展开后换算为引擎编号，`SUN`-`SAT` 名称不变。crontab 在 day-of-month 与 day-of-week 都受限时取 OR，引擎取 AND，所以两个字段都不以 `*` 或 `?` 开头的 5 field expression 以 `CronSyntax` 拒绝；需要 OR 时拆成两个计划。
- 6 与 7 field 的 day-of-week 只收 `SUN`-`SAT` 名称、`*`、`?` 与以 `*` 起始的步长，`/` 之前含数字的项以 `CronSyntax` 拒绝，因为同一串数字随字段数换义。day-of-month 与 day-of-week 同时受限时取 AND。
- `normalized()` 返回换算后的 7 field 形式，其中数字 day-of-week 按引擎编号（1 是 Sunday，7 是 Saturday），由 `CronSchedule::parse_normalized` 读回，`parse` 不接受；持久模板与跨进程 admission 同样按引擎编号读取，已落库计划的触发含义不变。

#### 计划句柄与命名计划

`schedule_cron` 返回 opaque `CronScheduleId` 和 `CronHandle<T>`，每个 accepted occurrence 对应一个 root TaskId，遵循相同的 deadline、retry、幂等和结果合同。取消计划阻止后续 occurrence，不取消已经接纳的 Task。

`TaskService::declare_cron(name, schedule, task)` 与 `AppCtxTasks::declare_cron` 建命名计划；`App::cron` 以 Task 的 `name` 为计划名、`App::cron_named` 以给定的名字经 `TaskService::declare_app_cron(name, schedule, task, generation)` 建同样的计划，另在模板上记「由 App 声明」与声明者的 `App::cron` 代次（u64，缺省是构建时刻，见下文）。多进程共享同一存储时，同名计划在全集群只有一条记录，由任一具备 scheduling 资格的进程扫描，与内容计划相同。

- 名字：1..=256 字节（`MAX_CRON_NAME_BYTES`，与声明名字上限相同），越界返回 `CronScheduleError::InvalidName`（500 `task_internal`）；名字的判定是不读运行期状态的 `TaskService::check_cron_declaration`，`App::cron` 登记时与声明入口调用同一个函数。
- id 与模板：持久模式下命名计划的 id 只由 `(声明名字, 计划名)` 派生，名字、App 标记、代次、misfire 与 overlap 依次写进模板的五个尾字段，只写到最后一个非缺省字段为止，缺省值的计划与只有前几个尾字段的版本写下的字节相同，扫描者按模板里的名字重算 id 校验记录。不认识这些尾字段的旧版本按内容重算出的 id 不符，把命名记录当作损坏跳过，每个租期写一次 error，不会误触发。
- 注册与替换：同 id 记录不存在或已取消时注册新代次；模板相同则不写入，返回现有代次；模板不同时以读到的代次与游标为条件 `replace_cron`，在同一 id 上原子换成新模板的新代次，没有已取消的中间状态，新代次从替换时刻之后的首个触发点起算，旧模板积压的 occurrence 不再补跑。两份模板只差 App 标记、`App::cron` 代次或 misfire 与 overlap 时触发集合相同，新代次沿用旧游标，积压按新模板的 misfire 处理。
- 代次保护：读到的记录带 App 标记、且 `App::cron` 代次高于这次 `declare_app_cron` 时不写入，返回该记录的 handle，并写一条带名字、已存代次与本进程代次的 warn。
- 竞争与旧 handle：替换与竞争的 advance 或另一声明方落空时重读，连续 8 轮落空返回 `AdmissionTimeout`。替换前取得的 handle 取消时返回 `Superseded`。

显式内存模式的命名计划同样是替换而不是并存。宣告与重宣告按 id 判定同一份内容，id 因此由内容 id 与名字共同派生：同名同内容重复声明复用同一条，同内容不同名是两条计划，改内容得到新 id。名字与声明时刻（Unix 毫秒）随模板写进 `KIND_TASK_CRON_ADMIT` 的尾字段 `label`；声明方的声明时刻至少比本机已知同名计划大 1，新计划发布之后以完整取消协议取消本机已知的同名旧计划。接收侧落地一条命名计划后，同名计划只保留 `(声明时刻, id)` 最大的一条，其余在本机停下并留 pending tombstone，由后台取消轮次扇出到全集群；滚动发布中旧进程仍在重宣告的旧内容由此被新进程的声明取代。替换前的 handle 取消时返回 `AlreadyCancelled`。不认识 `label` 的旧版本把它当内容计划落地，与新版本混跑期间同名的新旧计划可能并存，全部升级后由重新声明收敛。

#### App::cron 的对账与代次

`App::cron` 声明完成后由 `TaskService::retire_undeclared_app_crons(declared, generation)` 对账：遍历本进程注册的每个 Task 声明，按 id 逐页读计划、逐页取消，取消带 App 标记、`(声明名字, 计划名)` 不在本次声明集合里、且 `App::cron` 代次不高于 `generation` 的命名计划，返回取消的 id，由启动写一条 warn。运行期 `declare_cron` 与 `schedule_cron` 建的计划不带 App 标记，不受影响；运行期 `declare_cron` 用到 App 声明过的名字时替换那条计划并去掉标记。对账只在具备 scheduling 资格的持久模式进程上执行，命令进程关掉了 scheduling，不对账；多进程各自对账是幂等的。

代次是新版本取代旧版本的依据：滚动发布中旧代次的进程重启时，不改写、也不取消更高代次声明的计划，新版本加的 `App::cron` 因此不会被旧进程撤掉；同代次之间以最后启动的进程为准。同一构建的全部进程代次相同，声明也相同。代次的来源：

- 构建时刻（缺省）：`#[kxed::main]` 在应用 crate 编译时记下 unix 秒，新构建总比旧构建大，业务代码与部署配置都不用写，启动时 info 日志写出生效的代次。
- `SOURCE_DATE_EPOCH`：设了它的可复现构建取它，所以它必须随发布递增（取提交时间，如 `git log -1 --format=%ct`）；早于 2026-01-01 的值（例如 Nix 缺省的 315532800）不可能是提交时间，改取编译时刻。固定成同一个较新常量的构建，新旧版本代次相同，按同代次规则以最后启动的进程为准，回退保护不成立，这类构建要给每次发布配递增的 `tasks.cron.generation`。
- `tasks.cron.generation`：部署配置（`KXED__TASKS__CRON__GENERATION`，u64，缺省 0）非零时取代构建时刻，只在回退时使用；覆盖值与构建时刻同一口径，要高于任何已部署构建的 unix 秒才能胜出。
- 不经 `#[kxed::main]` 启动的进程（测试里直接 `App::start`）没有构建时刻，代次为 0。

回退到上一版产物时有两种结局：不设覆盖值，旧构建的代次更低，旧进程不改写、不取消新构建的计划，新版本加的与改过的计划保持新版本的内容继续触发；给回退的进程配一个高于新构建时刻的 `tasks.cron.generation`，旧声明重新生效，新版本改过的计划换回旧内容，新版本加的计划由对账取消，同一份旧产物不必重新构建。覆盖值取回退时刻的 `date +%s`，不要填更大的值：这些计划的代次随之升到覆盖值，之后只有代次高于它的进程才能改写、取消它们，代次更低的构建对 `App::cron` 的增删改都不生效，也不报错。因此再次发布前删掉覆盖值，发布在回退之后构建的产物；要重新上线回退前的那份产物，给它配一个比上次覆盖值更高的 `tasks.cron.generation`。

持久计划数没有上限，对账的总代价与全部声明的 Active 计划总数成正比，每页的存储代价见 [STORAGE.md](../capabilities/task/STORAGE.md)。对账以本进程的声明集合为全集，所以共用同一个 Task 存储 namespace 的进程必须登记同一组 `App::cron`：两个不同的 binary 共用存储且都编入了同一 Task 类型时，各自启动会取消对方声明的计划，这种部署给它们分配不同的 `tasks.storage.namespace`。

对账失败的处理：

- `retire_undeclared_app_crons` 失败时返回 `CronReconcileError`，带回出错前已经取消的计划。
- 瞬时存储错误（存储不可用、过载、提交确认丢失；取消幂等，重发不会多取消）：启动对账按 `tasks.storage.poll_interval` 与 `tasks.control_timeout` 取小为起点、逐次加倍的退避共试 3 次，已取消的计划每次都写 warn 列出。
- 3 次仍失败：`kxed_task_cron_reconcile_failure_total` 加一并写 warn，不回滚启动，之后在后台每隔 `tasks.storage.lease_duration` 再对账一轮（同样先试 3 次，失败再计一次），直到成功或进程开始 drain。
- 非瞬时错误：只计一次失败并写 warn，剩余计划下次启动再对账。

显式内存模式不对账：N=1 时删掉的 `App::cron` 随进程重启消失；N>1 时持有计划的进程按周期重宣告，滚动发布中仍在运行的旧进程把删掉的计划宣告给新进程，新进程落地后接着重宣告，计划继续触发。`CronLabel` 只带名字与声明时刻，没有 App 标记，新进程分不出这条计划来自 `App::cron`。这种部署删掉 `App::cron` 后，要在全部进程都停掉之后再启动，或在服务进程内用 `cron_schedules` 列出后经 `lookup_cron` 逐个 `cancel`；命令进程不加入集群，`cron list` 看不到这些计划。

#### 列出计划

`TaskService::cron_schedules::<T>(after, limit)` 按 id 升序列出 `T` 的声明名字下仍会触发（未取消、未耗尽）的计划。

- 分页：`limit` 取 1..=256（`MAX_CRON_SCHEDULE_PAGE`），`after` 是上一页最后一条的 id，越界返回 `CronReadError::InvalidLimit`。每行 `CronScheduleInfo` 带 `id`、`name`（命名计划才有）、`expression` 与 `next_due`。
- 持久模式：经 `CronStore::list_cron` 读共享存储；Redis 后端按该声明的字典序 id 索引分页，每页代价 O(log M + limit)，M 是该声明的活跃计划数。
- 显式内存模式：列本进程持有的计划（宣告让每个 scheduling 成员各持一份），命名计划带 `name`，`next_due` 恒为 `None`。
- 经上下文调用：`AppCtxTasks` 的 `declare_cron`、`cron_schedules` 与 `lookup_cron` 委托 `TaskService` 的同名方法（`lookup_cron` 收的 id 见第 7.2 节），没有安装 `TaskPlugin` 时分别返回 `CronScheduleError::Closed`、`CronReadError::Closed` 与 `CronLookupError::Closed`。

#### 不比对声明类型的运维方法

命令行只有名字与 id 文本，没有 `T`，下面四个方法不比对声明类型：

- `TaskService::inspect_any(id)` 与 `cancel_any(id)`：按 id 读与取消任意声明的 Task，返回 `TaskInfo`（id、名字、版本、状态与终态失败的 code 和文本）与 `CancelOutcome`；对已取消的 Task 再次取消仍返回 `Cancelled`，显式内存模式只看本进程。
- `cron_schedules_by_name(name, after, limit)`：按 Task 名或别名分页列这个声明在主名与各别名下存下的计划，名字未在本 service 注册时返回 `CronReadError::UnknownTask`（404 `task_not_found`）。
- `trigger_cron(id)`：读出计划，按模板立即接纳一条 `TaskOrigin::Instance(Now)` 普通 Task：不推进游标，不算一次 occurrence，不受 `CronOverlap` 约束，不带计划的幂等键，走普通提交的准入；`Lookup` 与 `Submit` 两个变体沿用内层错误的 code、分类与状态，显式内存模式返回 `ProcessLocal`。
- `dead_census()`：按名字统计仍在保留期内的死信，SQL 用一条 `GROUP BY`，Redis 按名次分页读 `:dead`，与 `backlog` 同受 `tasks.storage.startup_timeout` 约束，显式内存模式返回空列表。

`cron_schedule_page(task, after, limit)` 是 `cron list` 读的那一页，同样不比对声明类型，`limit` 的范围与 `cron_schedules` 相同。存储侧是 `CronStore::cron_catalog`，没有按声明归并的默认实现。按 `task` 取值列出的计划：

- `None`：把全部计划合在一页里按 id 升序，含存储里有、本 binary 已经没有声明的遗留计划，SQL 与 Redis/Valkey 存储相同，只是 Redis/Valkey 上早于 `:cron-catalog` 索引写入、声明已删除的计划不在索引里，列不出来（见 `capabilities/task/REDIS.md`）。
- 声明名或别名：列这个声明在主名与各别名下存下的计划。
- 其他名字：按存储里的名字列遗留计划，第一页为空时返回 `CronReadError::UnknownTask`。
- 显式内存模式：只列本进程持有的计划，都有声明，未注册的名字返回 `UnknownTask`。

返回 `CronSchedulePage { rows, next }`，每行 `CronScheduleRow` 带 Task 名、`declared` 与 `CronScheduleInfo`，有声明的行 Task 名写主名，遗留行写存储里的名字；`next` 只在后面确有计划时给出。

#### 持久 Cron 的扫描、错过触发与防重叠

持久 Cron 使用数据库时间扫描到期计划。接纳 Task、保存 occurrence 和推进游标在同一个事务中完成，多个扫描者竞争时只提交一个 occurrence。重启不需要重新注册计划，落后的游标按计划的 misfire 策略处理：

- `CronMisfire::Latest`（缺省）：用一次跳过把游标移到不晚于数据库时钟的最后一个 occurrence 再触发它。
- `CatchUp`：按有界批次补跑，每轮每条计划至多 `cron_catch_up_limit`（32）个，不会因进程停止而直接跳过积压；`App::cron` 声明的计划在这一策略下接下来一小时内触发超过 60 次时，启动写一条 warn 提示去掉 `CatchUp`。
- `Skip`：同样找到这个 occurrence，它落后数据库时钟超过 `tasks.cron.misfire_grace`（缺省 1 分钟）时连它也跳过，游标移到下一个 occurrence。

跳过是带 `admit = false` 的 `advance_cron`：与触发同样以游标比较提交，只移动游标，不写 occurrence 也不接纳 Task，计入 `kxed_task_cron_occurrence_total{outcome="skipped"}`。

`CronOverlap::Skip` 与 `Queue` 在推进前经 `CronStore::latest_cron_occurrence` 读这一代次计划时刻最晚的 occurrence，再经 `settled_among` 判断它的 Task 是否结束；未结束时 `Skip` 把游标跳过全部已到期的 occurrence，`Queue` 不推进并让本机扫描隔一个轮询间隔再看这条计划，避免停住的游标占满扫描页。判定与推进之间没有锁：新的 occurrence 只能经同一游标比较产生，并发进程至多一个推进成功。判定只读当前代次：沿用旧游标的替换（例如给已有计划加上 `with_overlap`）之后，新代次还没有 occurrence，第一次判定看不到上一代次仍在执行的 occurrence，可能与它重叠一次。

策略写在模板里，内容计划的 id 在策略非缺省时再混入策略，缺省策略的 id 与之前相同；不认识这两个尾字段的旧版本按缺省策略执行，滚动升级期间可能补跑或重叠一次。显式内存模式的宣告协议只带表达式，`schedule_cron` 与 `declare_cron` 收到非缺省策略时返回 `CronScheduleError::InvalidSchedule(TriggerError::CronPolicyNeedsStorage)`；它的 owner 落后不止一个 occurrence 时与 `Latest` 一样合并成不晚于当前时刻的最后一个，合并计一次 `skipped`。计划重建使用新的 incarnation，旧 handle、迟到取消和旧扫描结果不能影响新代次。取消和查询直接访问共享存储，不依赖原提交进程。

#### 持久计划 id 与 day-of-week 换算

持久 `CronScheduleId` 按 5 field 的字面展开（前置 `0`、追加 `*`，不换算 day-of-week）派生，数字 day-of-week 换算不改变已落库计划的 id。5 field 与其字面 7 field 展开因此共享 id。两者按各字段展开后的取值集合比较，而不是按字面：`*/2` 与 `1,3,5,7` 这类写法不同但触发时刻相同的两种调用是同一计划，写入相同模板；语义不同时后注册者得到 `IdempotencyConflict`，先注册者保持生效；两种调用各自写入可区分的模板格式。这里的 7 field 调用指以 `CronSchedule::parse_normalized` 构造的计划或旧版本节点的 admission，`parse` 不接受数字 day-of-week 的 7 field 写法。

换算之前的版本对两种调用写入相同模板，升级后同 id 的首个 5 field 或 7 field 调用认领这条旧记录：在同一 id 上把旧代次原子替换为按自身语义的新代次，不留下第二条计划，也没有已取消的中间状态，此后另一种调用得到 `IdempotencyConflict`。7 field 调用与旧记录触发集合相同，新代次沿用旧记录的游标，停机期间积压的 occurrence 照常补跑；5 field 调用改为 crontab 语义，新代次从认领时刻之后的首个触发点起算，按旧语义积压的 occurrence 不再补跑。未被认领的旧记录继续按引擎编号触发。

认领前取得的旧 handle 绑定旧代次，取消时返回 `Superseded`：本次没有停止任何记录，同 id 的计划仍以新代次触发，要停止它需重新 `lookup_cron`。旧记录先被取消、再以同 id 重建时，旧 handle 同样返回 `Superseded`。

#### 两套 Cron 协调协议

两套 Cron 协调协议按是否安装 TaskStore 二选一，不能在同一个 App 里混用。取舍如下：

| 维度 | 持久模式（共享 TaskStore） | 显式内存模式（Fabric HRW） |
|---|---|---|
| 谁触发 occurrence | 任一具备 scheduling 资格的进程扫描共享存储，事务竞争只提交一个 | HRW 选出的单个 owner，无全局 leader |
| 进程停机或重启 | 计划与游标在存储里，积压按计划的 misfire 策略补跑、合并或跳过 | 计划随进程消失，停机期间不补跑 |
| owner 变化或分区 | 不依赖放置视图，quorum 与放置面 degraded 不影响触发 | 放置视图 quorum 不成立时不触发；接管时至多重复最后一个 occurrence，更早的积压合并跳过 |
| 去重 | occurrence 与 Task 在同一事务提交，跨进程不重复 | 默认幂等 key 只在进程内去重，跨进程接管时不去重 |
| 取消 | 写共享存储，所有进程立即可见 | 向全部 scheduling 成员扇出并重试，有三种丢失条件（下文 L1-L3） |
| 依赖与代价 | 需要共享数据库或 Redis，每次扫描与触发是一次存储往返 | 不需要外部存储，只适合开发、测试与可以丢失或重复 occurrence 的周期工作 |

生产部署用持久模式。

#### 显式内存模式的 Cron HRW

以下 Cron HRW、Seen window、模板宣告和取消传播规则只适用于未安装 TaskStore 的显式内存模式。

每条 Cron schedule 在具有 scheduling 资格的进程集合上用 HRW 独立选择 owner，没有全局 leader。N=1 owner 是本进程。

| 条件 | 行为 | 指标 |
|---|---|---|
| N>1 且与本机视图指纹一致的成员数低于 `fabric.placement.quorum` | owner 判定无效，进程既不创建 occurrence 也不发起 handoff，主循环以 250ms 退避等待而不是热自旋 | 归属判定返回 `Unavailable`（quorum 不成立或候选集为空）的次数计入 `kxed_task_cron_placement_unavailable_total` |
| 成员或 generation 变化 | 旧 owner 停止创建 occurrence，并以 acknowledged handoff 传递容量 8 的 Seen window；pending snapshot 使用单调 revision，旧 target 的 late Ack 不能删除更新 snapshot | `kxed_task_cron_seen_transfer_total`，按 outcome 分类（见表后） |
| owner 存活时 capacity 满 | cursor 不越过未接纳的 occurrence；容量恢复后按 Latest 触发不晚于当前时刻的最后一个，被合并的更早 occurrence 计一次 `skipped` | `kxed_task_cron_occurrence_total{outcome="deferred"}` |
| 进程停机 | 停机期间没有持久补跑或 replay | 无 |
| 落后不止一个 occurrence（暂停、退避或接管） | 合并成不晚于当前时刻的最后一个再触发，更早的积压只计一次 `skipped`；接任者 cursor 落后于已触发位置时至多重复这一个 | `kxed_task_cron_occurrence_total{outcome="skipped"}` |

Seen window 交接按 `outcome="applied|stale|unknown|failed"` 计入 `kxed_task_cron_seen_transfer_total`。单轮 scan 和 transfer 各最多 32 项，同时 accepted occurrence 最多 1024 项。

crash、时钟变化和 owner 收敛仍可能丢失或重复 occurrence，重复的上界与去重的边界见 [DESIGN 10.5](DESIGN.md#105-triggercron-occurrence-和-routing)；需要跨进程幂等的副作用由业务用同一个 occurrence id 做 durable 条件写。

schedule 模板必须在每个可能成为 owner 的进程上都存在，否则 HRW 会把 owner 判给一个没有该 record 的进程，schedule 静默永不触发。因此 `schedule_cron` 在返回前用 `KIND_TASK_CRON_ADMIT` 向全部具备 scheduling 资格的成员扇出一次模板，owner 另外每 30 秒轮转重宣告自己拥有的 schedule，让晚加入的进程在一轮内收敛。`CronScheduleId` 由 `(声明名字, 规范化表达式, payload, 声明的重试与优先级)` 内容派生，命名计划再并入计划名，接收侧按同一组字段重新派生，因此重复宣告幂等，既不占第二个 schedule slot 也不产生第二条 record；接收侧还按自己的注册表 fail-closed 校验声明，名字或字节上限不匹配时拒绝落地。

本进程没有 scheduling 资格且没有任何成员接纳这条模板时，`schedule_cron` 撤销本地 record 并返回 `CronScheduleError::NoScheduler`，而不是交出一个永不触发的 handle。

取消同样是跨进程的。`CronHandle::cancel` 先停掉本进程的 record，再用 `KIND_TASK_CRON_CANCEL` 向全部具备 scheduling 资格的成员扇出一轮，只有每个成员都回话且每个回话都解码成确定结论时才返回 `Ok`；任何一个成员这一轮没回话，返回 `Err(CronControlError::Unavailable)`，表示本机已经不再触发但集群还没确认。重试同一次取消是幂等的，后台每 30 秒也会重跑一次还没确认的取消，发起进程在扇出中途 crash 也能收敛。`Ok(Cancelled)` 表示这一轮停掉了一条还在跑的记录，`Ok(AlreadyCancelled)` 表示它早就停了。

每个 `CronScheduleId` 带一个单调递增的 incarnation。显式内存模式的 `CronScheduleId` 由内容（命名计划再加名字）派生，同内容重建复用同一个 id，但取得下一代 incarnation：旧代次的迟到取消、旧代次的重宣告和旧 `CronHandle` 都只作用于自己那一代，不会误伤新一代。接收侧为已取消的代次保留一条有界 tombstone，重宣告撞上它时被拒绝，宣告方据此停掉自己那一份。

调度器主循环以 1 秒心跳自检。一拍心跳到期后又过了 `tasks.cron.resume_fence`（默认 3 秒，下限 1 秒）仍没被处理时判定本进程停摆过，实际阈值因此是一个心跳加 `resume_fence`（SIGSTOP、宿主挂起、长时间停顿），全部 active schedule 先失效，向对端发一次只读探针重新确认后才恢复触发，不补跑停摆期间积压的 occurrence。有对端确认这一代已取消时本机随之取消；任一对端不可达、应答无法解码或拒绝探针（例如滚动升级期缺少声明）时保持失效并在下一拍重试；其余情况（含全部对端都不认识这条 schedule）恢复触发，由重宣告补回对端的记录，fence 不自行停掉 schedule。集群里只剩本机有调度资格时（含 N=1）本机就是最终权威，确认自己即可。

取消有三种丢失条件：L1 一轮里连不上的成员在重试成功前继续持有该记录，但它不再是 owner 时不会触发；L2 tombstone 存量有界，被逐出后同代次的迟到重宣告或停摆恢复的探针确认会让它重新落地，直到下一轮取消再次收敛；L3 全部成员在同一轮里都失联时取消停在 `Unavailable`，本机已经停止触发，集群侧要等重试。

同内容计划在取消后重新创建时复用 `CronScheduleId`，但 `CronHandle` 只控制创建它时绑定的记录。旧 handle 再次取消返回 `AlreadyCancelled`，不会取消新记录。模板发布失败的迟到回滚也只能撤销它自己的记录。

重建后的计划若遇到本进程仍保留的相同 occurrence，跳过该 instant 并推进游标。该分支不重复占用 occurrence 槽位，也不把旧记录的历史移入新记录。

### 7.6 有界 ownership 和 Bytes

Task runtime分别限制ready items/bytes、scheduled items/bytes/horizon、active Cron schedules/occurrences、同时root、Normal runner、Map root、child per root/process、map batch items/bytes、result reservations/items/bytes/TTL、retry attempts、Cron scan/catch-up/Seen、transport inflight和deadline。每个限制都由nonzero typed config或public type上限与compile-time maximum共同校验；item、byte和TTL任一缺少上限都阻止启动。

所有 Task input在首次 admission前执行一次 bounded encode，之后只保存 `Bytes`；Task 输入、结果与控制载荷的解码要求恰好用尽输入，解出完整值后仍有剩余字节时按解码失败处理；本机排队、远端发送、handoff、retry和fan-out只移动或 O(1) clone相同 allocation。child result在执行面只编码一次，coordinator以 `Bytes` ownership结算；N=1和N>1不采用不同 payload模型。encode、decode、网络 await、用户 handler、mapper和reducer全部在 runtime lock外执行。permit随 retained payload/result跨queue、inflight、ledger和writer持有，直到terminal cleanup或TTL expiration。

### 7.7 N=1、N>1、Fabric adapter 和 durability

N=1 与 N>1 使用同一 Task API、TaskId 和状态机。默认持久模式由具备执行资格的实例从共享数据库领取 Normal root 与 Map child，并在领取进程执行；没有执行资格的进程可接纳任务但不运行 Normal handler。图协调器由具备调度资格的实例领取。新增实例自动领取已登记且声明匹配的工作。业务 API 不暴露 NodeId、generation、tell、ask 或 owner 选择。

持久领取的顺序与接力：

- 同一批声明（同一队列）内严格按优先级领取，`High` 先于 `Normal` 先于 `Low`，同级按 due 与 TaskId。持续的高优先级流量会让 `Low` 一直等待，需要隔离时用队列分组（第 7.11 节）。Redis 在同一优先级内跨声明轮转。
- 一次领满一批时，领取进程把接纳提示接力给下一个进程，积压不必等存储轮询才被其他进程领取；wire 不变。
- MySQL 与 TiDB 在逐批 `FOR UPDATE` 之前按可领取条件做一次无锁重读，只锁仍可领取的键。原因是 READ COMMITTED 下按主键命中、但已不满足条件的行，实测其锁会持有到事务提交，会让已被其他进程领走的记录的 attempt 检查点等到这次领取事务提交，证据见 [MySQL 持久 Task 判别试验](verification/2026-10-05-mysql-task-probe.md)。
- SQL 连接池已满且没有空闲连接时等连接超时（包括 `connect` 自建池上 `BEGIN` 的本地期限到期）返回确定未写入的 `TaskStoreError::Overloaded`（503 `task_storage_busy`）；池未满时的超时来自新建连接失败，仍是 `Unavailable`。数据库黑洞期间连接被挂住的语句占满，也记为 `Overloaded`。后台领取、续租、检查点、结算、清理与 Cron 扫描把两者同样当作瞬时错误，按存储重试间隔退避。

显式内存模式保留 Fabric 负载选路。负载来自每个进程每 100ms 采样并经 gossip 发布的 `queue_depth`；按 `(queue_depth, NodeId)` 选择执行面，同深度时按 NodeId 排序。N=1 跳过跨进程传输。持久模式只有显式亲和放置使用此跨进程执行接线。

`ctx.submit(task).affinity(TaskAffinity::new(R::NAME, key)?)` 声明一次放置亲和。`TaskAffinity::new(namespace, key)` 的 `namespace` 取对应 Resident 的 `Resident::NAME`，`key` 取实体 id 的字节；框架用与 Resident 归属完全相同的 `key_digest(namespace, key)` 和相同的候选集 `resident_hosts()` 做一次 HRW，算出的赢家是本机就本机执行，是别的进程就走跨进程执行路径。因此稳态下同一个 key 的 Task 与同名实体由同一个进程判定，房间结算这类工作不必跨进程回读实体状态。

亲和是 best-effort 提示，不提供实体归属唯一保证。Task 存储租约保护任务领取和终态，不替代 Resident 的实体串行化与外部写入 fence。需要唯一性的实体操作仍应在 `Resident::handle` 中执行，或使用业务存储 CAS。放置面 degraded 时亲和退回普通执行路由，业务仍须保证副作用幂等。

`namespace` 必须是非空 ASCII 且不超过 256 字节，`key` 必须非空、是合法 UTF-8 且不超过 256 字节；构造与跨进程解码使用相同判据。key 的 UTF-8 要求来自放置 digest 的文本输入合同。错误不回显 namespace 或 key 内容。输入声明上限扣除完整的 `REQUEST_ENVELOPE_OVERHEAD`，包括声明名字、上下文、幂等 key、亲和 key、最长审计操作者（`ACTOR_ENVELOPE_OVERHEAD`）、attempt 期限与持久租约；满额请求仍能装入一帧。

亲和目标可判定时只向该目标发送。亲和 HRW 的输入只含发布 `work_intake` 为真的 Resident 放置候选，drain 中的成员不是亲和目标。目标的 mailbox 以 `Closed` 拒收时说明它已停止接纳新工作，adapter 剔除它重算 HRW：新 owner 是远端则改投，是本机则在本机执行，剩余候选为空则按负载选路。传输层其他发送前拒绝会在同一目标上最多重试 3 轮，轮次共用 deadline，并从剩余预算分配退避。远端 admission 拒绝或传输重试耗尽都计入 `affinity_unavailable`，不回落本机。目标无法判定时，本机具备执行资格则在本机执行，否则按负载选择合格远端。远端执行的结局按 handler 是否可能已运行分类，再交给 7.4 的 `RetryPolicy`：

| 条件 | 分类 | 持久任务 | 显式内存任务 | 指标 |
|---|---|---|---|---|
| 亲和目标在 handler 运行前以容量、声明或 runner 不符拒绝 | `NotExecuted` | 交给 `RetryPolicy` | 交给 `RetryPolicy` | `kxed_task_attempt_total{outcome="not_executed"}`、`kxed_task_remote_execute_total{outcome="affinity_unavailable"}` |
| 目标停机（`Rejected(Closed)`）或传输重试耗尽（不可达） | `NotExecuted` | 不计这次 attempt、不写终态，把同一 attempt 写回未开始后 release，由其他进程接管；第 n 次连续交还延后 2^(n-1) 个存储重试间隔，同一 attempt 至多交还 8 次（次数随记录保存、换 attempt 时清零），之后按 `NotExecuted` 交给 `RetryPolicy` | 交给 `RetryPolicy` | `kxed_task_handoff_total{outcome="released|exhausted"}` |
| handler 被接收端停机打断，或接收端首次核对租约时存储不可用（应答 `Interrupted`） | `Indeterminate` | 同上交还，耗尽后按 `Indeterminate` 交给 `RetryPolicy` | 交给 `RetryPolicy` | 同上 |
| 传输超时、应答解不开，或接收端核对租约读到损坏记录等确定性存储错误（应答 `Aborted`） | `Indeterminate` | 不交还，交给 `RetryPolicy` | 交给 `RetryPolicy` | `kxed_task_attempt_total{outcome="indeterminate"}` |
| 本机 attempt 期限到期 | `Indeterminate`（终态 `AttemptTimeout`） | 交给 `RetryPolicy` | 交给 `RetryPolicy` | `kxed_task_attempt_total{outcome="timeout"}` |

持久任务遇到目标停机或不可达时按上表交还，不经 `RetryPolicy`。其余结局都交给 `RetryPolicy`：声明缺省的 `RetryPolicy::none()` 一律不重试，亲和目标拒绝直接结算为 `TaskFailure::NotExecuted`；`RetryPolicy::fixed` 与 `exponential` 的普通档只重试确定没运行的拒绝，结果未知的结局不重试；`.idempotent()` 档与 `at_least_once` 两者都重试。这些结局只在 N>1 出现，汇总见 [扩容指南](SCALING.md#跨进程才出现的结局)。

`kxed::task::TaskAffinity` 与边界常量 `kxed::limits::MAX_AFFINITY_NAMESPACE_BYTES`、`MAX_AFFINITY_KEY_BYTES` 由 facade 再导出，只依赖 facade 的应用不需要额外声明 `kxed-task` 依赖。

远端执行的 `KIND_TASK_EXECUTE` 携带声明的 64 位键与名字，以及执行上下文（TaskId、attempt、`TaskOrigin`、context deadline、幂等 key、审计操作者、result 上限），带租约的帧版本为 5，尾字段依次是 25 字节 trace context 与显式内存模式的检查点进度 `progress`（持久模式为 `None`），`REQUEST_ENVELOPE_OVERHEAD` 含 trace 的 26 字节与 `progress` 的 1 字节标记；其他版本的帧解码失败。应答 `RemoteExecuteReply::Snoozed(Duration)` 表示 handler 推迟后返回 `Ok`，coordinator 按本机推迟收尾；执行端经 `KIND_TASK_PROGRESS`（ask，`Dest::Node` 发回发帧进程）送回检查点，第 7.4 节。审计操作者是帧的尾字段，接收侧按本地 `Actor` 构造规则重新校验 type 与 id，不合法时整帧解码失败；不带该字段的旧帧按 `system` 执行，不沿用接收侧调用方的作用域。帧末尾另带本次 attempt 的绝对期限（`RetryPolicy` 声明了 attempt 超时时才有）。接收端的执行时限取 context deadline 与 attempt 期限中较早的一个，两者都没有时才用 `tasks.remote_execute_timeout`；不带 attempt 期限的旧帧按原规则计算，因此声明了 attempt 超时的亲和任务不会被远端默认时限截断。

接收侧按自己的注册表 fail-closed 解析 runner，声明不匹配直接 `Rejected`；随后走与本机提交同一组 admission（ready bytes、result bytes、running 并发槽），拿不到额度就在执行 handler 前拒绝。因此远端 `TaskCtx` 的这六项与 N=1 完全一致，`tasks.concurrency` 也真正约束入站远端执行。handler 在独立 task 内运行，源端 ask future 被 drop 时通过 `ctx.cancellation()` 协作取消，配额随 handler 一起释放。

入站远端执行在登记 executor task 前固定执行 deadline，等待首次调度不重置预算。已过期的请求不启动 handler；执行期间到期则不再 poll 业务 future，均使用既有 `Aborted` 应答。coordinator 按结果未知处理，不因此在同一次 attempt 内回落本机。

持久请求还携带存储租约。远端必须使用同一任务存储，在首次执行业务前确认租约、声明、输入和 attempt，随后持续观察有效期与检查点。远端不续租、不提交终态；观察失败、租约失效或 attempt 改变时停止 future 并回复 `Aborted`。本地截止时间从查询发出前计算；暂停恢复后每次 poll 前检查截止时间。取消与提前释放的传播受轮询间隔约束，外部副作用仍须幂等。完整协议见 `capabilities/task/STORAGE.md`。

普通远端选路在发送前被拒时可在同一 attempt 内回落本机，前提是本机具备执行资格；已判定的亲和目标拒绝不会触发回落。`Timeout`、`Interrupted` 与 `Aborted` 表示结果未知，归入 `Indeterminate` 按 `RetryPolicy` 处理；远端 panic 还原为对应 `TaskFailure`。接收端输入解不开时回 `InputUnreadable`，按 `NotExecuted` 交给 `RetryPolicy`，不靠形状指纹预先拒绝（第 7.10 节）。这些结局分别计入 `kxed_task_remote_execute_total{outcome="executed|fallback|indeterminate|panic|no_executor|affinity_unavailable"}`，不直接归为 `Lost`。

Task 的集群接线只依赖 `kxed-core` SPI，facade 私有 assembly 注入 Fabric adapter。adapter 负责执行选路和远端 admission；显式内存模式还使用 Cron HRW、模板宣告、Seen transfer 及 owner 控制协议。持久模式通过共享存储查询和取消，不要求原 owner 在线。显式内存模式通过 `KIND_TASK_STATUS`、`KIND_TASK_RESULT`、`KIND_TASK_CANCEL` 请求 owner，携带声明名字并受 `tasks.control_timeout` 限制；无法确认时返回 `OwnerUnavailable`，不将它解释成 Task 终态。

默认持久模式的任务、延时、Cron 游标、图状态与结果保存在应用选择的数据源中。进程失效后由其他进程按租约接管，旧租约不能提交终态。退出停止领取新任务，未提交终态的任务保留，被打断的 attempt 写回未开始并回到 `Queued`，不把尚未到期的 timer 写成取消。数据库确认丢失返回带 TaskId 的 `CommitUnknown`，调用方查询或按原幂等 key 重提。写入确定没有开始时返回 `Overloaded`（控制面取消在并发闸门排队时到期）或 `Closed`（退出时仍未取出的关联取消接纳），调用方可以直接重试；取消闸门排队到期与结果轮询名额用尽计入 `kxed_task_control_reject_total{reason="storage_gate|result_polls"}`。执行至少一次，业务副作用不保证只执行一次。

持久存储的检查点按 attempt 与写序号做条件写：同一租约内 attempt 或写序号倒退的检查点被拒绝，SQL 与 Redis 后端一致。已领到租约却无法解释的记录在第 5 次领取时以 `Failed(Unreadable)` 结算，计入 `kxed_task_unexplained_records_total{outcome="held|settled"}`。SQL 表结构、启动补列与后端最低版本见 [`capabilities/task/STORAGE.md`](../capabilities/task/STORAGE.md)。

执行信封按首字节的格式号分派解码：本格式（7）与前两个格式（6 与 5）直接读出，旧格式缺的字段取缺省值，写回时写过业务检查点的记录写格式 7、其余写格式 6；其他格式号的记录（更新的 binary，或格式 5 之前的 binary 写入）不执行、不计次、不结算，留给读得懂它的版本，计入 `outcome="foreign_format"`，告警 `KxedTaskForeignFormatReleased`。`N=1` 时没有进程会接手这类记录：`TaskService::foreign_format_records(limit)` 与 `task list --foreign-format` 列出它们，`task cancel --foreign-format --force` 批量取消。

`TaskStore` trait 的必需方法包括：

- `hold_unexplained(lease)`：在仍有效的租约下把无法解释计数加一并返回新值，租约已失效时为 `None`。
- `clock()`：存储时钟，unix 毫秒。`kxed_task_storage_clock_offset_seconds` 输出存储时钟减本机墙钟，存储时钟跳变计入 `kxed_task_storage_clock_jump_total{direction="forward|backward"}`。
- `name_census()`：本 namespace 内未结束记录按（键, 名字, 记录格式版本）的计数 `NameCount { key, name, version, pending }`，SQL 是一条带 `state < 6` 的 `GROUP BY`，Redis 按声明累加 ready 集合，被 wake 挪进 `:parked` 的图 child 不计入。

Task 的公开错误（`TaskSubmitError`、`TaskControlError`、`ResultReadError`、`TaskLookupError`、Cron 的五个错误枚举与 `TaskStoreError` 等）是 `#[non_exhaustive]`，`TaskOutcome` 的五个终态保持可穷尽。每个错误都实现 `CallFailure`，`class()` 是唯一的判定，`may_have_executed()` 由它推出。`class()` 的取值：

- `NotExecuted`：确定没生效、原样重试可能成功的错误，含存储 `Unavailable` 与 `Overloaded`、`TaskControlError::Closed` 与 `LeaseLost`、`CronControlError::Closed`、`CronReadError::Closed` 与 `CronScheduleError::NoExecutor`。
- `Indeterminate`：存储确认丢失与控制超时。`TaskControlError::Timeout` 可能已生效，不可重试。
- `Settled`：其余错误。

需要单独说明的错误：

- `CronControlError::Unavailable` 是 `NotExecuted` 里唯一已部分生效的结局：本进程已停止触发，集群还没确认。取消幂等，原样重发只会推进确认，所以仍归 `NotExecuted`、503、code `task_owner_unavailable`，`may_have_executed()` 为 false。
- `CronReadError::Unavailable` 是只读查询，没有副作用。
- `TaskSubmitError::commit_unknown_id()` 给出 TaskId。包装变体的 `source()` 返回内层错误。
- `MapCtx` 的 `MapEmitError` 与 `ChildKey::new` 的 `TaskKeyError` 同样实现 `CallFailure` 与到 `AppErr` 的转换，其中 `MapEmitError::AdmissionTimeout` 为 503，`Closed` 为 `Indeterminate`。

由请求给出的值构造失败是请求本身的问题，handler 里直接 `?` 得到 400（`Settled`）：

- `IdempotencyKey::new` 与 `TaskAffinity::new` 的 key 违规，提交时截止时刻已过或早于触发时刻（`TaskOptionsError`）。
- `CronSchedule::parse` 与 `InstanceTrigger::after` 的 `TriggerError`。
- `TaskId`、`CronScheduleId`、`CronOccurrenceId` 文本解析的 `ParseTaskIdError`、`ParseCronScheduleIdError`、`ParseCronOccurrenceIdError`（code `task_invalid_id`），与死信游标文本解析的 `ParseDeadLetterCursorError`（code `task_invalid_page`）。
- 提交与建计划时被拒的同一组 `InvalidOptions`。

`TaskOptionsError` 的其余变体（重试、超时、结果上限与亲和 namespace）是代码里写死的配置违规，为 500 `task_internal`。这些错误都实现到 `AppErr` 的转换，可重试的一律 503，code 都带 `task_` 前缀：

| 结局 | HTTP 状态 | code |
|---|---|---|
| 确定未执行的容量与关闭类 | 503 | `task_closed`、`task_no_executor`、`task_admission_timeout`、`task_result_capacity_exceeded`、`task_storage_unavailable`、`task_storage_busy`、`task_owner_unavailable` |
| 没有共享 Task 存储的进程里执行 `task`、`cron` 命令或本机 `stat`（含 `CronTriggerError::ProcessLocal`） | 503 | `task_shared_storage_required` |
| 存储确认丢失（`CommitUnknown`），detail 带 `task_id` 或 `schedule_id` | 504 | `task_commit_unknown` |
| 控制超时，操作可能已生效 | 504 | `task_timeout` |
| 写检查点时这次 attempt 已失去存储租约（`TaskControlError::LeaseLost`） | 503 | `task_lease_lost` |
| 输入或结果超出声明上限 | 413 | `task_too_large` |
| 请求给出的 trigger、分页参数、key、幂等键、亲和 key、互斥键、截止时刻、推迟时长或 id 文本非法 | 400 | `task_invalid_trigger`、`task_invalid_snooze`、`task_invalid_page`、`task_invalid_key`、`task_invalid_idempotency_key`、`task_invalid_affinity_key`、`task_invalid_exclusive_key`、`task_invalid_unique_key`、`task_invalid_deadline`、`task_invalid_id` |
| 队列控制的队列名、并发或暂停时长不合规（第 7.11 节） | 400 | `task_invalid_queue_control` |
| 维护口令不合规或维护文案放不进控制行（第 7.11 节） | 400 | `maintenance_invalid` |
| 没有打开 Task 存储时维护文件读写失败（第 7.11 节） | 503 | `maintenance_unavailable` |
| 幂等冲突、已取消 | 409 | `task_idempotency_conflict`、`task_cancelled`、`task_map_key_conflict`、`task_map_seal_conflict` |
| 记录从未存在、已回收或类型不符 | 404 | `task_not_found` |
| 结果已过保留期，记录仍在宽限期内 | 410 | `task_result_expired` |
| 存储内部错误、代码里写死的配置违规 | 500，响应体固定 `internal error`，原文只写日志 | `task_internal` |
| `#[on(E, every_process)]` 订阅里提交 Task、建 Cron 计划或 `ctx.emit`（`ForbiddenOrigin`，第 7.9 节） | 500，文案指向 `#[on(E, durable)]` 与发出 Event 的一侧 | `task_origin_forbidden` |
| `.within(&txn)` 遇到 Redis 存储或显式内存模式（`TransactionUnsupported`，第 7.4 节） | 500，文案写出去掉 `.within(..)` 或把 `tasks.storage.url` 指到事务所在的库 | `task_transaction_unsupported` |
| `.within(&txn)` 的事务不在 Task 存储所在的库上（`TransactionWrongDatabase`，第 7.4 节） | 500，文案写明事务所在库不是 `tasks.storage.url` 指向的库 | `task_transaction_database_mismatch` |
| Map 图已关闭，追加可能已提交（child 按键与序号幂等，map 重放得到同一批记录） | 504 | `task_map_closed` |
| Map 图容量用尽、root 期限已过 | 500 | `task_map_capacity_exceeded`、`task_deadline_exceeded` |

`TaskFailure` 是 Task 失败终态里的原因，经 `CallFailure::code()` 给出下面的 code；把 `TaskOutcome::Failed` 转成 HTTP 响应的应用据此分支：

| `TaskFailure` | code | 含义 |
|---|---|---|
| `Business` | `task_business` | handler 返回的业务错误 |
| `RetryExhausted` | `task_retry_exhausted` | 重试次数用尽，最后一次是业务错误或可重试失败 |
| `AttemptTimeout` | `task_attempt_timeout` | 本机 attempt 期限到期，handler 可能已运行 |
| `Panic` | `task_panic` | handler、mapper 或 reducer panic |
| `Codec` | `task_codec_failed` | 输入或结果编解码失败 |
| `ResultTooLarge` | `task_result_too_large` | 结果超过声明的 `max_result` |
| `NotExecuted` | `task_not_executed` | 远端确定没有运行 handler |
| `Indeterminate` | `task_indeterminate` | 请求已交出、结果未知 |
| `Unreadable` | `task_unreadable` | 存储里的记录无法被当前版本解释 |
| `Map` | `task_map_failed` | mapper 返回错误 |
| `MapNotSealed` | `task_map_seal_required` | mapper 返回前没有 seal |
| `MapperStateTooLarge` | `task_mapper_state_too_large` | 持久模式下 mapper 完成后的 Task 值超过上限 |
| `Children` | `task_children_failed` | Map 的 child 有失败，带 `MapReport` |
| `ChildFailed` | `task_child_failed` | 图 child 的失败上报给 root |
| `Reduce` | `task_reduce_failed` | reducer 返回错误 |

`TaskFailure<E>` 在 `E: CallFailure` 时实现 `CallFailure`。`Business`、`RetryExhausted`、`Map` 与 `Reduce` 带着 handler 的业务错误，`class()` 与 `may_have_executed()` 取业务错误自己的结论，code 是上表的值；经 `?` 转成 `AppErr` 时透传业务错误自己的状态码、code 与分类，所以 `outcome()`、`output()` 与 `?` 之后得到同一个分类，例如业务 503 都是 `NotExecuted`。框架结局：`NoExecutor` 与 `NotExecuted` 为 `NotExecuted`；`AttemptTimeout`、`Indeterminate` 与 `Panic` 为 `Indeterminate`；其余为 `Settled`。handler 已提交副作用的业务错误不要用 503，否则调用方会按「确定未执行」重新提交。

显式内存模式的 Task、timer、Cron Seen、coordinator 和 result 随进程消失，不接管图或重建 reducer。该模式下到期时刻在退出窗口之外的 At/After，以及下一次 attempt 在退出窗口之外的 retry，在 drain 开始时被结算为 `Cancelled`，跨进程控制和 timer 边界见上文的 owner 协议。它不提供持久恢复。

### 7.8 Result dispatch

`#[dispatch]` 标注一次请求响应 async function。参数与 `Result<T, E>` 应答是业务载荷，用 CBOR 编码，外层信封用 postcard（第 7.10 节），函数在具有 Task execution 资格的可用进程执行。选路比较 Task 和 dispatch 的负载，并立即预占目标，避免并发调用在 gossip 更新前集中选择同一进程；相同估计负载优先本机。

本机调用不经过 TCP，也不构造请求信封，但与远端遵守同一份帧合同：参数与应答都经编码再解码后交给函数与调用方；只有返回类型写字面 `Result<T, E>`、参数与 `T` 都由基础类型、`String`、`Bytes` 及它们的 `Vec`、`Option`、元组组成时，本机按精确编码长度判定上限而不做这一轮往返，只省分配，结局不变；参数信封按远端会发送的完整长度判定，信封与应答编码后各自不超过 Fabric 单帧 payload 上限 64 KiB。

其余类型的这一轮往返不能换成类型检查或尺寸计算：`#[serde(skip)]` 字段与自定义 serde 实现会在往返中改变值，编码或解码也可能失败，省掉它本机就会得到远端得不到的值或结局。`crates/kxed/src/tests/dispatch_parity.rs` 在本机与远端对照帧上限两侧的边界值、参数解码 panic、handler panic、应答编码 panic 与交错创建的调用。

因此同一次调用在 N=1 与 N>1 下得到相同结局：

- 参数信封超出帧上限为 413，函数不执行。
- 应答超出帧上限时函数已经执行，为 502 `dispatch_reply_undeliverable`，调用方不能把它当作未执行而缩小参数重发。
- serializer 报错为 500 `dispatch_encode_failed` 并写一条带 dispatch 名字的 warn 日志。
- 应答无法解码（两端应答类型不一致）时函数已经执行，为 502 `dispatch_reply_undecodable`，调用方不应盲目重试。

业务 `Err(E)` 恢复原错误类型，不降级为字符串或 `AppErr`。route selection 后建立统一 deadline，本机执行与远端 Fabric Ask 消耗同一预算。

远端信封携带调用时的 `current_actor()`，执行侧在该操作者作用域内运行函数；本机执行在同一个操作者的作用域内运行，两者写出的审计操作者相同，见 [`AUDIT.md`](AUDIT.md)。操作者是信封的固定字段，值为空时函数以 `system` 执行。信封解不开或函数名与本机注册不符时一律在 handler 前拒绝，按 `reason="decode|name|version"` 计入 `kxed_dispatch_schema_mismatch_total`，调用方得到 503 `dispatch_unavailable`（确定未执行）。参数兼容按第 7.10 节的 serde 规则判断；信封形状变化须整批替换。

`#[dispatch]` 函数的首参必须是上下文 `ctx: &AppCtx`（参数名任意，函数体不读它时可写 `_`，类型路径可带前缀如 `&kxed::AppCtx`，末段必须是 `AppCtx`，类型别名不被接受）。生成的公开函数只改首参类型：它接受任何 `&impl AsRef<AppCtx>`（`AppCtx`、`Running`、`Ws`、`ChannelCtx`、`Tcp`、`Udp`、`TaskCtx`、`MapCtx`、`ReduceCtx`、`ResidentCtx` 都可以直接传），其余参数与返回类型与声明一致，调用写 `f(&ctx, a, b)`；首参是 `impl Trait`，因此不能把函数取成 fn 指针，也不能写 turbofish。

首参不合要求时编译失败：

- 缺首参时报 `#[dispatch] requires the first parameter to be the context; write ctx: &AppCtx`
- 首参按值传递或是 `&mut` 时报 ``#[dispatch] first parameter must be `&AppCtx`, found `<实际类型>`; take the context by shared reference: write `ctx: &AppCtx` ``
- 首参引用到单段的非标准类型名（可能是 `type Ctx = AppCtx` 这类别名）时报 ``#[dispatch] first parameter must be `&AppCtx`, found `<实际类型>`; the type path must end in `AppCtx`, a type alias is not accepted``
- 其他类型报 ``#[dispatch] first parameter must be `&AppCtx`, found `<实际类型>`; the first parameter is the context, write `ctx: &AppCtx` before the other arguments``

调用方传入的上下文决定选路与 deadline；函数体内的首参是执行进程的上下文，不带调用方身份，本机与远端执行一致，业务状态因此不需要进程级 static。首参不进 wire。函数的错误类型 `E` 需要 `From<DispatchError>`。

`kxed::error::CallRetry::new(attempts).backoff(d).idempotent().run(|| call())` 按 `FailureClass::can_retry` 重发任意 `CallFailure`：`NotExecuted` 总是重发，`Indeterminate` 只在写了 `.idempotent()` 时重发，`Settled` 不重发，第 n 次失败后等 `backoff × n`；`run` 返回 `Result<T, E>`，即成功的值或最后一次的错误，错误类型与被调用的函数相同，handler 里直接写 `.run(..).await?`。需要实际调用次数时用 `run_counted`，返回 `Result<Retried<T>, Retried<E>>`，`Retried` 带 `value` 与 `attempts`，`E: Into<AppErr>` 时 `Retried<E>` 也转成 `AppErr`（取最后一次的错误）。构造函数是 `const fn`，可以写成常量。

`E = AppErr` 时 `DispatchError` 经 `From<DispatchError> for AppErr` 转换，状态码、code、`class()` 与 `may_have_executed()` 都保留（第 5.1 节），例如 `dispatch_panic` 是 500 且仍为 `Indeterminate`。自定义错误枚举用 `#[derive(CallFailure)]`（`kxed::CallFailure`，prelude 同样导出）按变体声明结局，不必手写实现：

| 变体属性 | `code()` | `class()` | `may_have_executed()` |
|---|---|---|---|
| `#[call_failure(code = "x")]` | `x` | `Settled` | 真：函数执行后才返回业务错误 |
| `#[call_failure(code = "x", executed = false)]` | `x` | `Settled` | 假：执行前就拒绝 |
| `#[call_failure(code = "x", class = not_executed)]` | `x` | `NotExecuted` | 假 |
| `#[call_failure(code = "x", class = indeterminate)]` | `x` | `Indeterminate` | 真 |
| `#[call_failure(transparent)]`，可加 `from` | 唯一字段的 | 唯一字段的 | 唯一字段的；`from` 另生成 `From<字段类型>` |
| `#[call_failure(code = "x", class = indeterminate, after_side_effect)]` | `x` | `Indeterminate` | 真；另生成 `From<SideEffectFailure>`，副作用之后的 `.after_side_effect()?` 落到这个变体。变体是单元变体时原错误按状态码限频写一条 `warn` 后丢弃，唯一字段是 `SideEffectFailure` 时原错误随变体保留（含序列化）；每个枚举至多一个 |
| 加 `status = 4xx` 或 `5xx` | 不影响 | 不影响 | 不影响；任一变体写了就生成 `From<E> for AppErr`（经 `call_failure_error_of`，保留 code、`class()` 与 `may_have_executed()`），每个 `settled` 与 `indeterminate` 变体都要写，`not_executed` 固定为 503，其余分类写 503 编译失败；只有 `not_executed` 与 `transparent` 变体的枚举给一个 `not_executed` 变体显式写 `status = 503` 才生成转换 |
| 加 `message = ".."` | 不影响 | 不影响 | 不影响；任一变体写了就生成 `Display` 与 `std::error::Error`，`{name}` 取命名字段，`{0}` 取元组字段，`transparent` 变体取字段的文案与 `source()` |

每个变体都要有这个属性；code 不是 `[a-z0-9_]`、`executed` 用在非 `settled` 变体、`transparent` 变体不止一个字段或同时写了 code、`status`、`message` 或 `after_side_effect`，`after_side_effect` 用在非 `indeterminate` 变体、变体形状不是单元或唯一 `SideEffectFailure` 字段、或标在多个变体上时编译失败。derive 只用于 enum；不写 `message` 时 `Display` 与 `std::error::Error` 由应用实现，不写 `status` 时到 `AppErr` 的转换由应用实现。

本机 dispatch 在每次 poll 业务 future 前检查统一 deadline，过期时不开始或恢复业务执行，返回既有 504 timeout 错误。该检查不能抢占已经进入的同步 poll。调用方的统一 deadline 取 `dispatch.timeout`（默认 5s，100ms..=10m）；远端 dispatch 在接收侧按本机同一配置另设上限，不依赖调用方的取消送达：到期丢弃业务 future，调用方得到 504 `dispatch_timeout`，不改投其他进程。集群内各进程的 `dispatch.timeout` 必须一致，执行侧按本机值截断。

业务函数 panic 时，本机调用与远端执行得到同一结局：调用方收到 `DispatchError::Panic`（转成 `AppErr` 是 500 `dispatch_panic`，`Indeterminate`），调用方所在的 HTTP、WebSocket 或 TCP 连接不受影响；panic 所在的执行进程增加 `kxed_handler_panic_total`，并写一条 `handler panicked` error 日志，字段 `protocol` 为 `dispatch`、`handler` 为 dispatch 的名字。

超时表示调用方停止等待，不证明本机或远端函数没有执行。具有副作用的result dispatch必须幂等。它不创建TaskId，不进入Task queue，不参与Task retry、result TTL或graph settlement。

并行分片与汇总由第 7.3 节的 `MapReduceTask` 提供。root 和 child 共用 Task 的名字、存储、取消、重试与结果合同。

### 7.9 Event

`#[event]` 标注 typed payload，发布只有一个入口 `ctx.emit(event)`（prelude 匿名引入的 `AppCtxEvent`），返回 `Emit<'_, E>`，它本身是 `Future`，`.await` 后得到 `Result<(), EmitError>`；发布写法与订阅者的种类无关，投递方式由订阅声明决定（下表）。没有 `.await` 就丢弃时事件不发布：`let _ = ctx.emit(e);` 触发 clippy 的 `let_underscore_future`，`Emit` 从未被 poll 就被丢弃时写一条带 `event_name` 的 warn。

`AppState` 里没有 `EventService`、启动屏障之前或 `EventPlugin` drain 之后返回 `EmitError::Emit(Reject::Closed)`，`begin_shutdown` 到 drain 之间仍可发布；`EmitError::reject()` 取出 Event 自身的拒收（`Encode` 与 `Emit` 两个变体），durable 投递的失败返回 `None`。同一进程可以有多个 `EventService`。

`#[on(EventType)]` 标注 async server-side handler，签名是 `async fn h(event: E)` 或 `async fn h(ctx: &AppCtx, event: E)`（ctx 取自 EventPlugin 所在 App 的 state），`durable` 订阅者另可写 `async fn h(ctx: &TaskCtx, event: E)`，返回 `()` 或 `Result<(), E2>`；`Err` 记为一次失败的投递（`EventOnOutcome::Failed`），`#[on(E, durable)]` 的 `E2` 必须实现 `CallFailure`。按值写上下文、首参类型末段不是 `AppCtx` 或 `TaskCtx`（类型别名不被接受）、非 durable 订阅写 `&TaskCtx`、只写 `&AppCtx` 或 `&TaskCtx` 一个参数（不读事件时写 `_: E`）、返回其他类型或 durable 订阅的 `E2` 没有分类都在编译期报错，报错给出正确写法。

Event payload 用 CBOR 编码，`#[serde(flatten)]`、`serde_json::Value` 等 serde 写法都可以用，兼容规则见第 7.10 节。一个 binary 里 `#[event]` 与 `#[on]` 各至多 1024 个（`MAX_EVENT_REGISTRATIONS`），超出时 `EventPlugin` 启动失败。

`emit` 对缺省订阅与每个活进程上的 `every_process` 订阅各进行一次 best-effort 有界接纳尝试；只有成功进入 subscriber queue 的 delivery 才会执行。这两类订阅不保存历史，离线进程不会补收（第 1.1 节）；必须执行的订阅声明为 `durable`。

订阅的投递方式由 `OnDelivery` 决定：

| 声明 | `OnDelivery` | 执行次数 | `ctx.emit` 的投递方式 |
|---|---|---|---|
| `#[on(E)]` | `Once`（缺省） | 只在 emit 所在进程执行一次，at-most-once；带 `.within` 时在提交后至少一次（见「持久订阅」） | 进本机 subscriber queue |
| `#[on(E, every_process)]` | `EveryProcess` | 每个活进程各一次，N 个进程执行 N 次，at-most-once；带 `.within` 时同上 | 进本机 queue，并经 `KIND_EVENT` 发给每个活进程 |
| `#[on(E, durable)]` | `Durable` | 每个订阅者至少一次，经持久 Task 执行 | 每个订阅者接纳一条持久 Task（见「持久订阅」） |

一次 `ctx.emit` 让每类订阅者各按自己的方式收到；给已上线的事件新增 durable 订阅者时发布写法不用改，发布结果的变化（要求 Task 存储、载荷上限收紧到 Task 输入上限、其余订阅者满载不再返回 `Busy`）见 [Event 教程的 durable 订阅](guide/07-events.md#durable-订阅)。不带 `.within` 且没有 durable 订阅者的发布不要求 Task 存储，也不碰 `TaskService`。facade 只导出 `ctx.emit` 这一个入口；直接依赖 `kxed-event` 的 capability 层 `EventService::emit` 与 `kxed_event::AppCtxEventFanout::emit_fanout` 只投递前两类，跳过 durable 订阅者时计 `kxed_event_durable_skip_total{name}` 并按事件限频写 warn；应用经 `kxed::prelude` 发布不会走到这条路径。

缺省订阅不接收跨进程帧，N=1 与 N>1 的副作用次数相同；某事件只有缺省订阅时 emit 不发跨进程帧。它同样是 at-most-once：emit 进程在派发前崩溃或订阅者队列满时这次执行丢失。它不用接收端 HRW 选进程，因为成员变化期间会出现 0 次或 2 次执行；也不经 Resident 路由，因为那样会引入 quorum 依赖。`every_process` 用于刷新各进程的本机 cache 与索引。旧关键字 `once` 编译失败并提示删掉它；`every_process` 与 `durable` 互斥；`name` 与 `aliases` 只能写在 durable 订阅上。

#### 持久订阅

`ctx.emit(event)` 返回的 `Emit<'_, E>` 在首次 poll 时才编码并发布；`E: Event` 约束写在 `emit` 上，缺 `#[event]` 时报错落在发布处。三个可选链式方法：

| 方法 | 作用 |
|---|---|
| `.key(impl Into<String>)` | 事件的稳定 key（如订单号），合法性在 `.await` 时总按 Task 幂等键同一规则判定，非法时返回 `Submit(InvalidOptions(..))`，400 `task_invalid_idempotency_key`；对持久记录去重，不带 `.within` 时缺省与 `every_process` 订阅者每次 `.await` 都会执行，不带 `.within` 且没有 durable 订阅者时只做合法性判定 |
| `.maybe_key(Option<impl Into<String>>)` | 键可有可无时用（如可选的 `Idempotency-Key` 请求头）：`Some` 同 `.key`，`None` 等于不设键，与 `Submit::maybe_key` 相同；经 `IdempotencyKeyHeader` 的键已带调用方作用域前缀 |
| `.within(&txn)` | 在调用方的 sea-orm `DatabaseTransaction` 里接纳本次发布，全部订阅者在事务提交后才执行，回滚则一个都不执行；总要求 SQL Task 存储，与有没有 durable 订阅者无关；非事务连接编译不过 |

每次 `.await` 为 `E` 的每个 durable 订阅者接纳一条持久 NormalTask，声明名字为 `kxed.event.durable`，幂等键为 blake3(event_id + 订阅者名)（derive-key 上下文 `kxed.event.durable.delivery.v1`），handler 在领取它的进程上执行。不带 key 时每次随机生成 event_id，是一个新事件；带 key 时由 `E::NAME` 与调用方 key 派生 event_id（derive-key 上下文 `kxed.event.durable.caller-key.v1`），所以同一事件类型、同一 key 的重发得到同一组投递幂等键，按第 7.4 节的幂等规则在 Task 存储保留期内复用已接纳的记录，不再投递；同一 key 换了事件内容返回 `Submit(IdempotencyConflict)`。durable 订阅者不进进程内队列，也不经 `KIND_EVENT` 投递。

不带 `.within` 时，全部 durable 记录接纳之后 `emit` 再把同一份 payload 投给缺省与 `every_process` 订阅者，所以 durable 记录接纳失败时其余订阅者也不执行，调用方重发不会让它们多执行一次。其余订阅者的结局：

| 情况 | `emit` 的结局 |
|---|---|
| 没有 durable 订阅者 | 不要求 Task 存储，不接纳任何记录；没有一方接纳时返回 `EmitError::Emit(Reject)`，code 与分类沿用 `Reject`（例如 503 `busy`），判定见本节末的返回值表 |
| 有 durable 订阅者，其余订阅者没有一方接纳 | 返回 `Ok(())`：它们是 at-most-once，本机队列满的拒收计入 `kxed_event_drop_total{name}`；Event 服务已关闭（drain 中或未安装）与跨进程投递失败不计入该指标，只写 debug 日志；返回错误会让调用方重发，不带 key 的 durable 订阅者再执行一次 |

带 `.within(&txn)` 时 `emit` 不在 `.await` 时派发任何订阅者，全部订阅者在事务提交后执行，回滚则一个都不执行；缺省与 `every_process` 订阅者在这条路径上是至少一次。

- 写入：在调用方事务里为每个 durable 订阅者写一条记录，另写一条订阅者名为保留值 `after commit` 的 `kxed.event.durable` 记录，幂等键同样由 event_id 与这个名字派生，所以 `.key` 对它同样去重。持久名字与别名不能含空格，保留值不会与 durable 订阅者重名。事务回滚则这些记录都不存在，没有订阅者执行。
- 提交后派发：领取 `after commit` 记录的进程按不带 `.within` 的同一规则把 payload 投给缺省与 `every_process` 订阅者：缺省订阅在该进程执行一次，`every_process` 订阅经 `KIND_EVENT` 到每个活进程，订阅者读得到同一事务写入的行。
- 错误与结局：部分接纳算成功；没有一方接纳（满载、Event 服务关闭、本 binary 没有声明这个 Event）时记录以 `event_committed_not_executed` 失败，`NotExecuted`，按投递记录的退避重试，用尽后进死信。记录在派发之后、确认之前进程崩溃时会被重新领取并再派发一次，这就是至少一次的来源。
- 升级兼容：投递 Task 的声明 version 仍为 1，引入 `after commit` 之前的进程也会领取这条记录，却不认识这个保留值，按 `HandlerMissing` 失败（所写 warn 里补 `aliases` 的建议对它不适用）并消耗重试次数；新旧版本混跑期间重试全落在旧进程上时记录进死信，缺省与 `every_process` 订阅者不执行。升级完成后用 `TaskService::requeue_dead` 把这些死信重新入队，或在升级窗口内暂不写 `.within`。

| 条件 | 行为 |
|---|---|
| handler 返回 `Err`，`class()` 为 `NotExecuted` 或 `Indeterminate` | 从 500ms 起指数退避重试，最多 10 次，之后进死信 |
| handler 返回 `Err`，`class()` 为 `Settled` | 不重试，直接进死信 |
| handler panic | 按同一退避重试 |
| 投递记录指名的订阅者不在本 binary（`HandlerMissing`），或订阅者改听了另一个 Event（`EventMismatch`） | 两者归 `Indeterminate`，按同一退避重试，滚动升级里另一版本的进程可能还认得这条记录；用尽后进死信，补上 `aliases` 后经 `TaskService::requeue_dead` 重新入队 |
| payload 解不开（`Rejected`） | `Settled`，直接进死信 |
| 事件有 durable 订阅者，`TaskPlugin` 却没有配置存储（不经 `kxed::App`、自行注册 `TaskPlugin::new` 的 host 与 harness） | `EmitError::DurableStorageRequired`，文案写出 `with_sql_storage`、`with_redis_storage`、`with_storage` 三种接法；经 `kxed::App` 启动时有 durable 订阅者就按 `tasks.storage.url` 打开存储，不会出现 |
| `.within(..)` 遇到 Redis 存储、显式内存模式或没有打开存储的 `TaskPlugin`（应用没有 Task 声明与 durable 订阅者、`tasks.storage.url` 又是缺省文件或内存 SQLite 时 `kxed::App` 不打开存储） | `EmitError::TransactionUnsupported`，与有没有 durable 订阅者无关；这类存储不能加入调用方事务，SQL 存储不论自建还是经 `App::task_store` 注入都能加入 |
| 任一投递记录（含带 `.within` 时的 `after commit` 记录）超过 Task 输入上限 | `EmitError::Encode(Reject::TooLarge)`，413；在提交任何一条之前判定，所有订阅者都不接纳。记录是 CBOR 编码的 Event 名字、订阅者名字与 payload，上限取 `kxed::limits::MAX_TASK_INPUT_BYTES` 与 `tasks.ready.bytes` 中较小的一个，比 Event 帧的上限小 |
| 事件或记录编码失败、Task 接纳失败 | `EmitError::Encode(Reject)`、`Submit(TaskSubmitError)` |
| 存储确认丢失 | `EmitError::Submit(Storage(CommitUnknown(task_id)))`，`Indeterminate`，504；记录可能已接纳。带同一 `.key(k)` 与同一事件重发不会重复投递，不带 key 重发会生成新事件，已接纳的订阅者再执行一次 |
| 已为部分订阅者接纳后，后续订阅者接纳失败 | `EmitError::PartiallyAdmitted { admitted, error }`，`Indeterminate`，504；已接纳的订阅者会执行。带同一 `.key(k)` 重发只补投其余订阅者，不带 key 重发会重复执行已接纳的订阅者 |

至少一次执行要求 durable 订阅者幂等。订阅者首参写 `ctx: &TaskCtx` 时，`ctx.delivery_key()` 返回这条投递记录的幂等键（`IdempotencyKey`）：同一事件、同一订阅者的每次重试与带 key 的重发都相同，不同订阅者不同；键由 event_id 与订阅者名字派生，改订阅者名字会换一组键。订阅者用它对副作用做条件写去重，或作为下游服务的幂等键（例如邮件的 Message-ID）。

判定只有 `class()`（第 12.1 节），与 `CallRetry` 同一口径；区别是投递记录走幂等档，`Indeterminate` 也重试，因为 durable 订阅者本来就必须幂等。没有记录分类的 `AppErr` 5xx（`AppErr::internal`、`From<std::io::Error>`、`From<String>`）是 `Indeterminate`，`.map_err(AppErr::internal)?` 传出的 SMTP、HTTP 客户端超时会被重试。确定不可恢复的业务错误返回 4xx 或 `#[derive(CallFailure)]` 的 `Settled` 变体，服务端数据违反不变量时写 `AppErr::invariant`，记录直接进死信，不再重复副作用。

死信与 Task 失败记录里的投递错误 code：

| code | 分类 | 含义 |
|---|---|---|
| `event_durable_handler_not_registered` | `Indeterminate` | 本 binary 没有声明这个订阅者，退避重试，等另一个版本的进程接手 |
| `event_durable_event_mismatch` | `Indeterminate` | 订阅者改听了另一个 Event，处理同上 |
| `event_durable_failed` | `Indeterminate` | 订阅者返回了可能已执行的失败，退避重试 |
| `event_durable_rejected` | `Settled` | 订阅者解不开这条事件，直接进死信 |
| `event_durable_settled` | `Settled` | 订阅者返回了结局已定的失败，直接进死信 |
| `event_committed_not_executed` | `NotExecuted` | 带 `.within` 的发布提交后，缺省与 `every_process` 订阅者没有一方接纳，退避重试 |

每个投递错误都带 Event 名，订阅者的失败另带订阅者名，失败文本是订阅者错误的 `Display`；这三项各按字符边界截到 1024 字节后存进结果，投递记录的结果上限按截满的最坏情况取 4 KiB，所以错误文本再长也按上表的分类重试，不会因结果超限在第一次失败就进死信。`TaskService::dead_letters` 返回的每条死信带 `failure`（code 与文本），durable 投递的文本形如 `durable subscriber <订阅者> of <Event> failed: <原因>`。

投递记录的 `RetryPolicy` 是 `RetryPolicy::at_least_once()`。Normal Task 要同样结局时声明 `#[task(dead_letter, retry = "at_least_once")]`，两条路径用同一个预设，见第 1.1 节的事务邮件行。

投递记录只保存 Event 名字、订阅者名字与 payload，执行时按订阅者名字找回 handler。订阅者名字的缺省值、`name` 与 `aliases` 的写法、找回顺序与重名报错见第 7.12 节。`HandlerMissing` 与 `EventMismatch` 共用全进程每 10 秒一条的 warn：找不到订阅者时写出补 `aliases` 与 `requeue_dead` 的改法，订阅者改听了别的 Event 时写出记录与订阅者两边的 Event 名字。服务进程在 TaskPlugin 之后启动 RuntimeView 时，扫描至多 16 页 `kxed.event.durable` 死信与至多 512 条未结束的投递记录：死信的最后一次失败是 `HandlerMissing` 或 `EventMismatch`、在途记录指名的订阅者不在本 binary 或改听了另一个 Event，且此刻仍找不回订阅者的，两者合计按（订阅者, Event）分组各写一条 warn，并设置 `kxed_event_durable_handler_missing_records`；补了 `aliases` 后已能执行或 requeue 的不算，`.within` 写下的提交后派发记录不算。超过上限时 warn 带 `truncated = true`，其余仍由投递路径的 warn 暴露；Task 存储不支持按名字列举时只扫死信。命令进程不扫描。

成本按订阅者计：一次 `emit` 为每个 durable 订阅者各提交一条持久 Task，依次 await，延迟约为订阅者数乘单次存储提交；依次提交是为了让 `PartiallyAdmitted` 能准确列出已接纳的订阅者。`.within(..)` 的各条提交（每个 durable 订阅者一条，加一条 `after commit`）在调用方同一事务里，随事务一次落盘，缺省与 `every_process` 订阅者的执行因此多一次 Task 领取的延迟；事务内各后端的语句数见 [Task 存储的事务内接纳](../capabilities/task/STORAGE.md#事务内接纳)。这条路径没有性能面，吞吐与 p99 记为 UNKNOWN，见 [已知问题](KNOWN-ISSUES.md#durable-emit-latency)。

`EmitError` 实现到 `AppErr` 的转换。持久订阅的执行与恢复语义同第 7.7 节的持久 Task，Event 的历史与离线补收仍不做。`.within(..)` 的事务约定：

- 错误与回滚：`.within(..)` 的全部记录在同一事务里，后续订阅者失败时不报 `PartiallyAdmitted`，错误保留单条 `Submit` 的分类；调用方收到错误必须回滚事务（`?` 丢弃事务即回滚），这样分类为 `NotExecuted` 的错误才确实没有投递。
- 开事务：写 `.within(..)` 的业务事务用 `db.begin_write().await?` 开（`kxed::task::storage::BeginWrite`，prelude 已引入）：SQLite 上它以 IMMEDIATE 开始，其他数据库等同 `begin()`。SQLite 的 deferred 事务先读后写时，若 Task 存储在两者之间提交过，升级写锁会立即返回 BUSY，Task 存储得到 `Storage(Unavailable)`，503 `task_storage_unavailable`；`.within` 的接纳自己就先读库身份，所以 deferred 事务在 SQLite 上总有这个风险。
- 存储何时打开：任何链接 facade 的 binary 都带上 `kxed.event.durable` 这条 Task 声明；存在 durable 订阅者或其他 Task 声明，或显式写出的 `tasks.storage.url` 指向缺省文件与内存 SQLite 以外的 SQL 库时，默认 assembly 打开 Task 存储；没写 `tasks.storage.url` 而沿用的业务库（`database.url`）不因此打开，所以只用缺省订阅者的应用把 `tasks.storage.url` 指到业务库才能写 `.within(..)`。

每个 subscriber queue 同时受 256 items 和 1MiB payload budget 约束，全部 subscriber 共享 64MiB process payload budget。一次 emit 的 process permit 只随唯一 payload allocation 保留一次，所有 subscriber 通过 `Bytes` 和共享 lease 做 O(1) fan-out；每个 queue item 另持有自己的 subscriber permit，直到 handler 完成。subscriber registry 按 Event 名字分为 64 个 shard，发送前只取得不可变 `Arc` snapshot，实际 fan-out 不持 registry lock；一个大 Event fan-out 不阻塞无关的 Event。

任一 admission 满时只丢弃对应本地通知并增加 `kxed_event_drop_total{name}` 与固定 scope 的 `kxed_event_admission_reject_total`。两者都以 subscriber delivery 为单位：

| 拒绝 scope | 计数方式 |
|---|---|
| `process_bytes` | 在 fan-out 前整体拒绝一次 emit，按该 Event 的 subscriber 数计入 |
| `subscriber_bytes`、`subscriber_items` | 每个被拒 subscriber 计一 |

`kxed_event_drop_total` 另外计入已关闭 subscriber 与 drain 放弃的 delivery。`name` 标签取本机注册的 Event 名字，计数为 0 的行也输出；`kxed_event_in_flight_bytes` 报告共享 process budget 当前用量。

没有 durable 订阅者时，`emit` 的返回值按本机与对端的接纳结果决定，下表的 `Busy`、`PeerDead` 都以 `EmitError::Emit(..)` 返回：

| 条件 | `emit` 返回 | 指标 |
|---|---|---|
| 本机至少一个 subscriber 接纳，跨进程投递全部 `Busy`、对端断连或其他拒绝 | `Ok` | 对端级的失败与 topic 部分失败一样计入 `kxed_topic_partial_busy_total` |
| 本机 Fabric 在接纳检查之后、发送之前关闭 | 同上 | 这一竞态只计入 `kxed_fabric_tell_reject_total` |
| 本机没有接纳，没有任何对端接纳，有对端 `Busy` | `Busy` | 无 |
| 本机没有接纳，全部对端断连 | `PeerDead` | `kxed_fabric_tell_reject_total{reason="peer_dead"}`，不计 `kxed_fabric_tell_busy_total` |
| 本机有订阅者且全部拒收，没有对端（N=1 或对端都不接纳 Event）；或该事件没有 `every_process` 订阅者且本机全部拒收 | `Busy` | 本机拒收计入 `kxed_event_drop_total` 与 `kxed_event_admission_reject_total` |
| 本机没有订阅者，也没有对端 | `Ok` | 无 |

判定只看「有没有任何一方接纳」，与进程数无关：本机或任一对端接纳就是 `Ok`，有订阅者却没有一方接纳就是 `Busy`（`NotExecuted`，503 `busy`），所以 N=1 压测里看到的过载结局与多进程部署相同。本机没有接纳且至少有一个对端时，`emit` 返回各对端失败按优先级聚合的原因。这些错误都表示没有任何 subscriber 接纳，调用方据此退避重发不会让 handler 重复执行；必须执行的订阅声明为 `durable`。

Fabric 内部不再保留无调用方、无 cardinality 上限的 legacy dynamic topic subscriber registry；server Event 的本机 fan-out 只由 EventPlugin 拥有。

宏生成的 bridge 用结构化内部 outcome 区分 handler 已执行和 payload decode reject。decode reject 不调用业务 handler，增加无 label 的 `kxed_event_decode_reject_total`，并写只含稳定分类与静态 Event 名字、不含 payload 的 warn，同一名字每 30 秒至多一条，其余计入下一条的 `suppressed`；同一 subscriber consumer 随后继续处理下一条 Event。handler panic 仍由独立 unwind boundary 隔离并增加 `kxed_event_panic_total`，不创建 per-event task、retry 或 payload copy。

跨进程 Event 帧带名字信封：固定 magic 前缀与 `Event::NAME`，payload 以 tail 形式附在头后；`otel` 构建下 Fabric 帧另带 25 字节 trace context，接收端在 `event.handle` span 里执行订阅者，与发出请求同一个 trace id。接收方零拷贝切片取回并完成校验，进入 subscriber queue 前再复制成独立分配，排队的 Event 不钉住 Fabric 读缓冲。接收侧按名字命中本机订阅，payload 的兼容按第 7.10 节的 serde 规则判断，解不开时按 decode reject 处理。

帧本身解不开或名字与 topic 不同名是坏帧，丢弃该帧、计入 `kxed_event_wire_reject_total` 并写 `category=decode` 的 warn；不向 Fabric 回错：Event 是 fire-and-forget，`emit` 侧没有应答通道能承接拒绝，因此坏帧不会触发 Fabric 的 route 拒绝 warn，也不计入表示容量淘汰的 `kxed_fabric_inbound_drop_total`。坏帧的 warn 按名字与拒绝类别分别限频：每 30 秒至多一条，其余只计数，下一条 warn 的 `suppressed` 带出被压下的条数；本机未注册的名字共用一组限频窗口。

本机 fanout 不经信封：`emit` 在编码 payload 后直接把原始 `Bytes` 交给本进程的 subscriber。信封只加在交给 Fabric 的那一份字节上。因为信封占用同一个 65536 bytes 帧预算，单个 Event 的有效 payload 上限是 `MAX_PAYLOAD` 减去 8 字节信封头再减去名字的字节数，超过时 `emit` 在本机 fanout 之前就返回 `TooLarge`。

`emit` 在本机 fanout 前完成实际跨进程 frame 编码与总长度检查。空 payload 也必须经过该检查，不能因 body budget 饱和减法得到 0，就让过长名字的信封绕过拒绝。实际 frame 超限返回 `TooLarge`，不产生本机 delivery；可编码的完整 65536-byte frame 保持可用。

payload 的有界编码区分容量耗尽和无法编码：只有输出超过 buffer 预算返回 `Reject::TooLarge`，业务 serializer 主动报错时返回 `Reject::Encode`，并写一条带 Event 名字与 `category=codec` 的 warn；WebSocket JSON 编码失败同样返回 `Reject::Encode`。server Event、客户端 Event body、带前缀编码和 UDP typed reply 使用相同分类。编码失败在投递前返回，不写入 subscriber 或连接 queue，不移除有效连接归属。HTTP handler 里以 `?` 传出时为 500。

`Event::NAME` 取自 `#[event(name = "..")]`，缺省为类型名；它同时是跨进程声明名、`#[on]` 订阅与客户端 codec 的选择键，以及 WebSocket JSON envelope 的 `kind`。`EventPlugin` 在 build 期检查整个 binary 的全部 Event 注册，两个 Event 的名字相同时拒绝启动，错误写出两处声明的路径，改法是给其中一个写 `#[event(name = "..")]`，见第 7.12 节。

`emit` 不向客户端连接写数据。客户端通知使用 `push` 或 `broadcast`。

`#[on(E, every_process)]` 订阅的 handler future 自身的 task-local scope 内禁止通过 `TaskService::submit` 或 `AppCtxTasks` 接纳 Task（包括 `schedule_cron`）；这些入口在该 scope 中同步返回 `TaskSubmitError::ForbiddenOrigin`（Cron 为 `CronScheduleError::ForbiddenOrigin`，code 都是 `task_origin_forbidden`，500、`Settled`），不编码 payload、不选择节点、不修改 queue。原因是 `every_process` 订阅在 N 个进程各执行一次，从里面提交会把一次 emit 放大成 N 条 Task。

同一 scope 内 facade 的 `ctx.emit(..)` 一律在首次 poll 时返回 `EmitError::Submit(ForbiddenOrigin)`（500 `task_origin_forbidden`），不编码、不接纳任何投递记录、不投递任何订阅者，与事件有没有 durable 订阅者、带不带 `.within` 无关：判定若取决于别的模块是否声明了 durable 订阅者，新增一个订阅者就会让这里在运行时从正常变成失败。缺省订阅只在 emit 所在进程执行一次，`#[on(E, durable)]` 本身就是一条持久 Task，两者不在这道闸门内，可以提交 Task、`schedule_cron` 和发布事件，例如 outbox 写法里的 durable 订阅者派生后续 Task。capability 层 `kxed_event::AppCtxEventFanout::emit_fanout` 触发的缺省订阅沿用发布方的来源，在 `every_process` 订阅里发出时同样在闸门内。

`every_process` 订阅内用 `tokio::spawn` 另起的 task 离开该 scope，框架不再拦截；需要从 Event 派生一次性全局 Task 时，去掉 `every_process` 或改用 `durable`，或由发出 Event 的业务路径直接 submit。

这道闸门只覆盖 Task 与 `emit`：`every_process` 订阅里调用 `ResidentRef::call`/`call_until`/`notify`、`AppCtxPush::push`/`broadcast` 或直接写库同样会被放大 N 次，框架不拦截，由业务保证幂等或改用缺省订阅、`durable`；`call_until`/`notify` 在 `every_process` 订阅（`ExecutionOrigin::EventHandler`）下会让 `kxed_resident_call_from_event_total` 加一，只用于让放大在指标上可见，不改变调用结果。

### 7.10 载荷编码与兼容

业务载荷用 CBOR（ciborium）编码：Task 的输入、结果、业务错误与 reducer 状态，Event payload（含 durable 投递记录与客户端 Event body），Resident 的消息、reply 与业务错误，`#[dispatch]` 的参数与应答。CBOR 按字段名编码，`#[serde(flatten)]`、`serde_json::Value` 这类依赖自描述格式的写法都能用。框架自己的信封、Fabric 控制帧与持久记录的外层结构仍用 postcard，形状由框架掌握。

上面列出的全部业务载荷（Task、Event 与 dispatch、Resident）里，内容为不定长字节串的大整数（CBOR tag 2/3）按解码失败处理，整份载荷拒绝：ciborium 把它读成 `ciborium::Value::Tag`，重编码成定长后再读却成了整数，最高位为 1 的 16 字节负数第二次还解不开，存储往返或转发一次值就变。kxed 的编码器只写定长形式，所以这条只拒绝外部写入的字节。

新旧进程能否互通只按 serde 规则判断，不需要声明版本号：

| 改动 | 结果 |
|---|---|
| 加字段，并给它 `#[serde(default)]` | 新旧进程互通：旧进程忽略不认识的字段，新进程读旧载荷时取缺省值 |
| 加字段，没有 `#[serde(default)]` | 新进程解不开旧进程写的载荷，按下表的解码失败处理 |
| 删字段 | 新进程忽略旧载荷里多出的字段；旧进程读新载荷时，被删的字段在旧代码里有 `#[serde(default)]` 才能解开 |
| 改字段类型、改字段名、给枚举加变体并被另一端收到 | 解码时明确失败，不会按位置错位解析 |

解码失败按 handler 有没有运行分类：

| 位置 | 结局 |
|---|---|
| Task 输入解不开（handler 没运行） | `NotExecuted`，按 `RetryPolicy` 重试；重试用尽仍解不开时结算为 `Failed(Codec)`，声明了死信的进死信 |
| Task 结果编码失败或解不开 | `Settled`，`TaskFailure::Codec` |
| durable 投递的 payload 解不开 | `Settled`，直接进死信（第 7.9 节） |
| 跨进程 Event 解不开 | 丢弃该 delivery，计入 `kxed_event_decode_reject_total` |
| dispatch 参数解不开 | 500 `dispatch_decode_failed`；应答解不开为 502 `dispatch_reply_undecodable` |
| Resident 消息或 reply 解不开 | `ResidentCallError::Codec`，见 [`RESIDENT.md`](RESIDENT.md) |

dispatch 参数与 Resident 消息解不开是例外：handler 没有运行，分类却是 `Settled`（500）。同一份载荷在同版本的进程上解码失败是确定性的；滚动升级期间 dispatch 按负载选路，重发可能落到已认识新形状的进程而成功，但多数仍会失败，修复要靠对端升级或调用方改正类型，所以不交给 `CallRetry` 自动重发，是否重发由调用方显式决定。Task 输入不同，持久记录会在之后的 attempt 由别的进程领取，滚动升级期间可能换到能解码的版本，因此按 `NotExecuted` 重试。

`#[task]`、`#[event]`、`#[resident]`、`#[dispatch]` 与 `#[handles]` 不接受 `version` 参数，写了编译失败并提示给新字段加 `#[serde(default)]`。

宏仍从声明处的 token 计算一个 `u64` 形状指纹，登记到 `kxed_core::wire_shapes()`，随 Fabric Hello 与对端交换。形状表只做诊断：形状不同的两端照常收发，不参与选路与拒收；两端都声明且形状不同的条目写一条 warn，存在不符项的 session 数是 gauge `kxed_fabric_wire_shape_mismatch_peers`，规则见 [`FABRIC-TRANSPORT.md`](FABRIC-TRANSPORT.md#wire-形状表)。Hello 版本本身不同时两端建不成 session，须整批替换。

代价：CBOR 带字段名，载荷比按位置编码大，编码与解码更耗 CPU；接近 64 KiB 单帧上限的载荷会更早得到 413，更大的数据写进对象存储或数据库，消息只传引用。

二进制字段写 `kxed::bytes::Bytes`（prelude 已导出 `Bytes`），或给 `Vec<u8>` 字段加 `#[serde(with = "serde_bytes")]`，两者都编码成 CBOR 字节串，体积与原始字节 1:1。serde 把普通 `Vec<u8>` 当成整数序列，CBOR 里大于等于 24 的字节各占 2 字节，载荷约翻倍，64 KiB 单帧能装的二进制约减半，每个字节也要单独编码一次；框架不能在 serde 之下改变 `Vec<u8>` 的编码，只能在字段类型上选择。

### 7.11 死信、优先级与队列分组

死信只用于持久存储上的 `#[task(dead_letter)]`。进入 `Dead` 的记录按 `tasks.dead_letter_retention`（默认 7d，1m..=365d）保留，运维入口在 `TaskService` 上：

| 方法 | 行为 |
|---|---|
| `dead_letters(DeadLetterQuery { name, after, limit })` | 按死信时刻分页，`name` 填声明名字，过滤某一类声明，返回 `DeadLetterPage`，合同见下文 |
| `requeue_dead(id)` | 原子地删除死信，以同一声明、输入、幂等键与优先级接纳新 `TaskId`；attempt 从 0 开始，不带原截止时刻；旧 id 读作不存在，幂等键改指新记录 |
| `requeue_dead_letters(query)` | 按与 `dead_letters` 相同的 `query` 读一页死信并逐条 `requeue_dead`，返回 `DeadLetterReplay { replayed, failed, next, interrupted }`，合同见下文 |
| `purge_dead(ids)` | 至多 256 个 id，超出返回 `TaskControlError::InvalidLimit`（400 `task_invalid_page`），让死信立即过期，由终态回收路径删除，返回处理条数 |

`requeue_dead` 与 `purge_dead` 和 `lookup_task` 一样收 `TaskId` 或它的文本（`&str`、`&String`，经 `IntoTaskId`），文本不合法返回 `TaskControlError::InvalidId`（400 `task_invalid_id`）；`purge_dead` 里任一文本不合法时整批不作用。内存模式下列表为空、清理返回 0。

`dead_letters(query)` 的合同：

- 页长：`limit` 取 1..=256（默认 64，`kxed::limits::MAX_DEAD_LETTER_PAGE`），越界返回 `TaskControlError::InvalidLimit`（400 `task_invalid_page`）。
- 一轮的范围：`after` 为 `None` 的第一页读一次存储时钟定下这一轮的边界，只取存储时钟记下的死信时刻不晚于读到的那一毫秒的记录，遇到第一条更晚的记录即结束；边界写进游标，后续页沿用，应用主机的时钟不参与。
- 游标：`DeadLetterPage.next` 是下一页游标 `DeadLetterCursor`，为 `None` 时这一轮已读完；游标的文本形式不透明，`Display`/`FromStr` 与 serde 都用它，解析失败为 `ParseDeadLetterCursorError`（400 `task_invalid_page`），经 `Query` 提取时为 400 `invalid_query`。
- 失败原因：每条 `DeadLetter` 带 `failure: Option<DeadLetterFailure>`。`code` 取业务错误的 `CallFailure::code`，没有业务错误时取 Task 结局的 code（如 `task_panic`、`task_lost`），`message` 是最后一次失败的文本（至多 1024 字节）；错误类型没有 `CallFailure` 时 `code` 是 Task 结局的 code，结果读不出来或声明不在本 binary 时为 `None`。
- 读取预算：每条死信的结果单独读一次，整页至多 16 个并发，SQL 存储上这些读取另受控制面闸门约束（至多连接池的一半）；整页共用一个 `control_timeout`，超过时未读完的条目 `failure` 为 `None`，重读该页即可。
- JSON 形状：`DeadLetterPage`、`DeadLetter`、`DeadLetterFailure`、`DeadLetterReplay` 与 `TaskBacklog` 实现 `Serialize`。`DeadLetterPage` 是 `{"letters", "next"}`，每条死信是 `{"id", "name", "failed_at_ms", "failure": {"code", "message"} 或 null}`，id 是 32 位十六进制文本，`failed_at_ms` 是 Unix 毫秒；`DeadLetterReplay` 是 `{"replayed": [{"id", "task_id"}], "failed": [{"id", "code", "message"}], "next", "interrupted": {"code", "message"} 或 null}`；`TaskBacklog` 按字段名输出。

`requeue_dead_letters(query)` 的合同：

- 结果：`replayed` 是 `(旧 id, 新 TaskId)`；`next` 为 `None` 时这一轮已处理完。
- 单条失败：记录本身解不开（`Storage(CorruptRecord)` 或 `Storage(InvalidRecord)`）的条目记进 `failed` 后继续，这些记录仍是死信；读页之后被别处重放或清理的条目跳过。
- 中途中断：其余错误（存储 `Unavailable`、`Overloaded`、`CommitUnknown`，`Timeout`，`Closed`）不属于单条记录。处理第一条时遇到，整次调用返回这个错误；处理过任何条目之后遇到，返回 `Ok`，`replayed` 与 `failed` 是已处理的部分，错误记进 `interrupted`，`next` 指向第一条没处理的死信，把它传给下一次的 `after` 续跑不会重复重放。列表读取失败返回错误，没有任何条目被重放。
- 预算：读完一页后重放部分以一个 `control_timeout` 为预算，用完时停在最后处理的条目，`next` 指向它。一次调用因此至多一次列表读取、`limit` 条重放和超出预算的那一条；第一页另加一次存储时钟读取与一轮边界一条所说的等待（以一个 `control_timeout` 为期限）。
- 一轮的边界：第一页定下边界之后、重放第一条之前，等存储时钟走过边界所在的毫秒，所以重放后再次失败的记录的死信时刻一定晚于边界，不算进这一轮，换下一轮（`after: None`）才会再次读到。存储时钟在 `control_timeout` 内没有走过这一毫秒时返回 `Timeout`。
- 内存模式返回空结果。

优先级是 `TaskPriority::{High, Normal, Low}`：声明处 `#[task(priority = "..")]` 给缺省值，`.priority(..)` 覆盖单次提交，不进入幂等指纹。Cron occurrence 只用声明的优先级。领取顺序见第 7.7 节。

队列分组由 `#[task(queue = "name")]` 声明，声明过的队列自动存在，不需要配置；最多 16 个队列（`MAX_TASK_QUEUES`），声明缺省落在 `default`（`DEFAULT_TASK_QUEUE`）。未单独配置的队列并发取 `tasks.queues.default_concurrency`，`default` 队列未配置时只受 `tasks.concurrency` 约束；`tasks.queues.<name>.{concurrency, consume}` 单独调整某个队列，配置了却没有任何声明的队列名启动失败，用来拦拼写错误，键与缺省值见 [配置参考](CONFIGURATION.md)。`tasks.routes.<task>` 按声明名把 Normal Task 改投到 `default` 或另一个声明过的队列，本节的队列规则都按改投后的队列计，合同见第 1.1 节能力边界表的「按配置改队列」。同队列的 Normal Task 在本进程（含入站远端执行）同时执行不超过 `concurrency` 个，名额用尽时其他队列照常执行。持久模式下每个消费的队列一条领取 lane；`consume = false` 的进程不从存储领取该队列，本机提交与入站远端执行仍受该队列的并发约束；亲和入站执行在队列名额满时按 `Busy` 拒绝。

运行期队列控制：`ctx.tasks()?` 返回的 `TaskService::pause_queue(name)`、`pause_queue_for(name, duration)`、`resume_queue(name)` 与 `set_queue_concurrency(name, Some(n) | None)` 写共享控制行，共用 Task 存储的每个进程按 `tasks.storage.poll_interval` 读回并应用，写入方立即生效。暂停的队列不再领取、不再开始执行，在执行的照常完成；带期限的暂停按存储时钟到期；并发覆盖是每个进程各自的上限，范围 1..=`tasks.concurrency`，运维命令 `task queue update <queue> --concurrency <n>` 与 `--reset-concurrency` 分别对应 `Some(n)` 与 `None`。`queue_states()` 返回每个队列的 `QueueState`。名字不属于任何声明或配置的队列时返回 `QueueControlError::UnknownQueue`，取值越界时返回 `InvalidConcurrency` 或 `InvalidDuration`，HTTP 均为 400 `task_invalid_queue_control`。显式内存模式的控制只在本进程生效。

按键互斥：`ctx.submit(t).exclusive(key)`、`.exclusive_or_skip(key)` 或 `.exclusive_or_queue(key)`，或在声明处写 `#[task(exclusive = "account:{account_id}")]` 生成 `TaskSpec::exclusive_key`（模板只引用 Task 自己的字段，`{{`、`}}` 是字面括号），再写 `exclusive_policy = "skip"` 设置 `TaskSpec::EXCLUSIVE_POLICY`；提交处 `.exclusive(key)` 只换键、处置沿用声明，`.exclusive_or_skip(key)` 换键并改为 `Skip`，`.exclusive_or_queue(key)` 换键并改为 `Queue`。同一 namespace 内同键的 Task 同一时刻至多一条持有租约在执行；处置为 `ExclusivePolicy::Queue` 的后来者等前一条结束，处置为 `Skip` 的后来者在轮到执行时以 `TaskStatus::Cancelled` 结束，handler 不运行。持有者崩溃后占用随租约到期让出。

互斥键是 1..=128 字节（`MAX_EXCLUSIVE_KEY_BYTES`）的可见 ASCII，不合规返回 `TaskOptionsError::InvalidExclusiveKey`（400 `task_invalid_exclusive_key`）；显式内存模式看不到其他进程在执行什么：声明了 `exclusive` 的 Task 在注册与 `config check` 预检时返回 `TaskRegisterError::ExclusiveRequiresDurable`，提交处的 `.exclusive(..)` 返回 `TaskOptionsError::ExclusiveNeedsStorage`（500 `task_internal`）。Cron occurrence 不带互斥键，键不进入幂等指纹。

唯一任务：在声明处写 `#[task(unique = "order:{order_id}")]` 生成 `TaskSpec::unique_key`，策略取 `unique_until`（`TaskSpec::UNIQUE_POLICY`，缺省 `UniquePolicy::UntilFinished`）；提交处 `ctx.submit(t).unique(key)` 只换键、策略沿用声明，`.unique_until_started(key)` 换键并改为 `UntilStarted`，`.unique_until_finished(key)` 换键并改为 `UntilFinished`。提交记录里的键与策略是 `Unique`（`key()`、`policy()`），与互斥键的 `Exclusive` 同形。同一 namespace 内同名 Task 同键已有记录处在挡住新提交的阶段时，这次提交不写入，`.await` 返回那一条的 `TaskHandle`；`UntilFinished` 挡到它进入终态，`UntilStarted` 只挡 `Scheduled` 与 `Queued`（含等待重试），它开始执行后可以再入队一条。判定看那一条此刻的状态，结算、取消与清理不需要另外解锁；并发的同键提交在存储里收敛到同一条，SQL 与唯一键行在同一个事务里写入，Redis/Valkey 在同一个接纳脚本里判定。

唯一键与幂等键 `.key(..)` 互不影响：幂等键认同一请求的重发，同键在保留期内一直返回第一次的记录；唯一键认同一件事，那一条结束后同键再提交会入队新的一条。键是 1..=256 字节（`MAX_UNIQUE_KEY_BYTES`），存储只保存它与 Task 名字派生的摘要，不合规返回 `TaskOptionsError::InvalidUniqueKey`（400 `task_invalid_unique_key`）；显式内存模式下声明了 `unique` 的 Task 在注册与 `config check` 预检时返回 `TaskRegisterError::UniqueRequiresDurable`，提交处的 `.unique(..)` 返回 `UniqueNeedsStorage`，同时写 `.cancellation(..)` 返回 `UniqueLinkedCancellation`（都是 500 `task_internal`），因为重复提交拿回的那一条不能被这个令牌取消。`.then` 的后继、失败钩子与 Cron occurrence 不带唯一键，键不进入幂等指纹。

时间窗限速与全局并发：`#[task(rate = "60/1m")]` 让共用 Task 存储的全部进程每个窗口合计至多开始执行 60 条，窗口从这一窗第一次开始执行时按存储时钟算起（固定窗口，相邻两窗的交界处至多连续开始两窗的条数）；`#[task(global_concurrency = 2)]` 让全部进程合计至多 2 条同时执行，名额随执行者的租约续期，持有者崩溃后随租约到期让出。两者可以同时写，只接受 Normal Task（Map 与 MapReduce 的 child 是 Normal Task，写在 child 上），对普通提交、Cron occurrence、后继与 child 都生效；别名记录与主名共用一份限额。超限的记录留在队列里保持 `Queued`，不领取、不计 attempt、不消耗重试次数，名额空出或下一窗口开始后按领取顺序继续；同一次领取里限额声明按各自余量单独领取，余量是领取前的读数，并发领取者抢先时交还多领的租约。需要持久存储，显式内存模式注册时返回 `TaskRegisterError::LimitRequiresDurable`，限额越界或写在 Map 与 MapReduce root 上返回 `InvalidLimit`；它们与本进程的 `tasks.concurrency`、队列并发同时生效，取最紧的一个。死信、失败钩子、限额、声明的唯一键与互斥键这五类需要持久存储的声明，没有存储的 `TaskPlugin` 在 build 与 `config check` 预检时按同一份声明给出同一个错误（`TaskSpec::storage_refusal`）。

失败留存预检：设了重试（`max_attempts > 1`）的 Normal Task，有持久存储却没写 `dead_letter` 时，或重试策略不是 `idempotent()` 档时，`config check` 与启动各写一条 warn 列出声明名；缺省值不变。

维护状态：`ctx.tasks()?.maintenance()` 与 `set_maintenance(Some(Maintenance::new().with_retry_after(..).with_message(..).with_bypass_secret(..)?) | None)` 读写共享控制行，类型在 `kxed::maintenance`，不影响 Task、Cron 与队列领取；没有打开 Task 存储时，`TaskPlugin::with_maintenance_storage(config)` 让维护状态读写这个 SQL 库的共享控制表 `kxed_task_control`（只建这张表、不建 Task 表、不领取 Task；默认 assembly 对沿用的业务库 `database.url` 打开它），没有业务库时读写工作目录下的 `kxed-maintenance` 文件（`TaskPlugin::with_local_maintenance`，默认 assembly 在 `tasks.storage.url` 不是内存 SQLite 时打开），只覆盖同一工作目录的进程，`TaskService::local_maintenance_file()` 返回这个文件，命令据此在多进程配置下拒绝执行，文件读写失败时返回 `MaintenanceError::File`，HTTP 为 503 `maintenance_unavailable`（`NotExecuted`），`MaintenanceError` 实现 `CallFailure`，存储与超时变体沿用 Task 控制面的 code 与分类。

HTTP 维护入口订阅 `TaskService::maintenance_updates()`：队列控制的刷新循环读控制行时一并发布维护快照，维护入口不再单独轮询。控制行只存放行 cookie 值的 blake3 hash，不存口令；口令不是 32 到 128 个 `A-Z`、`a-z`、`0-9`、`-`、`_` 字符时 `with_bypass_secret` 返回 `MaintenanceError::InvalidBypassSecret`，`Maintenance::generate_bypass_secret()` 给出 64 个十六进制字符的随机口令；放行入口按来源计错误口令，一个来源每个进程每分钟至多 10 次，超过后这个来源到这一分钟结束回 429 `rate_limited`；计数表每个进程每分钟至多记 1000 个来源，记满后没记下的来源同样回 429，已记下的来源照常比对口令；文案编码后超过控制行上限时 `set_maintenance` 返回 `MaintenanceError::MessageTooLarge`，HTTP 均为 400 `maintenance_invalid`。

### 7.12 跨进程名字与改名

跨进程投递与落库记录按声明的名字找 handler。所有声明都用同一个参数 `name`，缺省取类型名或函数名，不带 crate 前缀，也不带 module 路径：把声明搬到别的 module、拆出新 crate、在 `src/bin/*.rs` 与 lib 之间移动，名字都不变。

| 声明 | 参数 | 名字缺省 | `aliases` | 改名的后果 |
|---|---|---|---|---|
| `#[task]` | `name` | 类型名 | 有 | 旧名字下的未结束持久记录不再被认领 |
| `#[dispatch]` | `name` | 函数名 | 无 | 滚动升级期间新旧进程互相按名字不符拒绝，调用方得到 503 后回落或改投 |
| `#[event]` | `name` | 类型名 | 无 | 新旧进程互相丢弃这类 Event；WebSocket 客户端看到新的 `kind` |
| `#[on(E, durable)]` | `name` | 函数名 | 有 | 旧投递记录找不到订阅者，退避重试用尽后进死信 |
| `#[resident]` | `name` | 类型名 | 无 | 等于换一类实体，放置 key 与 wire 键随之改变 |
| `#[handles]` | `name` | 消息类型名的最后一段 | 无 | owner 不认识新名字的调用返回 `ResidentCallError::NotRegistered` |

名字为 1..=256 个可见 ASCII 字符，不含空白，编译期校验。wire 上 Task、Resident 消息与 dispatch 按名字派生的 64 位键（`kxed_core::key_of`）区分，全部 dispatch 函数共用一个 wire kind `DISPATCH_KIND`，帧头带 8 字节 little-endian 键。框架内部的声明用 `kxed.` 前缀（例如 durable 投递 Task `kxed.event.durable`），不会与应用的名字相撞。`#[task]`、`#[event]`、`#[on]`、`#[dispatch]`、`#[resident]`、`#[handles]` 的旧参数 `identity`、`namespace`、`message`、`version` 与 `kind` 编译失败，报错写出改法：前三个改写成 `name = ".."`，`version` 删掉并给新字段加 `#[serde(default)]`（第 7.10 节），`kind` 由名字派生。

同一 binary 内名字重复在启动前失败，报错写出两处声明的完整路径（`module_path::名字`）并给出改法：给其中一个写 `name = ".."`，Task 与 dispatch 的报错分别以 `Task name` 与 `dispatch name` 开头、以 `give one of them #[task(name = "..")]` 或 `#[dispatch(name = "..")]` 结尾。两个声明的名字不同但派生出同一个 64 位键时同样启动失败。不同 crate 里的同名类型因为缺省名字相同会撞名，这时按报错给其中一个写 `name`。

已上线的声明改类型名或函数名时按三步走：

1. 写 `name = "旧名字"` 固定原来的名字，或换新名字时把旧名字写进 `aliases = ["旧名字"]`（只有 `#[task]` 与 `#[on(E, durable)]` 有 `aliases`）。
2. 上线前用新旧两个 binary 各跑一次预检（[配置预检](CONFIGURATION.md#配置预检)），对比报告的 `name:` 段：每行是 `<kind> <名字> explicit|derived [aliases=..]`，kind 取 `task`、`dispatch`、`event`、`durable`、`resident`、`message`，消息行写成 `message <resident 名字>/<消息名字>`。消失或改名的 `task` 与 `durable` 行是旧持久记录会找不到 handler 的声明。
3. 上线后用 `TaskService::requeue_dead` 重放改名期间进了死信的记录。durable 订阅者漏写 `name` 或 `aliases` 时，新版本启动扫描对死信与在途记录按（订阅者, Event）分组写 warn（见第 7.9 节的持久订阅）。

`aliases` 让新声明认领旧名字下的记录。Task 的别名不能等于自己的名字，两个声明不能认领同一个别名，否则启动前报错；`TaskPlugin` 启动时普查到没有任何声明或别名认领的未结束记录时写 warn 并计入 `kxed_task_unregistered_name_records`（第 7.1 节）。durable 订阅者按以下顺序找回投递记录的 handler：先比订阅者名字，再比 `aliases`，最后比补写 `name` 之前的缺省名字（函数名），所以只给订阅者补上 `name`、函数名不变时不必写 `aliases`。订阅者名字与别名在整个 binary 内唯一，别名指向两个订阅者时启动失败；缺省名字不参与这项校验，两个同名函数都写了 `name` 时它归属不明、两边都不登记，旧记录要靠其中一个的 `aliases` 接回。

`ctx.identity()` 返回的 `Identity` 是认证身份，与声明的名字无关。

## 8. Presence、push 和 broadcast

Presence 是连接位置索引，不是用户数据库、鉴权系统或离线消息存储。在线查询（`is_online`、`online_count` 等）读本进程的表副本，一致性窗口见 [Presence README 的在线查询](../capabilities/presence/README.md#在线查询)。

`Uid` 是不透明 bytes，最大 65408 bytes。超限 bind 在修改本机连接表和发布 Presence 前返回 `Reject::TooLarge`，因此任何合法 Put、Evict 和权威快照都能放入 Fabric frame。

每个 Runtime 的 canonical Presence table 同时受 262144 条 route 和 64MiB uid 原始字节约束。新 route 在修改 route shard 或 owner index 前一次性取得两份 RAII permit，permit 随 route 持有到 Evict、成员死亡清理或 table drop；已有 uid 的 LWW 更新不重复计费。table 与 owner index 共用 uid 的一份独立副本，不引用调用方或来帧的缓冲，uid 预算对应实际保存的字节。任一预算不足返回 `Busy`，增加 `kxed_presence_admission_reject_total`，当前 `kxed_presence_uid_bytes` 作为 gauge 输出。

同一 uid 可以绑定在一个进程的多条 WebSocket/TCP/UDP 通道，本机 `ConnMap` 以 copy-on-write `Arc<[ConnEntry]>` 保留该 uid 的全部连接。

- 投递：热路径只 O(1) clone 不可变 snapshot 并在 shard lock 外校验和 enqueue；只有 bind、unbind 与单登录抢占重建该 uid 的有界列表。投递不摘除已进入 termination 的连接：该 uid 的连接全部处于 termination 窗口时 push 返回 `Closed`，route 与 canonical owner 保留到连接收尾的 unbind（见 5.2 节），只要还有一条连接接纳就按接纳结果返回。
- rebind：先接纳并提交新 uid，失败时旧 uid 保持可投递，成功后才移除旧 uid；同 uid 重复 bind 是 no-op。
- 广播失败：同步 bind/unbind 的结果表示本机 mutation 是否提交，提交后的 Put/Evict 广播失败不伪装成未绑定，而是记录稳定 warn，由下一个 reconcile tick 的权威快照修复。任一 live 对端没有入队即算该对端失败，即使其余对端已接纳，此时只有没入队的对端提前收到快照，其余对端仍按增量与 5 秒周期同步；全部对端都没入队或 publish 整体被拒时提升 recovery revision，向全部对端重发。

跨进程 Presence 对每个 uid 只保存一个 canonical owner：

```text
uid -> { canonical owner process, latest sequence }
canonical owner process -> all matching local connections or UDP mappings
```

`PresencePut { uid, node, seq }` 使用全局 LWW：sequence 更大者覆盖，sequence 相等时较小 `NodeId` 获胜。`PresenceEvict` 仅在 node 匹配 canonical owner 且 sequence 不小于当前值时删除，旧 owner 的晚到 Evict 不能删除新 owner。进程死亡也只删除仍由该进程持有的 canonical route。

sequence 是混合逻辑时钟，新 bind 抢占旧 canonical owner 只要求新节点已观测到当前 owner 的 route，不依赖跨主机时钟同步；时钟的位布局、吸收规则与上界见 [DESIGN 9.2](DESIGN.md#92-single-owner-lww-presence)。

| 条件 | 行为 | 指标 |
|---|---|---|
| 远端帧的 sequence 或 revision 领先接收端墙钟超过 24 小时 | 接收端在吸收之前以 `NoRoute` 拒绝该帧 | `kxed_presence_sequence_ahead_reject_total` |
| 远端 Put、Evict 或 Sync 帧解不开（截断、尾随字节、超长 uid） | 接收端以 `NoRoute` 拒绝该帧 | `kxed_presence_peer_decode_reject_total{operation}`，`operation` 为 `put`、`evict`、`sync` |
| 本机墙钟被拨快超过 24 小时又拨回，本机 sequence 超出自己墙钟允许的领先量 | 下一次 reconcile 把本机时钟与本机 route 重新编号到当前墙钟，清除快照退避并请求全量快照 | `kxed_presence_clock_rebase_total` |

拒绝领先帧使单个对端不能把集群时钟推到 u64 上限、让此后的 Put 与 Evict 都被按节点的 revision 闸门丢弃；墙钟仍领先其他进程超过 24 小时的进程，其 Presence 帧会一直被拒绝。墙钟拨回后超出领先量的 sequence 不可能被时钟正常的对端接纳，重新编号因此不需要等墙钟追平或重启进程。

单登录关闭（默认）时，抢占只改变 canonical route，不迁移或关闭旧进程的本机连接；单登录由旧连接所在进程执行，用配置键 `presence.single_connection`（默认 `false`）在全部进程统一打开：每个进程的 `PresencePlugin` 在 start 时按它开启，同一 uid 的新 bind 关闭其余连接，同一份配置保证各进程一致。被顶掉的 WebSocket 收到 close code 1008 `policy_violation`，与 `disconnect_user(.., PolicyViolation)` 相同：自动重连的客户端若把它当成普通断线，会反过来顶掉新连接。只用 `PresenceRuntime::set_single_connection` 在代码里打开而没有设这个键时，进程处于集群（启动时已在，或运行期被加入）会写一条 warn；部分进程生效的差异见 [`capabilities/presence/README.md`](../capabilities/presence/README.md)。

抢占者在线期间，旧连接收不到其他进程发来的推送。抢占者的连接全部离开或抢占者进程死亡、canonical route 被删除后，旧进程在下一次 reconcile（250ms 周期）为仍有活连接的 uid 重新发布本机 route，与 N=1 下同一 uid 只要还有连接就可达一致。

push 的入口是 `AppCtxPush::push(uid, event)`，在 `AppCtx`、`Ws`、`Tcp`、`Udp`、`ResidentCtx`、`TaskCtx`、`MapCtx` 与 `ReduceCtx` 上都可以直接调用。它是 async，返回 `Result<bool, PushError>`，入口相同、走同一 Presence 合同，不暴露 NodeId。用户离线是推送最常见的结局而不是故障，所以它是 `Ok(false)`，handler 里写 `ctx.push(..).await?` 不会因为对方离线让请求失败；需要把离线报给客户端的接口自己判断返回值：

| 结局 | 含义 | 调用方 |
|---|---|---|
| `Ok(true)` | 本机或某个候选 owner 的有界发送路径接纳了这一帧 | 不重发 |
| `Ok(false)` | 该 uid 此刻没有在线连接：全部候选都确认没有这个 uid，或单进程本机没有它的连接 | 通知类推送忽略；要求对方在线的接口自己返回错误，例如 404 |
| `PushError::Rejected(Reject)` | 确定没有送达；`Busy` 是候选容量满、断连或有成员却没有可投递候选，`TooLarge`、`Encode` 是帧本身的问题，`Closed` 是本机投递面已关闭 | 按 `Reject` 的分类处理，`Busy` 可以退避重发 |
| `PushError::Unconfirmed` | 收敛期等候选确认时超时或断连，帧可能已经送达 owner；code `push_unconfirmed`，HTTP 504，`FailureClass::Indeterminate` | 不能原样重发，否则用户可能收到两次 |
| `PushError::InvalidGuard` | uid 带 `:` 而 `:` 之前不合 guard 规则（`Uid::has_invalid_guard`），多半是 `Uid::of("Admin", id)` 这类写错的 guard 名；没有发出任何帧；code `push_invalid_guard`，HTTP 500，`FailureClass::Settled`；`disconnect_user` 对同样的 uid 返回它，`is_online` 按离线返回并写 warn | 改正 guard 名；`bind` 不做这项检查，应用自定的 uid 不写成「大写或保留名加 `:`」的形状；合规则但没有声明的 guard 名与 `tcp:alice` 这类裸 uid 无法区分，仍按离线返回 `Ok(false)` |

已知 route 时只向 canonical owner 投递一次，只入队、不等 ack，再由该 owner 写其全部匹配本机连接；本机 owner 直接调用 connection hook，远程 owner 写一条 session frame。已知 route 非空时不探测其他进程，结局按这一条 owner 路径：`NoRoute` 返回 `Ok(false)`，`TooLarge` 原样返回为 `Rejected`，Busy、session 级关闭与 PeerDead 都归为 `Rejected(Busy)`，本机投递面已关闭时为 `Rejected(Closed)`。

连接 bind 已完成但 Presence Put 尚未到达另一进程时，该进程的 route 可能暂时为空。此时 push 做一次收敛期扇出：尝试本机 connection hook，并向全部候选（至多 31 个远程进程）发送带 ack 的一帧，最多等 1 秒。已知 canonical owner 时绝不运行这条扇出。结局按下表收敛：

| 收敛结果 | `push` 返回 |
|---|---|
| 任一候选接纳 | `Ok(true)` |
| 全部候选回 `NoRoute`，或单进程没有候选 | `Ok(false)` |
| 有候选 Busy、Closed、PeerDead，acked 在途额度（16 帧）已满，或有成员却没有可投递候选，且没有成功 | `Rejected(Busy)` |
| 有超时或断连，且没有成功 | `Unconfirmed` |

同一 uid 每 1 秒窗口至多扇出 4 次，超出的推送被抑制；没有任何成员（N=1）时本机就是唯一候选，不计入窗口，本机没有该 uid 的连接时每次推送都返回 `Ok(false)`，不会转成 `Busy`。一次 acked 扇出的候选非空且全部回 `NoRoute` 时，按 uid 记录这次否定确认（表上限 4096 个 uid）；窗口内被抑制的推送有确认记录时返回 `Ok(false)`，没有时返回 `Rejected(Busy)`。本机 Presence 收到该 uid 的 Put 或快照合并时清除确认记录。远程接纳只表示该 peer 的有界发送路径接纳，非 owner peer 的拒绝由 `kxed_connection_push_reject_total` 观察。直接用 Fabric 的 crate 经 `FabricHandle::push_user` 得到对应的结局（`UserPushError`，离线仍是 `Rejected(NoRoute)`），见 [Fabric 传输](FABRIC-TRANSPORT.md)。

Put 和 Evict 是增量传播。新 peer、新 generation 或对该 peer 的明确发送失败触发权威快照，运行时另以 5 秒周期修复晚加入和丢帧；普通成功 mutation 不发送全量。接收端把每个 Put、Evict 和 Sync 的 claimed node、generation 与实际 Fabric Session peer identity 绑定，不能代报其它活节点。

单 owner snapshot 最多声明 `presence.max_owner_routes` 条 route（默认 8192，与默认的 4096 个 WS/TCP connection slot 加 4096 个 UDP binding 对应），它不随 `server.connections.max` 与 `server.udp.max_bindings` 变化；接收端用本进程的配置值校验，对超限 count 返回 `TooLarge`。发送端在 bind 时执行同一上限：本进程已持有这么多条 canonical route 时，新 uid 的 bind 返回 `Busy` 且不改变本机状态，已持有 uid 的重绑不受影响，快照 count 因此不会越界。两端配置不同时，配置较大的进程发出的快照会被配置较小的进程整份拒收，所以集群内必须使用同一个值。

快照使用 generation、revision 和 Begin/Entry/End 边界：

| 条件 | 行为 |
|---|---|
| Entry 容量失败 | 本轮无效 |
| exact route 完整应用 | End 获得 mailbox Ack |
| exact route 未完整应用 | End 返回 `NoRoute`，owner 不重试该帧，在下一个 reconcile tick 重发整份快照 |
| 对同一对端的快照连续失败 | 按对端指数退避：第一次失败仍在下一个 tick 重发，之后间隔为 250ms、750ms、1.75s、3.75s，封顶 5 秒全量周期 |
| 快照成功、对端换代或本机时钟重新编号 | 退避清零 |

表满或持续拒收的对端因此不会每 250ms 收一整份快照。

快照期间到达的更新 Put/Evict 不作废本轮快照：Entry 按 LWW 合并，快照 revision 之后的 Evict 挡住同一快照里晚到的旧 Entry，End 只清扫 sequence 不大于快照 revision 的缺失 route；发送端只向本轮期间漏投的 peer 重发。

增量广播漏投或被拒时，漏投对端数（被拒记 1）累计到 `kxed_presence_delivery_miss_total`，告警日志每 10 秒最多一条并带被压下的条数。不完整或过期的快照不能删除较新 route，旧 owner 的快照也不能覆盖更新的 canonical route。End 与 Empty 在 Ack 前只登记一次待清扫；该 owner 剩余 stale route 的实际删除由 Presence reconcile task 每 256 条一批推进，最长延迟一个 250ms tick，不在 Fabric session reader 内同步扫描全表。

`join(topic)` 只保存本机连接 membership。每条连接最多加入 256 个 topic，每个 Runtime 最多保留 `16 × server.connections.max` 个 connection-topic membership（默认 65536），全部 canonical topic key 合计最多 16MiB；重复 join 返回 Ok 且不重复占用额度。任一容量不足返回 Busy；leave 和 connection cleanup 精确归还额度。`kxed_topic_key_bytes` 输出当前 canonical key 原始字节，key 预算拒绝计入 `kxed_topic_admission_reject_total{scope="key_bytes"}`。

框架先完成重复检查、membership 和 key-byte admission，再分配或共享 `Arc<str>` 并写 registry。该 canonical allocation 同时支撑 TopicState 的共享 `TopicId(Bytes)`，snapshot 只 O(1) clone 它；已 join topic 的 warm broadcast 不再复制 topic bytes。没有本机 membership 的 remote-only broadcast 必须为 Fabric destination 做一次必要的 owned copy。key permit 随 topic state 持有到最后一个 membership leave，即使 Closed sink 已从发送 snapshot 清理也不提前释放。

每个 topic 的连接 map 是 copy-on-write `Arc<HashMap<...>>`，broadcast 只 O(1) clone snapshot，不预扫描或复制 sink map；实际 enqueue 发现 Closed 后才在独立清理步骤通过 `Arc::make_mut` 更新。join 和 leave 使用相同 mutation 路径。

`broadcast(topic, event)` 在本机 fan-out，并向每个活远程进程发送一帧，由目标进程对本机 topic 连接 fan-out。它与 `push`、`emit` 一样返回 future，`.await` 时才投递，不等远端确认，结果是 `Result<(), kxed::presence::BroadcastError>`，判定与 `emit` 相同，只看投递对象有没有被拒：topic 在本机没有连接、也没有活远程进程时没有投递对象，返回 `Ok`；有投递对象而且全部被拒时返回 `Rejected(reject)`，分类、code 与状态码同内层 `Reject`，所以 `Rejected` 不表示房间没人，判断有没有成员用 `topic_members` 或 `is_online`；本机任一连接或任一远程进程已接纳时返回 `Ok`，其余路径被拒（本机连接队列满、wire 无法表示、远程 session 队列满或断连）不回滚、不报错，在源进程增加一次 `kxed_topic_partial_busy_total`，并按全进程每 10 秒一条写 warn（带 topic、被拒原因的 code 与已接纳数）。所以 HTTP handler 对 `broadcast` 直接写 `.await?`，一条慢连接不会让发布方失败。

远程进程只要求有界发送路径接纳，它对本机连接的 fan-out 结果不回传源进程（见下文）。`broadcast` 一律使用 `KIND_BROADCAST_EVENT`；`KIND_BROADCAST` 只保留 facade 的 topic fan-out route，产品代码没有生产者。远程 AppMailbox 对这两个 kind 的 frame decode 和本机 fan-out 产生任意 Reject 时，都在该目标进程增加一次 `kxed_topic_partial_busy_total` 并写稳定 warn，不只统计 Busy。

push 返回 `Ok` 与 broadcast 成功表示源进程的有界发送路径以及本机连接 queue 已完成接纳，不表示远端 owner 的连接 queue 或客户端已读取数据。远端 owner 的连接 queue、decode 或 codec 拒绝分别增加 `kxed_connection_push_reject_total` 或 `kxed_topic_partial_busy_total`，日志只含 kind、Reject、category 和 status，不含 payload、uid 或 topic 内容。Fabric 对 `KIND_BROADCAST` 和 `KIND_BROADCAST_EVENT` 跳过本机 mailbox topic 回送，因此源进程显式执行的本机 fan-out 不会被同一路径重复计数。需要离线送达、设备清单或读取回执时，业务使用自己的持久模型。

混合 wire 的 `TooLarge` 按 sink 降级，不是全 uid 或全 topic 的原子失败。同一 uid 或同一 topic 里某条 WebSocket sink 的最终 JSON 超过 65536 bytes 时，只跳过这一条 sink 并计入 `kxed_connection_wire_drop_total` 或 `kxed_topic_wire_drop_total`；其余 sink、以及跨节点的 `tell_tagged` 扇出照常执行。调用方仍然收到该 wire 的 `TooLarge`，因为对被跳过的客户端而言这一帧确实没有送达。topic 广播按 sink 降级只限 `TooLarge`：发起进程本机有 WebSocket 成员时，JSON 编码失败在任何本机 sink 与跨节点 `tell_tagged` 之前整体返回 `Encode`。

`ctx.broadcast(topic, event)` 返回 `kxed::presence::Broadcast<E>`，实现 `IntoFuture`。`.except(ws.connection_id())` 只在发起广播的进程的本机 fan-out 里跳过这条连接，发往远程进程的帧不带它，也没有 wire 改动；发送者的连接总在发起进程上，所以效果是不发给发送者自己。

`ctx.disconnect_user(uid, CloseReason)` 是同步调用：先关闭本进程绑定到 `uid` 的全部连接，再经 Presence 控制 topic 向全部活远程进程发 `SyncFrame::Disconnect { uid, code }`，各进程只关闭自己持有的连接，不摘路由，route 由连接收尾的 unbind 清理。连接写给客户端的 close frame 带 `CloseReason` 的 code 与原因：`Unauthorized` 是 4001 `unauthorized`，`PolicyViolation` 是 1008 `policy_violation`。返回 `Result<usize, PushError>`，值是本进程关闭的条数；有活远程进程没有入队这一帧时返回 `Rejected(Busy)`，本进程的连接已经关闭，重试是幂等的；投递面已关闭与运维命令进程返回 `Rejected(Closed)`；uid 的 guard 段不合规则时返回 `InvalidGuard`，不关闭任何连接。`HELLO_VERSION` 13 及更早的进程解不开 `Disconnect` 变体，按 Sync 解码失败丢帧，Hello 握手不让两者同在一个集群。认证 plugin 在任一 guard 上撤销某 subject 的全部认证记录后经 `SharedConnectionControl` 以 `Uid::of(guard, subject)` 调用它，见 [AUTH 撤销与活动](AUTH.md#撤销与活动)。

push 与 broadcast 是无序、无 fence、无补偿的尽力投递。Resident 归属迁移期间旧 owner 的 `deactivate` 与新 owner 的 `activate` 可以各自 push，两批帧经不同 mesh session 到达持有连接的进程，顺序不确定。需要顺序或去重的业务必须在 payload 内自带单调序号，框架不提供。

成员跟踪的变更按每进程序号经 Presence 控制 topic 增量发给全部 live 成员；接收方发现序号缺口或每秒一次的摘要不一致时向发送方要整表快照，漏投在约 1 秒到数秒内修复。进程崩溃、被 membership 移出或换代后，其余进程在下一个 reconcile 周期（250ms）丢弃它名下的登记，只在那里有连接的 uid 各产生一次离开；离开延迟的上界是 membership 判死时间（由 `fabric.detector.phi_threshold` 与 `fabric.detector.gossip_interval` 决定）加 250ms。presence 帧只投给 WebSocket 连接；一次操作的变化在每个 topic 合成一帧 `presence_diff`（先 `leaves` 后 `joins`），由 Presence 的投递任务串行交出，订阅请求与对端帧接纳不替别人扇出；收不下 diff 的连接、合计超过 256KiB 的 diff 与投递积压超过 16384 条后被丢弃增量的 topic，都改发一帧 `presence_state` 纠正成员表，连接不关闭，等出站预算超过 `OUTBOUND_STALL_LIMIT`（120s）的连接才按慢读关闭，规则见 [channels 的 presence channel](../crates/kxed/src/protocol/ws/channels/README.md#presence-channel)。

## 9. Resident：有状态长期实体

Resident 是进程集合上的有状态长期实体：每个 `(NAME, ResidentId)` 在任意时刻至多在一个进程上处于激活状态，同一实体的 `handle` 严格串行。归属由放置视图上的 HRW 现算，不被复制、存储或 gossip；框架不搬运内存状态，新 owner 通过 `Resident::activate` 从业务存储重建，停用、迁移或抢占时业务在 `deactivate` 决定是否落盘。`N=1` 候选集恒为本机，`N>1` 同一套 API 在视图变化时把归属迁给新赢家。

业务实现 `Resident` trait 并用 `#[resident(..)]` 声明，参数都可省，`max_call`、`max_reply` 省略时取协议上限 `kxed::limits::MAX_RESIDENT_MESSAGE_BYTES`，声明只用来收紧，数值见 [`RESIDENT.md`](RESIDENT.md)。

`impl Resident` 块只写 `activate(ctx: &ResidentCtx)`、`tick(&mut self, ctx: &ResidentCtx)` 与 `deactivate(&mut self, reason: DeactivateReason, ctx: &ResidentCtx)`，`deactivate` 收到的 `ctx` 与本次激活同一份，落盘带同一个 `ctx.fence()`，每种消息写一个标了 `#[handles]` 的 `impl Handles<M> for T { type Reply = R; async fn handle(&mut self, m: M, ctx: &ResidentCtx) -> Result<R, E> }`，`Resident::Call`、`Reply` 与分派入口由宏生成。

`error` 省略时从 `activate` 的签名推断 `E`，规则与 `#[task]` 相同，见 [`RESIDENT.md` 第 2 节](RESIDENT.md#2-声明)。每种消息在 wire 上按消息名识别，消息名缺省取消息类型名的最后一段，可用 `#[handles(name = "..")]` 固定（第 7.12 节）；对端没有这个消息名时调用返回 `ResidentCallError::NotRegistered`。旧的 `messages`、`call`、`reply` 参数编译失败；`impl Handles<M>` 漏写 `#[handles]` 时编译失败，首个报错是 E0277 `` `impl Handles<M> for T` is missing `#[kxed::handles]` ``。

`ResidentRef::call(message)`、`call_until` 与 `notify` 按消息类型泛型，`call` 直接返回该消息的 reply，没有需要匹配的其他 reply 分支。`ResidentCtx` 与 `ResidentRef` 只暴露 `ResidentId`、`&str`、`u64`、`bool`、`Arc<T>` 与业务类型。

- 身份：`Resident::NAME` 是实体类别的唯一身份，取自 `#[resident(name = "..")]`，缺省为类型名，wire 键由它派生。`otel` 构建下 `call` 与 `notify` 的帧携带 25 字节 trace context，owner 在 `resident.handle` span 里执行。
- 空闲：`idle` 参数可以省略，省略时该声明改用进程级 `residents.idle_timeout`。
- `call` 与 `call_until`：`ResidentRef::call` 有截止时间并按 `residents.placement.max_redirects` 重定向，`call_until(message, deadline)` 的 `deadline` 是从调用时起算的相对时长（`Duration`），不是绝对时刻；`Timeout` 与 `Interrupted` 是终局，框架不重发；远端 owner 的实例、mailbox 或 id 字节预算耗尽时返回 `Busy` 而不是 `Unavailable`。
- `notify`：at-most-once，接收方视图切换时转发恰好一跳；它与 `call` 共用有界重试，只重试确定没投递出去的 `Unavailable` 与 `Busy`。

`Resident::TICK_INTERVAL` 非零时框架在 owner 进程上按该间隔调用 `Resident::tick(&mut self, &ctx)`，声明写法是 `#[resident(tick = "5s")]`，省略即不需要周期回调。tick 与 `handle` 在同一个 actor loop 里被同一个 `select!` 选中，任何时刻只有其中一个持有 `&mut self`，因此不需要业务再加锁。tick 不重置空闲计时：只有真正的调用才推进 `IDLE_TIMEOUT`，带 tick 的实体照样会被空闲回收，需要常驻的实体必须显式声明 `idle = "0s"`。tick 返回 `Err` 只让 `kxed_resident_tick_error_total` 加一并写 warn，不停用实体；tick 里 panic 被独立 unwind boundary 兜住，同样只计数。失去归属或进入 `deactivate` 后 tick 立刻不再触发。ticker 使用 `MissedTickBehavior::Delay`，进程被节流或被一次长调用卡住之后不补跑积压的 tick，恢复后从当前时刻重新起算一个间隔。

`ResidentRef::call` 与 `call_until` 在框架内部做有界重试。只有 `Unavailable` 与 `Busy` 会被重试，这两类都确定没有进过任何 owner 的 handler；`Timeout`、`Interrupted` 与 `ReplyUndeliverable`（handler 已执行但 reply 或业务错误无法交付）的 owner 可能已经执行，框架绝不重试，业务错误与其余终局错误也不重试。重试预算是 `residents.call_retry.*`：`attempts` 含首次尝试，退避从 `initial_backoff` 指数增长到 `max_backoff` 并带确定性半程抖动。全程受同一个调用 deadline 约束，次数没用完不代表还等得起，deadline 先到就立刻把上一次的错误返回给调用方。每次真正发生的重试让 `kxed_resident_call_retry_total` 加一，因此「本来就没事」与「靠重试才稳定」在指标上分得开。`ResidentCallError::Unavailable` 表示暂时没有可用的托管进程，框架已经替调用方重试过。

调用方用 `class()` 判断能否重发：

- `Unavailable`、`Busy`、`Superseded`、`Closed`、`NotRegistered` 是 `NotExecuted`，与转成 503 的集合一致，比框架自动重试的集合多出 `Superseded`（要由业务决定是否先重读状态）、`Closed`（本进程在停机）与 `NotRegistered`（滚动升级期 owner 还不认识这个类型或消息名，与 dispatch 的名字不符同为 503）。
- `Timeout`、`Interrupted`、`ReplyUndeliverable`、`Panic` 是 `Indeterminate`。
- `Business` 与 `Activate` 的 `class()` 与 `may_have_executed()` 取业务错误自己的 `CallFailure` 结论，与它经 `?` 透传的状态码同一结论，例如业务 503 为 `NotExecuted`，`CallRetry` 会重发（`Activate` 失败时由新的激活从存储重建）；handler 已提交副作用的业务错误不要用 503。

`ResidentCallError<E>` 因此在 `E: CallFailure` 时实现 `CallFailure`，`AppErr` 满足这一条件；分类方法只有这一份实现，业务错误类型没有实现 `CallFailure` 时先转成 `AppErr` 再判定。`InvalidId` 是 `Settled`，转成 400、code `resident_invalid_id`。`ResidentError` 的 `Closed`、`Unavailable`、`Busy` 是 `NotExecuted`，`NotRegistered`（本机未声明该类型，装配错误）是 `Settled`，转成 500、code `resident_not_declared`，与远端不认识时的 503 `resident_not_registered` 区分。

调用写成一行：`ctx.resident::<R>(id).call(message).await?`。`resident::<R>(impl Into<String>)`（`AppCtxResidents`）返回 `ResidentRef<R>`，取句柄本身不会失败：id 非法时调用返回 `ResidentCallError::InvalidId`，service 不在、已 drain 或关闭时调用返回 `Closed`。同一进程可以有多个 `ResidentService`，直接持有它的 Plugin 与测试写同名同参的 `service.resident::<R>(impl Into<String>)`（`ResidentId` 也可），非法 id 同样推迟到调用时返回 `InvalidId`。HTTP handler 里对调用结果直接用 `?`：`From<ResidentCallError<E: Into<AppErr>>>` 与 `From<ResidentError>` 把框架结局转成带 `resident_*` code 的 `AppErr`（503、504、502、413、400 或 500），业务错误按 `E` 自己的转换透传，完整对照表见 [`RESIDENT.md` 第 4 节](RESIDENT.md#4-调用语义)。`Business` 与 `Activate` 的 code 是 `resident_business` 与 `resident_activate_failed`。实体代码在 `ResidentCtx` 上读 state 与 config、发起出站调用，它不带请求身份（第 5.1 节）。

入站的远端 `call` 与 `notify` 在放置面尚未 primed 时同样等待重判，而不是立刻拒绝：本机还没算过第一次视图属于启动窗口，与「已知失去归属」不是一回事。`call` 的等待窗口取 `residents.placement.release_timeout`，它严格小于 `call_timeout`，因此等待不会把调用方的 ask 拖成语义更差的 `Timeout`；`notify` 在有界的后台任务里等待，不占用调用方，窗口取 `call_timeout`。等待后仍未就绪的 notify 计入独立的 `kxed_resident_notify_drop_total{reason="bootstrapping"}`，不与 `unavailable` 混在一起。

`ctx.fence()` 的高 32 位是本次激活时刻的 unix 秒，低 32 位是同一秒内的自增序列。跨节点单调由两条路径保证：走 release 握手时前任在应答里回报 fence 高水位，接管方吸收后再发放；跳过握手时由 takeover window 的 1 秒下限保证激活秒严格增大；单进程部署不等待，同一秒内崩溃重启后再次激活同一实体时写入可能被 CAS 短暂拒绝。前提是集群时钟偏斜小于一个 takeover window。

放置正确性依赖视图一致性 quorum：每个进程发布自己的 membership 投影指纹，只有与本机指纹一致的成员数达到 quorum 时视图才有效。quorum 有显式 `fabric.placement.quorum` 时取显式值，否则 seeds 为空取 1、seeds 非空取 `fabric.placement.expected_nodes / 2 + 1`，两项都缺时启动失败。

未达 quorum、候选集为空、活进程超过 32、或 quorum 持续不是活节点数的多数派，都使视图 degraded；degraded 进程拒绝新的激活与接管、不刷新租约，已激活实体不再接受调用但不被主动停用。进程租约 `residents.placement.lease_duration` 过期后所有调用返回 `Unavailable`，冻结进程因此在 TTL 内自然失去资格；租约失效后视图恢复时先把全部残留实体以 `Relocated` 停用再续约，失效期间在别处激活的实例不会与残留实例并存服务。

`Absent -> Activating` 只经过一个接管门控：除从未观察到远端成员的单进程部署，或视图稳定超过一个接管跨度（takeover window `max(lease_duration + claim_grace, 1s)` 与离开保持期中较大者，默认 7.5s；且 takeover window 不短于不握手下界 `PLACEMENT_PROBE_TTL + lease_renew_interval + 1s`，默认值下为 4.5s，默认 4s 窗口因此一律走握手）外，新 owner 必须先取得全部前任的 release 结论，并等启动满一个接管跨度且 `(视图 epoch, 租约代次)` 未变；稳定起点在每次租约失效后续约时重新起算。

承载 Resident 的进程对 `residents.hosting.enabled` 与 `tasks.execution.enabled` 的要求见 [推导默认值与键间约束](CONFIGURATION.md#推导默认值与键间约束)。发布 `resident_hosting` 的进程在接管门控第一次放行前 `/readyz` 返回 503（`resident takeover pending`，放行后锁存），在放置面连续 degraded 超过 30 秒后同样返回 503。

`residents.*`、`fabric.placement.expected_nodes` 与 `fabric.placement.quorum` 的完整配置表见 [配置参考](CONFIGURATION.md)；状态机、握手结局、容错边界、指标与容量见 [`RESIDENT.md`](RESIDENT.md)。

## 10. N=1、N>1 和进程能力

### 10.1 N=1

零配置时 Fabric 在 loopback 的内核分配端口上启动 gossip 和节点 TCP listener，实际端口写回 advertise，成员视图只有本进程，不建立 peer session，也不发送外部 gossip。HTTP、WebSocket、业务 TCP、业务 UDP、Task、Event、push 和 broadcast 仍使用完整同一套 API。本机 Task 仍在 admission 时执行一次 bounded encode，之后以同一 `Bytes` allocation 排队和执行；local adapter 只跳过 socket 与 Fabric frame。

默认协议地址：

| Config key | 默认值 |
|---|---|
| `server.http.bind` | `127.0.0.1:8080` |
| `server.websocket.bind` | 空，使用 HTTP upgrade |
| `server.tcp.bind` | `127.0.0.1:9443`，`server.tcp.listeners.<name>.bind` 的缺省 |
| `server.udp.bind` | `127.0.0.1:9444`，`server.udp.listeners.<name>.bind` 的缺省 |
| `fabric.cluster.bind` | 空：`fabric.seeds` 为空时取 `127.0.0.1:0`（内核分配端口，同机多个单进程应用互不冲突），`fabric.seeds` 非空时取 `127.0.0.1:7900` |
| `fabric.gossip.bind` | 空，取 cluster bind 的同一 IP、端口加 1；cluster 端口为 0 时也取 0 |

### 10.2 N>1

配置私网 bind、advertise 和 seeds 后，多进程通过成员网络互相发现。seed 只是加入入口，不是协调器或固定节点名单。

- 发布内容：每个活进程通过 chitchat gossip 发布内部 capability mask、Fabric 地址、Task admission gates、`resident_hosting`、放置视图指纹 `placement_view`、Task queue depth 和 `conn_count`，并与其他活进程维持最多一条双向 Fabric TCP session。
- 采样：queue depth 和 connection count 每 100ms 采样；它们只用于负载与观测，不触发 Cron owner 重算。采样直接借用 chitchat 已维护的有序 live-node watch snapshot，流式计算完整 logical node count，同时只保留最小 32 个 candidate；不会再构造随错误节点数增长的第二份 HashMap 或 Vec。
- 成员投影：随后一次构建有界 `MembershipProjection`，同时保存 remote peer map 和预排序的 Task execution/Cron scheduling eligible inline slice，并通过 `ArcSwap` 发布；mesh、路由和资格读取使用 lock-free snapshot guard。

显式内存模式的 Task 放置每次调用读取 members 快照，短暂持有 sessions 锁，扫描至多 31 个远端成员，从已连接、当前 generation、external accepting、work intake 打开且具备 Task execution 资格的进程中取 `(queue_depth, NodeId)`，连同本机 queue depth 组成固定容量的负载快照。选路取最小 queue depth，按 NodeId 稳定打破同深度平局。默认持久 Normal 由数据库租约分配，不经这条负载路由。快照不持有 Session；尚未建立 Session 的成员不会替代可立即执行的本机或其他远端。实际发送只短暂读取当前 session map，并由 Session 内的 admission gate 原子镜像及不可变 capability mask 防御成员变化。成员离开、换 generation 或关闭 external admission 时先关闭镜像再退休 Session，因此过期选择返回 `Busy` 或 `PeerDead`，不会向已退休 generation 新增入队。

发布的 Task queue depth 包含本机 ready、运行中的本机 Task，以及已取得 running 槽的入站远端执行；未到期的 scheduled Task 不计入。`kxed_task_running_items` 同时计入本机和远端执行，远端容量只在 handler 结束或取消完成后归还。

产品支持最多 32 个活进程，运维视角的说明与超限时的表现见 [扩容指南](SCALING.md#32-个活进程上限)。32 来自全网状 session 与放置 agreement 探针的 O(N²) 代价：N=64 时每 tick 要发 4032 条探针、每进程 63 条 TCP session，ask 槽位与固定数组也要成倍放大，并重跑性能门禁；N>32 没有验证证据。每次成员采样按 NodeId 选择全局一致的最小 32 个节点作为有界 allowed projection；其中的进程最多保存 31 个远端成员，projection 外的本机不保存远端路由。观测到的完整活节点数仍进入 metric 和容量判断。topic、Presence 和 Task 都只消费有界 projection，session 也不超过 31 条。晚加入、进程退出和同 `fabric.node_id` 新 generation 都通过成员视图收敛。

超过 32 个活进程只让放置面 fail-closed：`resident_hosts()` 返回 `over_limit` degraded，Resident 与显式内存 Cron 拒绝新的激活与接管并返回 `Unavailable`。持久 Cron 继续由共享存储协调。HTTP、WebSocket、业务 TCP、业务 UDP 与本机 Task 继续服务，`/readyz` 不因此返回 503。这些面不依赖候选集在进程间一致，把它们一起摘掉会让第 33 个进程上线即打掉整个执行面。可观测性由 `kxed_fabric_over_capacity` 承担：它在超限时为 1，并在进入该状态时写一条 error 日志。新 peer 建 session 时仍按 31 条远端上限拒绝，超限期间是新节点连不上，而不是已在线的节点被拖垮。

### 10.3 配置派生能力

框架从 typed config 派生内部 process capability mask，不解析节点职责枚举，也不公开对应 enum。三个独立开关的默认值都是 `true`：

| Config key | 业务 HTTP/WS/TCP/UDP | Task execution | Task scheduling |
|---|---:|---:|---:|
| `server.public.enabled` | 是 | 不影响 | 不影响 |
| `tasks.execution.enabled` | 不影响 | 是 | 不影响 |
| `tasks.scheduling.enabled` | 不影响 | 不影响 | 是 |

`residents.hosting.enabled`（默认 `true`）与这三个开关不是同级独立开关，它依赖 Task execution，约束见 [推导默认值与键间约束](CONFIGURATION.md#推导默认值与键间约束)。

三项全开就是普通 backend。execution 负责 Normal handler 与 Map child，scheduling 负责 Cron 扫描与 Map/MapReduce coordinator。持久 Normal 的 At/After 由 execution 实例按数据库到期时间领取；两项都关闭的实例仍可接纳持久任务和计划，记录等待合格实例处理。显式内存模式由 scheduling 维护 At/After timer，再将 Normal 工作路由到 execution 实例。

两项都关闭的进程仍保留 typed submission client、lookup、health、metrics 和接收侧拒绝。部署可以把相同 artifact 配置为 `public` 或 `background` preset，但这些名称不是 API、环境变量枚举、plugin identity 或 Fabric identity。公开连接关闭时，HTTP listener 仍挂载 health、readiness 和 metrics，业务 Router、WebSocket、TCP 和 UDP listener 不启动。

Task、result dispatch、未开始工作 handoff 和 Cron Seen 只允许发往具有相应 capability 的 Session。发送端在占用 peer credit、远端 mailbox、AckTable 或 AskTable 前完成同步 preflight；不合格目标返回 `Busy`。接收端保留 capability 防御检查，误到达的 Task frame 不进入 queue，并增加 `kxed_task_remote_reject_total{reason="busy"}`。

## 11. 统一 Config Repository

框架、官方 plugin 和业务 plugin 使用同一个不可变 `ConfigRepository`。每个 namespace 只有一个完整的 `ConfigSection` schema owner，统一提供默认值、类型解析与启动校验。handler 和 `Running` 读取同一份解析结果。

section 只有一种写法：`#[derive(Deserialize, ConfigSection)]`。namespace 缺省取类型名去掉 `Config` 后缀的 snake_case（`ChatConfig` 是 `chat`），字段写 `#[config(default = ..)]` 给缺省值（按字段类型在编译期检查），没写的字段为必填；结构体上可写 `#[config(namespace = "..", check = f, owners = [P], cluster_consistent = ["key"])]`，`f(&Self) -> Result<(), E>`（`E: Display`，如 `String` 或 `AppErr`）的错误文案经 `ConfigError::section(namespace, message)` 带上 namespace。只依赖 `kxed-core` 的 plugin 经 core 再导出用同一个 derive，写 `#[config(owners = [P])]` 标明由哪些 plugin 读取。handler 读取写 `ctx.config::<ChatConfig>()?`（第 5.1 节），`App::provide_with` 的闭包写 `config.config::<T>()?`。

编入 binary 的 section 都认领自己的 namespace。没有 `owner` 的应用 section 在预检与 `start` 里总是读取校验，缺必填项在任何 plugin 启动前失败，报错写出点分键与对应的环境变量名；plugin 的 section 没有配置值时只有默认值，缺省必填项留给 plugin 启动时判定；owner 都没注册的 plugin section 不做 schema 校验，配了值而应用没读过时报 `UnregisteredOwners`，见下表。

配置来源、优先级、全部键名、默认值与校验边界由 [配置参考](CONFIGURATION.md) 定义。配置不能改变 N=1 与 N>1 的业务 API。Task 数据源由使用者显式选择，不按进程数量切换。

配置错误一律在启动期 fail-closed，不静默退回默认值：

| 条件 | 结果 |
|---|---|
| 显式选择了 environment（builder、进程 `KXED_ENV` 或 `<root>/.env` 里的 `KXED_ENV`），config dir 存在，但 `environments/<env>` 与 `.env.<env>` 都不存在 | `ConfigError::MissingEnvironment` |
| `.env.<env>` 里出现 `KXED_ENV` 或 `KXED_CONFIG_DIR` | `ConfigError::EnvironmentSelector` |
| `credentials/<env>.toml.enc` 存在而 `KXED_CREDENTIALS_KEY` 没设或格式不对、密文被改、密钥不对、文件属于别的环境，或明文不是 TOML | `ConfigError::Credentials`，报错不带明文与密钥，见 [加密配置文件](CONFIGURATION.md#加密配置文件) |
| 任何 plugin 启动之前，仍有没有 schema owner 的顶层 namespace（`config.strict` 默认 `true`） | `ConfigError::UnclaimedNamespaces`，进程不启动任何 plugin；`config.strict = false` 时只写 target `kxed::config` 的 warn |
| 任何 plugin 启动之前，配了值的 section 归未注册的 plugin，应用也没声明自用，判定条件见 [section 的归属](CONFIGURATION.md#section-的归属) | `ConfigError::UnregisteredOwners`，预检与 start 同一判定，文案以 `config sections are read by plugins this App does not register: <namespace> (<plugin>)` 开头并给出改法；`config.strict = false` 时每段写一条 target `kxed::config` 的 warn，这段配置不生效也不校验 |
| `residents.*` 越界或跨字段矛盾 | 按 `residents.*` 公开键报错，见 [`RESIDENT.md` 第 8 节](RESIDENT.md#8-配置) |

`ConfigError` 是 `#[non_exhaustive]`。启动时 target `kxed::config` 写一条 info「configuration loaded」，列出 environment、来源、config dir、已读文件与被忽略的 dotenv 键名；同样的来源信息经 `ConfigRepository::sources() -> &ConfigSources`（含 `EnvironmentOrigin`）读取，只有来源，没有生效值。

## 12. 有界接纳和错误语义

kxed 不使用无界 queue 隐藏压力。Fabric 本机 mailbox 同时受 4096 条和 16MiB queued payload 约束；每个远端 session 的 application outbound 与 inbound 各自同时受 256 条和 8MiB 约束，其中最后 1 条信用只供 24 字节的放置探针，探针不计入 8MiB。连接队列、Task、Event、Ask、Ack、Reply 和 UDP handler 也都有固定 item 容量和 byte budget。跨进程 Event 的 payload 在进入 subscriber queue 前复制成独立分配，预算按实际保留字节计费；Reply 每个 slot 在 handler 运行前按最大 Reply 帧 67630 字节预留，每 session 256 个 slot。开发者可见 Reject：

| Reject | 含义 | `class()` | `code()` |
|---|---|---|---|
| `Busy` | 当前有界 queue、queued-byte budget、credit 或 fan-out 路径没有容量 | `NotExecuted` | `busy` |
| `Closed` | 本进程或 channel 正在关闭 | `NotExecuted` | `closed` |
| `PeerDead` | 目标 session 不存在或投递期间失效 | `NotExecuted` | `peer_dead` |
| `NoRoute` | uid route 不存在且收敛期全部候选确认没有它、资格进程或注册 kind 不存在；facade 的 `push` 把 uid 离线转成 `Ok(false)`，只有直接用 `FabricHandle::push_user` 时才看到 | `Settled` | `no_route` |
| `TooLarge` | Fabric payload 超过 65536 bytes、destination key 超过 65535 bytes、TCP/框架受控 WebSocket payload 超过 65536 bytes、UDP payload 超过 65507 bytes、未认证 UDP 来源的回复超过入站 3 倍，或 uid 超过 65408 bytes | `Settled` | `too_large` |
| `Encode` | 载荷在本机无法编码（非超限），是调用方类型或 serializer 的缺陷；只在本机产生，不上 wire | `Settled` | `encode_failed` |

每个变体都表示该路径的有界发送 queue 没有接纳这一帧、目标 handler 没有执行；broadcast 把它包在 `BroadcastError::Rejected` 里返回，部分投递返回 `Ok`（第 8 节）。`NotExecuted` 的三个变体与转成 503 的集合一致，原样重发可能成功。`Reject` 是 `#[non_exhaustive]`，实现 `Display`（英文句子，即第 5.1 节表中的 message）与 `std::error::Error`，可以用 `?` 传给 `Box<dyn Error>` 或 anyhow；`code()` 是写进 HTTP 错误响应 `error` 字段的稳定机器码。

面向应用的公开错误类型是 `#[non_exhaustive]`，跨 crate 的 `match` 必须带通配臂；`TaskOutcome` 的五个终态、Fabric SPI 的 wire 枚举与框架内部合同的错误不加属性。两份清单都只维护在 [`DESIGN.md` 第 3 节](DESIGN.md#3-facade-和-prelude)。

`AppErr` 跨进程传输（`#[dispatch]` 应答、Resident 业务错误载荷）时编码为 `(status u16, message String, code Option<String>, retry_after_secs Option<u32>, details Vec<(String, String)>, fields Vec<(String, String)>, failure Option<(FailureClass, bool)>)` 七元组，`failure` 是转换时记下的分类与 `may_have_executed`，反序列化拒绝非法 status、保留 detail 键与跟 status 矛盾的 `failure`。这个形状与旧形状不兼容，滚动升级须整批替换。

`emit` 和 `broadcast` 是有界试探，不等待远端业务 handler；`push` 在已知 route 时同样只入队，收敛期等候选确认最多 1 秒（第 8 节）。投递分为三层：

1. 同步拒绝：帧没有进入该路径的有界发送 queue。
2. 发送路径接纳：返回 Ok，但业务 handler 或客户端尚未确认执行或读取。
3. 业务执行完成：只有 result dispatch 等等待结果的 API 提供。

`PushError::Unconfirmed` 落在第 1 与第 2 层之间：候选没有在期限内确认，帧可能已经被接纳。它与 dispatch 的 `Timeout` 一样归 `Indeterminate`，调用方不能当作未执行原样重发。

Fabric 内部还提供 opt-in mailbox ack，用于明确需要 mailbox acceptance 的 fan-out 和验证。Task handoff 使用 acknowledged admission，并校验目标 accepted identity，不把 tell enqueue 当成接纳成功。ack 的含义：

- 发送时机：ack 只在 exact route 存在、receive-side item 与精确 byte admission 成功且 frame 进入有界 inbound queue 后发送，不等待普通 route consumer、Event subscriber、Task handler 或其它异步业务副作用。
- Presence control route：保留的 Presence control route 会在 admission 中完成身份、容量和 snapshot 状态接纳，queued handler 只消费已标记 frame；其它 route 的业务处理仍发生在 Ack 后。
- 拒绝：Busy、Closed、NoRoute 和 TooLarge 使用结构化 wire reject，分别还原为 `AckError` 或 `AskError`，不会伪装成成功 Ack 或 `AskError::Handler`；`tell_acked` 收到的 wire Busy 还原为 `AckError::PeerBusy`，与本机拒发的 `AckError::Busy` 区分；接收侧 admission 返回本机专用的 `PeerDead` 或 `Encode` 时按 Closed 上报。
- 不能证明的：超时或连接中断仍无法证明副作用没有发生。

Fabric reader 只在完整读取 length-prefix 和 frame body，并通过 codec 校验后才接纳 Envelope。EOF 留下半截 length-prefix、半截 frame 或收到非法 frame 时拆除该 session，该 Envelope 不送达；进程内 queue 的丢失单位也是一条完整 Envelope。这是帧中断边界，不改变发送路径 Ok、mailbox ack 或 crash durability 的含义。

count slot、credit 和 byte permit 必须在 enqueue 前一起保留，并由 queued entry 持有到 dequeue 或 drop；临时检查后立即释放不算有界接纳。每个 session 的发送 credit 始终在 0..=256。

| 条件 | 行为 | 指标 |
|---|---|---|
| 接收超额或溢出的 Credit control frame | 关闭 session | 无 |
| 信用暂时失同步使 256-entry inbound queue Full | reader 丢弃最旧的完整 Tell 或 Ask、归还它的 permit 和 credit，再接纳当前 frame，连接不断；被淘汰的 Ask 收到结构化 Busy，Tell 遵循 at-most-once | `kxed_fabric_inbound_drop_total` |
| 8MiB byte budget 不足 | 不淘汰旧 entry，而是拒绝当前 frame | 无 |
| session 关闭，对端先发 Departing 再断开 | queue 里剩余 Tell 照常路由 | 无 |
| session 关闭的其余情况 | queue 里剩余的 Tell 与全部 Ask 不再执行，不会无声消失 | `kxed_fabric_inbound_drop_total{reason="session_closed"}` |

Ack 只证明生成 Ack 时 entry 已进入 mailbox，不取消这个明确的异常溢出丢失边界。

Remote Ask 从 queue 取出后仍必须在等待全局 handler permit、执行 handler 和 Reply queue admission 的完整区间持有 inbound lease、byte permit 和 credit；credit 随 Reply 或 Reject 留到 writer 取走该帧，因此守信用的对端排队的 Reply 不超过 256 条。成功、reject、panic、close 或 owner drop 都只能释放一次。

跨节点 Tell、Ask 和 Reply 在进入 session writer 之前保留原 `Bytes` payload，不得为 wire encode 或每个 fan-out peer 深复制 payload。生产 wire item 最多由固定 header、destination、payload 三段组成，队列 budget 按三段完整长度计算；control frame 可以保持 contiguous。session writer 把一个批次拷贝进该 session 的连续缓冲，按 record 上限切开做 AES-256-GCM 加密后一次写出，空 payload 合法，写失败作为 session I/O failure 处理。禁止为单帧创建 task，或按 peer 构造 payload 副本。

Capability preflight 的 `Busy` 属于第一层同步拒绝。tell 和 tell_acked 走同一 `kxed_fabric_tell_busy_total{target="node"}` 与 reject 计数；ask 在创建 correlation slot 前返回 `AskError::Busy`，因此不会留下 ask 或 ack inflight。

Remote Ask 的 caller future 使用 RAII correlation owner。正常 Reply 只完成 slot，不发送 cancel；future Drop 或 deadline 通过原 Session 的高优先级 `CancelAsk` control frame请求取消。接收侧每 Session 最多跟踪 1024 个 remote Ask，不为每个 Ask spawn task；cancel-before-handler、等待全局 handler permit 和正在 poll handler 都通过同一 registry 实际 drop future 并释放 inbound lease。cancel queue 独立有界且不消耗 application credit，queue 满、unknown 或 late cancel 都只增加固定低基数 metric。Session 断开立即 drop 该 peer 的全部 inbound Ask。取消是协作停止和资源回收，不是业务事务回滚证明。

Fabric payload 上限为 65536 bytes，与 destination key 的 u16 长度上限独立。wire length 上限是固定 header、实际 destination key 和 65536-byte payload 之和；Node、User 与 Topic 都能携带完整 65536-byte payload。业务 TCP frame 和 typed Event 的 CBOR body 上限为 65536 bytes；跨节点客户端 Event 的 128-bit codec id 放在固定 Fabric header，不占 payload，因此 push 和 broadcast 仍可携带完整 65536-byte CBOR body。WebSocket 以最终 JSON text 的 65536-byte 上限为准，因此 escaping 后可能更早拒绝；UDP 是 65507 bytes。确定性的 TooLarge 在本机 Event handler 或任何连接 queue 接纳前返回。更大内容存入对象存储、数据库或文件服务，消息只携带引用、版本和校验值。

### 12.1 跨能力调用一览

全部出站调用都从上下文发起，第 5.1 节上下文表里的每个上下文都能直接调用。prelude 匿名引入下表的扩展 trait 与失败分类 trait `CallFailure`，分类枚举与重发工具在 `kxed::error::{FailureClass, CallRetry}`。只在多进程出现或变常见的结局集中列在 [扩容指南](SCALING.md#跨进程才出现的结局)。

| 入口 | 写法 | 错误类型 |
|---|---|---|
| `AppCtxTasks` | `submit(task)` 加 `.at`、`.after`、`.key`、`.retry`、`.within` 等链式方法后 `.await`；`lookup_task::<T>(id).await`；`schedule_cron(schedule, task).await`、`declare_cron(name, schedule, task).await`、`cron_schedules::<T>(after, limit).await`、`lookup_cron::<T>(id).await` | `TaskSubmitError`、`TaskLookupError`、`CronScheduleError`、`CronReadError`、`CronLookupError` |
| `TaskHandle`、`CronHandle` | `status()`、`output()`、`outcome()`、`cancel()`、`occurrences(cursor, limit)`，都是 `async`，写 `.await` | `TaskStatusError`、`TaskOutputError<E>`、`ResultReadError`、`TaskControlError`、`CronControlError`、`CronReadError` |
| `MapCtx` | `emit_child(key, child).await`、`emit_children(children).await`、`seal().await`；`ChildKey::new` | `MapEmitError`、`TaskKeyError` |
| `AppCtxEvent` | `emit(event)` 加可选 `.key(k)`、`.within(&txn)` 后 `.await`；durable 订阅者首参 `&TaskCtx` 上的 `delivery_key()` | `EmitError` |
| `AppCtxResidents` | `resident::<R>(id)` 取句柄不会失败，之后 `call(message).await`、`call_until(..).await`、`notify(message).await` | `ResidentCallError<E>` |
| `AppCtxPush` | `push(uid, event).await`、`broadcast(topic, event).await`、`subscribe_topic(topic)` | `PushError`、`BroadcastError`、`Reject` |
| `AppCtxPresence` | `is_online(uid)`、`is_online_local(uid)`（与 `push` 一样接受 `impl Into<Uid>`）、`online_count()`、`online_count_local()`、`topic_connection_count_local(topic)`、`topic_members(topic, limit).await`、`disconnect_user(uid, reason)`，语义见第 1.1 节的在线状态行与第 8 节 | 前五个无错误，runtime 停止后按无人在线返回，`is_online` 系列收到 guard 段不合规则的 uid 时按离线返回并写 warn；`topic_members` 返回 `TopicMembersError`；`disconnect_user` 返回 `PushError` |
| `#[dispatch]` 函数 | `f(&ctx, ..)` | 业务错误 `E`，框架错误 `DispatchError` 经 `From<DispatchError>` 转入 |

这些错误都实现 `CallFailure` 与到 `AppErr` 的转换，handler 里直接写 `?`；带业务错误参数的 `TaskOutputError<E>` 与 `ResidentCallError<E>` 要求 `E: Into<AppErr>`。`CallFailure` 要求实现 `code()` 与 `class()`：`code()` 是写进响应 `error` 字段的稳定机器码；`class()` 返回 `FailureClass`，序列化为 snake_case，是所有重试消费方（`CallRetry`、Task 重试、durable 投递、HTTP 与 gRPC 映射、Fly 的 `into_resource_error`）的唯一判定：

| `FailureClass` | 含义 | `can_retry(idempotent)` | HTTP 状态 | 例子 |
|---|---|---|---|---|
| `NotExecuted` | 确定没有执行，原样重发可能成功 | 总是 true | 503，响应层补 `Retry-After: 1` | `Reject::Busy`、`Closed`、`PeerDead`；`task_closed`、`task_no_executor`、`task_owner_unavailable`、`task_storage_unavailable`、`task_storage_busy`、`maintenance_unavailable`；`resident_unavailable`、`resident_busy`、`resident_superseded`、`resident_closed`；`dispatch_unavailable`、`dispatch_no_executor`；`database_unavailable`、`database_busy` |
| `Indeterminate` | 可能已经执行，结果未知 | 只在幂等时 true | 504、502 或 500，绝不是 503 | `task_commit_unknown`、`task_timeout`、`task_deadline_exceeded`、`task_lost`、`resident_timeout`、`resident_interrupted`、`resident_panic`、`dispatch_timeout`、`dispatch_interrupted`、`dispatch_panic`、`push_unconfirmed`、`database_connection_lost`、`database_failed`，以及没有记录分类的 `AppErr` 5xx（含 `AppErr::internal`） |
| `Settled` | 结局已定，重发得到同样结果 | 总是 false | 各错误的固定状态码 | `no_route`（404）、`too_large` 与 `task_too_large`（413）、`task_not_found`（404）、`task_result_expired`（410）、`task_idempotency_conflict` 与 `task_cancelled`（409）、`task_invalid_*` 与 `resident_invalid_id`（400）、`encode_failed`、`task_internal`、`task_origin_forbidden`、`task_transaction_unsupported`、`task_transaction_database_mismatch` 与 `database_backend_unsupported`（500） |

`may_have_executed()` 与 `#[derive(kxed::CallFailure)]` 的写法见第 7.8 节。没有记录分类的 `AppErr` 按 `FailureClass::of_status(status)` 分类（第 5.1 节）。`ResidentCallError` 的 `Business` 与 `Activate`、`TaskFailure` 与 `TaskOutputError` 中的业务错误都取业务错误自己的 `CallFailure` 分类，`?` 前后结论相同。HTTP 响应按各错误到 `AppErr` 的转换透传业务错误。

停机时各入口返回关闭错误：Task 在启动屏障前与 drain 后返回 `TaskSubmitError::Closed`；Event 在启动屏障前与 `EventPlugin` drain 后返回 `EmitError::Emit(Reject::Closed)`，`begin_shutdown` 到 drain 之间仍可 `emit`；Resident service drain 或关闭后调用返回 `ResidentCallError::Closed`。

## 13. 生命周期

`App::supervise()` 在启动之前注册 SIGINT 和 SIGTERM，启动完成后返回持有这组信号的 `Supervised`（可当作 `Running` 使用）；`App::run()` 等价于 `supervise()` 后立即 `Supervised::wait()`。

启动档命令的命令进程走同一套启动与停机：启动前注册信号，执行命令体，结束后完整停机；执行中收到 SIGINT 或 SIGTERM 时停机并以 130 退出，第二个信号同样立即结束进程。命令体 panic 由框架接住，停机后以 70 退出。

启动期收到信号时中止启动，已启动 plugin 走有界 drain/shutdown、kernel 停机后以回滚结果退出，`supervise()` 返回 `None`；启动已经失败、回滚进行中时收到信号不打断回滚，进程返回启动错误。`wait()` 等待停机信号或 `Running::terminal_failure()`，两者都执行完整停机。

终局失败包括任一 plugin 在 drain 之外的 `PluginHealth::fail`，以及 Fabric 自有 task 失败：service 在停机前退出（membership、mesh、accept 等循环结束）、任一 owned task 或 Session reader/writer/consumer panic、本机 Ask 执行器失败；Fabric 失败的来源记为 `fabric`。终局失败返回 `plugin failed terminally: ...` 错误，进程以非零状态退出，交给进程管理器重启。

信号触发的停机过程中再收到一次信号立即以退出码 1 结束进程，不再等下面的 deadline；终局失败触发的停机与 `Supervised::shutdown()` 都不是由信号发起，第一个信号只记录，第二个信号才强制退出。强制退出经 `std::process::exit`，与编排器在退出窗口到期后发送的 SIGKILL 一样不运行析构：非阻塞日志写入器（`run` 默认安装的写入器，见 [DESIGN 18.3](DESIGN.md#183-logging)）缓冲中尚未刷出的日志随进程丢失，包括 plugin 停机超时的 warn 与这条强制退出的 error。停机卡住时的判断因此不依赖停机期间的日志，以 Prometheus 已抓到的 `/metrics` 时序（HTTP drain 切片结束、listener 释放后不再可抓）与编排器记录的停机耗时（发出 SIGTERM 到进程退出）为准。

收到停机信号和停机完成（带耗时）各记一条 info 日志。`Running::shutdown()` 执行相同阶段，但不处理信号。PluginManager 的 drain 和 shutdown 共用一个 12 秒绝对 deadline；manager 完成 hook、async task cleanup 和 state 清理后，Fabric final shutdown 使用独立 3 秒 deadline。部署退出窗口与这些期限的余量按本列表之后的进程终止预算核对。已经开始的 `PluginTasks::spawn_blocking` closure 不受这两段 deadline 约束，因此 operation 自身的硬上限必须落在采用者的进程终止预算内；Tokio 阻塞线程池上的工作见本列表之后的说明。停机按以下阶段执行：

1. admission 立即关闭，`/readyz` 变为 503。本机经 gossip kv `work_intake=false` 退出 dispatch 与 Task 执行候选，对端随后不再向它选路，亲和 Task 按剔除它之后的 HRW 改投；Resident 放置候选不变。gossip 送达前的陈旧选路由接收侧兜底：新的远端 dispatch ask 与 Task 远端执行在 handler 前以 `Closed` 拒收，调用方把它当作未执行。dispatch 含首次投递最多走 3 个路由，仅对 Closed、PeerDead、NoRoute 这类确定未送达的结局改投剩余候选，没有候选时回落本机执行，Busy 与 Overloaded 只回落本机；Task 改投其他候选或回落本机执行。Fabric `accepting` 保持为真直到全部 plugin drain 结束。
2. 全部 plugin 按逆拓扑各跑一遍 `begin_drain`，只停止接纳新工作，不等待也不释放资源。`ResidentPlugin` 在这一步拒绝新的冷激活与接管，保留 `resident_hosting`，已激活实体继续接受调用；`resident_hosting` 到 Resident 自己的 `drain` 才撤销。这一轮全部返回之后才执行第一个 `drain`。
3. terminal Transport 的 drain 开始时取消 `HttpDrainSignal`，公网 HTTP 连接同时收口：HTTP/2 发 GOAWAY，HTTP/1 不再 keep-alive。Transport 从总窗口切出一段 HTTP drain 切片（总窗口的 10%，至少 100 ms，不超过剩余时间），先在切片内等在途 HTTP 请求结束，再停止 HTTP/WS/TCP/UDP accept。`kxed::http::sse` 在 drain 开始时发 `kxed.drain` 帧后主动结束，不记退出错误；到 `http_window` 减去 min(切片/4, 250ms) 时仍在进行的流式 gRPC 以 `grpc-status: 1`（CANCELLED）结束，计入 `kxed_http_grpc_stream_drain_cancel_total`，同样不记退出错误。已建 HTTP 连接的 graceful 等待止于这段切片，到期即取消连接；只有不响应 `HttpDrainSignal` 的自定义长响应会走到这一步，并记为退出错误，不结束的响应因此不能占用后续 Task 与 Resident drain 的预算。

   随后以 per-connection termination signal 关闭 WS/TCP handler admission，并等待已接纳 outbound、物理 close/shutdown 和一次性 Presence/topic cleanup。每条 WS/TCP 的普通 drain 最多 1 秒，Runtime shutdown 则取该 deadline 与全局绝对 deadline 中的更早者；期间连接仍占 registry、指标和 slot。UDP 先在同一段 Transport 切片内等待已接纳 handler，使其仍能 reply；切片到期即丢弃未完成的 handler 并记为退出错误，再关闭 outbound sender 并排空 writer。其余步骤共用同一个绝对 deadline，超时由 owned task abort 收口。
4. facade assembly 的 Task completion barrier 关闭 external root admission 和 Cron occurrence admission，不再接纳新的 Normal、Map 或 MapReduce root。持久 dispatcher 停止领取与扫描，等待已开始的存储操作。已经接纳的图可以在退出窗口内完成自己的 child、retry 和 settlement，不能借此创建新 root。显式内存 Cron 在 Mailbox 和 Fabric 仍 operational 时尝试交接 Seen window，持久 Cron 保留数据库游标。
5. Task 在同一个绝对 lifecycle deadline 内等待本机已接纳执行、coordinator 和 settlement。完成或期限到达后关闭 internal gate，取消并 join 本机 owned task，所有路径以 RAII 归还 item 与 byte permit。持久任务不因停机写成取消，未完成记录、未到期 timer 和图状态保留供恢复；显式内存模式将未完成图结算为取消，跳过未开始的 reduce 并丢弃晚到 result。
6. Mailbox 的 Task completion barrier 先等待工作完成，期限到达后取消并 join 剩余 handler；清理完成后才停止业务路由并在剩余窗口内等待已接纳的 tell 和 ask。Resident 的调用、通知与 release 不在停止之列，也不计入这段等待：已激活实体继续服务远端调用，直到 Resident drain 撤销归属并排空在途调用。drain 超时保留为退出错误，不能跳过清理。custom plugin 的 managed service 在 Task 清理之后才进入 drain。async service/work 在进入 dependency drain 前完成或 abort 后 join；blocking work 到期后取消排队项并停止观察已运行 closure。
7. 全部 plugin node 完成 drain 后按逆拓扑执行 shutdown；Presence、Event 和 custom state 只在其 dependent 的 async work 结束后释放。已运行 blocking closure 捕获的 owned value 可以保留到该 closure 自行返回，不能依赖这些 shutdown hook。
8. PluginManager 清空 per-App state 后，`FabricKernel` 最后关闭 Fabric session、等待中的 ask/ack、成员和全部 owned task；失败与 plugin cleanup error 一起汇总为 shutdown error。

上面的退出窗口和「第二个信号以退出码 1 结束」只覆盖 `App` 自身的停机，到 `run()` 返回为止。handler 交给 `tokio::task::spawn_blocking` 或 `tokio::fs` 的工作在 handler future 被丢弃后照常运行，框架的静态文件挂载（`static-files`）与证书热加载（`tls`）同样在这个线程池上读文件。SIGINT 与 SIGTERM 由 Tokio 的信号处理器接管、不恢复默认动作，runtime 析构若无限等待阻塞线程，再发信号也不能结束进程。`#[kxed::main]` 因此在 `run()` 返回后对自建的多线程 runtime 调用 `shutdown_timeout`，至多再等 2 秒就放弃阻塞线程、进程正常退出，所有应用写同一个入口。这段等待同样计入进程终止预算：12 秒 Plugin 生命周期、3 秒 Fabric 收尾与这 2 秒共 17 秒，20 秒部署窗口仍留 3 秒调度余量；部署文档与其他合同只链接这里，不另写这组数字。被放弃的阻塞工作可能停在任意位置，留下的半成品（临时文件等）由业务自己回收。

Presence 的 drain 与 shutdown 各取 `min(lifecycle 剩余预算, 1s)`：即使对端持续 Busy，Presence 也不能吃掉 12 秒全局退出预算。它在该窗口内流式发布本机 Evict，不按 uid 排序，也不缓存全部编码 payload；每 256 项检查 deadline 并让出 executor，随后以 AckBatch 确认最终 Empty snapshot。这样退出内存峰值只包含 canonical route 的 O(1) `Bytes` key snapshot 和单个编码 frame，不再额外复制全部 uid payload。Presence 的 Put/Evict/Sync 是集群状态同步而不是新工作：admission 已关闭或 Mailbox 已 drain 的进程仍在 reader 内同步应用它们，因此多个进程同时收到 SIGTERM 时，对端的最终 Empty snapshot 仍能取得 Ack，退出不会因为对端也在退出而报错。

standalone `PresenceRuntime::new` 的 shutdown 等待自有 reconcile task。调用方取消等待时，runtime 请求 abort 并保留 JoinHandle；后续 shutdown 必须等待实际析构，并发 shutdown 不得因另一个调用方持有 handle 而提前报告成功。显式退出窗口包含 shutdown 所有权和 lifecycle 锁的等待，超时返回 `PresenceShutdownError::Timeout`。超大窗口按 Tokio duration timer 的远期 deadline 执行清理，不在关闭前因时间加法 panic。managed runtime 的任务仍由其注册者等待，默认 assembly 使用 PluginManager 的 managed task ownership。

一个 `FabricHandle` 在生命周期内只承载一个 `PresenceRuntime`。本机 route 与对端记录的 Presence 状态都归属 Fabric 的 node 与 generation；关闭后的 runtime 仍对这一身份执行清理，析构与 abort 清空本机名下全部 route，失败后重试的 shutdown 向对端发送 Empty snapshot，同一身份上的后继 runtime 发布的路由会被前任删除。第二次构造先于 runtime 本身失败，返回 `PresenceStartError::FabricInUse`，不生成会在析构时清除本机路由的半成品；重建 Presence 必须连同 Fabric 一起重建。facade 每次启动都新建 Fabric，不受此限制。

最终 Empty snapshot 对各目标独立尝试，一个对端的永久拒绝不能取消其他对端仍在期限内的发送和 Busy 重试。全部目标共用原 deadline，尝试结束后再返回错误；单个错误保留原类型，多个错误使用 `PresenceShutdownError::Multiple`。Ack 只确认待清扫状态接纳，远端旧路由的删除仍遵守 Presence reconcile 的分批清扫合同。

`PeerDead` 与 `Interrupted` 不代表 membership 已判死，最终 Empty 在原 deadline 内按同一 generation/revision 重试。期限内未取得 Ack、对端仍是同一代成员且窗口里回过 `Busy` 或 `Overloaded` 时报告失败、不标记 drain 完成；整个窗口只有 `PeerDead`、`Interrupted`、`Timeout` 或 `Closed`（对端既没应答也没宣告离开，例如刚被 SIGKILL；本机 session 随它断开时也回 `Closed`）时放弃该目标并写 warn，drain 返回 `Ok` 但不标记完成（连接恢复后再次 drain 或 shutdown 仍补发），对端崩溃后立即停机的进程因此不以失败退出；重试的错误集合、退避、放弃条件和免重试的对端见 [kxed-presence](../capabilities/presence/README.md)。整批 SIGTERM 因此不会让每个进程各自撞满一遍重试预算。

显式 `Running::shutdown()`、`Supervised::wait()`、`Supervised::shutdown()` 和 `App::run()` 是可等待、可报告错误的完整退出合同。`Running` 在 Tokio runtime 内被 Drop 时会启动同一 async shutdown；cleanup future 被 cancel 或 runtime 正在销毁时转入逆拓扑同步 emergency stop。Tokio runtime 外 Drop 直接关闭 admission、abort async task、标记排队 blocking task 取消、关闭 Transport/Fabric 并释放 App state；已经运行的 blocking closure 仍自行完成。该路径无法等待 hook 或返回聚合错误。因此服务进程和测试不得用隐式 Drop 代替显式退出。

启动中任何配置、listener 或 route 错误都执行资源清理并释放单 App slot；回滚先停 Fabric kernel（发出 `Departing`、关闭监听）再释放 slot。`App::start()` 在独立 task 中执行，调用方取消等待时启动随之中止，已启动 plugin 同样走有界 drain/shutdown 而不是 emergency stop，收尾失败由启动 task 记 error 日志。EC2 systemd 和 Docker Compose 示例提供 20 秒进程终止窗口；Kubernetes 示例先执行 5 秒 `preStop` sleep 等 endpoint 摘除传播，再发送 SIGTERM，宽限期因此为 25 秒。部署层必须先从 readiness 流量池移除进程，再发送终止信号。

## 14. 可观测性

配置了 `server.management.bind` 的进程在分离的 management 监听上另提供只读 `GET /stat`，返回本进程的 JSON 快照：`process`（pid、版本、构建代次、运行秒数、环境、进程能力）、`http`（在途请求与按 1xx..5xx 的响应累计，与 `/metrics` 同一数据源）、`connections`、`presence`（本进程与集群在线数）、`resident`、`fabric`（集群 id 与存活成员数）、`task`（本进程队列深度）、`log` 与各 plugin 经 `StatSections` 登记的段落。`GET /stat?cluster=1` 由收到请求的节点经 Fabric 向每个存活成员收集快照（单成员 2 秒期限，drain 中的进程也回答），成员只以十六进制 id 出现；同一进程同时只执行一次收集，期间到达的 `?cluster=1` 请求返回 429。业务端口与没配 management 的进程没有这个路径；它不占业务请求名额，与 `/metrics` 共用 scrape 通道（上限 `HTTP_SCRAPE_CAPACITY`），通道占满时返回 503，不占用留给探针的名额。`stat --remote` 与 `stat --remote <a> --cluster` 读的就是它。

`/metrics` 始终输出核心 Prometheus series：

- Runtime：
  - 进程：`kxed_ready`、`kxed_build_info{kxed_version,app_version,hello_version,revision,panic_strategy}`（值恒为 1，`app_version` 来自 `App::version`，`revision` 来自编译期 `KXED_BUILD_REVISION`，缺省 `unknown`，`panic_strategy` 为 `abort` 或 `unwind`，就绪日志 `kxed ready` 带同名字段）、`kxed_handler_panic_total`、`kxed_handler_slow_polls_total{surface}`（单次 poll 超过 `server.slow_poll_threshold` 的次数）、`kxed_log_line_drop_total`（`kxed::logging` 安装的 stdout 写入器因缓冲写满丢弃的行数，应用自装 subscriber 时不导出）、`kxed_error_report_drop_total`（错误上报队列写满丢弃的事件数，没有注册 `ErrorReporter` 时不导出）、`kxed_dispatch_schema_mismatch_total{reason="decode|name|version"}`。
  - 长响应：`kxed_http_sse_drop_total`（`Sse::from_topic` 缓冲满丢弃的帧）、`kxed_http_grpc_stream_drain_cancel_total`（停机时以 CANCELLED 结束的流式 gRPC）。
  - 连接：`kxed_connection_registry_entries`、`kxed_connection_in_flight`、`kxed_connection_limit`、`kxed_connection_admission_reject_total{protocol,reason}`（reason 含 `busy` 与 `source_busy`）、`kxed_connection_read_timeout_total{protocol="tcp|websocket",reason="first_frame|read_idle"}`、`kxed_listener_error_total{protocol}`。
  - HTTP 请求：`kxed_http_request_in_flight`、`kxed_http_request_limit`、`kxed_http_request_admission_reject_total{reason}`、`kxed_http_responses_total{class}`、`kxed_http_handler_timeout_total`、`kxed_http_request_abandon_total{reason}`。
  - HTTP 耗时：`kxed_http_request_duration_seconds{method,route,class}`（histogram，桶 0.005..60 秒；route 取 `MatchedPath` 模板，未匹配为 `unmatched`，超过 1024 个 (method, route) 之后归入 `overflow`；计时从准入到 handler 返回响应头）。
  - HTTP operation：`kxed_http_operation_in_flight`、`kxed_http_operation_limit`、`kxed_http_operation_admission_reject_total{reason}`。
- Task：
  - 队列与容量：`kxed_task_ready_items`、`kxed_task_ready_bytes`、`kxed_task_scheduled_items`、`kxed_task_scheduled_bytes`、`kxed_task_running_items`、`kxed_task_roots`、`kxed_task_children`、`kxed_task_results_items`、`kxed_task_results_bytes`、`kxed_task_result_reserved_bytes`。
  - 执行与结果：`kxed_task_start_total{mode,trigger}`、`kxed_task_terminal_total{mode,state}`、`kxed_task_reject_total{scope,reason}`、`kxed_task_attempt_total{outcome}`、`kxed_task_panic_total{phase}`、`kxed_task_settlement_ignore_total{reason}`、`kxed_task_cancel_total{outcome}`、`kxed_task_result_read_total{outcome}`、`kxed_task_control_reject_total{reason}`、`kxed_task_duration_seconds{mode,state,name}`（histogram）、`kxed_task_queue_wait_seconds{queue,name}`（histogram）、`kxed_task_unexplained_records_total{outcome="held|settled|foreign_format"}`。
  - 路由与跨进程：`kxed_task_route_total{scope}`、`kxed_task_remote_execute_total{outcome}`、`kxed_task_remote_reject_total{reason}`、`kxed_task_handoff_total{outcome}`。
  - 存储：`kxed_task_storage_error_total{operation}`、`kxed_task_storage_operation_total{operation}`、`kxed_task_storage_operation_seconds_total{operation}`、`kxed_task_storage_degraded`、`kxed_task_storage_clock_jump_total{direction="forward|backward"}`、`kxed_task_storage_clock_offset_seconds`、`kxed_task_unregistered_name_records`（启动普查时没有声明或别名认领的未结束记录数）。
  - Cron：`kxed_task_cron_schedules`、`kxed_task_cron_occurrences`、`kxed_task_cron_occurrence_total{outcome}`、`kxed_task_cron_migration_total`、`kxed_task_cron_cancel_total{outcome}`、`kxed_task_cron_fence_total{outcome}`、`kxed_task_cron_tombstone_evict_total{state}`、`kxed_task_cron_corrupt_total`、`kxed_task_cron_reconcile_retire_total`（启动对账取消的 `App::cron` 计划）、`kxed_task_cron_reconcile_failure_total`（重试 3 次仍失败的对账轮次）、`kxed_task_cron_seen_transfer_total{outcome}`、`kxed_task_cron_placement_unavailable_total`。
  - 标签取值：`kxed_task_attempt_total` 的 outcome 含 `not_executed` 与 `indeterminate`，`timeout` 只表示本机 attempt 期限；`kxed_task_reject_total` 的 reason 含 `results_full` 与 `transaction`；`kxed_task_terminal_total` 与 `kxed_task_duration_seconds` 的 status 含 `dead`；存储三个 operation 计数的 operation 含 `health` 与 `dead_letter`。
- Fabric：
  - tell、ask 与 ack：tell ok/busy/reject、ask ok/timeout/in_flight、ack in_flight、`kxed_fabric_ask_table_full_total`、`kxed_fabric_ack_table_full_total`、`kxed_fabric_ask_peer_quota_full_total`、`kxed_fabric_ack_peer_quota_full_total`、`kxed_fabric_ask_reject_total{reason}`、`kxed_fabric_foreign_settle_total`。
  - session 与成员：session、live node、per-peer credit、`kxed_fabric_mesh_tick_stall_total`、`kxed_fabric_inbound_drop_total{reason}`、`kxed_fabric_user_convergence_suppression_total`、`kxed_fabric_user_convergence_acked_full_total`、`kxed_fabric_session_close_total{reason}`、`kxed_fabric_silent_session_reap_total`、`kxed_fabric_peak_live_nodes`、`kxed_fabric_over_capacity`。
  - 握手与鉴权：`kxed_fabric_handshake_reject_total`、`kxed_fabric_auth_reject_total`、`kxed_fabric_gossip_auth_reject_total`、`kxed_fabric_accept_error_total`、`kxed_fabric_accept_handshake_failure_total`、`kxed_fabric_accept_peer_reject_total`、`kxed_fabric_hello_version_mismatch_total`、`kxed_fabric_wire_shape_mismatch_peers`（只做诊断，第 7.10 节）、`kxed_fabric_cluster_consistent_mismatch_total`（集群一致键摘要与对端不同，只计数不拒绝），以及 PSK 轮换用的 `kxed_fabric_psk_accept_total{key="primary|accept"}`（入站握手认证通过）、`kxed_fabric_gossip_accept_total{key}`（本集群 gossip datagram 认证通过）与 gauge `kxed_fabric_psk_accept_configured`。
  - 放置成员：`kxed_fabric_placement_quorum_undersized`、`kxed_fabric_placement_silent_peers`、`kxed_fabric_placement_excluded_peers`、`kxed_fabric_seed_resolve_failure_total`（hostname seed 解析失败或 5 秒超时）。
  - `kxed_fabric_peak_live_nodes` 在对端优雅退出（Departing）时下降，crash 缩容后由 `Running::reset_fabric_peak_live_nodes()` 复位。
- Presence：uid 数、远端 connection push reject、`kxed_connection_wire_drop_total`，以及快照同步的 `kxed_presence_sync_failure_total{reason}`、`kxed_presence_sync_complete_total`、`kxed_presence_sync_failing_peers`、`kxed_presence_resync_request_total`、`kxed_presence_delivery_miss_total`、`kxed_presence_peer_decode_reject_total{operation}`、`kxed_presence_sequence_ahead_reject_total` 和 `kxed_presence_clock_rebase_total`。
- Resident 与放置：
  - 实体与邮箱：`kxed_resident_instances`、`kxed_resident_instance_limit`、`kxed_resident_mailbox_depth`、`kxed_resident_mailbox_bytes`、`kxed_resident_mailbox_reject_total{reason}`、`kxed_resident_mailbox_drop_total`。
  - 激活与停用：`kxed_resident_activate_total{outcome}`、`kxed_resident_activate_reject_total{reason}`、`kxed_resident_activate_in_flight`、`kxed_resident_activate_seconds_total`、`kxed_resident_deactivate_total{reason}`、`kxed_resident_deactivate_force_total`、`kxed_resident_deactivate_panic_total`、`kxed_resident_deactivate_in_flight`、`kxed_resident_deactivate_seconds_total`、`kxed_resident_supersede_total`。
  - 调用：`kxed_resident_call_total{outcome}`、`kxed_resident_handle_total{source,outcome}`、`kxed_resident_handle_in_flight{source}`、`kxed_resident_handle_seconds_total{source}`、`kxed_resident_call_from_event_total`、`kxed_resident_notify_forward_total`、`kxed_resident_notify_drop_total{reason}`、`kxed_resident_redirect_total`、`kxed_resident_release_total{outcome}`、`kxed_resident_call_retry_total`、`kxed_resident_call_abandon_total`。
  - tick：`kxed_resident_tick_total`、`kxed_resident_tick_error_total`、`kxed_resident_tick_in_flight`、`kxed_resident_tick_seconds_total`。
  - 放置视图：`kxed_placement_epoch`、`kxed_placement_candidates`、`kxed_placement_degraded`、`kxed_placement_degraded_reason{reason}`、`kxed_placement_quorum_agreeing_members`、`kxed_placement_quorum_size`、`kxed_placement_primed`、`kxed_placement_unstable_identity`、`kxed_placement_readiness`。
  - 租约与接管：`kxed_placement_lease_expire_total`、`kxed_placement_lease_teardown_total`、`kxed_placement_left_at_evict_total`、`kxed_placement_fence_skew_total`、`kxed_placement_fence_skew_max_seconds`、`kxed_placement_takeover_settled`、`kxed_placement_claim_total{outcome}`。
- Fan-out：Event drop、Event in_flight bytes、Event admission/decode reject、Event panic、`kxed_event_wire_reject_total`、`kxed_event_handler_total{name}`、`kxed_event_handler_seconds_total{name}`、`kxed_event_handler_in_flight{name}`（`#[on]` handler 不设执行时限，卡住只从在途数与耗时上可见）、`kxed_event_durable_skip_total{name}`（绕过 facade 的 `kxed_event::EventService::emit` 或 `kxed_event::AppCtxEventFanout::emit_fanout` 发布有 durable 订阅者的事件，经 facade 的 `ctx.emit` 不会出现）、`kxed_event_durable_handler_missing_records`（gauge：启动扫描时，`kxed.event.durable` 死信与在途记录里本 binary 找不回订阅者的条数）、UDP drop、UDP binding 数与 admission reject、topic membership、topic admission reject、topic partial busy 和 `kxed_topic_wire_drop_total`。
- Topic 的服务端订阅与出站过滤：`kxed_topic_subscription_drop_total`（`subscribe_topic` 的队列满时丢弃的消息）、`kxed_topic_outbound_filter_panic_total`（`Ws::filter_outbound` 回调 panic 而丢弃的帧）。
- Livecell（只在启用 `livecell` feature 时输出）：
  - 转发与扇出：`kxed_livecell_locate_total{outcome}`、`kxed_livecell_forward_total{operation,outcome}`、`kxed_livecell_forward_seconds_total{operation}`、`kxed_livecell_forward_owner_total{operation,outcome}`、`kxed_livecell_forward_owner_seconds_total{operation}`、`kxed_livecell_forward_in_flight_reject_total`、`kxed_livecell_forward_rate_reject_total`、`kxed_livecell_relay_total{target,outcome}`、`kxed_livecell_relay_asset_drop_total`、`kxed_livecell_push_drop_total{reason}`、`kxed_livecell_remount_total{outcome}`。
  - 页面与会话：`kxed_livecell_pages`、`kxed_livecell_sessions`、`kxed_livecell_replay_bytes{name}`、`kxed_livecell_mount_capacity_reject_total`、`kxed_livecell_retiring_components`、`kxed_livecell_command_busy_reject_total`、`kxed_livecell_session_push_lag_total`、`kxed_livecell_async_load_drop_total`。
  - 超时与释放：`kxed_livecell_command_timeout_total`、`kxed_livecell_command_lock_timeout_total`、`kxed_livecell_mount_timeout_total`、`kxed_livecell_navigation_unavailable_total`、`kxed_livecell_drop_timeout_total`、`kxed_livecell_retiring_overflow_total`。
  - 上传：`kxed_livecell_upload_in_flight_bytes`、`kxed_livecell_upload_budget_reject_total`、`kxed_livecell_upload_handler_total{outcome}`、`kxed_livecell_upload_handler_seconds_total`、`kxed_livecell_upload_store_degraded`、`kxed_livecell_upload_discard_total{outcome}`、`kxed_livecell_upload_cleanup_fallback_total`。
  - 分块流：`kxed_livecell_streams`、`kxed_livecell_stream_bytes_total`、`kxed_livecell_stream_reject_total`。
  - i18n：`kxed_livecell_i18n_miss_total{locale}`，文案回退到 key 本身时计数，回退到默认语言或 `en` 不计。
  - 三个 `*_seconds_total` 单位为秒（6 位小数）。
  - 接公开连接且 `livecell.forward.enabled` 不是 `false` 的进程（含 N=1 下的 `auto`）输出全部 forward family 与分块流的 `kxed_livecell_streams`、`kxed_livecell_stream_*`；`livecell.forward.enabled = false` 或不接公开连接的进程不输出这三个 family。
- 官方 HTTP plugin（分别在启用 `security`、任一 session feature、`auth` 与 `authz` feature 时输出，plugin 未注册也以零值或 `# TYPE` 行占位），标签取值见 [DESIGN 18.2](DESIGN.md#182-metrics)：
  - security：`kxed_security_reject_total{reason}`，reason 只有 `body_limit`、`rate_limit`、`forwarded_header`、`websocket_origin`、`csrf`、`rate_backend`、`host` 七个；`kxed_security_forwarded_header_ignore_total` 统计按连接对端计 key 却带转发头的请求：`trusted_proxy.policy` 为 `unset` 或 `peer`，或连接对端不在非空的 `trusted_proxy.cidrs` 内。
  - session：`kxed_session_evict_total`、`kxed_session_anonymous_evict_total`、`kxed_session_record_reject_total{operation}`、`kxed_session_backend_error_total{operation}`、`kxed_session_sweep_failure_total`。
  - auth 与 authz：`kxed_auth_decisions_total{guard,outcome}`、`kxed_auth_unavailable_total{reason}`、`kxed_auth_store_timeout_total{guard,source}`、`kxed_auth_store_pool_exhaustion_total`、`kxed_auth_renew_failure_total`、`kxed_auth_login_limit_saturation_total{limit}`、`kxed_auth_observer_drop_total` 和 `kxed_authz_decisions_total{guard,outcome}`。
  - i18n：启用 `i18n` feature 时输出 `kxed_i18n_miss_total{locale}`，HTTP 文案回退到 key 本身时按请求语言计数，回退到默认语言或 `en` 不计；`kxed_i18n_format_error_total{locale}` 按定义文案的语言统计 Fluent 格式化出错（少传参数、未注册函数、`NUMBER` 或 `DATETIME` 收到不接受的参数）。
- 按进程分裂的存储：三个 0 或 1 的 gauge 标出按进程分裂的存储：`kxed_security_rate_limit_process_local_clustered`（启用 `security` 时始终输出）、`kxed_session_store_degraded`（任一 session feature）与 `kxed_cache_degraded`（`cache`），判据见第 3.2 节。
- TLS（只在编入 `tls` 或 `tls-ring` 时输出）：`kxed_tls_certificate_expiry_timestamp_seconds`（叶子证书过期的 Unix 秒，未加载时为 0）、`kxed_tls_reload_total{outcome="ok|error|unchanged"}`、`kxed_tls_handshake_failure_total{protocol="http|websocket|tcp"}`（握手失败与超时都计入）。

框架手写的全部 `kxed_*` family（runtime、Fabric、Task、Presence、Event、Resident 与放置、Livecell 和官方 plugin）都输出 `# HELP` 与 `# TYPE`。

`metrics_renderer` 或 `metrics_text` 的输出追加到核心文本，不替换核心指标。`metrics_renderer` 是每次抓取时在 async worker 上同步调用的 `Fn`，请求超时抢占不了它：它必须廉价，只读内存计数，不得做阻塞 I/O、查库或长时间持锁，否则抓取占住的 worker 同时服务 Fabric 与业务 handler。facade 在 runtime 组装时安装进程级 Prometheus recorder，应用用 facade 重导出的 `metrics` 宏打的点无需配置就出现在 `/metrics`，位于核心文本之后、`metrics_renderer` 输出之前。应用在此之前自行安装了 global recorder 时 facade 不抢占，记一条 warn，这些埋点由应用自己的 exporter 渲染。`kxed_*` family 不经 recorder 输出，官方 plugin 的计数同样由固定 renderer 读取 plugin 发布的计数句柄。

#### Task 指标的计数口径

Task 的计数按执行与终态分开统计，对全部实例求和即为集群的数量：

- attempt：Task attempt 计数覆盖 Normal 和子任务的每次执行，包括重试前的失败。
- panic：Task panic 按 `phase="normal|map|reduce"` 统计协调者观测到的异常，子任务使用 `normal`；Mapper 和 Reducer 不计为 Normal attempt。远端 panic 在协调者收到结果后计数，存储接管后的新执行独立计数。
- 耗时：`kxed_task_duration_seconds{mode,state,name}` 是每个 Task 从接纳到终态的墙钟时间直方图，与 `kxed_task_terminal_total` 同时更新，`name` 是声明名 `T::NAME`；`kxed_task_queue_wait_seconds{queue,name}` 是 Normal 模式 Task 每次 attempt 从可以执行到开始执行的等待，在执行进程上记录。立即提交从接纳时刻算起，`.after`/`.at` 与重试从到期时刻算起；持久任务按存储记下的 `due_unix_ms` 与本机墙钟计算，因此别的进程领取时也计入，两边时钟偏差算出的负值截为零。Map/MapReduce 的 root 与 child 不计等待。两个直方图的桶边界都是 0.005、0.01、0.025、0.05、0.1、0.25、0.5、1、2.5、5、10、30、60、300、900、3600 秒与 `+Inf`，另有 `_sum` 与 `_count`，只输出 count 大于 0 的组合。

`kxed_task_terminal_total` 在协调者提交终态时计一次，Normal 与图任务、内存与持久模式按同一口径可比：

- 显式内存模式以本机结果 ledger 为准，包括尚未运行就被取消的任务。
- 持久模式只在存储 finish 胜出时计数。确认丢失的 finish 已生效、重试因租约已消耗被拒时，读回的终态与结果都等于本机提交的内容也计一次。
- 租约丢失、停机与本机取消都不计，由存储直接提交的取消只计入 `kxed_task_cancel_total`。

持久图使用 `kxed_task_graph_phase_seconds_total{phase}` 与 `kxed_task_graph_phase_observations_total{phase}` 记录各阶段累计墙钟时间与次数。固定标签 `prepare|map|children|reduce|settle` 分别表示恢复和容量检查、Mapper 与持久接纳及检查点、子任务终态等待、Map 汇总或 Reducer、根结果持久提交。计数在阶段退出时更新，包含失败和取消，也包含阶段内的容量等待与存储往返。并行图的阶段时间可以重叠，不能用其总和代替整批耗时或 CPU 时间。

#### Plugin 健康与运行时日志

Plugin kernel 另输出 `kxed_lifecycle_phase`、`kxed_plugin_ready{name}` 和 `kxed_plugin_failure_total{name}`。Redis、SeaORM 的依赖探测连续失败达到 `redis.health_check_failure_threshold` 或 `database.health_check_failure_threshold`（默认 3）次后，对应 plugin health 以 `not_ready_soft` 降级：`/readyz` 返回 503、`kxed_plugin_ready` 为 0，进程 admission 不关闭，已接纳与新请求照常处理；单次失败不改变 readiness。恢复探测可以重新置 ready，但 shutdown 期间不会重新开放 admission。

运行时日志记录 lifecycle、peer、kind、目标类别和错误，不记录 Fabric payload。Fabric Session 的 reader、writer 或 consumer panic、以及未关闭时意外返回，会先物理关闭该 Session、清除匹配 route、触发重连，并进入有界 Fabric task failure history，使 readiness fail closed，同时触发第 13 节的终局失败停机，进程非零退出。该日志只记录 peer、稳定 task 名和 task id，不渲染 panic message。

框架生成的 HTTP、WebSocket、TCP 和 UDP handler、writer、framer 与 child-task 事件只记录稳定的 `category`、`status`、`handler`、`protocol` 和 `lifecycle` 字段，TCP 与 WebSocket 的协议错误另记连接的 `request_id`，handler panic 另记 `location`（panic 的源码 `file:line:column`，含 handler 在返回 future 之前的同步段），不渲染 `AppErr` message、panic message、payload、body 或 uid 原值。

Task handler、mapper 或 reducer panic 记录 ERROR，并包含 phase、mode、numeric kind、TaskId、声明名字和 `location`，不包含 panic message、Task payload、result 或 body；远端执行的 panic 由执行进程另记一条带 `location` 的 ERROR，协调者的计数日志没有 `location`。Event handler、Resident `activate`/`handle`/`tick`/`deactivate` 与 `#[dispatch]` handler 的 panic 同样记录 ERROR 与 `location`，不渲染 panic message 或 payload。应用 handler 自己负责业务日志脱敏。Task 执行的日志在 `task.run` 下的子 span `task.attempt` 里，字段 `task`（声明名）、`task_id`、`attempt` 不依赖 otel feature。

#### 启动提示与协议错误分级

启动期另有几条配置提示，target 都是 `kxed::runtime`，每次启动至多一条：

| 条件 | 级别 | 日志原文 |
|---|---|---|
| 就绪 | INFO | `kxed ready`，字段带 kxed 与应用版本、node 与全部监听地址 |
| HTTP 或独立 WebSocket listener 绑定到 loopback 之外、没有注册 `SecurityPlugin` 而设了 `server.http.allow_without_security = true`（category `security`） | WARN | `<key> <bind> is reachable beyond loopback without SecurityPlugin (server.http.allow_without_security = true): no CSRF check, WebSocket Origin check, CORS policy, security headers or rate limit; only server.http.max_body_bytes bounds request bodies`，`<key>` 是 `server.http.bind` 或 `server.websocket.bind` |
| 进程开启公开连接（`PUBLIC_CONNECTIONS`）、没有注册 `SecurityPlugin`，HTTP 与独立 WebSocket listener 都绑在 loopback（category `security`） | INFO | `HTTP listener is bound to loopback without SecurityPlugin: no CSRF check, WebSocket Origin check, CORS policy, security headers or rate limit in this process; if a reverse proxy on this host serves it publicly, register SecurityPlugin (facade feature security)` |
| 进程开启公开连接、注册了 `SecurityPlugin`，listener 都绑在 loopback 而 `security.trusted_proxy.policy` 仍为 `unset`（category `security`） | WARN | `HTTP listener is bound to loopback while security.trusted_proxy.policy is unset: if a reverse proxy on this host serves it, every client shares the proxy IP and one rate-limit bucket; set it to "forwarded_headers" when that proxy sets X-Forwarded-For, or "peer" when clients connect directly` |
| `server.public.enabled = false` 的进程把 `server.http.bind` 绑到通配地址（`0.0.0.0`、`[::]`）或公网地址；回环、私网（`10/8`、`172.16/12`、`192.168/16`、`fc00::/7`）与链路本地地址不告警（category `security`） | WARN | `this process has server.public.enabled = false but its HTTP listener is bound to a wildcard or public address: /metrics, /healthz and /readyz are served there without authentication; bind it to loopback or a private network address, or probe server.management.bind instead` |
| binary 以 `panic = "abort"` 构建 | WARN | 见第 4 节 |
| Linux glibc 下没有设置 `MALLOC_ARENA_MAX` | INFO | `MALLOC_ARENA_MAX is not set; glibc creates up to 8 malloc arenas per core, set it (for example to 2) to bound resident memory` |

四种协议的错误按同一张表分级。HTTP 的 handler `Err` 由响应状态码表达：4xx 不写日志，5xx 每个路由模板每 10 秒写一条 WARN（字段见第 5.1 节），每个响应按状态类计入 `kxed_http_responses_total{class}`（`1xx` 到 `5xx`）。取得 permit 后、handler 产生响应前连接就被关闭的请求没有状态码，不进任何 class，改计入 `kxed_http_request_abandon_total{reason}`：`client_gone` 是客户端或负载均衡器先断开（依赖故障拖慢 handler 时，5xx 曲线可能持平而它上升），`shutdown_abort` 是停机的 HTTP drain 切片到期后取消连接。WebSocket、TCP 与 UDP 没有响应可承载状态码，由框架按 `AppErr` 状态码写日志：

| 来源 | 状态码 | 级别 | 字段 |
| --- | --- | --- | --- |
| WebSocket 入站超限、协议违规、非法 UTF-8（`Ws::recv` 的 `Err`） | 400 | 由 handler 传出时 DEBUG | `category="client_error"`、`handler="connection"`、`lifecycle="finished"` |
| TCP 解码失败、payload 超 64KiB、wire buffer 到达 `max_frame_len`、对端以 FIN、RST、超时或不可达离开时残留半帧（`Tcp::recv` 的 `Err`） | codec 给出的状态码，框架路径为 400 | 4xx 为 DEBUG，5xx 为 ERROR 并与 handler 的 5xx 共用 TCP 的计数器与限频窗口，不论 handler 是否传出 | `handler="codec"`、`lifecycle="decode"` |
| WebSocket、TCP、UDP handler 返回的 `Err` | 4xx | DEBUG | `category="client_error"`、`lifecycle="finished"` |
| WebSocket、TCP、UDP handler 返回的 `Err` | 5xx（503 除外） | 逐条计入 `kxed_protocol_error_total{protocol}`；ERROR 每个协议每 30 秒至多一条，期间其余计入下一条的 `suppressed` | `category="app_error"`、`lifecycle="finished"` |
| WebSocket、TCP、UDP handler 返回的 503（`Busy`、`Closed`、`PeerDead` 一类） | 503 | 逐条计入 `kxed_protocol_busy_total{protocol}`；WARN 每 30 秒至多一条，期间其余计入下一条的 `suppressed` | `category="overload"`、`lifecycle="finished"` |
| 远端 Tell 被本机 mailbox 拒收（含 topic、connection push 的 `Busy`） | `Reject` | 逐条计入既有拒收计数器；WARN 每 30 秒至多一条并带 `suppressed`，不逐帧记录 | `kind`、`reject` |
| 连接出站队首帧排队超过 120 秒，或积压持续不低于 256KiB 超过 120 秒，被判为慢读连接 | 无 | WARN，计入 `kxed_connection_stall_evict_total`，连接随后关闭 | `category="overload"`、`status="evicted"`、`handler="writer"` |
| 自定义 codec 的 `encode` 返回 `Err` 或输出越出 `1..=max_frame_len` | encode 的状态码或 500 | ERROR | `handler="codec"`、`lifecycle="encode"` |
| HTTP handler、响应体，WebSocket、TCP、UDP handler 与 TCP codec 的 panic | HTTP 为 500 | ERROR，计入 `kxed_handler_panic_total` | `category="panic"`、`lifecycle="terminated"`、`location` |
| `#[dispatch]` handler 的 panic，含调用方取消、执行期限到期或停机时丢弃的 handler future 析构 panic | 调用方收到 500；执行期限到期时为 504 | ERROR，计入 `kxed_handler_panic_total`；不关闭 Fabric Session，不进入 Fabric task failure | `category="panic"`、`protocol="dispatch"`、`location` |
| TCP writer 写失败（对端停止读取、RST 或断开） | 无 | DEBUG | `handler="writer"`、`lifecycle="write"` 与 `lifecycle="stopped"` |
| WebSocket、TCP writer 单次写（含 WebSocket Ping 与 close frame）满 60 秒仍未完成，或 HTTP 连接写持续无进展超过 `server.http.write_idle_timeout` | 无 | WARN，计入 `kxed_connection_write_timeout_total{protocol,phase="write"}`，连接随后关闭；`write_idle_timeout` 在 upgrade 之前到期计入 `protocol="http"`，之后到期计入 `protocol="websocket"`，同一次写停滞只计一次 | `category="io"`、`status="timeout"`、`handler="writer"`、`lifecycle="write"` |
| WebSocket、TCP 连接终止后 writer 未在 1 秒 drain deadline 内写完已接纳的帧 | 无 | WARN，计入 `kxed_connection_write_timeout_total{protocol,phase="drain"}`，drop writer 物理关闭 socket | `category="timeout"`、`status="aborted"`、`handler="writer"`、`lifecycle="drain"` |
| WebSocket、TCP 对端离开（FIN、close、RST、超时或不可达，`recv` 返回 `None`） | 无 | 不记录 | 无 |
| UDP writer `send_to` 失败 | 无 | `ConnectionRefused`、`HostUnreachable`、`NetworkUnreachable` 为 DEBUG；其余本端错误 WARN，每 30 秒至多一条，期间其余计入下一条的 `suppressed` | `category="io"`、`handler="writer"`、`lifecycle="send"`、`kind` |
| HTTP（含 WebSocket）、TCP listener 的 accept 或 UDP socket 的 receive 遇到本端错误（EMFILE、ENFILE、ENOBUFS 一类；连接被拒、中止或重置不算） | 无 | ERROR，计入 `kxed_listener_error_total{protocol}`，退避 1 秒后重试，listener 不退出 | `category="io"`、`status="retrying"`、`handler="listener"`、`lifecycle="accept"` 或 `"receive"` |
| WebSocket writer 丢弃未通过出站校验的一帧 | `Reject` 的状态码 | 4xx 为 WARN，5xx 为 ERROR | `category="validation"`、`handler="writer"`、`lifecycle="encode"` |

#### panic hook 的作用域

`App::start` 与 `App::run` 在启动时安装一次进程级 panic hook。handler 作用域内发生的 panic 不再交给之前安装的 hook，payload 因此不会被默认 hook 原文写到 stderr，也不会到达应用自己安装的 hook；框架只把源码位置写进对应的 ERROR 日志。handler 作用域包括：

- HTTP handler 调用与每次 poll、响应体 poll、响应体的析构。
- WebSocket/TCP/UDP handler 的每次 poll。
- handler future 的析构，含客户端断开或停机取消时在 await 点被丢弃的用户状态的 `Drop`；HTTP 与 WebSocket/TCP 的析构 panic 同样计入 `kxed_handler_panic_total`。
- TCP codec 的工厂、`decode` 与 `encode`。
- `#[dispatch]` handler 的每次 poll 与 dispatch handler future 的析构（调用方取消、执行期限到期与停机时在 await 点被丢弃）。
- Event handler。
- Task 的 Normal handler 与 mapper、reducer 及其状态快照与恢复。Task 的作用域覆盖一次 attempt 的完整执行，包括本机选路与远端等待。
- Resident 的 `activate`、`handle`、`tick` 与 `deactivate`。

作用域外的 panic（包括 handler 内 `tokio::spawn` 出去的 task）照常交给之前的 hook。

#### 告警规则与抓取边界

告警规则分四个文件，必须一起加载；每个文件的告警数与覆盖面只在 [`deploy/observability/README.md`](../deploy/observability/README.md) 维护，由 docs-check 与规则文件逐个核对。Grafana dashboard 在 [`deploy/observability/grafana-kxed.json`](../deploy/observability/grafana-kxed.json)。

公网 NGINX、Caddy、Gateway API 与 Ingress 示例不暴露 `/metrics`；EC2 从 localhost 抓取，Kubernetes 从集群内直接抓取每个 Pod。

## 15. 安全和部署示例

Fabric TCP 经 `Noise_NNpsk0_25519_AESGCM_SHA256` 握手后走 AES-256-GCM record 层，gossip UDP 的每个 datagram 经 AES-256-GCM 封装并做重放去重，两者都有机密性、完整性与前向保密。任一 Fabric bind 或 advertise 不是回环地址时必须配置 `fabric.psk`（至少 32 字节），否则启动失败。组 PSK 的任一持有者都能冒充其他成员，每次 accept 都要做 X25519，因此部署示例仍把 7900/tcp 与 7901/udp 限制在私网，由 Security Group、NetworkPolicy 或等价控制限制到同一应用执行面。协议细节见 [`FABRIC-TRANSPORT.md`](FABRIC-TRANSPORT.md#安全与可观测性)，安全属性、边界与轮换流程见 [`SECURITY.md`](../SECURITY.md)。

官方 security、auth、authz 与 session plugin 提供 HTTP 请求级的 body/CORS/CSRF/WebSocket Origin/rate/header、token/session/JWT identity、domain RBAC policy 和 cookie session 集成。它们不代替 secret manager、业务 TCP/UDP 身份、应用输入校验或租户数据隔离；TLS 终止由可选 feature `tls` 提供（第 5.1 节），也可以继续放在入口代理。kxed 的有界 queue 和 frame limit 是资源边界，不代替业务认证授权。

仓库提供与 `examples/full-backend` 配套的可运行部署示例：

- [`deploy/ec2`](../deploy/ec2/README.md)：systemd、NGINX、stock Caddy、EC2 private advertise、HTTP/WS/TCP/UDP 暴露策略。
- [`deploy/compose`](../deploy/compose/README.md)：N=1、NGINX、stock Caddy、public/background split 和 PostgreSQL/Redis full stack。
- [`deploy/k8s`](../deploy/k8s/README.md)：Kustomize app/split、Gateway API HTTPRoute/TCPRoute/UDPRoute、Ingress 加 L4 LoadBalancer Service。
- [`deploy/observability`](../deploy/observability/README.md)：Prometheus scrape 边界和告警规则。

这些文件演示 image digest 固定、私网 metrics、入口隔离、split 到 N=1 的两阶段切换、EC2 checksum、`LimitNOFILE`、SIGTERM 和 20 秒退出窗口。它们是可复制的配置示例，不是 framework runtime 验收，也不是对任意云账号、网络策略、证书、控制器版本或生产容量的认证；采用者必须按自己的环境完成安全和容量验证。仓库维护者若执行 Kubernetes runtime 或 server-side dry-run，只能在本机现有 OrbStack 集群上显式使用 `--context orbstack`，不得访问、切换或修改其他集群。

回到 N=1 不依赖核心 feature flag，也不切换 Task 数据源。Kubernetes 使用一个默认 capability 的 `app` replica 并清空 `fabric.seeds`；EC2 只保留一个默认 `app` 实例、停止其他 peer 并清空 seeds。保留原 Task 数据库与 namespace，使未完成任务、延时、图和 Cron 游标继续恢复。业务副作用仍用稳定 key 保证幂等，完整操作清单见对应部署 README。

## 16. 完成和验收

产品完成必须同时满足：

- 每个代码文件最多 350 个物理行，每个连续 line comment 或 block comment 最多 3 行；`cargo xtask code-shape` 扫描全仓并拒绝 scope 参数，同时拒绝在 `crates/core/src/testing/limits.rs` 之外重定义共享测试期限（`EVENT_LIMIT`、`STORAGE_SETTLE`、`UNTESTED_LEASE`、`UNTESTED_DEADLINE`）或写 `Duration::from_secs(55)` 字面量；超限实现按职责拆分，长说明写入 Markdown。
- 根 workspace 的 fmt、strict Clippy、tests 和 rustdoc 全部 PASS。
- 所有 product library crate 能生成 distributable crate tarball；仓库外分别运行只声明 `kxed = "=0.1.0"` 的默认 assembly consumer，以及直接声明 `kxed-core` 与官方 Plugin package 的开放组合 consumer。
- [`examples/README.md`](../examples/README.md) 登记的全部 `examples/*` 应用能够在根 workspace 构建；hello 完成真实 HTTP 启动和 signal 退出，full-backend 完成全部公开协议、三种 TaskMode、四种 Trigger 和 push，custom framer 验证 partial/multiple frame，plugin lifecycle 覆盖 custom dependency、typed state、managed service/work task、测试 harness 和逆序退出，plugin-stack 覆盖直接 package 与 facade re-export 两种官方 Plugin 组合、HTTP pipeline、cache、Redis 与 ORM state，并验证缺失外部 resource secret 时 fail closed。example 构建或静态 QA 不替代真实进程运行门禁。
- package 门禁从实际 `.crate` artifact 在仓库外编译并运行两类 consumer：只使用默认 `kxed` 组装的普通 backend，以及直接依赖 `kxed-core` 与官方 `kxed-plugin-*` package 的开放组合。两类测试都断言运行行为，不检查源码文本，也不动态生成虚构 consumer source。
- HTTP、WebSocket、TCP、UDP、Task、Event、Presence、process capability、配置拒绝、过载和 shutdown 有功能测试；Task 测试覆盖 typed submit/lookup、`TaskHandle::output` 与 `outcome`、内存执行的 `Lost` 和 `ResultExpired`、持久记录保留与存储错误、`Submit` builder 的 retry/key/cancellation、过去 At 与非法 After(0)、UTC Cron、execution/scheduling 组合、MapReport、有序 streaming reduce、容量与 permit 释放。`cargo xtask task-cluster-smoke` 用两个真实 OS 进程和共享存储证明跨进程 lookup/status/result/cancel、转发执行的亲和 Task 写检查点与推迟、执行者 SIGKILL 后同一任务接管并完成、Cron 取消不复活，以及原调度进程退出后计划继续触发。SQL adapter 另覆盖三个后端的竞争、事务回滚、SIGSTOP/SIGKILL、旧租约 fencing 与各图阶段恢复。
- `plugins/livecell/engine` 的 browser bundle 由 `vp check`、`vp test`、`vp run bundle` 重跑后与仓库内 `assets/` 逐字节一致；`cargo xtask livecell-cluster-smoke` 用两个真实 OS 进程证明 Pinned 归址转发、owner SIGKILL 后带 `event_id` 的 remount 信号、带 store 快照的真实重挂与同 `event_id` 重放幂等。
- release Fabric gates 和 N>=10 真实 OS 进程编排达到 [`BENCH.md`](BENCH.md) 的门槛。
- deployment examples 具备独立静态 QA，覆盖 Compose topology、EC2 proxy、Kustomize render、入口隔离、两阶段 rollback 和 image 引用；该 QA 只证明示例自洽，不计作 framework 行为或生产环境验收。
- 根 `Cargo.lock`、`fuzz/Cargo.lock` 与按 `third_party/` 补丁上游版本合成的锁文件三次 `cargo audit` 都不带 ignore，没有任何 vulnerability。完整依据见 [`SECURITY.md`](../SECURITY.md)。
- [`DESIGN.md`](DESIGN.md)、[`MODEL.md`](MODEL.md)、[`BENCH.md`](BENCH.md) 和 [`LAYOUT.md`](LAYOUT.md) 与本规格、当前代码和运行命令一致。

顶层 `benchmark/` 直接链接当前产品实现，属于根 workspace 并共享根 `Cargo.lock`。仓库不保留已被替代的 transport prototype 或第二份依赖图。
