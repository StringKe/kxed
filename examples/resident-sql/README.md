# resident-sql

给要把 Resident 状态放进数据库的开发者：计数器 Resident 的权威值在 SQL 里，用 `ctx.fence()` 做条件写，归属迁移后前任 owner 的迟到写入被数据库拒绝。

## 演示的能力

- `activate` 用 fence 认领一行再读状态，见 [RESIDENT 的生命周期](../../docs/RESIDENT.md#3-生命周期)
- 每次写入带 fence 条件，被更新的激活抢先时 `ctx.supersede()` 让出
- `SeaOrmPlugin::migrate` 启动迁移建表，`activate` 里不执行 DDL
- 数据库停机、冻结与黑洞期间调用有界结束，恢复后不重启

## 运行

单进程默认使用当前目录下的 SQLite 文件 `resident-sql.sqlite`，进程监听 `127.0.0.1:8080`：

```bash
cargo run --locked -p kxed-example-resident-sql
curl -X POST http://127.0.0.1:8080/counters/visits
curl -X POST http://127.0.0.1:8080/counters/visits
curl http://127.0.0.1:8080/counters/visits
```

预期输出，每次 POST 返回加一之后的值，GET 返回当前值；值存在文件里，重启进程后从库里读回：

```text
1
2
2
```

多进程时，所有进程把 `KXED__DATABASE__URL` 指向同一个 PostgreSQL，Fabric 端口与 seeds 的设置见 [教程的多进程一篇](../../docs/guide/10-cluster.md)：

```bash
KXED__DATABASE__URL=postgres://kxed:kxed@127.0.0.1:5432/kxed cargo run --locked -p kxed-example-resident-sql
```

## 建表

表 `resident_counters(id, value, fence)` 每个计数器一行，由启动迁移建出，`activate` 里不执行 DDL。`SeaOrmPlugin::new().migrate::<schema::Migrator>(schema::lock())` 在发布连接之前执行 `sea_orm_migration` 的 `Migrator`，迁移失败即启动失败；多个进程同时首次启动的规则见 [SeaORM plugin 的业务表迁移](../../plugins/seaorm/README.md#业务表迁移)。

## fence 条件写

- `activate` 调用 `store::claim`。它在一个事务里插入缺失的行，执行 `UPDATE ... SET fence = $fence WHERE id = $id AND fence <= $fence`，再读回这一行。读回的 fence 不等于本次激活的 fence，说明更新的 owner 已经接管：本次激活调用 `ctx.supersede()` 并返回错误。同一次激活重复认领时 fence 相等，认领放行。
- 每次增量调用 `store::commit`，执行 `UPDATE ... SET value = $value WHERE id = $id AND fence = $fence`。影响 0 行说明行已被更大的 fence 认领，本次激活调用 `ctx.supersede()` 让出，不覆盖新 owner 的计数。

内存里的 `value` 只是当前 owner 的缓存，权威值在数据库里。写入出错时库里的值可能已经更新，所以写入出错也会让出本次激活，由下一次激活从库里重读。

## 存储中断

写入在 `await` 途中被 `residents.call_timeout` 取消时，handler 收不到任何错误：库里可能已经是新值，发出的 `UPDATE` 也可能还停在网络或冻结的数据库里，恢复后才执行。这条迟到写入带的是本次激活的 fence，同一次激活的下一次写入挡不住它。框架因此在 handler 超时或 panic 后以 `DeactivateReason::Interrupted` 结束本次激活，`Counter` 不需要自己记未决状态：下一次调用的新激活用更大的 fence 认领行并重读，迟到的旧写入随之影响 0 行。

数据库停机、冻结或网络黑洞期间，调用在有界时间内结束，故障解除后同一个进程不重启即恢复：

| 故障 | 调用方看到的结局 |
| --- | --- |
| 停机 | 建连被拒，`database.acquire_timeout` 内得到 503 `database_unavailable`；池里已被服务端断开的连接在执行期报错，得到 504 `database_connection_lost` |
| 冻结、黑洞 | 连接不报错。池里空闲不足 60 秒的连接不探活，语句一直挂到 `residents.call_timeout`，得到 504 `resident_timeout`，结果未知的写入可能稍后落地，本次激活随之结束；之后的冷激活取不到连接得到 503 `database_unavailable`，拿到挂起的连接则在 `residents.activate_timeout` 得到 504 `resident_timeout` |

`database.acquire_timeout` 短于 `residents.activate_timeout` 时，连不上数据库的冷激活是 503，调用方可以直接重试；反过来则先撞上激活超时，得到可能已执行的 504。这些结局由 `src/tests/outage/` 在 PostgreSQL 与 MySQL 上实测，命令见下文「测试」。

## HTTP 状态码

| 情况 | 状态码 |
| --- | --- |
| 实体不可用、繁忙、被抢占；激活时认领被更新的激活抢先或数据库暂不可用 | 503，调用没有写入，可以重试 |
| 激活时其他数据库错误 | `DbErr` 经 `?` 转成 `AppErr` 时按类分：唯一键或外键冲突 409，记录不存在 404，连接中断 504，其他 500 |
| 增量写入被更新的激活抢先 | 409，未写入 |
| 增量写入出错 | 同上分类：数据库暂不可用或繁忙 503，未执行；连接中断 504 与其他错误 500 可能已经落库，不要盲目重发 |
| 超时 | 504，可能已经执行 |
| 中断、应答无法送达 | 502，可能已经执行 |

## 关键代码

- [src/counter.rs](src/counter.rs)：`Counter` Resident 的 `activate`、`Increment` 与 `Get`。
- [src/store.rs](src/store.rs)：`claim` 与 `commit` 两条带 fence 的 SQL。
- [src/schema.rs](src/schema.rs)：`resident_counters` 的迁移与迁移锁。
- [src/main.rs](src/main.rs)：默认数据库地址、`SeaOrmPlugin` 与两条 HTTP 路由。

## 测试

```bash
cargo test --locked -p kxed-example-resident-sql
```

存储中断用例要专用的 PostgreSQL 与 MySQL，并要 `docker compose --profile tools build netfilter` 构建的镜像，由真实库轮次运行；测试服务的启动方式见 [贡献指南的本地测试服务](../../CONTRIBUTING.md#本地测试服务)：

```bash
cargo xtask services rounds --sql pg --only resident-sql
cargo xtask services rounds --sql mysql --only resident-sql
```

## 相关教程

- [Resident](../../docs/guide/06-residents.md)
- [关系数据库](../../docs/guide/16-database.md)
