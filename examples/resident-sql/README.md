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

表 `resident_counters(id, value, fence)` 每个计数器一行，由启动迁移建出，`activate` 里不执行 DDL。`SchemaPlugin` 依赖 `SeaOrmPlugin`，在 start 阶段执行 `sea_orm_migration` 的 `Migrator`，迁移失败即启动失败。迁移经 `kxed::plugins::seaorm::migrate_serialized` 执行，多个进程同时首次启动时只有取得锁的进程迁移，其余进程拿到锁时看到迁移已记录；各数据库的取锁方式见 [SeaORM plugin 的业务表迁移](../../plugins/seaorm/README.md#业务表迁移)。

## fence 条件写

- `activate` 调用 `store::claim`。它在一个事务里插入缺失的行，执行 `UPDATE ... SET fence = $fence WHERE id = $id AND fence <= $fence`，再读回这一行。读回的 fence 不等于本次激活的 fence，说明更新的 owner 已经接管：本次激活调用 `ctx.supersede()` 并返回错误。同一次激活重复认领时 fence 相等，认领放行。
- 每次增量调用 `store::commit`，执行 `UPDATE ... SET value = $value WHERE id = $id AND fence = $fence`。影响 0 行说明行已被更大的 fence 认领，本次激活调用 `ctx.supersede()` 让出，不覆盖新 owner 的计数。

内存里的 `value` 只是当前 owner 的缓存，权威值在数据库里。写入出错时库里的值可能已经更新，所以写入出错也会让出本次激活，由下一次激活从库里重读。

## HTTP 状态码

| 情况 | 状态码 |
| --- | --- |
| 实体不可用、繁忙、被抢占；激活时认领被更新的激活抢先或数据库暂不可用 | 503，调用没有写入，可以重试 |
| 激活时其他数据库错误 | `DbErr` 经 `?` 转成 `AppErr` 时按类分：唯一键或外键冲突 409，记录不存在 404，连接中断 504，其他 500 |
| 增量写入被更新的激活抢先 | 409，未写入 |
| 增量写入出错 | 同上分类：数据库暂不可用或繁忙 503，未执行；连接中断 504 与其他错误 500 可能已经落库，不要盲目重发 |
| 超时 | 504，可能已经执行 |
| 中断、应答无法送达 | 502，可能已经执行 |
