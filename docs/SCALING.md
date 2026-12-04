# 扩容指南

本文提供将 kxed 应用从单实例（`N=1`）平滑扩容到多实例集群（`N>1`，上限 32 个活实例）的配置改造清单、两项代码核查点与上线验收命令。业务 [Procedure](PROCEDURE.md)、HTTP handler 与 Resident 逻辑一行不改，只需先选定 Fabric 组网方式（`multicast` / `storage` / `seeds`），再将进程内数据面切到共享后端（底层规格见 [SPEC 第 10 节](SPEC.md#10-n1n1-和进程能力)，部署编排见 [部署指南](../deploy/README.md)）。

```mermaid
flowchart LR
    s1["1. 选 Fabric 组网方式与 PSK"] --> s2["2. 切 PostgreSQL / Redis / S3 共享后端"]
    s2 --> s3["3. 核查 every_process 与跨节点错误"]
    s3 --> s4["4. 跑 config check 比对指纹并灰度验收"]
```

## 扩容前后对照

| 配置面 | 单实例（`N=1`） | 多实例集群（`N>1`） |
| --- | --- | --- |
| Fabric 组网方式与发现 | `fabric.discovery.mode = "none"`（默认），回环临时端口免配置 | 先按环境三选一：`fabric.discovery.mode = "multicast"`（本机/局域网加密组播）、`"storage"`（云 VPC 复用共享 SQL/Redis 控制表）或 `"seeds"` 搭配 `fabric.seeds`（K8s/固定种子）；跨机监听 `0.0.0.0` 时配 `fabric.advertise_cidr = "private"` 或 `fabric.pod_ip` |
| 集群密钥与规模 | 回环免配 | 离开回环必填同一份 `fabric.psk`（>= 32 字节），设 `fabric.placement.expected_nodes` 为稳态实例数以计算多数派 quorum |
| 应用主密钥与站点 URL | 单实例自洽即可 | 全实例必须统一 `app.key`、`app.previous_keys` 与 `app.url`（[集群一致键](CONFIGURATION.md#集群一致键)），确保跨实例验签与加解密互通 |
| Task 存储与维护控制 | 默认复用非内存 SQL 业务库、`kxed-tasks.sqlite` 或内存 | 共用 PostgreSQL / MySQL / TiDB / Redis 及同一 `tasks.storage.namespace`（维护开关 `down`/`up` 与队列启停随之全集群同步） |
| Auth、Session、Cache、限流、可靠推送、状态机 | 默认进程内内存实现 | 开启 `cluster-backends` feature（展开 `redis` 与各 `*-redis` 后端），注册 `RedisPlugin` 并设 `backend = "redis"`（别名 `"valkey"`）；Auth、Session、Cache 与状态机也可选 `backend = "database"`（别名 `"sql"`） |
| 认证存储与复式账本 | 内存或单机文件 | `AuthPlugin::new().with_database(accounts)` 连共享 SQL；`LedgerPlugin` 开 `ledger-sql` 并设 `ledger.backend = "sql"` |
| Notify / Features / Settings | 单实例 `database.url` | 共用同一 SQL 业务库（Notify 按租约分摊 outbox，Features 与 Settings 按 `refresh_interval` 轮询同步） |
| Search、对象存储、Livecell | 内存引擎与本地目录可用 | Search 改用 `database` 或外部引擎；对象存储改配 `object_store.s3.*`；Livecell 上传写共享存储且各实例静态资产目录一致 |
| 公网安全与运维端口 | 回环监听可省略 | 业务端口离开回环必须注册 `SecurityPlugin`、显式设 `security.trusted_proxy.policy` 并配置独立 `server.management.bind` |

> [!NOTE]
> `cluster-backends` 汇总 feature 会同时编入 `redis`、`task-redis`、`auth-redis`、`session-redis`、`cache-redis`、`security-redis`、`state-machine-redis`、`reliable-push-redis`、`batch-ingest-redis` 与 `mesh-iam-redis`，但各插件的 `backend` 配置默认值仍为 `"memory"`，必须在配置文件中显式改为 `"redis"`（或 SQL）。若应用既无持久 Task 存储也无共享 SQL 业务库，`down` / `up` 维护命令在多实例配置下会直接拒绝执行。

## 代码要核对的两处

### 按实例数放大的订阅

`#[on(E, every_process)]` 会让每次 `ctx.emit` 在**每一个存活实例**上各运行一次订阅函数（3 个实例就会发 3 封邮件或写 3 次库，且框架禁止在 `every_process` 内提交 Task）。扩容前按下表核对每个事件订阅者：

| 订阅目的 | 正确标注写法 | 投递语义与多实例行为 |
| --- | --- | --- |
| 清理或刷新各实例本机内存缓存/指标 | `#[on(E, every_process)]` | 每个存活实例各跑一次（尽力投递，单节点繁忙或失联时丢弃该份；强一致缓存请直接用 Redis `Cache`） |
| 轻量通知，全集群只需跑一次且允许偶发丢失 | 缺省 `#[on(E)]` | 仅在调用 `emit` 的当前实例执行一次（at-most-once），不随实例数放大 |
| 关键业务副作用（发邮件、记账、扣款），全集群必须跑且不丢 | `#[on(E, durable)]` | 自动转为持久 Task 至少执行一次；首参写 `&TaskCtx` 并用 `ctx.delivery_key()` 做幂等保护（见 [Event 合同](../crates/runtime/docs/EVENT.md#1-发布与投递)） |

### 跨实例才出现的结局

多实例运行期遇到成员扩缩容、滚动发版或瞬时拥塞时，跨实例调用会返回明确的错误分类：`NotExecuted`（确定未执行，可安全退避重试）、`Indeterminate`（可能已执行，仅业务幂等时可重试）与 `Settled`（确定失败，不重试）。完整规格见 [SPEC 第 12 节](SPEC.md#12-有界接纳和错误语义)。

| 场景与返回结局 | 状态码 / 错误码 / 指标 | 分类 | 多节点触发原因与处置方式 |
| --- | --- | --- | --- |
| `Reject::PeerDead` | `503 peer_dead` | `NotExecuted` | 目标节点会话断开或不存在；退避重试 |
| `emit` / `broadcast` 部分节点繁忙仍返 `Ok` | 计入 `kxed_topic_partial_busy_total` / `kxed_event_drop_total` / `kxed_event_decode_reject_total` | 非错误 | 本机或任一对端收下即返 `Ok`；切勿整单重发广播以免重复投递，必达逻辑改用 `durable` 或持久存储 |
| 空房间 `broadcast` 返 `BroadcastError::Rejected` | `503 busy` / `peer_dead` | `NotExecuted` | 本机无订阅者且远端全部拒收；查在线用 `topic_members`，handler 内直接 `?` 转 503 即可 |
| `PushError::Unconfirmed` | `504 push_unconfirmed` | `Indeterminate` | 成员收敛期向候选节点推送时超时或断连，消息可能已送达；切勿盲目原样重发 |
| 离线 `push` 返 `PushError::Rejected(Busy)` | `503 busy`（带 `Retry-After: 1`） | `NotExecuted` | 同一离线 `uid` 1 秒内收敛期探测满 4 次且尚未收齐 `NoRoute`；消息未发出，按退避重试（见 [Presence 合同](../crates/runtime/docs/PRESENCE.md#1-presencepush-和-broadcast)） |
| `disconnect_user` 计数与 `Busy` | `503 busy` | `NotExecuted` | 返回值仅统计本进程关掉的连接数；有存活节点未收下通知时返 `Busy`（本机已关，原样重试幂等，见 [断开用户](WEBSOCKET.md#断开用户)） |
| Livecell `publish` / `broadcast` / `notify` 返回值 | 远端拒收计 `kxed_livecell_relay_total{target="notify",outcome="rejected"}` | 非错误 | 返回计数仅含本进程命中的页面或会话，其余节点异步尽力扇出；必达通知请用 `NotifyPlugin` 站内信 |
| Livecell 通知动作跨节点转交错误 | `409 livecell_outcome_unknown` / `503 livecell_unavailable` / `404 livecell_session_not_found` | `Indeterminate` / `NotExecuted` / `Settled` | 分别对应 `OutcomeUnknown`（超时未知，先核状态）、`Addressing`（未执行，可重试）与 `SessionNotFound`（会话已失效，重挂页面） |
| `dispatch` / `Resident` 连接中断或应答超限 | `502 dispatch_interrupted` / `resident_interrupted`（应答超限为 `*_reply_undeliverable`） | `Indeterminate` | 请求已发往执行节点但连接中断或回包超限；仅当目标函数幂等时重试 |
| 滚动升级期 `dispatch` / `Resident` 版本差异 | `503 dispatch_unavailable` / `resident_not_registered`；参数不兼容返 `500 dispatch_decode_failed` | `NotExecuted` / `Settled` | 新节点调旧节点尚未注册的名字返 503（计 `kxed_dispatch_schema_mismatch_total{reason}`，退避等升级完恢复）；新增字段漏标 `#[serde(default)]` 返 500（见 [SPEC 第 7.10 节](SPEC.md#710-载荷编码与兼容)） |
| `Resident` 放置未达多数派（`Unavailable`） | `503 resident_unavailable` | `NotExecuted` | 存活同意节点低于 quorum 或总节点超 32；结合 `/readyz` 的 `placement degraded` 排查网络 |
| Split 拓扑无执行节点（`NoExecutor`） | `503 task_no_executor` / `dispatch_no_executor` | `NotExecuted` | `public` 接入节点禁用了本机执行且当前无存活 `background` 工作节点；恢复工作节点后重提 |
| `Task` 远端执行未知或亲和目标拒绝 | 计 `kxed_task_attempt_total{outcome="indeterminate"}` / `kxed_task_remote_execute_total{outcome="affinity_unavailable"}` | `Indeterminate` / `NotExecuted` | 默认 `RetryPolicy::none()` 不自动重试；幂等任务可配 `.idempotent()` 或 `retry = "at_least_once"`（见 [Task 第 7 节](../crates/runtime/docs/TASK.md#7-n1n1fabric-adapter-和-durability)） |
| 显式内存 Task / Cron 跨节点控制与格式演进 | `503 task_owner_unavailable`；旧进程遇到新格式计 `kxed_task_unexplained_records_total{outcome="foreign_format"}` | `NotExecuted` | 内存任务跨节点状态不可达时换持久存储；Cron 取消返 503 原样重试幂等；未知格式任务租约到期自动交由新节点处理（废弃格式用 `task list/cancel --foreign-format` 清理） |
| Presence 在线查询（`topic_members` / `topic_presence`） | 繁忙返 `503 presence_topic_members_busy` | `NotExecuted` | `topic_members` 超时节点记入 `unreachable`（非离线）；`topic_presence` 副本短暂最终一致且单次上限 1024 人 |

## 进程内数据的判定

配置了 `fabric.seeds` 或开启了 `fabric.discovery.mode`（`"multicast"` / `"storage"` / `"seeds"`）时，下表列出的 11 个数据面若仍停留在单机内存或本地目录实现，启动预检会直接报错拦截。部署方必须将其切换为共享后端，或在 `fabric.allow_process_local` 数组中显式写入对应名字承认按实例分裂：

| 名字 | 进程内实现 | 按实例分裂的后果 | 生产共享方案 |
| --- | --- | --- | --- |
| `session` | `SessionPlugin::new()` 默认 Moka 存储 | 请求落到其他实例即丢失登录会话 | 开 `session-redis`（或 `cluster-backends`）配 `RedisPlugin` + `session.backend = "redis"`；或配 `SeaOrmPlugin` + `session.backend = "database"`（Fly 可直接用 `FlyAccountPlugin::seaorm`） |
| `cache` | `CachePlugin::new()` 默认 Moka 缓存 | 缓存命中率按实例数稀释，单机失效不通知其他实例 | 开 `cache-redis`（或 `cluster-backends`）注册 `RedisPlugin` 设 `cache.backend = "redis"`（别名 `"valkey"`），或开 `cache-sql` 注册 `SeaOrmPlugin` 设 `cache.backend = "database"`（别名 `"sql"`） |
| `rate_limit` | `SecurityPlugin` 内存令牌桶，以及未装 `SecurityPlugin` 时 `AuthPlugin` 的进程内登录/TOTP/密码确认失败计数（`SOURCE_QUOTA`、`LOGIN_QUOTA`、`ACCOUNT_LOGIN_QUOTA`、`TWO_FACTOR_QUOTA`、`PASSWORD_CONFIRMATION_QUOTA`） | 攻击者轮询 N 个实例可获 N 倍请求与口令猜测配额 | 开 `security-redis`（或 `cluster-backends`），同时注册 `SecurityPlugin` 与 `RedisPlugin`，设 `security.rate_limit.backend = "redis"` |
| `task_storage` | 进程内存或相对路径 SQLite 文件 | 任务、结果与 Cron 在实例间不可见且随进程销毁 | 将 `tasks.storage.url`（或默认复用的 `database.url`）指向共享 PostgreSQL / MySQL / TiDB / Redis |
| `search` | `MemoryEngine` 进程内存索引 | 索引写入仅在本实例可见 | 设 `search.engine = "database"` 或接入外部检索引擎 |
| `auth` | `MemoryAuthStore` 或连内存 SQLite 的 `SqlAuthStore` | 跨实例不认已签发 Token，吊销仅在本机生效 | 开 `auth-redis`（或 `cluster-backends`），注册 `RedisPlugin` 并用 `AuthPlugin::new().with_redis(validator)`（或 `with_backend(validator)` 配 `auth.backend = "redis"` / `"valkey"`）；或开 `auth` + `seaorm-postgres` / `seaorm-mysql`，用 `AuthPlugin::new().with_database(accounts)`（或 `FlyAccountPlugin::seaorm`）连接共享数据库 |
| `object_store` | `ObjectStorePlugin::memory()` 或本机 `object_store.local.root` | 上传文件在其他实例读取 404，且无法签发 S3 `signed_url` | 使用 `ObjectStorePlugin::new()` 配置 `object_store.s3.*` 连接 S3 兼容对象存储（见 [对象存储](../crates/plugins/docs/OBJECT-STORE.md)） |
| `reliable_push` | `ReliablePushPlugin::new()` 进程内存重放缓冲或连内存 SQLite 的 SQL 后端 | 客户端断线重连到另一实例时无法按 `resume_from` 补发漏帧 | 开 `reliable-push-redis`（或 `cluster-backends`）注册 `RedisPlugin` 设 `reliable_push.backend = "redis"`（别名 `"valkey"`），或开 `reliable-push-sql` 注册 `SeaOrmPlugin` 连共享数据库并设 `reliable_push.backend = "database"`（别名 `"sql"`）（见 [可靠推送](../crates/plugins/docs/RELIABLE-PUSH.md)） |
| `ledger` | `LedgerPlugin::new()` 的 `memory` 内存存储或 `wal` 本机日志目录 | 跨实例无法共享账本状态，切主后无法恢复历史余额与流水 | 开 `ledger-sql` 与 `seaorm-postgres` / `seaorm-sqlite`，注册 `SeaOrmPlugin` 并设 `ledger.backend = "sql"`（见 [复式账本](../crates/plugins/docs/LEDGER.md)） |
| `state_machine` | `StateMachinePlugin::new()` 的 `memory` 内存适配器 | 各实例状态转移、乐观锁版本与幂等重放记录互不相通 | 开 `state-machine-redis`（或 `cluster-backends`）注册 `RedisPlugin` 并设 `state_machine.backend = "redis"`；或配 `SeaOrmPlugin` 设 `state_machine.backend = "database"`（见 [持久化状态机](../crates/plugins/docs/STATE-MACHINE.md)） |
| `batch_ingest` | `BatchIngestPlugin::new()` 的 `memory` 内存攒批缓冲 | 未刷盘批次留在单进程内存，进程被 `kill -9` 时丢失且无法由其他实例接管 | 开 `batch-ingest-redis`（或 `cluster-backends`），注册 `RedisPlugin` 并设 `batch_ingest.backend = "redis"`（见 [攒批写入](../crates/plugins/docs/BATCH-INGEST.md)） |

未配置 `fabric.seeds` 且未开启 `fabric.discovery.mode` 的独立实例（注意：充当其他实例 seed 的首节点必须显式固定 `fabric.cluster.bind` 端口）若在运行期被其他实例拉入集群且未声明承认，实例保持在线但会打 warn 日志并将 `kxed_session_store_degraded`、`kxed_cache_degraded`、`kxed_task_storage_degraded` 等降级指标置 `1`（即使列入 `fabric.allow_process_local` 豁免，限流指标 `kxed_security_rate_limit_process_local_clustered` 仍保持 `1` 以提示 N 倍配额）。

## Cache 后端对照

业务代码统一调用 `Cache` 句柄，切换 `cache.backend` 无需改代码（详见 [Cache 说明](../crates/plugins/docs/CACHE.md#redis-后端)）：

| 维度 | 进程内 Moka（`"memory"`，默认） | 集群共享 Redis（`"redis"`） |
| --- | --- | --- |
| 可见范围与容量 | 仅本进程可见；受 `cache.max_capacity_bytes` 与 `cache.max_entries` 双重约束 | 全集群共享；受 Redis `maxmemory` 与单值上限 `cache.redis.max_value_bytes` 约束 |
| 过期时间要求 | `time_to_live` 与 `time_to_idle` 均可省略 | 至少配置其中一项（写入附带 `PX`），否则启动报错 |
| 原子计数与去重（`increment` / `insert_if_absent`） | 仅单实例内互斥累加 | 全集群 `SET NX PX` / `MULTI + INCRBY`；网络超时断连返 `504 Indeterminate`，不可盲目重发 |
| 分布式锁（`try_lock` / `run_exclusive`） | 单实例最多 65536 把内存锁（满表返 `503 Unavailable`） | 全集群互斥锁；共用 Redis 实例必须设 `maxmemory-policy noeviction` 防锁键被驱逐 |
| 全量失效与停机（`invalidate_all` / shutdown） | 立即清空本机内存；停机释放 | 自增全局 generation 键（其他节点最迟经 `cache.redis.generation_refresh_interval` 生效）；停机保留共享数据 |

## 32 个活进程上限

Fabric 采用全网状连接与 O(N²) 放置探针，单集群硬上限为 **32 个活实例**（每实例最多维护 31 条远端会话）：

- **超限安全保护**：当第 33 个实例加入时，`kxed_fabric_over_capacity` 置 `1` 并触发 `KxedFabricOverCapacity` 告警；前 32 个已在线实例的 HTTP、WebSocket、持久 Task/Cron 与 `/readyz` 保持正常，Resident 与内存 Cron 暂停新激活/接管（返 `Unavailable`），第 33 个实例 `/readyz` 保持 `503` 不接流量，待多余实例退出后自动恢复（经 [BENCH O7](../benchmark/docs/BENCH.md#34-多进程-fabric-门禁) 33 进程故障注入验证）。
- **滚动发布容量预留**：稳态副本数加上滚动升级的 `maxSurge` 峰值总数不得超过 32。

## 多实例长任务滚动发布

运行耗时数分钟以上的长任务时，直接发送 SIGTERM 等待 30s 租约过期会拖慢发布或导致任务中断。推荐结合 `split` 拓扑与协作式交还原语完成秒级无缝接力（详见 [TASK 第 4 节](../crates/runtime/docs/TASK.md#4-deadlineretry-和幂等)）：

- **拆分执行面与滚动预算**：采用 `split` 拓扑将公网入口（`public`）与后台执行（`background`）解耦；在满足 `2 × quorum > sum(replicas + maxSurge)` 且总实例数不超过 32 的前提下，为工作负载配置 `maxSurge: 1`、`maxUnavailable: 0`，确保新版本实例先就绪接手。
- **阶段 1（管理端口预排空）**：向待下线旧实例的内网管理端口（`server.management.bind`，严禁暴露公网）发送 `POST /drain/tasks`，立即停止领取新任务与 Cron 触发，并激活在途任务的 `ctx.drain_token()`。长任务检测到 `ctx.is_draining()` 后保存检查点并调用 `ctx.yield_for_handoff(&state).await`，零延迟释放租约退回 `Queued`，由新实例在秒级内读回 `ctx.last_checkpoint()` 续跑，且不消耗业务 `attempt` 重试次数。
- **阶段 2（轮询归零再停机）**：轮询旧实例管理端口 `GET /drain/tasks`，待返回 `{"draining": true, "in_flight": 0}` 后再发送 SIGTERM 结束进程；若直接进入 SIGTERM 优雅停机，框架同样会自动触发 `drain_token()` 协作交还。

## 扩容步骤

1. **选定 Fabric 组网方式并配置私网密钥**：在 `fabric.discovery.mode` 中按环境选 `"multicast"`、`"storage"` 或 `"seeds"`（搭配 `fabric.seeds`），为跨机节点配 `fabric.cluster.bind`、`fabric.advertise_cidr` 与 `fabric.psk`，设好 `fabric.placement.expected_nodes`，并统一 `app.key` 与 `app.url`。
2. **接入共享数据库与 Task 队列**：启用 `task-postgres`、`task-mysql` 或 `task-redis`（使用 MySQL 时全集群须指向同一主库，不可经多主代理分流连接以免触发 `500 task_transaction_database_mismatch`，见 [库身份](GLOSSARY.md#db-identity)）。
3. **切换 Redis、SQL 与对象存储**：启用 `cluster-backends`，注册 `RedisPlugin` 并将用到的 `session`、`cache`、`security.rate_limit`、`reliable_push`、`state_machine` 的 `backend` 设为 `"redis"`（或按需走共享 SQL）；Livecell 应用同步核对 [共享上传与静态资产](../deploy/README.md#livecell-多进程)。
4. **复核两处业务代码**：检查全部 `#[on(E, every_process)]` 订阅者与跨实例 `Indeterminate` 错误处理逻辑。
5. **比对全集群配置一致性指纹**：在各台主机或 Pod 内运行 `config check`，确保 `cluster_consistent:` 行完全一致（`App::plugins_with` 动态构造的存储在下一步真实启动时核验，见 [配置预检](CONFIGURATION.md#配置预检)）：

```bash
app=kxed-example-full-backend
# EC2 主机巡检
for host in app-1 app-2 app-3; do
  ssh "$host" sudo /opt/kxed/bin/kxed-command.sh config check | grep '^cluster_consistent:' > "fingerprint-$host.txt"
done
# Kubernetes Pod 巡检
for pod in $(kubectl -n kxed get pods -l "app.kubernetes.io/name=$app" -o name); do
  kubectl -n kxed exec "$pod" -- "/usr/local/bin/$app" config check | grep '^cluster_consistent:' > "fingerprint-${pod#pod/}.txt"
done
for file in fingerprint-*.txt; do diff -u "$(ls fingerprint-*.txt | head -n 1)" "$file"; done
```

6. **灰度上线与指标核验**：先起首实例确认无进程内数据面报错，全部实例拉起后核对 `/metrics` 中 `kxed_fabric_live_nodes == 实例数`、`kxed_placement_primed == 1` 且所有 `*_degraded == 0`，或执行 `./app stat --remote <a> --cluster` 汇总巡检。

> [!TIP]
> 增加实例提升的是整体并发接入与后台队列吞吐，不会自动把单个请求内的串行大循环拆到多机并行（单作业并行分片请使用 `Map` / `MapReduce`）。容量压测请在 Linux 容器或独立物理机上进行，基准与上限见 [当前性能结果](PERFORMANCE.md) 与 [容量与期限上限](LIMITS.md)。

## 跨应用内网互联

本文前文所述 `Fabric` 仅用于**同一应用**的多个实例组成集群（共享同一份二进制与 `app.slug`）。若同一私网内有多个**不同 `kxed` 应用**需要互相调用（例如网关服务调用计费或库存服务），请勿将不同应用混入同一 Fabric 集群，而应启用 `mesh` feature 并注册 `MeshPlugin`：

- 通过 `[mesh]` 配置主/旧预共享密钥（`psk` / `previous_psks`）、`allow_peers` 白名单与按需单向拨号 `peers.<slug>.urls`，建链后正反向完全对等。
- 在单条多路复用 WebSocket 长连接上直接发起同步 RPC、异步通知、全实例扇出与带信用背压的双向实时流，并自动联动 `Plugin::begin_drain` 滚动排水切流与指数退避重连，详见 [内网双向对等互联](../crates/plugins/docs/MESH.md)。
