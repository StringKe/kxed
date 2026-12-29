---
name: kxed-backend-development
description: 在依赖 kxed 的应用里写或审阅任何后端逻辑，动手写循环、锁、表、客户端或工具函数之前使用；任务词含数据库读写（database、SeaORM、SQL）、事务与写冲突重放（transaction、deadlock、retry）、重试退避（backoff）、分布式锁（lock）、租约续期（lease、heartbeat）、定时与单实例（cron、scheduler、singleton）、后台任务与队列（task、job、queue、worker）、流程编排（workflow、pipeline、saga）、出站 HTTP 与内网访问限制（reqwest、webhook、SSRF）、幂等（idempotency、dedup）、限流（rate limit、throttle）、对象存储与文件上传（S3、upload）、配置与环境变量（config、env）、金额与小数（money、decimal）、加密与签名（HMAC、sha256、encrypt、sign）、迁移与审计列、软删（migration、audit、soft delete）、分页与过滤（pagination、filter）、权限（auth、permission、role）、错误类型与错误信封（error）、服务间 RPC 与领域事件（mesh、JSON-RPC、event、outbox）、缓存（cache）、健康检查、指标与日志（health、metrics、log）、邮件（mail、SMTP）、搜索（search）、多语言（i18n）、测试替身与夹具（fake、fixture）、命令行子命令（CLI command）。
---

动手前先查 [意图对照表](../../../docs/reference/INTENT-INDEX.md)。

# kxed 后端能力对照

下面每一项 kxed 都已经提供。先按「要做什么」找到行，读手册，再写代码。没找到行不代表没有，按 [查找办法](references/lookup.md) 查完再下结论。

本文件里的路径都相对 kxed 检出根目录。下游仓库要读锁定版本的 cargo 检出，定位办法见 [查找办法](references/lookup.md)。

## 什么时候读参考文件

| 情况 | 读 |
| --- | --- |
| 要写事务重放、单实例周期任务、出站请求或写接口幂等 | [四段短例](references/examples.md) |
| 同一件事看到两个以上入口（重试、锁、租约、幂等、限流、事件、配置） | [入口怎么选](references/entry-choice.md) |
| 表里没有，或编译找不到名字 | [查找办法](references/lookup.md) |
| 写后台页面、列表、表单、详情、仪表盘 | 同级 skill `kxed-fly-development` |

方法写作 `Type::method`。`AppCtx...` 开头的 trait 方法直接在 `ctx` 上调用。插件能力要开对应的 cargo feature 并注册插件，见 `docs/reference/CAPABILITIES.md`。

表里的短路径补全规则：`seaorm`、`fence`、`redis`、`cache`、`security`、`webhook`、`mesh`、`jsonrpc`、`outbox`、`domain_events`、`state_machine`、`search`、`i18n`、`identity` 在 `kxed::plugins::` 下（`fence`、`tidb` 在 `seaorm` 内，`jsonrpc` 在 `rpc` 内）。`utils`、`money`、`crypto`、`error`、`audit`、`lock_version`、`plugin`、`command`、`testing` 在 `kxed::` 下。`retry`、`net`、`log_gate` 在 `kxed::utils::` 下。

## 数据与并发

