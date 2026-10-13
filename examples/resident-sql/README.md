# resident-sql

Resident 的状态放在 SQL 里，用 `ctx.fence()` 做条件写。归属迁移后，前任 owner 的迟到写入会被数据库拒绝。

## 运行

单进程默认使用当前目录下的 SQLite 文件 `resident-sql.sqlite`：

```bash
cargo run --locked -p kxed-example-resident-sql
curl -X POST http://127.0.0.1:8080/counters/visits
curl http://127.0.0.1:8080/counters/visits
```

多进程时，所有进程把 `KXED__DATABASE__URL` 指向同一个 PostgreSQL，Fabric 端口与 seeds 的设置见 [教程的多进程一篇](../../docs/guide/10-cluster.md)：

```bash
KXED__DATABASE__URL=postgres://kxed:kxed@127.0.0.1:5432/kxed cargo run --locked -p kxed-example-resident-sql
```

## 建表

表 `resident_counters(id, value, fence)` 每个计数器一行，由启动迁移建出，`activate` 里不执行 DDL。`SeaOrmPlugin::new().migrate::<schema::Migrator>(schema::lock())` 在发布连接之前执行 `sea_orm_migration` 的 `Migrator`，迁移失败即启动失败。多个进程同时首次启动时只有取得迁移锁的进程迁移，其余进程拿到锁时看到迁移已记录；各数据库的取锁方式见 [SeaORM plugin 的业务表迁移](../../plugins/seaorm/README.md#业务表迁移)。

## fence 条件写

- `activate` 调用 `store::claim`。它在一个事务里插入缺失的行，执行 `UPDATE ... SET fence = $fence WHERE id = $id AND fence <= $fence`，再读回这一行。读回的 fence 不等于本次激活的 fence，说明更新的 owner 已经接管：本次激活调用 `ctx.supersede()` 并返回错误。同一次激活重复认领时 fence 相等，认领放行。
- 每次增量调用 `store::commit`，执行 `UPDATE ... SET value = $value WHERE id = $id AND fence = $fence`。影响 0 行说明行已被更大的 fence 认领，本次激活调用 `ctx.supersede()` 让出，不覆盖新 owner 的计数。

内存里的 `value` 只是当前 owner 的缓存，权威值在数据库里。写入出错时库里的值可能已经更新，所以写入出错也会让出本次激活，由下一次激活从库里重读。

## 存储中断

写入在 `await` 途中被 `residents.call_timeout` 取消时，handler 收不到任何错误：库里可能已经是新值，发出的 `UPDATE` 也可能还停在网络或冻结的数据库里，恢复后才执行。这条迟到写入带的是本次激活的 fence，同一次激活的下一次写入挡不住它。所以 `Counter` 在提交之前把 `unsettled` 置为 true，提交返回后才清掉；下一次调用看到它仍为 true，就调用 `ctx.supersede()` 并返回 503 `counter_write_interrupted`。新激活用更大的 fence 认领行并重读，迟到的旧写入随之影响 0 行。

数据库停机、冻结或网络黑洞期间，调用在有界时间内结束，故障解除后同一个进程不重启即恢复：

| 故障 | 调用方看到的结局 |
| --- | --- |
| 停机 | 建连被拒，`database.acquire_timeout` 内得到 503 `database_unavailable`；池里已被服务端断开的连接在执行期报错，得到 504 `database_connection_lost` |
| 冻结、黑洞 | 连接不报错。池里空闲不足 60 秒的连接不探活，语句一直挂到 `residents.call_timeout`，得到 504 `resident_timeout` 并留下未决写入；下一次调用得到 503 `counter_write_interrupted`；之后的冷激活取不到连接得到 503 `database_unavailable`，拿到挂起的连接则在 `residents.activate_timeout` 得到 504 `resident_timeout` |

`database.acquire_timeout` 短于 `residents.activate_timeout` 时，连不上数据库的冷激活是 503，调用方可以直接重试；反过来则先撞上激活超时，得到可能已执行的 504。这些结局由 `src/tests/outage/` 在 PostgreSQL 与 MySQL 上实测，轮次命令见 [CONTRIBUTING](../../CONTRIBUTING.md) 的「本地测试服务」。

## HTTP 状态码

| 情况 | 状态码 |
| --- | --- |
| 实体不可用、繁忙、被抢占；激活时认领被更新的激活抢先或数据库暂不可用；上一次写入被取消后让出（`counter_write_interrupted`） | 503，调用没有写入，可以重试 |
| 激活时其他数据库错误 | `DbErr` 经 `?` 转成 `AppErr` 时按类分：唯一键或外键冲突 409，记录不存在 404，连接中断 504，其他 500 |
| 增量写入被更新的激活抢先 | 409，未写入 |
| 增量写入出错 | 同上分类：数据库暂不可用或繁忙 503，未执行；连接中断 504 与其他错误 500 可能已经落库，不要盲目重发 |
| 超时 | 504，可能已经执行 |
| 中断、应答无法送达 | 502，可能已经执行 |
