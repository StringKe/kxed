# 用 Redis 或 Valkey 存储任务

[运行时](../README.md)

`RedisTaskStore` 在 Redis 或 Valkey 上保存任务、Cron、MapReduce 子图和死信，支持单机、主备、Sentinel 和 Cluster 四类拓扑。需要与业务 SQL 一起提交时，改用 [SQL 事务内接纳](TASK-STORAGE.md#事务内接纳)。

## 接入

给 `kxed` 启用 `task-redis`，并给目标主节点（Cluster 下为 `{namespace}` 所属主节点）设置 `maxmemory-policy noeviction`。支持全部 14 种 Redis 与 Valkey 协议，由 URL 协议自动决定拓扑。

| 拓扑 | 明文协议 | TLS 协议（需 `task-redis-tls`） | 补充要求 |
| --- | --- | --- | --- |
| 单机与主备 | `redis://`、`valkey://` | `rediss://`、`valkeys://` | 连接主节点，健康检查自动识别降级副本 |
| Cluster | `redis-cluster://`、`valkey-cluster://` | `rediss-cluster://`、`valkeys-cluster://` | 仅使用默认 DB 0；同 `namespace` 全部键落在同一槽位 |
| Sentinel | `redis-sentinel://`、`valkey-sentinel://` | `rediss-sentinel://`、`valkeys-sentinel://` | 内置 `sentinelUsername` / `sentinelPassword` 认证支持 |
| Unix Socket | `redis+unix://`、`valkey+unix://` | 无 | 需同时启用主包 `redis-unix-sockets` 特性 |

直接连接本机 Valkey 时，在应用的 `config` 目录中创建 `tasks.toml`，写入以下内容。文件名已提供 `tasks` 这一层。

```toml
[storage]
backend = "redis"
url = "valkey://127.0.0.1:6379/0"
namespace = "orders"
```

如果应用已通过 [RedisPlugin](../../plugins/docs/REDIS.md) 配置 `redis.url`（单机、主备、Sentinel、Cluster 或 Unix 地址均可），可在同一个 `tasks.toml` 里改用下面的写法。

```toml
[storage]
backend = "redis"
namespace = "orders"
```

也可将 `backend` 写成 `"valkey"`。非空的 `tasks.storage.url` 优先于 `redis.url`。两个地址都缺失时配置报错。若省略 `backend`，单独设置 `redis.url` 不会让任务改用 Redis。复用地址时，[任务存储](../src/task/storage/redis/connection.rs)仍创建自己的连接池。连接数、超时和租约见[任务配置](../../../docs/reference/CONFIGURATION.md)。

在服务的工作目录运行 `./app about`，核对 `task_storage` 与实际 URL 的协议一致。随后按[后端检查步骤](TASK-STORAGE.md#检查实际后端和恢复任务)核对队列。同一应用的各进程要使用同一个数据库编号和命名空间。`namespace` 仅允许 1..=128 个 ASCII 字母、数字与 `._-`，上例的键前缀为 `kxed:task:{orders}`，所有任务、图、Cron、死信与控制键均落在同一 Cluster 槽位。

| 问题 | 处理 |
| --- | --- |
| 启动或健康检查返回 `BackendMisconfigured("maxmemory-policy must be noeviction")` | 在实际连接的主节点（Cluster 下为 `{namespace}` 所属主节点）关闭淘汰策略 |
| 主备切主后返回 `Unavailable` 或连到只读副本 | 非 Cluster 模式核验 `INFO replication`，识别 `role:slave` / `role:replica` 与运行期 `READONLY` 并主动重连解析新主；Cluster 模式定向刷新槽位拓扑；托管服务禁用 `INFO replication` 时跳过这项检查 |
| 账户权限不足 | 允许 `INFO`、`TIME`、`EXISTS`、`SCRIPT LOAD`、`EVALSHA` 和字符串、Hash、ZSET 读写。空库首次写 `:format` 另需带 `KEYS[1]` 的 `EVAL` 与 `SCAN`（Cluster 下定向 `{namespace}` 所属主节点） |
| 自行组装运行时 | 用 `TaskPlugin::with_redis_storage`。自管连接在 drain 后调 `RedisTaskStore::close` |

## 原子操作与恢复

Lua 脚本在主端点原子地更新状态，用服务端 `TIME` 计算[租约与过期时间](TASK-STORAGE.md#taskservice-接入)。

每次调用用唯一的 nonce 核对 `[nonce, reply]`。不匹配时读返回 `Unavailable`，写返回 `CommitUnknown`。Fred 禁用隐式重试，断线前未发出的命令由 `kxed-fred` 放弃。

| 功能域 | Redis 键后缀与结构 | 脚本协议要点 |
| --- | --- | --- |
| 优先级就绪队列 | `:ready:<声明摘要>:<码>` ZSET | High `-1`、Normal `0`、Low `1`，分数为可领时刻，同级声明轮转 |
| 图子任务停靠 | `:parked` ZSET + `:graph:<id>` Hash | 被并发上限或 `reorder_window` 挡住的 child 移入 `:parked`，同图结算时按最小 ordinal 唤醒；Hash 维护 O(1) 进度 |
| 互斥、唯一与全局限额 | `:exclusive` Hash、`:unique` Hash、`:slots:<group>` ZSET、`:rate:<group>` Hash | 领取与接纳脚本内原子判定、占用与剔除到期项 |
| 死信、控制行与回收 | `:dead[:<name>]` ZSET、`:control` Hash、`:expires` ZSET | `finish` 脚本原子写入终态与 `.then`/`.catch`/`failed` 后继；`prune` 每批回收至多 64 项 |
| Cron 计划与目录 | `:cron-ready:<摘要>`、`:cron-index:<摘要>`、`:cron-catalog` | 双 ZSET 同步推进与字典序分页；`:cron-catalog` 跨声明收录活跃计划，旧库经 `:cron-backfill` 每轮增量补齐 512 项 |

一次 Lua 调用最多扫描 128 条记录。客户端最多续领 8 批，满 250ms 就返回已得租约。

队列暂停、并发调整、维护、节点发现和单个 Cron 计划的暂停都走[共享控制行](TASK-STORAGE.md#队列控制与互斥键)。暂停计划后仍能在 `:cron-catalog` 找到它。通过 `cron_schedule_page` 查 `paused`，调用 `resume_cron` 恢复，保留计划原有的游标和错过触发策略。

元数据缺失、类型错误或解码失败时，脚本把该记录移入 `:quarantine`，记录带 `task_id` 的错误日志，继续处理其余任务。累计 5 次无法解释则标记 `Failed`。

## 服务器繁忙与写满

服务端拒绝或阻塞命令时，按是否可能已执行写命令严格区分返回类型（同一幂等键重提在两种情况下均收敛为单条记录）：

| 服务器状态 | 带期限接纳（`admit_by`）结果 | 是否已写入 | 调用方安全动作 |
| --- | --- | --- | --- |
| `BUSY`（长脚本占住）或 `OOM`（`noeviction` 写满） | 立即返回 `Overloaded`（503 `task_storage_busy`） | 确定未写入 | 可原样重试；腾出内存后免重连自动恢复 |
| `LOADING`（加载数据集） | 立即返回 `CommitUnknown`（504，读返 `Unavailable`） | 未知 | 按 `TaskId` 查询，或带同一幂等键重提 |
| `CLIENT PAUSE`、进程冻结或慢脚本超时 | 到期返回 `CommitUnknown` | 未知 | 按 `TaskId` 查询，或带同一幂等键重提 |

## 审计字段

记录以十进制微秒字符串（避开 Lua `cjson` 浮点精度丢失）与 `["<规范 id 或空串>", "<actor_type>"]` 保存等价于 SQL 审计列的操作者信息（写入前按 `Actor::stamp` 校验格式，旧记录缺字段兼容读作 `system`）：

| 存储位置 | 字段 | 记录内容与更新规则 |
| --- | --- | --- |
| task hash `m` 与 `a` | `m.cb`；`a.{ca,ua,ub}` | `cb` 为提交者；`claim`/`release` 写 `ub = scheduler`，`checkpoint`/`finish` 写 `m.cb`，`cancel` 写调用者，`renew`/`prune` 不改 |
| graph hash `a` | `ca`、`cb`、`ua`、`ub` | `open_graph` 新建写 root `m.cb`，追加子任务、封口、进入归约与完成同步更新，root `cancel` 写调用者 |
| cron hash `a` | `ca`、`cb`、`ua`、`ub`、`da`、`db` | 注册写创建者，`advance` 写 `cron`，`replace` 写认领者，`cancel` 写 `da`/`db`（重注册保留 `ca`/`cb` 清空删除列） |

## 持久化边界

启动时检查目标主节点（Cluster 下定向 `{namespace}` 所属主节点）的 `INFO persistence` 与 `CONFIG GET appendfsync`，未开启 `appendonly yes` + `appendfsync always` 时输出 warn 但不阻断启动。主从异步复制切换或恢复旧快照可能回退已确认状态与栅栏号，跨故障切换的一致性需由业务侧稳定幂等键兜底。

## 业务结果落库

Map / MapReduce 可在 Redis 内完成中间分片汇总，在 reducer 结束后再带稳定业务幂等键提交一条写业务 SQL 库的持久 Task，勿依赖可丢弃的内存 Event 触发关键落库。

## 验证与依据

按[贡献指南](../../../CONTRIBUTING.md#本地测试服务)启动根目录 `compose.yaml` 的专用实例（`--profile task`）。运行容器测试。

```bash
cargo test --locked -p kxed-runtime --features task-redis,testing --test task_storage_redis -- --include-ignored --test-threads=1 --skip process::worker_entry
```

测试覆盖网络黑洞、`noeviction` 16MB 写满、50ms `BUSY`、3s `CLIENT PAUSE`、墙钟跳变和双进程队列控制，另含标注 `#[ignore]` 的 Cluster 与 Sentinel 真实拓扑集成测试。参见[当前性能结果](../../../docs/maintainers/PERFORMANCE.md#33-task)。

| 核对项 | 协议依据 |
| --- | --- |
| 命令执行与回滚 | [Redis Lua 原子性](https://redis.io/docs/latest/develop/programmability/eval-intro/) · [Redis 事务不回滚](https://redis.io/docs/latest/develop/using-commands/transactions/) |
| 数据恢复与复制 | [Valkey 持久化](https://valkey.io/topics/persistence/) · [Valkey 异步复制](https://valkey.io/topics/replication/) |
| 服务器状态 | [Redis INFO](https://redis.io/docs/latest/commands/info/) |