| 要做什么（常见说法） | 用什么 | 手册 | 不要写什么 |
| --- | --- | --- | --- |
| 事务、死锁或写冲突后整笔重放（deadlock retry、write conflict） | `AppCtxDatabase::transaction`、`AppCtxDatabase::transaction_of` | `crates/plugins/docs/SEAORM.md` 「事务与冲突重试」 | 套 `db.begin` 的 `for attempt` 循环、按错误文本认冲突 |
| 判断唯一键冲突、可重放冲突 | `seaorm::is_unique_violation`、`seaorm::is_retryable_tx_conflict` | 同上 | 匹配错误号字符串 |
| 两个人同时改一行（乐观锁、version） | `kxed::lock_version`、`lock_version::update_checked` | `crates/plugins/docs/SEAORM.md` 「乐观锁」 | 手写 `WHERE version =` 再数影响行数 |
| 调用失败后退避重试（retry、backoff） | `error::CallRetry`、`retry::BackoffPolicy` | `docs/reference/SPEC.md` 「7.8 Result dispatch」 | `sleep(base << attempt)` |
| 分布式锁、防并发执行（mutex、SET NX） | `Cache::try_lock`、`Cache::run_exclusive`、`CacheLock::spawn_renewal` | `crates/plugins/docs/CACHE.md` 「`Cache` 句柄」 | Redis Lua 续租脚本、内存锁表兜底 |
| 数据库租约、长任务同一时刻只一个持有者（lease、leader、heartbeat 续期） | `seaorm::WorkerLease`（`acquire`、`renew`、`verify_owned`、`release`） | `crates/plugins/docs/SEAORM.md` 「分布式任务租约」 | 自建租约表、用本机时钟判过期 |
| 挡住旧持有者的迟到写入（fencing） | `fence::FencedTable` | `crates/plugins/docs/SEAORM.md` 「接管后的条件写入」 | 手写带编号比较的 `UPDATE` |
| 多实例瓜分固定数量的连接或分片，自动续期 | `redis::SlotLeasePool`、`SlotLeasePool::maintain_until_lost` | `crates/plugins/docs/REDIS.md` 「在多个实例间分配固定槽位」 | `ttl/3` 续约的 `select!` 循环 |
| 同一业务键串行处理、有状态对象 | `#[resident]`，或 `#[task(exclusive = "account:{account_id}")]` | `crates/runtime/docs/RESIDENT.md`、`crates/runtime/docs/TASK.md` 「互斥与唯一」 | 进程内 `HashMap<键, Mutex>` |

## 后台执行

| 要做什么（常见说法） | 用什么 | 手册 | 不要写什么 |
| --- | --- | --- | --- |
| 定时跑，多实例只跑一份（cron、scheduler、singleton） | `App::cron`、`App::crons`，配持久任务存储 | `crates/runtime/docs/TASK.md` 「5. Trigger 和 Cron occurrence」 | `tokio::spawn` 加 `interval` 加自抢租约 |
| 放到后台做、排队、重试、死信（job、queue）；同一对象只排一条用宏参数 `unique` | `#[task]`、`NormalTask`、`AppCtxTasks::submit` | `crates/runtime/docs/TASK.md`、`docs/guide/10-tasks.md` | 自建任务表和认领循环 |
| 多步外部操作、失败后人工续跑（workflow、saga、pipeline） | `state_machine::Flow`、`FlowDefinition`；单纯前后衔接用 `Submit::then`、`Submit::catch` | `crates/plugins/docs/STATE-MACHINE.md` 「多步骤流程」、`docs/guide/10-tasks.md` | 步骤状态列加 CAS 认领 |
| 状态只能按规则流转（状态机） | `state_machine::StateMachinePlugin` | `crates/plugins/docs/STATE-MACHINE.md` | 散落的状态 `if` |
| 每个副本都跑的常驻循环、批量领取 | `PluginRun::spawn_batch_worker`、`plugin::BatchLoopOptions` | `crates/core/docs/PLUGIN.md` 「9. managed task」 | 裸 `tokio::spawn` 死循环 |
| 存活心跳日志 | `plugin::HeartbeatLoop`、`plugin::emit_heartbeat`；定时任务用 `.heartbeat(..)` | 同上 「记录健康心跳」 | 手打 heartbeat 日志字段 |
| 业务写入和「待发送」一起提交（outbox） | `domain_events::DomainEvents::emit_in_tx`；自定义投递表看 `outbox::run_relay_loop` | `crates/plugins/docs/OUTBOX.md`、`crates/plugins/docs/DOMAIN-EVENTS.md` | 提交后直接调外部接口 |

## 对外与服务间

