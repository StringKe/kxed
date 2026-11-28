# resident-sql

围绕分布式访问计数器场景，演示如何将有状态 Resident 持久化到关系数据库，并用单调递增的激活 `fence` 条件写彻底阻断进程迁移或假死唤醒后的旧实例脑裂覆写。

## 核心看点

- **激活认领带水位保护**：`activate` 在事务内以 `WHERE id = $id AND fence <= $fence` 认领记录并恢复计数值，发现库内已有更高 `fence` 时立即调用 `ctx.supersede()` 主动让出，见 [RESIDENT 生命周期](../../capabilities/resident/docs/RESIDENT.md#3-生命周期)。
- **增量落盘精确比对 fence**：每次递增执行 `UPDATE ... SET value = $value WHERE id = $id AND fence = $fence`，影响 0 行即代表归属已转移，返回 `409` 且绝不污染新 owner 数据。
- **启动期统一迁移建表**：由 `SeaOrmPlugin::migrate` 在多副本迁移锁下完成 DDL，`activate` 热路径零建表开销，见 [业务表迁移](../../plugins/seaorm/README.md#业务表迁移)。
- **存储故障有界返回与自愈**：数据库停机、进程暂停或网络黑洞期间所有请求在超时上限内确定性返回，数据源恢复后无需重启应用进程。

```mermaid
flowchart LR
    req["POST /counters/{id}"] --> owner["当前 Owner 进程<br/>Counter Resident (携带 fence)"]
    owner -->|"UPDATE ... WHERE fence = $fence"| sql["SQL 数据库<br/>resident_counters(id, value, fence)"]
    stale["前任 Owner 迟到写入<br/>旧 fence"] -.->|"影响 0 行，被拒绝"| sql
```

## 本地运行

单进程默认读写工作目录下的 `resident-sql.sqlite`，在仓库根目录一键启动并监听 `127.0.0.1:8080`：

```bash
cargo run --locked -p kxed-example-resident-sql
```

多进程集群部署时，将各节点的 `KXED__DATABASE__URL` 指向同一个共享 PostgreSQL 并配置 Fabric 互联参数（见 [多进程教程](../../docs/guide/10-cluster.md)）：

```bash
KXED__DATABASE__URL=postgres://kxed:kxed@127.0.0.1:5432/kxed cargo run --locked -p kxed-example-resident-sql
```

## 验证请求

另开终端连续递增计数器并读取当前值：

```bash
curl --fail -X POST http://127.0.0.1:8080/counters/visits; echo
curl --fail -X POST http://127.0.0.1:8080/counters/visits; echo
curl --fail http://127.0.0.1:8080/counters/visits; echo
```

预期依次返回递增后的计数值；重启服务进程后再次执行 `GET /counters/visits`，计数值从 SQLite 原样恢复。

## 存储中断

当一次数据库写入在 `await` 等待期间因 `residents.call_timeout` 到期被取消时，底层 SQL 语句可能仍在冻结的连接或网络队列中，稍后仍有可能落盘。由于同一次激活内的多次调用共用同一个 `fence`，继续复用当前内存实例将无法拦截刚才滞留在途的那条写入。

因此框架在 handler 超时或 panic 后强制以 `DeactivateReason::Interrupted` 销毁当前激活。后续请求触发的新一轮激活会携带更大的 `fence` 重新认领并读库，确保滞留在途的旧 SQL 抵达数据库时因 `fence` 不匹配影响 0 行。

| 故障与运行期情形 | HTTP 状态码与客户端处置建议 |
| --- | --- |
| 数据库停机取连接失败、实体繁忙、迁移窗口或冷激活被抢先 | `503`（确定尚未写入，客户端可直接安全重试） |
| 增量提交时发现行已被更高 `fence` 的新实例接管 | `409`（未覆盖新值，可重新读取最新状态） |
| 数据库连接中断或调用在 `residents.call_timeout` 到期 | `504`（结果未知、可能已落库，非幂等增量切勿盲目重发） |
| 激活期间中断或应答无法送回调用方 | `502`（结果未知、可能已落库） |

运行三节点真实进程故障接管测试，以及外部真实数据库故障注入轮次（前置容器见 [本地测试服务](../../CONTRIBUTING.md#本地测试服务)）：

```bash
cargo test --locked -p kxed-example-resident-sql
cargo xtask services rounds --sql pg --only resident-sql
cargo xtask services rounds --sql mysql --only resident-sql
cargo xtask services rounds --sql tidb --only resident-sql
```

## 关键源码

| 文件 | 职责 |
| --- | --- |
| [src/main.rs](src/main.rs) | 默认 SQLite 地址配置、`SeaOrmPlugin` 迁移挂载与 `/counters/{id}` 路由 |
| [src/counter.rs](src/counter.rs) | `Counter` Resident 的 `activate` 认领、条件递增提交与被接管让出逻辑 |
| [src/store.rs](src/store.rs) | `claim` 与 `commit` 两条带 `fence` 水位条件的原子 SQL 实现 |
| [src/schema.rs](src/schema.rs) | `resident_counters` 表结构迁移与多副本迁移锁 |
| [tests/cluster/main.rs](tests/cluster/main.rs) | 三进程共享 SQLite 下的 `SIGSTOP` / `SIGKILL` 接管与不丢数验证 |
