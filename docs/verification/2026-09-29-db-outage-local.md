# 2026-09-29 本机 C4 数据源断连与恢复

`cargo xtask db-outage` 在 `04d89cc9` 上连续跑 10 次：9 次 PASS，1 次 FAIL。每次覆盖 4 个格子、N=1 与 N=3、每组 2 至 3 个故障，共 20 个判定。FAIL 出现在第 1 次的 Valkey N=1 冻结恢复阶段：一个 Task 已查到 `succeeded`，随后读结果返回 404。单独跑 Valkey 格子 20 次全部 PASS，没有复现。

之后同一症状在 MySQL N=3 冻结恢复后又出现 2 次，其中 1 次出现在恢复后逐进程重复读结果 20 遍的强化判定中。MySQL 的根因已定位：冻结期间被取消的 `BEGIN` 让连接带着服务器端事务回到连接池，见下文 B644。Valkey 的那 1 次没有找到对应机制，记为 B645。

修复后在 `1472e8c3` 上连续跑 mysql 与 valkey 两个格子 20 次，20/20 PASS，每次都包含恢复后逐进程重复读结果 20 遍的判定。

其余判定全部成立，包括：

- 数据源停机或冻结时，请求在超时上限内失败，进程存活。
- `/readyz` 在上限内翻为 503。
- 数据源回来后无需重启即恢复，session 计数不丢不重。
- 故障前提交的持久 Task 全部成功，且结果一致。

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `04d89cc9`（full-backend 驱动在 `b9021cd2`）；10 次循环的代码与 `04d89cc9` 的差别只有结算失败诊断和格子过滤参数 |
| binary | debug 构建的 `target/debug/kxed-full-backend`，`KXED_ENV=external` |
| 数据源 | harness 每组新建专用容器：`postgres:18.6-alpine`、`mysql:8.4`、`redis:8.10.1-alpine`、`valkey:8.1.10-alpine`，Redis/Valkey 开启 AOF `always` 与 `noeviction`；结束后删除 |
| 覆盖配置 | request timeout 10s，数据库与 Redis 健康检查间隔 1s，Task 租期 6s，推导见 [BENCH 第 3.5 节](../BENCH.md#35-resident-多进程门禁) C4 段落 |
| 主机 | macOS 27.0，Apple M5 Max，18 核，128 GiB，OrbStack |

## 命令

```bash
for i in {1..10}; do cargo xtask db-outage; done
for i in {1..20}; do cargo xtask db-outage valkey; done
# 1472e8c3，修复 B644 之后
for i in {1..20}; do cargo xtask db-outage mysql valkey; done
```

## 结果

以下数值取自 9 次 PASS 的完整运行，每项给出最小值到最大值。

| 故障 | 请求最长耗时（上限 12s） | `/readyz` 翻为 503（上限） | 数据源回来后恢复（上限） |
| --- | --- | --- | --- |
| SQL 停机 | 2,001 至 7,255ms | 10,029 至 19,412ms（25s） | 13 至 1,133ms（15s） |
| SQL 冻结 | 10,001 至 10,005ms，由 request timeout 截断 | 19,008 至 19,035ms（25s） | 6 至 3,903ms（15s） |
| Redis/Valkey 停机 | 5,002 至 5,005ms | 10,019 至 14,017ms（17s） | 2,556 至 12,025ms（43s） |
| Redis/Valkey 冻结 | 5,002 至 5,005ms | 14,010 至 14,021ms（17s） | 5 至 1,043ms（43s） |

- **持久 Task 执行次数**：Task 存储本身断开时，执行次数多于任务数。例如 N=3 下 9 个任务执行了 21 次。原因是续租失败后租约到期，Task 被重新领取执行，符合 [`SPEC.md`](../SPEC.md) 的「执行至少一次」。SQL 格子里只断 Redis 时，Task 存储不受影响，执行次数等于任务数。
- **SQL 冻结时的请求耗时**：SeaORM 默认没有 statement timeout，冻结期间已取得连接上的 ping 要等 request timeout 取消。在此之前连接一直被占用。
- **N=3**：session 计数跨进程连续递增，没有跳号。

## MySQL 冻结后读不到新记录（B644）

sea-orm 2.0.2 使用 sqlx 0.9。sqlx 的 MySQL 与 PostgreSQL `begin` 在服务器回复 `BEGIN` 之后才增加事务深度。如果 future 在 `BEGIN` 已发出、回复未到时被取消，深度仍为 0，`DatabaseTransaction` 的 Drop 不会排队 ROLLBACK。连接随后回池，服务器端却已开启事务：

- MySQL 默认 REPEATABLE READ，这条连接之后的单条 SELECT 都在旧快照里执行。之后提交的 Task 在这条连接上查不到，`inspect` 返回空，HTTP 返回 404。
- PostgreSQL 为 READ COMMITTED，读不受影响，但这条连接上的写要到下一次提交才生效，遇到回滚则丢失。

数据库冻结时，request timeout 与控制期限会大量取消在途调用，正好命中这个窗口。

确定性复现：单连接、取出前不探活的 store 在冻结期间以 300ms 期限调用 `finish`，恢复后由另一连接池提交一批新 Task，再用单连接 store 读取。修复前 MySQL 读到 `None`，修复后 MySQL 与 PostgreSQL 都 PASS。

修复：Task、Auth 与 Fly 的 SQL 存储改在独立 tokio 任务中开启事务，`BEGIN` 总能完成；调用方已离开时，事务随任务结束排队回滚。确定性复现用例与冻结期间取消调用的用例都保留在 `capabilities/task/tests/storage_sql/pause_consistency.rs`，MySQL、PostgreSQL 与 Valkey 上 PASS。

同一轮还修复了 harness 的端口竞争：选好端口后释放再交给容器或进程，期间可能被其他进程占用，第 11 次运行因此报 `AddrInUse`。`1472e8c3` 起端口在临时端口范围外选取，并一直持有到分配结束。

## 未定位的失败（B645）

第 1 次运行的 Valkey N=1 冻结阶段，恢复后出现如下现象：

- `GET /tasks/ed611c3a28924688897dc638af81666c` 返回 `succeeded`。
- 1ms 后，同一进程的 `/result` 返回 404 `task not found`，即存储的 `inspect` 返回了 nil。

静态审查没有找到能在结果保留期（5 分钟）内删除已成功记录、或让它不可见的路径。剩余嫌疑按可能性依次为：

1. 冻结期间回复与请求错配。
2. Valkey 时钟前跳。
3. key 被外部删除。

harness 已在结算失败时抓取服务器 `TIME`、Task 记录和过期索引分数，再次出现时即可区分这三种情况。Valkey 的存储测试在冻结期间取消读取、批量查询与 `finish` 后读回新旧记录，串行套件 PASS，没有复现。

`994b7807` 上又连续跑 `cargo xtask db-outage valkey` 30 次，30/30 PASS，仍未复现。加上 B644 修复后的 20 次，Valkey 格子已连续 50 次 PASS。

复查 fred 10.1.0 的路由后，没有找到回复错位的路径：
- 在途命令按先进先出匹配回复。
- 超时命令不写出，或者在队列中照常占位。
- `max_command_attempts=1` 保证断线后不重发。

脚本按 id 读取时，记录不存在与其他脚本的否定回复都是 nil，客户端无法区分，所以回复错位会被误报成 404。

处置：Task 的 `get`、`inspect` 与 Cron 的 `get` 脚本改为回显请求 id，返回 `{id, 回复}`，记录不存在时回复为 nil。客户端收到裸 nil 或别的 id 时，记错误日志并返回 `Unavailable`（HTTP 503，可重试），不再当作不存在。

## 回归

- `1472e8c3` 上 `cargo xtask db-outage mysql valkey` 20/20 PASS。
- `bc7ff488` 上 `cargo xtask db-outage valkey` 20/20 PASS，没有错位日志；`storage_redis` 串行套件在专用 Valkey 与 Redis 容器上各 62/62 PASS。
- 同一 revision 上 `cargo xtask rooms-cluster` PASS，覆盖共享的集群启动代码。
- `cargo test --locked -p xtask` 115/115 PASS。
- `cargo test --locked -p kxed-example-full-backend` 20/20 PASS。
- `cargo clippy --locked -p xtask -p kxed-example-full-backend --all-targets -- -D warnings` PASS。
- `cargo fmt --all -- --check` PASS。
- `cargo xtask code-shape` PASS。
