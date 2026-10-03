# resident-sql

Resident 的状态放在 SQL 里，用 `ctx.fence()` 做条件写。归属迁移后，前任 owner 的迟到写入会被数据库拒绝。

## 运行

单进程默认使用当前目录下的 SQLite 文件 `resident-sql.sqlite`：

```bash
cargo run -p kxed-example-resident-sql
curl -X POST http://127.0.0.1:8080/counters/visits
curl http://127.0.0.1:8080/counters/visits
```

多进程时，所有进程把 `KXED__DATABASE__URL` 指向同一个 PostgreSQL，Fabric 端口与 seeds 的设置见 `docs/GUIDE.md` 第 8 节：

```bash
KXED__DATABASE__URL=postgres://kxed:kxed@127.0.0.1:5432/kxed cargo run -p kxed-example-resident-sql
```

## fence 条件写

表 `resident_counters(id, value, fence)` 每个计数器一行。

- `activate` 调用 `store::claim`。它在一个事务里插入缺失的行，执行 `UPDATE ... SET fence = $fence WHERE id = $id AND fence <= $fence`，再读回这一行。读回的 fence 不等于本次激活的 fence，说明更新的 owner 已经接管：本次激活调用 `ctx.supersede()` 并返回错误。同一次激活重复认领时 fence 相等，认领放行。
- 每次增量调用 `store::commit`，执行 `UPDATE ... SET value = $value WHERE id = $id AND fence = $fence`。影响 0 行说明行已被更大的 fence 认领，本次激活调用 `ctx.supersede()` 让出，不覆盖新 owner 的计数。

内存里的 `value` 只是当前 owner 的缓存，权威值在数据库里。写入出错时库里的值可能已经更新，所以写入出错也会让出本次激活，由下一次激活从库里重读。

## HTTP 状态码

| 情况 | 状态码 |
| --- | --- |
| 实体不可用、繁忙、被抢占、激活失败 | 503，调用没有写入，可以重试 |
| 增量写入失败 | 500，可能已经落库，不要盲目重发 |
| 超时 | 504，可能已经执行 |
| 中断、应答无法送达 | 502，可能已经执行 |
