# Redis/Valkey Task 存储

> [!NOTE]
> `RedisTaskStore` 完整实现 `TaskStore`、`CronStore`、`GraphStore` 与 `DeadLetterStore`，向上提供与 SQL 后端完全一致的持久 Task、Cron、MapReduce 与死信能力（通用协议见 [STORAGE.md](STORAGE.md)）。

## 接入

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["task-redis"] }
```

依赖安装方式见 [仓库 README 快速开始](../../../README.md#快速开始)。任务配置示例：

```toml
[storage]
backend = "redis" # 未写 url 时自动复用已配置的 redis.url；亦可显式写 url 指向独立 Redis/Valkey 实例
url = "valkey://127.0.0.1:6379/0"
namespace = "backend"
max_connections = 4
startup_timeout = "10s"
connect_timeout = "5s"
lease_duration = "30s"
poll_interval = "100ms"
```

- **连接协议与特性**：支持 `redis://`、`valkey://`；TLS 使用 `rediss://`、`valkeys://` 并开启 `task-redis-tls`（独立包为 `storage-redis` / `storage-redis-tls`，缺失返回 `FeatureDisabled`）。独立组装调 `TaskPlugin::with_redis_storage`，自管连接在 drain 后调 `RedisTaskStore::close`。
- **单主端点与 `noeviction` 硬要求**：连接单个主端点（不支持 Cluster 分片、Sentinel 或读副本）；服务端必须配置 `maxmemory-policy noeviction`，否则启动与健康检查返回 `BackendMisconfigured("maxmemory-policy must be noeviction")`。
- **最小命令权限**：账户需具备 `INFO`、`TIME`、`EXISTS`、`SCRIPT LOAD`、`EVALSHA` 及字符串、Hash、ZSET 读写权限（空库首次写 `:format` 另需 `EVAL` 与 `SCAN`）；日志自动脱敏连接串与载荷。

## 原子操作与恢复

所有状态迁移均通过 Lua 脚本在主端点原子执行，租约与过期统一采用服务端 `TIME`（时钟监控指标见 [STORAGE.md](STORAGE.md#taskservice-接入)）：

- **防错位 `[nonce, reply]` 包裹**：每次脚本调用生成唯一 nonce 作为返回首元素，对不上时读返 `Unavailable`、写返 `CommitUnknown`；Fred 关闭隐式重试，断线未发出命令由内置 `kxed-fred` 自动标为放弃，防止恢复后迟到写入。
- **核心键布局一览**：

| 功能域 | Redis 键后缀与结构 | 脚本协议要点 |
| --- | --- | --- |
| 优先级就绪队列 | `:ready:<声明摘要>:<码>` ZSET | High `-1`、Normal `0`、Low `1`，分数为可领时刻，同级声明轮转 |
| 图子任务停靠 | `:parked` ZSET + `:graph:<id>` Hash | 被并发上限或 `reorder_window` 挡住的 child 移入 `:parked`，同图结算时按最小 ordinal 唤醒；Hash 维护 O(1) 进度 |
| 互斥、唯一与全局限额 | `:exclusive` Hash、`:unique` Hash、`:slots:<group>` ZSET、`:rate:<group>` Hash | 领取与接纳脚本内原子判定、占用与剔除到期项 |
| 死信、控制行与回收 | `:dead[:<name>]` ZSET、`:control` Hash、`:expires` ZSET | `finish` 脚本原子写入终态与 `.then`/`.catch`/`failed` 后继；`prune` 每批回收至多 64 项 |
| Cron 计划与目录 | `:cron-ready:<摘要>`、`:cron-index:<摘要>`、`:cron-catalog` | 双 ZSET 同步推进与字典序分页；`:cron-catalog` 跨声明收录活跃计划，旧库经 `:cron-backfill` 每轮增量补齐 512 项 |

- **分批领取与损坏隔离**：单次 Lua 扫至多 128 个候选，客户端至多续领 8 批（满 250ms 提前返回已得租约）；发现元数据缺失、类型不符或无法解码的损坏记录时，单条移入 `:quarantine` ZSET 并打带 `task_id` 的 error 日志，不阻塞同批其余任务（累计 5 次无法解释结算为 `Failed`）。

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

启动时检查 `INFO persistence` 与 `appendfsync`，未开启 `appendonly yes` + `appendfsync always` 时输出 warn 但不阻断启动。主从异步复制切换或恢复旧快照可能回退已确认状态与栅栏号，跨故障切换的一致性需由业务侧稳定幂等键兜底。

## 业务结果落库

Map / MapReduce 可在 Redis 内完成中间分片汇总，在 reducer 结束后再带稳定业务幂等键提交一条写业务 SQL 库的持久 Task，勿依赖可丢弃的内存 Event 触发关键落库。

## 验证与依据

真实容器套件连接根 `compose.yaml`（`--profile task`）的专用实例，覆盖网络黑洞、`noeviction` 16MB 写满、50ms `BUSY`、3s `CLIENT PAUSE`、墙钟跳变与双进程队列控制（详见 [贡献指南](../../../CONTRIBUTING.md#本地测试服务) 与 [当前性能结果](../../../docs/PERFORMANCE.md#33-task)）：

```bash
cargo test --locked -p kxed-runtime --features task-redis,testing --test task_storage_redis -- --include-ignored --test-threads=1 --skip process::worker_entry
```

协议依据：[Redis Lua 原子性](https://redis.io/docs/latest/develop/programmability/eval-intro/)、[Redis 事务不回滚](https://redis.io/docs/latest/develop/using-commands/transactions/)、[Valkey 持久化](https://valkey.io/topics/persistence/)、[Valkey 异步复制](https://valkey.io/topics/replication/)与 [Redis INFO](https://redis.io/docs/latest/commands/info/)。