| 要做什么（常见说法） | 用什么 | 手册 | 不要写什么 |
| --- | --- | --- | --- |
| 调第三方 HTTP（reqwest、client、超时、熔断） | `AppCtxHttp::http`、`HttpClient`、`OutboundPacer` | `crates/plugins/docs/HTTP-CLIENT.md` | `reqwest::Client::builder` |
| 访问用户给的地址、只许公网（SSRF、内网、私有 IP） | `HttpClient::only_public_targets`；非 HTTP 场景用 `net::is_public_unicast` | `crates/plugins/docs/HTTP-CLIENT.md` 「重定向与 SSRF」 | 自己解析 DNS 判内网再固定 IP |
| 写接口防重复（Idempotency-Key、dedup） | `cache::IdempotencyLayer`、`Submit::maybe_key` | `crates/plugins/docs/CACHE.md` 「HTTP 路由级幂等中间件（`cache-http`）」 | 「锁、读缓存、执行、回写」自拼 |
| 限流（rate limit、throttle、配额） | 过程宏 `rate_limit = QUOTA`、`security::RateQuota`、`AppCtxRateLimiter::rate_limiter` | `crates/plugins/docs/HTTP-SECURITY.md` 「handler 内按主体限流」 | `increment` 计数器、手写令牌桶 |
| 发和收第三方回调（webhook） | 发用 `webhook::WebhookPlugin`；收用 `WebhookSource` 加 `App::webhook`，密钥要动态查时用 `webhook::verify_inbound_webhook` | `crates/plugins/docs/WEBHOOK.md`、`docs/guide/23-signing-webhooks.md` 「接收 webhook」 | 手拼签名头和投递重试 |
| 应用间调用（RPC、内部接口） | `mesh::MeshPlugin`、`AppCtxMesh::mesh`、`MeshClient::peer` | `crates/plugins/docs/MESH.md` | 自建内部 HTTP 加共享密钥 |
| 调 JSON-RPC 2.0 服务 | `jsonrpc::JsonRpcClient` | `crates/plugins/docs/RPC-JSONRPC.md` 「出站客户端（JsonRpcClient）」 | 手写信封结构体和 id |
| 进程内事件、跨应用业务事件 | `#[on]` 加 `ctx.emit`；`domain_events::DomainEventsPlugin` | `crates/runtime/docs/EVENT.md`、`crates/plugins/docs/DOMAIN-EVENTS.md` | 全局回调列表、轮询对方的表 |
| 写接口本身（REST 和 RPC 同一份声明） | `#[query]`、`#[mutation]` | `docs/reference/PROCEDURE.md` | 为同一操作写两套 handler |

## 数据访问与领域类型

| 要做什么（常见说法） | 用什么 | 手册 | 不要写什么 |
| --- | --- | --- | --- |
| 建表改表（migration） | `SeaOrmPlugin::migrate`、`MigrationLock`、`tidb::ensure_index` | `crates/plugins/docs/SEAORM.md` 「业务表迁移」 | 启动时裸跑 DDL |
| 创建人、更新人、软删（audit、deleted_at） | `#[kxed::audit]`、`audit::soft_delete`、`audit::find_visible`、`audit::columns` | `crates/plugins/docs/SEAORM.md` 「审计实体」、`docs/reference/AUDIT.md` | 手写九列和 `deleted_at IS NULL` |
| 分页、排序、筛选、搜索参数解析 | `AppCtxList::list`、`seaorm::ListSpec`、`ListInput`、`PaginateJson::paginate_json` | `crates/plugins/docs/SEAORM.md` 「分页」 | 手解 `page`、`sort` 字符串拼 SQL |
| 多租户过滤 | `#[kxed::tenant]` | `crates/plugins/docs/SEAORM.md` 「多租户作用域」 | 每条查询手加 `tenant_id` |
| 金额解析、计算（money、decimal） | `money::Money`、`money::parse_minor_units_i64` | `crates/utils/README.md` 「模块一览」 | `f64`、浮点舍入 |
| 最小单位转千分位文本 | `money::format_minor_grouped_i64`、`money::format_minor_grouped_i128` | `crates/livecell/docs/SDUI-DISPLAY.md` 「在 Rust 代码里把最小单位转成带千分位的文本」 | 手写除法、补零、插逗号 |
| 按对方协议算 HMAC、SHA-256、常量时间比较 | `utils::crypto::hmac_sha256_hex`、`utils::crypto::verify_hmac_sha256`、`utils::crypto::sha256_hex`（feature `utils-crypto`） | `docs/guide/23-signing-webhooks.md` 「按对方协议算 HMAC」 | 手写 ipad/opad、用 `==` 比签名 |
| 加密字段、签名链接与令牌 | `AppCtxCrypto::crypto`、`Signer::sign_url`、`Signer::sign_token`、`crypto::require_signature` | `docs/reference/CRYPTO.md` 「加解密数据」、`docs/guide/23-signing-webhooks.md` | 自造 `过期时间.签名` 格式 |
| 上传、下载、预签名、S3（文件、附件） | `AppCtxObjectStore::object_store`、`FilePartStore::store`、`ObjectStoreClient::signed_url` | `crates/plugins/docs/OBJECT-STORE.md` | 直接依赖 S3 SDK |
| 排行榜、按分数取前几名（leaderboard、ZSET） | `Cache::sorted` | `crates/plugins/docs/CACHE.md` 「有序集合」 | 每次请求排序整张表 |
| 缓存、读穿、冷却去重（cache、TTL） | `AppCtxCache::cache`、`Cache::get_or_compute_json`、`Cache::tags`、`Cache::try_cooldown` | `crates/plugins/docs/CACHE.md` | 带过期时间的 `HashMap` |
| 读配置（env、config） | `#[derive(ConfigSection)]`、`ctx.config::<T>()` | `docs/guide/03-config.md`、`docs/reference/CONFIGURATION.md` | `std::env::var` |
| 运行期可改的开关和设置 | `AppCtxSettings::settings`、`AppCtxFeatures::features` | `crates/plugins/docs/SETTINGS.md` | 自建 KV 表 |

