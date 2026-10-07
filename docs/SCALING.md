# 扩容指南

一个 kxed 进程扩到多个进程时，业务代码不变，要换的是配置与数据源：Fabric 地址让进程互相发现，进程内的数据要换成共享存储或显式承认按进程分裂。本文按顺序列出要改的项、每项的判据与验证方法。

合同细节见 [SPEC 第 10 节](SPEC.md#10-n1n1-和进程能力)，部署清单见 [deploy](../deploy/README.md)，配置键见 [配置参考](CONFIGURATION.md)。

## 扩容前后对照

| 项目 | 单进程 | 多进程 |
|---|---|---|
| Fabric 地址 | 缺省回环加内核分配的临时端口，不需要配置 | `fabric.cluster.bind`、`fabric.cluster.advertise` 写私网地址，`fabric.seeds` 写至少一个其他进程的地址 |
| Fabric 密钥 | 回环上不需要 | 端点离开回环时必须配置 `fabric.psk`（至少 32 字节），全集群同一份 |
| 集群规模 | 不需要 | `fabric.placement.expected_nodes` 写稳态进程数，quorum 由它推出多数派 |
| Task 存储 | 缺省 SQLite 文件 | 共享的 PostgreSQL、MySQL、TiDB、Redis 或 Valkey，全部进程同一个 `tasks.storage.url` 与 `tasks.storage.namespace` |
| Session、Cache、限流 | 进程内实现 | 注册 `RedisPlugin` 并设 `redis.url`，三者的 `backend = "auto"` 自动选 Redis；session 也可以用 `SqlSessionStore` 存进共享数据库 |
| 认证记录 | 任意 `AuthStore` | 共享数据库上的 `SqlAuthStore`；`MemoryAuthStore` 与内存 SQLite 按下节判定 |
| Search | 任意引擎 | `search.engine = "memory"` 只适合单进程；多进程用 `database` 或外部引擎 |
| Livecell 上传与资产 | 本地目录 | `UploadHandler` 写全集群可读的共享存储；`livecell.assets.local_dir` 内容全集群一致 |
| 运维端口 | 回环上可省 | 业务端口离开回环时必须配置 `server.management.bind` |
| 来源采信 | 回环上可省 | 注册了 SecurityPlugin 而业务端口离开回环时，必须写 `security.trusted_proxy.policy` |

## 进程内数据的判定

下列六项落到进程内实现时，每个进程各存一份。框架不会悄悄把它们变成分布式状态，而是要求部署方二选一：换成共享存储，或在 `fabric.allow_process_local` 里显式承认按进程分裂。

| 名字 | 进程内实现 | 按进程分裂的后果 | 共享做法 |
|---|---|---|---|
| `session` | `SessionPlugin::new()` 的 Moka store | 用户落到另一个进程就读不到会话，等于掉线 | `redis.url` 加 `session.backend = "auto"`，或 `SessionPlugin::sql(SqlSessionStore::new(..))` |
| `cache` | `CachePlugin::new()` 的 Moka cache | 命中率按进程数摊薄，一个进程上的失效到不了其他进程 | `redis.url` 加 `cache.backend = "auto"` |
| `rate_limit` | SecurityPlugin 的进程内令牌桶 | 一个客户端分散到 N 个进程时拿到 N 倍额度 | `redis.url` 加 `security.rate_limit.backend = "auto"` |
| `task_storage` | 内存或相对路径 SQLite | 任务、结果与 Cron 状态对其他进程不可见，并随本进程丢失 | `tasks.storage.url` 指向共享数据库 |
| `search` | `MemoryEngine` | 每个进程一份索引，写入只在本进程可见 | `search.engine = "database"` 或外部引擎 |
| `auth` | `MemoryAuthStore`，或连到内存 SQLite 的 `SqlAuthStore` | 一个进程签发的 token 到其他进程认不出来，撤销只在本进程生效 | 共享 PostgreSQL、MySQL 或 TiDB 上的 `SqlAuthStore` |

判定时机：

| 时机 | 未承认时的行为 |
|---|---|
| 启动时已配置 `fabric.seeds` | 启动失败，错误指向对应的共享做法与 `fabric.allow_process_local` |
| 启动时没有 seeds，运行期被其他进程加入集群 | 继续运行，readiness 不变；写一次 warn，对应 gauge（`kxed_session_store_degraded`、`kxed_cache_degraded`、`kxed_task_storage_degraded` 等）置 1，触发 `deploy/observability` 里的 ProcessLocal 告警；`search` 与 `auth` 只写 warn，没有 gauge |

启动时没有 seeds、要被其他进程当作 seed 加入的进程，必须显式配置 `fabric.cluster.bind`（需要时再配 `fabric.gossip.bind`）。没有 seeds 时缺省端口由内核分配，其他进程无法把它写进 `fabric.seeds`。

承认之后照常启动，运行期加入集群也不写 warn、不置 gauge。限流例外：`kxed_security_rate_limit_process_local_clustered` 在承认之后仍为 1，因为 N 倍额度是持续存在的后果。

## Cache 后端对照

| 方面 | 进程内 Moka（`memory`） | Redis（`redis`） |
|---|---|---|
| 选中条件 | `cache.backend = "memory"`，或 `auto` 且没有 `RedisPool` | `cache.backend = "redis"`，或 `auto` 且 `RedisPlugin` 提供了连接池 |
| 数据可见范围 | 本进程 | 全集群 |
| 容量上限 | `cache.max_capacity_bytes` 与 `cache.max_entries` 两维有界 | Redis 的 `maxmemory` 与淘汰策略；单值上限 `cache.redis.max_value_bytes` |
| 过期 | `time_to_live`、`time_to_idle` 可以都不设 | 至少设一项，否则 start 失败；写入带 `PX` |
| `invalidate_all` | 立即清空本进程 | 对 generation key 执行 `INCR`，其他进程最迟 `cache.redis.generation_refresh` 后生效 |
| 读取开销 | 只增加引用计数，不复制 payload | 一次 Redis 往返，按上限截取 |
| 错误 | `ValueTooLarge`、`KeyTooLarge` | 另有 `Unavailable`（Redis 不可达），按进程每 10 秒至多一条 warn |
| shutdown | 清空并释放内存 | 不删 Redis 数据，共享 key 属于整个集群 |
| `CacheScope::locality()` | `ProcessLocal` | `Shared` |

业务代码拿到的都是同一个 `Cache` 句柄，换后端不改调用。键与配置细节见 [Cache](../plugins/cache/README.md)。

## 32 个活进程上限

放置面最多 32 个活进程。32 来自全网状 Fabric session 与放置探针的 O(N²) 代价：每个进程最多 31 条远端 session，N=64 时每个 tick 要发 4032 条探针。

| 情况 | 行为 |
|---|---|
| 活进程不超过 32 | 全部协议面正常 |
| 超过 32 | 放置面 fail-closed：Resident 与显式内存 Cron 拒绝新的激活与接管，返回 `Unavailable`；HTTP、WebSocket、业务 TCP、业务 UDP、本机 Task 与持久 Cron 照常服务，`/readyz` 不因此返回 503 |
| 超过 32 时新 peer 建 session | 按 31 条远端上限拒绝，新进程连不上，已在线的进程不受影响 |

超限时 `kxed_fabric_over_capacity` 为 1，进入该状态时写一条 error，`deploy/observability` 的 `KxedFabricOverCapacity` 告警成立。滚动发布时集群进程数与 `maxSurge` 之和也不能超过 32。N>32 没有验证证据，记 UNKNOWN，见 [已知问题](KNOWN-ISSUES.md)。机制见 [SPEC 第 10.2 节](SPEC.md#102-n1)。

## 扩容步骤

1. 给每个进程配置 Fabric 地址、seeds、`fabric.psk` 与 `fabric.placement.expected_nodes`。
2. 把 Task 存储换成共享数据源，构建时打开对应的 `task-postgres`、`task-mysql` 或 `task-redis` feature。
3. 注册 `RedisPlugin` 并设 `redis.url`（facade feature `cluster-backends` 一次编入 Session、Cache、限流与 Task 的 Redis 后端），或按上表逐项换成共享做法；确实要按进程分裂的项写进 `fabric.allow_process_local`。
4. Livecell 应用另按 [Livecell 多进程](../deploy/README.md#livecell-多进程) 核对上传与资产。
5. 对每个进程用 `KXED_CONFIG_CHECK=1` 预检，报告的 `cluster_consistent:` 行列出要求全集群一致的键，逐项对比各进程的取值。
6. 启动后核对 `/metrics`：`kxed_fabric_live_nodes` 等于进程数，`kxed_placement_primed` 为 1，各 `*_degraded` gauge 为 0。

## 扩容收益

增加进程增加的是接入与执行能力，不会把一个 handler 内部的串行计算拆开，需要并行的数据由业务用 Map 或 MapReduce 分片。收益受共享数据库、网络与硬件资源限制：同一台 macOS 主机的回环网络上增加进程只能得到很小的收益，扩容数字要在 Linux 容器或独立主机上测。性能阈值与测量方法见 [BENCH](BENCH.md)，当前 revision 的证据边界见 [BENCH 第 1.1 节](BENCH.md#11-证据边界)。
