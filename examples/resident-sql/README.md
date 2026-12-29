# 把房间计数器保存到 SQL

递增计数器后重启进程，检查数值能否从 SQLite 恢复。

写法见[有状态房间教程](../../docs/guide/14-residents.md)，接管和存储规则见 [Resident 手册](../../crates/runtime/docs/RESIDENT.md)。

## 启动

在仓库根目录运行。默认数据库是当前目录的 `resident-sql.sqlite`。[启动迁移](src/schema.rs)负责建表。若启动失败，先确认目录可写以及数据库账号有迁移权限。

```bash
cargo run --locked -p kxed-example-resident-sql
```

多实例集群部署时，将各节点的 `KXED__DATABASE__URL` 指向同一个共享 PostgreSQL 并配置 Fabric 互联参数（见 [多实例集群教程](../../docs/guide/16-cluster.md)）。

```bash
KXED__DATABASE__URL=postgres://kxed:kxed@127.0.0.1:5432/kxed cargo run --locked -p kxed-example-resident-sql
```

## 验证

另开终端先读基线，再连续递增同一个计数器并复查。计数器 ID 最长 256 字节，超长返回 400。示例的[建表定义](src/store.rs)把 `id` 列限为 128 个字符，在 PostgreSQL 和 MySQL 上超过这个长度的 ID 无法写入。

```bash
curl --fail http://127.0.0.1:8080/counters/visits; echo
curl --fail -X POST http://127.0.0.1:8080/counters/visits; echo
curl --fail -X POST http://127.0.0.1:8080/counters/visits; echo
curl --fail http://127.0.0.1:8080/counters/visits; echo
```

全新数据库依次返回 0、1、2、2。复用旧库时，在没有其他写入的情况下，最后一次读取应比基线大 2。重启服务后，用原来的工作目录和数据库 URL 再请求 `GET /counters/visits`，数值应保持不变。

## 存储中断

写入超时后，滞留的 SQL 仍可能到达数据库。处理超时或 panic 时，框架会以 `DeactivateReason::Interrupted` 终止当前激活。

下次激活以更大的 `fence` 重新认领计数器并读库。旧 SQL 迟到时，条件不再匹配，影响 0 行。[写入逻辑](src/counter.rs)只在数据库提交成功后更新内存。提交报错或所有权发生变化时，当前实例调用 `supersede()` 让出计数器。

| 故障与运行期情形 | HTTP 状态码与客户端处置建议 |
| --- | --- |
| 数据库停机取连接失败、实体繁忙、迁移窗口或冷激活被抢先 | `503`（确定尚未写入，客户端可直接安全重试） |
| 增量提交时发现行已被更高 `fence` 的新实例接管 | `409`（未覆盖新值，可重新读取最新状态） |
| 数据库连接中断或调用在 `residents.call_timeout` 到期 | `504`（结果未知、可能已落库，非幂等增量切勿盲目重发） |
| 激活期间中断或应答无法送回调用方 | `502`（结果未知、可能已落库） |

本地测试验证 SQLite 读写、旧实例写入被拒绝和集群接管。外部数据库中断与恢复另见[故障测试](src/tests/outage/mod.rs)。运行后三条命令前先准备[本地测试服务](../../CONTRIBUTING.md#本地测试服务)。

```bash
cargo test --locked -p kxed-example-resident-sql
cargo xtask services rounds --sql pg --only resident-sql
cargo xtask services rounds --sql mysql --only resident-sql
cargo xtask services rounds --sql tidb --only resident-sql
```

## 源码

[src/main.rs](src/main.rs) · [src/counter.rs](src/counter.rs) · [src/store.rs](src/store.rs) · [src/schema.rs](src/schema.rs) · [tests/cluster/main.rs](tests/cluster/main.rs)
