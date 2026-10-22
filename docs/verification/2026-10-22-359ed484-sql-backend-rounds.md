# 2026-10-22 本机 359ed484 TiDB 上的时钟跳变、冻结、黑洞与存储中断轮次，以及 sqlx-core 补丁判据

| 项 | 结论 |
| --- | --- |
| TiDB 时钟跳变轮次 | PASS，3 个用例 |
| TiDB 冻结、黑洞与存储中断五轮 | PASS |
| TiDB durable Event 轮次（含停机一步） | PASS |
| TiDB Task 存储轮次 | PASS，389 个用例 |
| activation 用例与 `process::` 用例并发循环（tidb） | 10 次全部 PASS |
| 续租语句编译耗时 | 没有复现 0.5s 以上，下限写入 STORAGE.md |
| sqlx-core 补丁判据 | 原版上 4 条用例失败、带补丁 4 条用例通过，判据成立 |
| TiDB 的 fly-tenant 格子 | UNKNOWN，见「未运行」与 [KNOWN-ISSUES](../KNOWN-ISSUES.md#tidb-fly-tenant-outage) |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | 运行在 `359ed484` 加本次改动的工作区上，改动提交后的第一个提交即本记录所在提交 |
| 主机 | macOS 27.0，arm64；其他会话同时占用 CPU，1 分钟负载约 20 |
| 工具链 | rustc 1.98.1 |
| 服务 | OrbStack；`compose.yaml` 的 `tidb`（v8.5.8，unistore）、`pg`、`mysql`；`compose.tools.yaml` 的 `netfilter` 与新增的 `tidb-faketime` |

## 结果

| 命令 | 结果 |
| --- | --- |
| TiDB 时钟跳变 | PASS：向前越过租期只接管一次、向后跳变不提前接管、越过 `result_ttl` 读成 410 再 404 |
| TiDB 冻结 | PASS，2 个用例 |
| TiDB 回池黑洞 | PASS，4 个用例 |
| TiDB Resident 存储中断 | PASS，3 个用例 |
| TiDB Auth 冻结 | PASS，2 个用例 |
| TiDB Auth 黑洞 | PASS，3 个用例 |
| TiDB durable Event | PASS，非中断 6 个用例与 `outage_` 1 个用例 |
| TiDB Task 存储 | PASS，389 个用例 |

命令形如 `cargo xtask services rounds --sql tidb --only <轮次>`，轮次依次为 `task-sql-clock`、`task-sql-pause`、`task-sql-blackhole`、`resident-sql`、`auth-sql-pause`、`auth-sql-blackhole`、`event-durable`、`task-sql`；退出码均为 0。

TiDB 的 pause 与 auth 轮次第一次运行时失败在测试库里留着旧版本 schema（`Unknown column 'due_unix_ms'`，上一代代码建的表）；删掉并重建 `kxed_task_test` 与 `kxed_auth_test` 后全部 PASS，与本次代码无关。

## TiDB 时钟注入

tidb-server 是静态链接的 Go 程序，时间走 vDSO，`LD_PRELOAD` 的 libfaketime 无效。`tidb-faketime` 镜像在构建时把 tidb-server 里的 `__vdso_clock_gettime` 与 `__kernel_clock_gettime` 符号名改成不存在的名字，Go 运行时回退到真实的 `clock_gettime` 系统调用；启动器 `faketime-go` 用 seccomp user notification 截获 `CLOCK_REALTIME`，写回加上偏移文件秒数的时间，其余时钟放行。镜像内实测：偏移 `+4000` 时 `unix_timestamp(current_timestamp(3))` 比真实时间大 4000s，`-3600` 时小 3600s。

TiDB 前跳时钟后有一处额外行为：schema 有效期按本机墙钟计，超过 `--lease` 后到下一次 schema 重载前写事务提交返回 8027。默认 lease（45s）下前跳后约 18s 才恢复，镜像默认 `--lease=3s` 后第一次写入在 1s 内成功；用例的 `jump` 在存储时钟越过跳变量后再等一次写入成功才断言。

## activation 用例

用例把两条记录的到期余量从 300ms 放大到 5s，停机后与就绪失败阶段两次读记录的 `generation`，要求都为 0（从未被领取），并断言原进程停机前没有执行过任何 attempt。在 TiDB 上与 `process::` 用例同一次 nextest 并发运行 10 次，全部通过；没有发现未就绪进程领取，「就绪失败不领取」的合同没有被违反。

## 续租编译耗时

在单机 unistore 上开慢日志（`tidb_slow_log_threshold` 50ms），用 `information_schema.slow_query` 的 `Compile_time` 采集：

| 场景 | 续租形状 UPDATE 的最大 Compile_time |
| --- | --- |
| 8 个会话循环 DDL（建库、建表、加索引、加列、删库），同时每秒约 10 次续租 UPDATE，80s | 0.041s |
| 同上，TiDB 容器限 0.3 CPU，40s | 0.073s |

没有复现 0.5s 以上。此前失败时段的慢日志显示同一秒内其他 namespace 的语句 Compile_time 同样在 0.3s 到 0.94s，因此触发条件记为整台 TiDB 的编译被同时拖慢，不是续租语句自身的问题。

## sqlx-core 补丁判据

临时去掉根 `Cargo.toml` 的 `[patch.crates-io]` 条目（用 crates.io 的 sqlx-core 0.9.0），并注释掉各 crate 里检查补丁标记的 `const _` 行，运行 `cargo xtask services rounds --sql mysql --only task-sql-blackhole`：

原版上的结果（均为预期的失败）：

- `an_idle_connection_reaped_on_a_blackholed_server_frees_the_pool_slot`：空闲回收的连接在黑洞服务器上一直没有关闭。
- `closing_a_pool_whose_idle_connection_is_blackholed_completes`：关池超过 15s 不返回。
- `an_abandoned_write_on_a_blackholed_connection_frees_the_pool_slot` 与 `an_overage_connection_with_an_abandoned_write_frees_the_pool_slot`：连接池硬关闭的补丁一并去掉，名额一直放不出。

带补丁时 4 条全部通过。

去补丁的改动没有提交，运行后已还原，还原后带补丁的轮次复跑 4 条 PASS。

## 未运行

| 项 | 状态 | 说明 |
| --- | --- | --- |
| TiDB 的 fly-tenant 格子 | UNKNOWN [KNOWN-ISSUES](../KNOWN-ISSUES.md#tidb-fly-tenant-outage) | 格子已改为在 tidb 上运行，但本机负载约 20 时 full-backend 的首个 `/plugins` 请求在约 100ms 返回 503，baseline 就失败，没有走到 fly-tenant；同一现象在 `db-outage pg` 上同样出现，不是 TiDB 特有，也与本次改动无关。条件：机器空闲时重跑 `cargo xtask db-outage tidb` |
| TiDB 其余轮次 | SKIP | 本次未改动 |
