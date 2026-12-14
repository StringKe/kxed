# 把房间计数器保存到 SQL

递增计数器后重启进程，检查数值能否从 SQLite 恢复。

## 启动

在仓库根目录运行。默认数据库是 `resident-sql.sqlite`。

```bash
cargo run --locked -p kxed-example-resident-sql
```

多实例集群部署时，将各节点的 `KXED__DATABASE__URL` 指向同一个共享 PostgreSQL 并配置 Fabric 互联参数（见 [多实例集群教程](../../docs/guide/16-cluster.md)）。

```bash
KXED__DATABASE__URL=postgres://kxed:kxed@127.0.0.1:5432/kxed cargo run --locked -p kxed-example-resident-sql
```

## 验证

另开终端连续递增计数器并读取当前值。

```bash
curl --fail -X POST http://127.0.0.1:8080/counters/visits; echo
curl --fail -X POST http://127.0.0.1:8080/counters/visits; echo
curl --fail http://127.0.0.1:8080/counters/visits; echo
```

两次递增后，读取应返回第二次的值。重启后再请求 `GET /counters/visits`，数值应保持不变。

## 存储中断

写入超时后，滞留的 SQL 仍可能到达数据库。处理超时或 panic 时，框架会以 `DeactivateReason::Interrupted` 终止当前激活。

下次激活以更大的 `fence` 重新认领计数器并读库。旧 SQL 迟到时，条件不再匹配，影响 0 行。

| 故障与运行期情形 | HTTP 状态码与客户端处置建议 |
| --- | --- |
| 数据库停机取连接失败、实体繁忙、迁移窗口或冷激活被抢先 | `503`（确定尚未写入，客户端可直接安全重试） |
| 增量提交时发现行已被更高 `fence` 的新实例接管 | `409`（未覆盖新值，可重新读取最新状态） |
| 数据库连接中断或调用在 `residents.call_timeout` 到期 | `504`（结果未知、可能已落库，非幂等增量切勿盲目重发） |
| 激活期间中断或应答无法送回调用方 | `502`（结果未知、可能已落库） |

运行三节点接管与外部数据库故障测试。先准备[本地测试服务](../../CONTRIBUTING.md#本地测试服务)。

```bash
cargo test --locked -p kxed-example-resident-sql
cargo xtask services rounds --sql pg --only resident-sql
cargo xtask services rounds --sql mysql --only resident-sql
cargo xtask services rounds --sql tidb --only resident-sql
```

## 源码

[src/main.rs](src/main.rs) · [src/counter.rs](src/counter.rs) · [src/store.rs](src/store.rs) · [src/schema.rs](src/schema.rs) · [tests/cluster/main.rs](tests/cluster/main.rs)
