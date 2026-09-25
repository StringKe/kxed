# Redis/Valkey Task 存储

`RedisTaskStore` 实现完整的 `TaskStore`、`CronStore` 和 `GraphStore`，使用与 SQL 相同的 Task、Cron、MapReduce API。所有执行进程连接同一个主端点和 namespace。存储选择由应用配置决定，与进程数量无关。

## 接入

```toml
[dependencies]
kxed = { version = "0.1", features = ["task-redis"] }
```

```toml
# config/tasks.toml
[storage]
url = "valkey://127.0.0.1:6379/0"
namespace = "backend"
max_connections = 4
startup_timeout = "10s"
connect_timeout = "5s"
lease_duration = "30s"
poll_interval = "100ms"
```

URL 支持 `redis://`、`valkey://`。TLS 使用 `rediss://`、`valkeys://`，并启用 `task-redis-rustls`。独立 `kxed-task` 对应 feature 为 `storage-redis`、`storage-redis-rustls`，通过 `TaskPlugin::with_redis_storage(RedisTaskStoreConfig)` 接入。应用管理连接时使用 `RedisTaskStore::connect` 和 `with_storage`，并在 Task drain 完成后调用 `RedisTaskStore::close`。

适配器连接单个 Redis/Valkey 主端点，不实现 Cluster 分片、Sentinel 发现或副本读取。服务端必须使用 `maxmemory-policy noeviction`，否则启动和健康检查失败。逐出框架记录会破坏租约、图关联和结果保留，不能把 Task namespace 放入可逐出的缓存实例。连接账户需要 `INFO`、`TIME`、`SCRIPT LOAD`、`EVALSHA` 及脚本使用的字符串、Hash、ZSET 读写权限。namespace 不是权限隔离，应用仍需配置账户和网络访问控制。

TaskPlugin 持有全部连接驱动。启动失败关闭已创建连接；drain 停止任务，shutdown 再关闭并 join 连接。错误不输出连接串、凭据、业务 payload 或底层服务器错误。

## 原子操作与恢复

每次操作通过 Lua 在主端点原子检查并修改记录，租约和到期时间来自服务端 `TIME`。generation 和字节预算以十进制字符串保存，避免 Lua 浮点数改变整数 fencing 值。输入、检查点和结果作为独立二进制 Hash 字段保存，不对每次读取编码整个 namespace。

按任务声明维护 ready ZSET。领取在声明间轮转，在声明内部按可领取时间和 TaskId 排序。单次 Lua 至多检查 128 个候选或队列，客户端分批继续扫描；每批各自生效，后续批次失败时返回已领取的记录，不丢弃已写入的租约。未知声明不会占用领取名额。图子任务领取同时检查全局有效租约数和最早未完成 ordinal，所有进程共用图并发和重排窗口。

Cron 的游标、occurrence 和 Task 在同一次脚本内写入。脚本在第一次写入前校验代次、预期游标、任务冲突及容量。Lua 执行具有原子性，但错误不会回滚已经执行的写命令；损坏类型、人工改键和未经测试的代理行为不属于可恢复的业务拒绝。不要直接修改框架键。

图状态按 root TaskId 和 incarnation 隔离。取消 root 时原子关闭图，子任务读取立即得到取消状态，旧租约不能继续写入。物理清理分批完成，不在一次取消里遍历整个图。子结果保留至 root 不再需要它；每次 prune 最多处理 64 个逻辑记录或关联。仍被未结束图保留的子结果索引按 1s 间隔再次检查，不影响公开保留期和结果可见性。

Fred 禁止命令隐式重试。提交响应丢失时返回 `CommitUnknown` 或 `CronCommitUnknown`，由现有持久执行协议按 id 和幂等键恢复。`NOSCRIPT` 明确表示脚本尚未运行，适配器可以重新加载脚本并执行。客户端退出和重新连接不重置 namespace 格式或运行状态。

## 持久化边界

应用负责配置 Redis/Valkey 的磁盘持久化、备份和故障切换。框架不会修改服务端配置。需要进程重启后恢复时使用 AOF，并选择符合业务要求的 fsync 策略；本仓库验收使用 `appendonly yes`、`appendfsync always`、`maxmemory-policy noeviction`。仅启用 RDB 或使用 `appendfsync everysec` 会产生不同的数据丢失窗口，关闭持久化则不提供服务器重启恢复。

Lua 原子操作和租约不能消除异步复制故障切换造成的已确认写入丢失。旧主与新主并存、恢复旧快照或提升落后副本可能回退 Task 状态和 fencing 值。适配器不承诺跨这种故障的线性一致性，也不把 `WAIT` 当成共识协议。生产部署需根据可接受的 RPO/RTO 选择数据源和切换策略；业务副作用仍使用稳定业务键保证幂等。

## 业务结果落库

Map/MapReduce 子任务可以只计算和提交 Redis 中的执行结果。reducer 聚合完成后，直接提交负责业务数据库写入的持久 Task，并等待接纳确认。使用稳定业务幂等键，使 reducer 重试或恢复不会重复创建业务操作；落库 handler 通过幂等写入处理至少一次执行。

Event 用于可丢失通知。需要最终落库的流程不能依赖 Event listener 收到通知后才创建 Task，否则 Event 丢失时不会产生可靠重试。框架运行状态的持久写入与业务数据库写入是两个不同的成本维度，MapReduce 不要求每个 child 都写业务 SQL。

## 验证与依据

真实后端验证使用独立测试实例，设置 `KXED_TEST_TASK_REDIS_URL` 与 `KXED_TEST_TASK_REDIS_CONTAINER`。容器名必须以 `kxed-task-` 开头；测试会 SIGKILL 并重启该容器以验证 AOF，必须串行运行。

```bash
cargo test --locked -p kxed-task --features storage-redis --test storage_redis -- --include-ignored --test-threads=1
```

共享后端性能由 `KXED_TASK_BENCH_DATABASE_URL` 选择，运行 `benchmark/` 中的 `kxed-task-orchestrator`，覆盖 N=1/2/4/8/10 的 Normal 与 MapReduce 完成吞吐、延迟、CPU、RSS 和参与进程。配置和实测数字见 [benchmark README](../../benchmark/README.md)。

实现通过 Context7 核对 [Redis Lua 原子性](https://redis.io/docs/latest/develop/programmability/eval-intro/)、[Redis 事务不回滚](https://redis.io/docs/latest/develop/using-commands/transactions/)、[Valkey 持久化](https://valkey.io/topics/persistence/)和[Valkey 异步复制](https://valkey.io/topics/replication/)。INFO 的服务端字段通过 Exa 和真实 Redis/Valkey 实例核对：[Redis INFO](https://redis.io/docs/latest/commands/info/)。
