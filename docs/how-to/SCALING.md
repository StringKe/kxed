# 从单实例扩到多实例

[操作指南](README.md)

先确认[进程内数据](#进程内数据的判定)能否独立保留，再按业务规模选择[四种进程拓扑组合](#四种进程拓扑组合与切换)并配置共享存储。启用 Fabric 集群时，一个集群最多 32 个活进程。

[四种拓扑与切换](#四种进程拓扑组合与切换) · [核对代码](#代码要核对的两处) · [执行扩容](#扩容步骤) · [滚动发布](#多实例长任务滚动发布)

## 四种进程拓扑组合与切换

同一个可执行文件仅靠 `KXED__SERVER__ROLE` 与 `KXED__SERVER__MULTI_PROCESS` 即可在四种形态间切换，不需要改代码或重新编译。

| 组合 | 适用条件 | 关键配置 | 必需共享存储与配套要求 |
| --- | --- | --- | --- |
| `1x all` | 单机、开发或中小流量单体部署 | `server.role = "all"`、`server.multi_process = false`（开发与测试默认，生产须显式声明） | 本地 SQLite 或单库即可。要让 Livecell 页面在进程重启后不必重新加载，显式设 `livecell.recovery.enabled = true` |
| `Nx all` | 多副本部署，队列不需要单独扩缩（ALB 直挂或 Fabric 集群） | `server.role = "all"`，无 Fabric 时必设 `server.multi_process = true`；跨节点转发或 Resident 另配 Fabric | 全部实例共用业务库、Task 存储、Session、Auth、Cache、限流、对象存储和同一份 `app.key`。`livecell.recovery.enabled = "auto"` 会自动开启恢复 |
| `Nx web + 1x worker` | 需要入口水平扩容，后台任务、Cron、Outbox 与清理集中到单一工作进程 | 入口设 `server.role = "web"`；后台设 `server.role = "worker"`；推荐 `database.auto_migrate = "worker_only"` 或 `"off"` | 共用业务库、任务库、`app.key` 和所有已启用的共享后端。启用 `OAuthProviderPlugin` 时，至少保留 1 个 `worker` 负责登出投递与清理 |
| `Nx web + Mx worker` | 异步队列吞吐高或后台要求高可用，入口与后台分别扩缩和滚动发布 | 入口 `server.role = "web"`；多台后台 `server.role = "worker"`；推荐 `database.auto_migrate = "off"`（流水线跑 `migrate up`）或 `"worker_only"` | 在 `Nx web + 1x worker` 的基础上接入 Redis/Valkey，用于共享锁和 `RedisWakeupBus` 跨进程唤醒。多个 `worker` 运行 `RollupsPlugin` 时须启用共享 Cache 锁 |

### 角色无缝切换步骤

1. 从 `1x all` 扩到 `Nx all` 或 `web + worker` 前，先按[进程内数据的判定](#进程内数据的判定)把所有在用组件切到共享 SQL、Redis 或 S3，并统一 `app.key`。然后在目标配置上运行 `./app config check`，确认没有报错。
2. 拆成 `web + worker` 时，先拉起至少 1 个 `KXED__SERVER__ROLE=worker` 进程，确认 `/readyz` 返回 200，再把入口实例切换为 `KXED__SERVER__ROLE=web`。`web` 不执行普通任务、图 root 与存储清理。它声明的 `App::crons` 只用于本地展示，不推进或改写共享存储中的 Cron 游标。
3. 生产环境可以给 `web` 与 `worker` 分发同一份 `config/`，只覆写 `KXED__SERVER__ROLE`（及管理端口）。以下功能会按角色调整行为：
   - `MeshPlugin` 在 `role = "worker"` 且 `mesh.listen_in_worker = false`（默认）时不绑定 `mesh.bind`，因此不会因端口或私网 IP 冲突报错。出站拨号照常工作。
   - `database.auto_migrate = "worker_only"` 时，`web` 启动时不对主库与具名库执行 DDL，只有 `worker` / `all` 串行建表。MySQL 与 TiDB 先只读检查有没有待跑迁移，没有就不加锁。有待跑迁移时用会话锁 `GET_LOCK` 串行执行，进程异常断连后数据库自动释放这把锁。
   - `OAuthProviderPlugin` 在 `web` 上不执行登出投递与过期清理。共享存储里出现逾期未处理的工作时，`web` 才写告警，所以切换时要自行确认配套 `worker` 已在线。
4. 切回 `all` 单体时，先在旧 `worker` 管理端口执行 `./app drain --wait` 排空在途批次，再停掉旧 `web` 与 `worker`。然后以 `KXED__SERVER__ROLE=all` 拉起新进程，它会从共享存储接着处理已有的持久任务与 Cron 游标。

### 跨进程 `RedisWakeupBus` 自动唤醒与全副本广播选型

启用 `redis` 特性并注册 `RedisPlugin` 后，同一应用的多个副本之间有两类跨进程通道，按消息由几个副本处理来选：

| 消费语义 | 对应机制 | 适用场景与行为 |
| --- | --- | --- |
| 1-of-N 消费（持久可靠） | Task、Outbox Relay、`Mesh::notify_ack` | 一条业务任务或领域事件只需被任意一个可用副本消费一次 |
| 全副本广播（实时通知与失效） | [`BroadcastBus`](../../crates/plugins/docs/REDIS.md#全副本跨进程广播broadcastbus)（`ctx.broadcast()`） | `worker` 向所有 `web` 实时推送，或某个 `web` 通知所有副本失效本地短缓存 |

- `DomainEventsPlugin`、`NotifyPlugin`、`SearchPlugin` 经频道 `kxed:pubsub:{slug}:{component}:wakeup` 异步唤醒远端 `worker` 立即拉库。`{component}` 依次为 `domain_events`、`notify`、`search_sync`。`{slug}` 取 `app.slug`，未设时由 `app.name` 派生，两者都没有时为 `default`。
- Redis 异常时，这三个插件只唤醒本进程，其他副本靠轮询取到新记录。
- `BroadcastBus` 的订阅端收到 `BroadcastEvent::Reconnected` 或 `Lagged` 时，应立即清空本地缓存或按游标补拉。
- 注册了 `RedisPlugin` 但没有配置 `redis.url` 时，`BroadcastBus` 只在本进程内广播。没有注册 `RedisPlugin` 时，`ctx.broadcast()` 返回错误。

## 扩容前后对照

| 配置面 | 单实例（`N=1`） | 多实例集群（`N>1`） |
| --- | --- | --- |
| Fabric 组网方式与发现 | `fabric.discovery.mode = "none"`（默认），回环临时端口免配置 | 先按环境三选一：`fabric.discovery.mode = "multicast"`（本机/局域网加密组播）、`"storage"`（云 VPC 复用共享 SQL/Redis 控制表）或 `"seeds"` 搭配 `fabric.seeds`（K8s/固定种子）。跨机监听 `0.0.0.0` 时配 `fabric.advertise_cidr = "private"` 或 `fabric.pod_ip` |
| 集群密钥与规模 | 回环免配 | 离开回环必填同一份 `fabric.psk`（>= 32 字节），设 `fabric.placement.expected_nodes` 为稳态实例数以计算多数派 quorum |
| 应用主密钥与站点 URL | 只需本实例内前后一致 | 全部实例必须使用相同的 `app.key`、`app.previous_keys` 与 `app.url`（[集群一致键](../reference/CONFIGURATION.md#集群一致键)），否则一个实例签名或加密的数据，其他实例无法验签或解密 |
| Task 存储与维护控制 | 依[选库规则](../../crates/runtime/docs/TASK-STORAGE.md#facade-配置)复用业务库、使用默认 SQLite 文件或进程内存 | 编入对应 Task 驱动，连接同一个 PostgreSQL、MySQL、TiDB、Redis 或 Valkey 库，共用 `tasks.storage.namespace`，同步维护开关和队列启停 |
| Auth、Session、Cache、限流、可靠推送、状态机 | 默认进程内内存实现 | 开启 `cluster-backends` feature（展开 `redis` 与各 `*-redis` 后端），注册 `RedisPlugin` 并设 `backend = "redis"`（别名 `"valkey"`）。Auth、Session、Cache、可靠推送与状态机也可选 `backend = "database"`（别名 `"sql"`） |
| 认证存储与复式账本 | 内存或单机文件 | `AuthPlugin::new().with_database(accounts)` 连共享 SQL；`LedgerPlugin` 开 `ledger-sql` 并设 `ledger.backend = "sql"` |
| Notify / Features / Settings | 单实例 `database.url` | 共用同一 SQL 业务库（Notify 按租约分摊 outbox，Features 与 Settings 按 `refresh_interval` 轮询同步） |
| Search、对象存储、Livecell | 内存引擎与本地目录可用 | Search 改用 `database` 或外部引擎；对象存储改配 `object_store.s3.*`；Livecell 上传写共享存储且各实例静态资产目录一致 |
| 公网安全与运维端口 | 回环监听可省略 | 业务端口离开回环必须注册 `SecurityPlugin`、显式设 `security.trusted_proxy.policy` 并配置独立 `server.management.bind` |

开启 `cluster-backends` 只会编入驱动。逐个修改插件的 `backend`，再用 `config show` 确认生效。若无持久 Task 存储或共享 SQL 业务库，多实例下的 `down` 和 `up` 会拒绝执行。

## 入口、调度与执行如何分开

扩容时按进程承担的职责估算容量。给 `web` 增加副本可以分担入口流量，但不会增加任务消费者。`worker` 跳过主业务入口，任务执行和调度仍分别受配置限制。任务和 Cron 都关闭时，依赖后台工作能力的插件也不会随入口扩容。

| 观察到的瓶颈 | 调整对象 | 上线后核对 |
| --- | --- | --- |
| 入站并发、长连接或请求体占用 | 入口副本和对应监听的限额 | 代理连接数、请求耗时、拒绝状态和请求体预算 |
| 持久队列增长 | 有执行权限且订阅目标队列的进程 | 存储中的待领任务下降，业务结果落库，重复副作用没有增加 |
| 只有定时触发停滞 | 调度实例、计划暂停状态和存储 | 观察下一次自动触发。一次手动触发只能证明任务能执行 |
| 后台独立接口不可达 | 目标实例角色、监听条件与端口 | 内部调用成功，公开入口没有意外开放同一路由 |

部署清单中的 `public` 和 `background` 是服务名。它们通过分项开关实现分工，详见[角色与实际监听](../../deploy/README.md#角色与实际监听)。

## 代码要核对的两处

### 按实例数放大的订阅

`#[on(E, every_process)]` 会让每次 `ctx.emit` 在每一个存活实例上各运行一次订阅函数，3 个实例就会发 3 封邮件或写 3 次库。框架禁止在 `every_process` 内提交 Task。扩容前按下表核对每个事件订阅者：

| 订阅目的 | 正确标注写法 | 投递语义与多实例行为 |
| --- | --- | --- |
| 清理或刷新各实例本机内存缓存/指标 | `#[on(E, every_process)]` | 每个存活实例各跑一次。投递不保证成功，某个节点繁忙或失联时丢弃它那一份。要求强一致的缓存直接用 Redis `Cache` |
| 轻量通知，全集群只需跑一次且允许偶发丢失 | 缺省 `#[on(E)]` | 仅在调用 `emit` 的当前实例执行一次（at-most-once），不随实例数放大 |
| 关键业务副作用（发邮件、记账、扣款），全集群必须跑且不丢 | `#[on(E, durable)]` | 自动转为持久 Task，至少执行一次。首参写 `&TaskCtx`，用 `ctx.delivery_key()` 去重（见 [Event 合同](../../crates/runtime/docs/EVENT.md#1-发布与投递)） |

### 跨实例才出现的结局

成员扩缩容、滚动发版或瞬时拥塞时，跨实例调用可能失败。错误分三类：`NotExecuted`（确定未执行，可退避重试）、`Indeterminate`（可能已执行，仅业务幂等时可重试）与 `Settled`（确定失败，不重试）。完整规格见 [SPEC 第 12 节](../reference/SPEC.md#12-有界接纳和错误语义)。

| 场景与返回结局 | 状态码 / 错误码 / 指标 | 分类 | 多节点触发原因与处置方式 |
| --- | --- | --- | --- |
| `Reject::PeerDead` | `503 peer_dead` | `NotExecuted` | 目标节点会话断开或不存在；退避重试 |
| `emit` / `broadcast` 部分节点繁忙仍返 `Ok` | 计入 `kxed_topic_partial_busy_total` / `kxed_event_drop_total` / `kxed_event_decode_reject_total` | 非错误 | 本机或任一对端收下即返 `Ok`。不要重发整条广播，已收下的节点会重复收到。必须送达的改用 `durable` 或持久存储 |
| 空房间 `broadcast` 返 `BroadcastError::Rejected` | `503 busy` / `peer_dead` | `NotExecuted` | 本机无订阅者且远端全部拒收；查在线用 `topic_members`，handler 内直接 `?` 转 503 即可 |
| `PushError::Unconfirmed` | `504 push_unconfirmed` | `Indeterminate` | 成员收敛期向候选节点推送时超时或断连，消息可能已送达。业务没有去重时不要原样重发 |
| 离线 `push` 返 `PushError::Rejected(Busy)` | `503 busy`（带 `Retry-After: 1`） | `NotExecuted` | 收敛期内，同一离线 `uid` 在 1 秒内已探测 4 次，仍未收齐 `NoRoute`。消息未发出，按退避重试（见 [Presence 合同](../../crates/runtime/docs/PRESENCE.md#1-presencepush-和-broadcast)） |
| `disconnect_user` 计数与 `Busy` | `503 busy` | `NotExecuted` | 返回值只统计本进程关掉的连接数。有存活节点未收下通知时返 `Busy`，此时本机连接已关，可以原样重试（见 [断开用户](../reference/WEBSOCKET.md#断开用户)） |
| Livecell `publish` / `broadcast` / `notify` 返回值 | 远端拒收计 `kxed_livecell_relay_total{target="notify",outcome="rejected"}` | 非错误 | 返回计数只含本进程命中的页面或会话。发往其余节点的部分异步进行，不保证送达。必须送达的通知用 `NotifyPlugin` 站内信 |
| Livecell 通知动作跨节点转交错误 | `409 livecell_outcome_unknown` / `503 livecell_unavailable` / `404 livecell_session_not_found` | `Indeterminate` / `NotExecuted` / `Settled` | 分别对应 `OutcomeUnknown`（超时未知，先核状态）、`Addressing`（未执行，可重试）与 `SessionNotFound`（会话已失效，重挂页面） |
| `dispatch` / `Resident` 连接中断或应答超限 | `502 dispatch_interrupted` / `resident_interrupted`（应答超限为 `*_reply_undeliverable`） | `Indeterminate` | 请求已发往执行节点但连接中断或回包超限；仅当目标函数幂等时重试 |
| 滚动升级期 `dispatch` / `Resident` 版本差异 | `503 dispatch_unavailable` / `resident_not_registered`；参数不兼容返 `500 dispatch_decode_failed` | `NotExecuted` / `Settled` | 新节点调用旧节点尚未注册的名字返 503，计 `kxed_dispatch_schema_mismatch_total{reason}`，退避重试到升级完成即可恢复。新增字段漏标 `#[serde(default)]` 返 500（见 [SPEC 第 7.10 节](../reference/SPEC.md#710-载荷编码与兼容)） |
| `Resident` 放置未达多数派（`Unavailable`） | `503 resident_unavailable` | `NotExecuted` | 存活且同意的节点数低于 quorum，或总节点数超过 32。结合 `/readyz` 的 `placement degraded` 排查网络 |
| Split 拓扑无执行节点（`NoExecutor`） | `503 task_no_executor` / `dispatch_no_executor` | `NotExecuted` | `public` 接入节点禁用了本机执行且当前无存活 `background` 工作节点；恢复工作节点后重提 |
| `Task` 远端执行未知或亲和目标拒绝 | 计 `kxed_task_attempt_total{outcome="indeterminate"}` / `kxed_task_remote_execute_total{outcome="affinity_unavailable"}` | `Indeterminate` / `NotExecuted` | 默认 `RetryPolicy::none()` 不自动重试；幂等任务可配 `.idempotent()` 或 `retry = "at_least_once"`（见 [Task 第 7 节](../../crates/runtime/docs/TASK.md#7-n1n1fabric-adapter-和-durability)） |
| 显式内存 Task / Cron 跨节点控制与格式演进 | `503 task_owner_unavailable`；旧进程遇到新格式计 `kxed_task_unexplained_records_total{outcome="foreign_format"}` | `NotExecuted` | 查不到其他节点上的内存任务时，换成持久存储。取消 Cron 返 503 时可以原样重试。未知格式的处理见表后 |
| Presence 在线查询（`topic_members` / `topic_presence`） | 繁忙返 `503 presence_topic_members_busy` | `NotExecuted` | `topic_members` 把超时的节点数记入 `unreachable`，不代表这些节点上的用户离线。`topic_presence` 读本机副本，更新会短暂滞后。两者单次最多返回 1024 人 |

旧进程遇到未知格式的任务时不执行，等租约到期后由新节点处理。废弃格式的任务用 `task list/cancel --foreign-format` 清理。

## 进程内数据的判定

满足以下任一条件时，启动预检与正式启动都会检查下表中的 13 项：

- 配置了 `fabric.seeds`，或选择 `"multicast"` / `"storage"` / `"seeds"` 发现方式。
- 设置了 `server.multi_process = true`。
- 使用拆分角色 `server.role = "web"` / `"worker"`。

通过 `with_store` / `with_backend` 等显式注入的内存或本机目录实现也在检查范围内。命中时切换为共享后端。确实允许各实例保有独立数据时，才在 `fabric.allow_process_local` 数组中写入对应名字。

| 名字 | 进程内实现 | 按实例分裂的后果 | 生产共享方案 |
| --- | --- | --- | --- |
| `session` | `SessionPlugin::new()` 默认 Moka 存储 | 请求落到其他实例即丢失登录会话 | 开 `session-redis`（或 `cluster-backends`）配 `RedisPlugin` + `session.backend = "redis"`；或配 `SeaOrmPlugin` + `session.backend = "database"`（Fly 可直接用 `FlyAccountPlugin::seaorm`） |
| `cache` | `CachePlugin::new()` 默认 Moka 缓存 | 缓存命中率按实例数稀释，单机失效不通知其他实例 | 开 `cache-redis`（或 `cluster-backends`）注册 `RedisPlugin` 设 `cache.backend = "redis"`（别名 `"valkey"`），或开 `cache-sql` 注册 `SeaOrmPlugin` 设 `cache.backend = "database"`（别名 `"sql"`） |
| `rate_limit` | `SecurityPlugin` 内存令牌桶。未装 `SecurityPlugin` 时，是 `AuthPlugin` 的进程内登录/TOTP/密码确认失败计数（`AUTH_SOURCE_QUOTA`、`AUTH_IDENTIFIER_SOURCE_QUOTA`、`AUTH_IDENTIFIER_QUOTA`、`TWO_FACTOR_QUOTA`、`PASSWORD_CONFIRMATION_QUOTA`） | 攻击者轮流访问 N 个实例，可获得 N 倍的请求与口令猜测配额 | 开 `security-redis`（或 `cluster-backends`），同时注册 `SecurityPlugin` 与 `RedisPlugin`，设 `security.rate_limit.backend = "redis"` |
| `task_storage` | 内存 SQLite 或相对路径 SQLite 文件 | 内存 SQLite 随进程退出丢失。文件按各进程的工作目录解析，重启后可保留，但不同实例可能各有一份队列、结果和 Cron | 先[核对旧队列](../../crates/runtime/docs/TASK-STORAGE.md#检查实际后端和恢复任务)，再将所有实例切到同一持久库和命名空间 |
| `search` | `MemoryEngine` 进程内存索引 | 索引写入仅在本实例可见 | 设 `search.engine = "database"` 或接入外部检索引擎 |
| `auth` | `MemoryAuthStore`、内存 `OAuthProviderStore` 或连内存 SQLite 的 SQL 认证存储 | 跨实例不认已签发 Token 与 OAuth 授权，吊销仅在本机生效 | 开 `auth-redis`（或 `cluster-backends`），注册 `RedisPlugin` 并设 `backend = "redis"` / `"valkey"`；或配 `SeaOrmPlugin` 连接共享 SQL 数据库 |
| `identity` | `IdentityPlugin::with_memory()` 的 `MemoryIdentityStore` | 跨实例不认已注册主体与已签发会话，改密、冻结或撤权仅在本机生效 | 开 `identity-sql` 并配 `seaorm-postgres` / `seaorm-mysql`（或 `identity-postgres` / `identity-mysql`），注册 `SeaOrmPlugin` 并用 `IdentityPlugin::with_sql()` 连接共享业务库（见 [统一身份](../../crates/plugins/docs/IDENTITY.md)） |
| `object_store` | `ObjectStorePlugin::memory()` 或本机 `object_store.local.root` | 上传文件在其他实例读取 404，且无法签发 S3 `signed_url` | 使用 `ObjectStorePlugin::new()` 配置 `object_store.s3.*` 连接 S3 兼容对象存储（见 [对象存储](../../crates/plugins/docs/OBJECT-STORE.md)） |
| `reliable_push` | `ReliablePushPlugin::new()` 进程内存重放缓冲或连内存 SQLite 的 SQL 后端 | 客户端断线重连到另一实例时无法按 `resume_from` 补发漏帧 | 开 `reliable-push-redis`（或 `cluster-backends`）注册 `RedisPlugin` 设 `reliable_push.backend = "redis"`（别名 `"valkey"`），或开 `reliable-push-sql` 注册 `SeaOrmPlugin` 连共享数据库并设 `reliable_push.backend = "database"`（别名 `"sql"`）（见 [可靠推送](../../crates/plugins/docs/RELIABLE-PUSH.md)） |
| `ledger` | `LedgerPlugin::new()` 的 `memory` 内存存储或 `wal` 本机日志目录 | 跨实例无法共享账本状态，切主后无法恢复历史余额与流水 | 开 `ledger-sql` 与 `seaorm-postgres` / `seaorm-sqlite`，注册 `SeaOrmPlugin` 并设 `ledger.backend = "sql"`（见 [复式账本](../../crates/plugins/docs/LEDGER.md)） |
| `state_machine` | `StateMachinePlugin::new()` 的 `memory` 内存适配器 | 各实例状态转移、乐观锁版本与幂等重放记录互不相通 | 开 `state-machine-redis`（或 `cluster-backends`）注册 `RedisPlugin` 并设 `state_machine.backend = "redis"`；或配 `SeaOrmPlugin` 设 `state_machine.backend = "database"`（见 [持久化状态机](../../crates/plugins/docs/STATE-MACHINE.md)） |
| `batch_ingest` | `BatchIngestPlugin::new()` 的 `memory` 内存攒批缓冲 | 未刷盘批次留在单进程内存，进程被 `kill -9` 时丢失且无法由其他实例接管 | 开 `batch-ingest-redis`（或 `cluster-backends`），注册 `RedisPlugin` 并设 `batch_ingest.backend = "redis"`（见 [攒批写入](../../crates/plugins/docs/BATCH-INGEST.md)） |
| `domain_events` | `DomainEventsPlugin` 默认内存 `MemoryDomainEventStore` | Outbox 待发记录、Inbox 去重表与水位留在单机内存，重启即丢且 `web` 与 `worker` 无法互通 | 开 `domain-events-sql` 并注册 `SeaOrmPlugin` 连接共享业务库（见 [跨服务领域事件](../../crates/plugins/docs/DOMAIN-EVENTS.md)） |

独立进程在运行中加入集群时不会自动切换存储。检查告警和 `kxed_session_store_degraded`、`kxed_cache_degraded`、`kxed_task_storage_degraded`。作为种子的首个节点还要固定 `fabric.cluster.bind` 端口。

`backend = "memory"` 下，普通 Task 依靠 Fabric 向所属进程查询或发送控制请求。该模式能通过 `task_storage` 预检，指标也为 0，进程退出后任务仍会丢失。绝对路径 SQLite 同样不触发这项检查，各主机的同名路径可能指向不同文件。持久事件订阅和 `fabric.discovery.mode = "storage"` 各有额外的存储要求，见[集群预检](../../crates/runtime/docs/TASK-STORAGE.md#集群预检)。

即使允许进程内限流，`kxed_security_rate_limit_process_local_clustered` 仍会显示 `1`。每个实例都有一份配额，集群总量随实例数增加。

## Cache 后端对照

业务代码统一调用 `Cache` 句柄，切换 `cache.backend` 无需改代码（详见 [Cache 说明](../../crates/plugins/docs/CACHE.md#redis-后端)）：

| 维度 | 进程内 Moka（`"memory"`，默认） | 集群共享 Redis（`"redis"`） |
| --- | --- | --- |
| 可见范围与容量 | 仅本进程可见；受 `cache.max_capacity_bytes` 与 `cache.max_entries` 双重约束 | 全集群共享；受 Redis `maxmemory` 与单值上限 `cache.redis.max_value_bytes` 约束 |
| 过期时间要求 | `time_to_live` 与 `time_to_idle` 均可省略 | 至少配置其中一项（写入附带 `PX`），否则启动报错 |
| 原子计数与去重（`increment` / `insert_if_absent`） | 仅单实例内互斥累加 | 全集群 `SET NX PX` / 单键原子 Lua 计数；网络超时或断连返 `504 Indeterminate`，操作可能已生效，不能直接重发 |
| 分布式锁（`try_lock` / `run_exclusive`） | 单实例最多 65536 把内存锁（满表返 `503 Unavailable`） | 全集群互斥锁；共用 Redis 实例必须设 `maxmemory-policy noeviction` 防锁键被驱逐 |
| 全量失效与停机（`invalidate_all` / shutdown） | 立即清空本机内存；停机释放 | 自增全局 generation 键（其他节点最迟经 `cache.redis.generation_refresh_interval` 生效）；停机保留共享数据 |

## 32 个活进程上限

稳态副本数加上滚动更新的 `maxSurge` 不能超过 32。超过上限时，`kxed_fabric_over_capacity` 变为 `1`，触发 `KxedFabricOverCapacity`。

| 对象 | 第 33 个实例加入后 |
| --- | --- |
| 原有实例 | HTTP、WebSocket、持久任务和就绪探针继续工作 |
| Resident 与内存 Cron | 暂停新激活和接管，返回 `Unavailable` |
| 多出的实例 | `/readyz` 返回 503，不能接收流量 |

先撤掉多余实例，再确认指标和就绪状态恢复。[容量测试 O7](../../benchmark/docs/BENCH.md#34-多进程-fabric-门禁)覆盖这一过程。

## 多实例长任务滚动发布

耗时数分钟的任务应保存检查点，避免重启后从头执行。使用 `split` 分开入口进程和后台进程时，先确认 `2 × quorum > sum(replicas + maxSurge)` 且实例总数不超过上限。

1. 启动新实例并等待就绪。容量允许时可用 `maxSurge: 1`、`maxUnavailable: 0`。
2. 向旧实例的内网管理端口发送 `POST /drain/tasks`，停止领取任务和触发 Cron。
3. 任务收到 `ctx.drain_token()` 信号后保存进度，调用 `ctx.yield_for_handoff(&state).await` 归还租约。接手的实例通过 `ctx.last_checkpoint()` 续跑，不增加重试次数。
4. 轮询 `GET /drain/tasks`，确认 `draining` 为 `true` 且 `in_flight` 为 `0`，再发送 SIGTERM。

若发布中断且旧实例还未停机，在旧实例上运行 `./app drain --resume`，再用 `./app drain --status` 确认 `draining` 已变为 `false`。如果恢复请求返回 409，旧实例已经开始停机，需要补充可用实例。

排空时间过长时，先检查任务是否响应信号，再核对参与排空的插件批次。命令等待超时不会自动恢复领取。见[任务排空与恢复](OPERATIONS.md#任务排空与恢复)和[超时、重试和幂等](../../crates/runtime/docs/TASK.md#4-deadlineretry-和幂等)。

### `BackgroundDrain` 排空覆盖清单

向管理端口发送 `POST /drain/tasks` 后，下表的后台循环都停止领取新批次，在途工作计入 `GET /drain/tasks` 的 `in_flight`。调用 `DELETE /drain/tasks`（或 `./app drain --resume`）后，它们一起恢复：

| 组件 | 受控后台循环 | 运行角色范围 |
| --- | --- | --- |
| Task / Cron | 普通任务、图任务 root、Cron 调度与过期清理 | `all`、`worker` |
| `DomainEventsPlugin` | 领域事件 Outbox Relay | `all`、`worker` |
| `BatchIngestPlugin` | Redis 后端的消费与刷盘循环 | 全部角色 |
| `NotifyPlugin` | `NotifyRelay`（站内信与外部通知 Outbox 投递） | `all`、`worker` |
| `SearchPlugin` | `SyncRelay`（搜索索引 Outbox 同步） | `all`、`worker` |
| `RollupsPlugin` | `rollups-scheduler`（增量预聚合刻度与按天调度） | `all`、`worker` |
| `AuthPlugin` | `auth-session-cleanup`（过期会话与令牌清理） | `all`、`worker` |
| `IdentityPlugin` | `identity-cleanup`（过期访客与会话清理；只读 `identity-settings-sync` 在全角色持续运行） | `all`、`worker` |
| `OAuthProviderPlugin` | `oauth-provider-logout-relay` 与 `oauth-provider-cleanup` | `all`、`worker` |

签名出站 Webhook 的投递循环由应用调用 `SignedWebhookOutbox::run(cancel)` 启动，`/drain/tasks` 不会暂停它。需要在发布前停止投递时，由应用取消传入的 `cancel`。见 [Webhook](../../crates/plugins/docs/WEBHOOK.md)。

## 扩容步骤

1. 按[部署环境](../reference/CONFIGURATION.md#最少配置)选择节点发现方式，统一集群密钥、预期节点数、`app.key` 和 `app.url`。
2. 用 `./app about` 比对各节点的 `features` 和 `task_storage`。`task_storage` 只显示后端类型，实际库和 `tasks.storage.namespace` 要另行核对。确认各节点一致后，在各节点用 `./app task show <TaskId>` 查询同一条未过期的已知任务。核对时留意以下情况：
   - 复用 PostgreSQL 业务库时，需同时启用 `seaorm-postgres` 和 `task-postgres`。
   - 显式设了 `tasks.storage.backend = "memory"` 时，只改 URL 不生效。
   - MySQL 多主分流可能引发 `task_transaction_database_mismatch`，详见[库身份](../reference/GLOSSARY.md#db-identity)。
3. 根据[对照表](#扩容前后对照)切换共享存储。Livecell 还要检查[上传和静态资源](../../deploy/README.md#livecell-多进程)。
4. 检查[每个进程都执行的订阅和跨节点重试](#代码要核对的两处)。
5. 在各节点运行 `./app config check`。比对输出的 `cluster_consistent:` 行。指纹不一致时停止扩容，按[配置优先级](../reference/CONFIGURATION.md#来源与优先级)排查。动态创建的插件仍需在启动时验证。

以下两种方式任选一种，主机名和应用名换成实际值。

**EC2**

```bash
for host in app-1 app-2 app-3; do
  echo "$host"
  ssh "$host" sudo /opt/kxed/bin/kxed-command.sh config check | grep '^cluster_consistent:'
done
```

**Kubernetes**

```bash
app=kxed-example-full-backend
for pod in $(kubectl -n kxed get pods -l "app.kubernetes.io/name=$app" -o name); do
  echo "$pod"
  kubectl -n kxed exec "$pod" -- "/usr/local/bin/$app" config check | grep '^cluster_consistent:'
done
```

### 验证和回退

每个节点都应输出相同指纹。没有输出时，去掉 `grep` 查看完整错误。先启动一个新实例，验证业务读写，再逐步增加流量。

扩容后检查 `/metrics`。`kxed_fabric_live_nodes` 应等于目标实例数，`kxed_placement_primed` 为 `1`，相关 `*_degraded` 为 `0`。不满足时暂停切流，核对共享后端和密钥，必要时按[回退步骤](../../deploy/RECOVERY.md)恢复。

## 跨应用内网互联

Fabric 连接同一应用的多个实例。网关调用计费服务等跨应用场景，使用 [MeshPlugin](../../crates/plugins/docs/MESH.md)。在 `[mesh]` 中配置独立私网监听 `bind`、共享密钥 `psk`、`allow_peers`、`allow_ips` 和 `peers.<slug>`（多副本直连可使用 `dial_mode = "all"`）。