## 访问控制、错误与运维

| 要做什么（常见说法） | 用什么 | 手册 | 不要写什么 |
| --- | --- | --- | --- |
| 登录要求、角色、记录级权限（auth、permission） | 过程宏 `role`、`permission`、`can` 加 `Found`；`ctx.require_identity`、`ctx.auth().authorize_action` | `docs/reference/PROCEDURE.md` 「3. 输入校验与记录授权」、`crates/plugins/docs/AUTHZ.md` | handler 里比较角色字符串 |
| 会员账号、注册登录、游客转正、停用与注销（identity、signup） | `identity::IdentityPlugin`、`identity::IdentityService` | `crates/plugins/docs/IDENTITY.md` 「在代码里操作账号」 | 自建用户表和密码哈希 |
| 返回业务错误、错误码、统一响应格式 | `AppErr::with_code`、`#[derive(CallFailure)]`、`error::ErrorFormatter` | `docs/reference/HTTP.md`、`docs/reference/ERRORS.md` | 自建 `json_error` 信封 |
| 入参校验 | `#[derive(Validate)]` 加 `#[garde(..)]` | `docs/guide/02-procedures.md`、`docs/reference/PROCEDURE.md` | handler 里逐字段 `if` |
| 健康检查、依赖探活 | 内置 `/healthz`、`/readyz`，`App::health_check` | `crates/core/docs/PLUGIN.md` 「10. health 与 readiness」 | 自写健康路由 |
| 指标、日志、脱敏 | `kxed::metrics`（内置 `/metrics`）、`kxed::tracing`、`utils::redact`、`log_gate::LogWindow` | `docs/reference/SPEC.md` 「14. 可观测性」 | 用日志字段冒充指标 |
| 发邮件、站内信和推送 | `AppCtxMail::mailer`、`AppCtxNotify::notify` | `crates/plugins/docs/MAIL.md`、`crates/plugins/docs/NOTIFY.md` | 事务里直接发 SMTP |
| 全文检索（search） | `search::Searchable`、`AppCtxSearch::search` | `crates/plugins/docs/SEARCH.md` | 自写倒排和同步任务 |
| 多语言文案（i18n、translate） | `i18n::RequestLanguage`（`t`、`t_with`）、`AppCtxI18n::i18n` | `crates/plugins/docs/I18N.md` | 按语言码 `match` 文案 |
| 命令行子命令（CLI、运维脚本） | `#[derive(Command)]`、`command::Command` | `docs/guide/04-commands.md` | 自己解析 `std::env::args` |
| 起测试应用、假外部服务、夹具 | `testing::TestApp`、`HttpFake`、`MailFake`、`seaorm::testing::TestDatabase`、`seaorm::testing::Factory` | `docs/reference/TESTING.md`、`crates/plugins/docs/HTTP-CLIENT.md`、`crates/plugins/docs/MAIL.md`、`crates/plugins/docs/SEAORM.md` 「测试数据」 | 自搭监听端口、mock trait、建删库脚本 |

## 容易踩的默认值

- `#[mutation]` 的 `idempotent` 只告诉客户端可以重发，不做去重。
- `App::cron` 要靠持久任务存储保证跨节点只触发一次。内存模式只用于开发和测试。
- 任务默认只尝试一次。
- `HttpClient` 默认只尝试一次，默认不限制内网地址。
- `AppCtxDatabase::transaction` 和 `CallRetry` 都会重跑闭包，外部调用放到事务成功之后。
- `ActiveModel::delete` 在审计实体上报错，删除用 `audit::soft_delete`。
