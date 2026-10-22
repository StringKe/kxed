# 2026-10-14 本机 34fad653 TiDB 上 Cron occurrence 在 drain 中被重跑

[第 50 轮修复记录](2026-10-14-58aaa161-r50-fix.md)登记过一次失败：TiDB 上的 `process::cron::a_drained_executor_finishes_its_in_flight_occurrence_once` 以 `Succeeded(2)` 结束。本记录给出来源、合同判定、用例改动与改后的运行结果。

| 项 | 结论 |
| --- | --- |
| 来源 | 续租在 TiDB 上超过用例 400ms 的 `control_deadline`，本地租期到期后第一个进程按合同交还，第二个进程接管重跑 |
| 合同 | 执行是至少一次，用例「只执行一次」的断言依赖续租及时确认，超出合同 |
| 框架缺陷 | 没有发现 |
| 用例改动 | `34fad653`：Cron 多进程场景的 worker 租期 1.5s 改为 4.5s，首个到期时刻余量 2s 改为 3s，drain 场景的断言消息附带两个进程的日志与退出结果；新增 drain 中续租未确认交出 attempt 的确定性用例 |
| 改后 TiDB 运行 | 目标用例 57 次 PASS，整轮 5 次 PASS |
| 未运行 | 见「未运行」表 |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | 改前运行在 `288970f6` 加临时诊断输出上（`ExecutionLease::renew`、`settle`、领取与 `drain_for` 处的 `eprintln!`，不改行为，没有提交）；改后运行在 `34fad653` 上，工作区与该提交一致 |
| 主机 | macOS 27.0，arm64，18 核；运行期间其他会话占用 CPU，1 分钟负载约 20 |
| 工具链 | rustc 1.98.1；shell 继承了 `RUSTUP_TOOLCHAIN=1.98.0`，循环脚本先 `unset` 它再调用 cargo |
| 服务 | OrbStack；仓库根 `compose.yaml` 的 `tidb`（v8.5.8，unistore）、`pg`、`mysql`、`redis`、`task-redis`、`task-valkey`，结束后 `docker compose stop` |

## 来源

失败轮次是 `58aaa161`（提交时间 11:49:33 UTC）之后的第一轮 TiDB `task-sql`，开始于 11:49:50 UTC。TiDB 慢日志（阈值 300ms）在这一轮里有一条属于 Cron 进程场景的续租：

| 时刻（UTC） | 语句 | 耗时 |
| --- | --- | --- |
| 11:50:31.194 | namespace `db71cf3d-…` 的 `kxed_task_control` 读取 | Query 0.442s，Compile 0.441s |
| 11:50:31.360 | 同一 namespace、task `321d1609…`、generation 1 的续租 UPDATE，租期参数 1500ms | Query 0.609s，Compile 0.531s |
| 11:50:31.757 | 同一 namespace 的 `kxed_cron_schedules` 读取，`kind = 44350`、`identity = 'test.cron-process'`，即 `CronProcessTask` | Query 0.331s，Compile 0.317s |

同一秒内其他 namespace 的语句也有 0.3s 到 0.94s 的 Compile 时间，执行本身只有几毫秒。主日志里这一轮的 `schemaVersion` 在十几秒内从 40423 升到 41249，其他用例在同一个 TiDB 上建删临时库与表。

场景 worker 的设置是租期 1500ms、续租间隔 500ms、单次续租期限 `control_deadline` 400ms、重试退避 20ms。`ExecutionLease::renew` 在期限内没有得到确认时返回 `Unconfirmed`，不延长本地租期。从最后一次确认起，约 1s 内的续租都没有在 400ms 内确认，本地租期就会到期：`guard` 撤销 handler，`settle` 交还租约，记录保留 `started`，第二个进程领取后按接管计 attempt 1 并重跑。`Succeeded(2)` 里的 2 是 `CronProcessTask::run` 返回的 host 编号，表示结算来自第二个进程。失败那次耗时 5.4s，平时约 3s，多出的时间与「租期到期后接管再跑 1.5s」一致。

慢日志只记到一条超时的续租；后续续租可能排在被慢语句占满的 4 条连接之后，在客户端取连接时超时，不会到达服务端。这一点是推断，失败时两个进程的日志没有保留。

本机复现没有成功：改前共 30 次 TiDB 整轮、400 次目标用例压测，打出的续租耗时最大 61ms、最小剩余租期 845ms。在 TiDB 上每秒约 35 次 DDL（`CREATE TABLE`、`CREATE INDEX`、`ALTER TABLE`、`DROP TABLE`）的压测里，续租耗时最大 18ms；能让编译变慢到 0.5s 以上的具体条件仍是 UNKNOWN。

## 已排除的路径

| 路径 | 结论 | 依据 |
| --- | --- | --- |
| 续租未确认，本地租期到期后交还，另一进程接管 | 成立 | 上文慢日志；新用例 `faults::renewal::a_draining_owner_whose_renewals_stay_unconfirmed_hands_the_attempt_over` 在 SQLite 与 TiDB 上确定性地走通这条路径 |
| 同一 occurrence 被重新触发成另一个 Task | 排除 | 失败结果来自同一个 `TaskHandle`，TaskId 相同；`advanced_once` 只检查结果之后的计划状态 |
| 第二个进程在租约有效时领走 | 排除 | 领取条件 `lease_until <= now` 在服务端按行锁读取求值，unistore 单节点；只有续租没有落地时才成立，回到第一条 |
| `58aaa161` 修过的 drain 中途领取交还 | 排除 | 那条路径只交还 drain 开始后才答复的领取；这里的记录已在执行，由 `settle` 在本地租期到期后交还 |
| 第一个进程结算失败后等租期过期再接管 | 不能完全排除 | 失败时的第一个进程日志没有保留；结算失败后要再等一个完整租期，总耗时应超过 6s，与 5.4s 不符 |
| drain 在窗口内置 `stopping` 或撤销租约 | 排除 | `drain_for` 只关闭外部准入并等在途归零，`stopping` 与 `lease_stop` 只在 `shutdown_for` 置位 |

## 合同判定

[SPEC](../SPEC.md) 的持久模式一节写明执行至少一次、业务副作用不保证只执行一次。[Task 存储协议](../../capabilities/task/STORAGE.md)写明租约失效后由其他进程以新 generation 接管、按接管计 attempt，旧 owner 的终态提交被 fence 拒绝。[Task README](../../capabilities/task/README.md) 的 drain 只承诺等待已接纳的任务，不延长租约。恰好一次只对结算成立：一个 occurrence 只有一次终态写入赢下。

生产缺省是租期 30s、`control_deadline` 1s、续租间隔 10s，连续未确认可以持续约 20s；用例的 1.5s 租期只容得下约 1s。

## 改动

| 文件 | 改动 |
| --- | --- |
| `capabilities/task/tests/cron_process_scenario/worker.rs` | worker 租期 4.5s，续租间隔 1.5s，可容约 3s 连续未确认 |
| `capabilities/task/tests/cron_process_scenario/mod.rs` | `window` 从存储时钟三秒后开始；DDL 压测下登记计划超过 2s 余量，`schedule_cron` 以 `CronNoFuture` 失败过一次 |
| `capabilities/task/tests/cron_process_scenario/drain.rs` | 断言消息附带第一个进程的退出结果与两个进程的日志 |
| `capabilities/task/tests/storage_sql/faults/renewal.rs` | 新增 drain 中续租一直未确认的用例：handler 被撤销且没有 `finished`，drain 返回 Ok，接管方以 attempt 1 结算为 `Succeeded((2, 1))` |

## 结果

改前（`288970f6` 加诊断输出）：

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| 目标用例单独循环 | PASS | 32 次 |
| `process::` 组循环 | PASS | 10 次，每次含 6 条 Cron 场景 |
| `cargo xtask services rounds --sql tidb --only task-sql` | 11 次 PASS，1 次 FAIL | 每次 374 个；FAIL 的一次见「其他失败」，之后 TiDB 上的 task-sql 见 [第 51 轮记录](2026-10-14-9b5d6968-r51.md#结果) |
| 整轮 nextest 与目标用例压测并发 | 整轮 17 次 PASS、1 次 FAIL；压测 240 次 PASS | FAIL 的一次见「其他失败」，登记在 [TiDB 轮次复跑记录](2026-10-22-359ed484-sql-backend-rounds.md) |
| 目标用例压测，与 xtask 整轮并发 | 59 次 PASS，1 次 FAIL | 失败的一次由测试环境造成，见「其他失败」，之后 TiDB 上的 task-sql 见 [第 51 轮记录](2026-10-14-9b5d6968-r51.md#结果) |
| 目标用例压测，24 个 `yes` 占满 CPU | PASS | 40 次 |
| 目标用例压测，TiDB 每秒约 35 次 DDL | 59 次 PASS，1 次 FAIL | `CronNoFuture`，由 `window` 余量改动处理，之后 TiDB 上的 task-sql 见 [第 51 轮记录](2026-10-14-9b5d6968-r51.md#结果) |

改后（`34fad653`）：

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| SQLite 上 `faults::renewal::` 与 `process::cron::` | PASS | 5 个、6 个 |
| TiDB 整轮 nextest（`task-sql` 的同一筛选）与目标用例压测并发 | PASS | 整轮 5 次，每次 375 个；目标用例压测 40 次 |
| TiDB 上 `process::cron::` 与新用例压测，每秒约 35 次 DDL | PASS | 12 次，每次 7 个 |
| `cargo xtask services rounds --sql pg --only task-sql` | PASS | 380 个，70.1s |
| `cargo xtask services rounds --sql mysql --only task-sql` | PASS | 374 个，63.3s |
| `cargo xtask services rounds --kv redis --only task-kv` | PASS | 136 个，含 6 条 Cron 进程场景 |
| `cargo xtask services rounds --kv valkey --only task-kv` | PASS | 136 个 |
| `cargo nextest run --locked --no-fail-fast -p kxed-task --all-targets --all-features` | PASS | 888 个，SQLite |
| `cargo clippy --locked -p kxed-task --all-targets --all-features -- -D warnings`、`cargo fmt --check -p kxed-task` | PASS | |
| `cargo test --locked -p xtask`、`cargo xtask code-shape`、`cargo xtask docs-check` | PASS | xtask 576 个 |

目标用例在改后的 TiDB 上共运行 57 次，全部 PASS。

## 其他失败

| 用例 | 现象 | 结论 |
| --- | --- | --- |
| `activation::recovery_waits_for_activation_and_readiness_failure_does_not_claim_work` | 与目标用例压测并发的第 4 次整轮里，存储时钟越过到期时刻后记录是 `Queued` 而不是 `Scheduled`，租约为空 | 此后在 359ed484 上同形并发循环 10 次未再出现，见 [TiDB 轮次复跑记录](2026-10-22-359ed484-sql-backend-rounds.md) |
| `faults::remote_observe::a_corrupt_lease_record_counts_the_attempt_instead_of_handing_it_back`，以及压测中的目标用例 | 0.008s 与 0.089s 内失败，后者报 `cron_process_scenario/worker.rs:102` 启动子进程 `NotFound` | 测试环境造成：两个 cargo 进程环境变量不同，并发运行时互相重新链接同一个测试二进制，子进程按旧路径启动；改后的运行不再并发调用两种环境 |
| 目标用例（DDL 压测） | `schedule_cron` 返回 `CronNoFuture` | `window` 只留 1 到 2s 余量，慢库上登记计划超过余量；改为 3s 起 |

运行期间 TiDB 慢日志里另有几条续租的 `LockKeys_time` 约 3.06s，来自其他用例持有任务行锁的场景，不在本记录的范围内。

## 未运行

| 项 | 状态 | 原因 |
| --- | --- | --- |
| `cargo xtask gate` | UNKNOWN -> PASS | 本次只按改动范围运行了 kxed-task 的 nextest、clippy、fmt 与 xtask 的检查；完整 gate 在包含本提交的 `9b5d6968` 上 PASS，见 [第 51 轮记录](2026-10-14-9b5d6968-r51.md) |
| task-sql-pause、task-sql-clock、task-sql-blackhole | SKIP | 没有改存储或冻结、时钟、回池路径 |
| TiDB 编译耗时 0.5s 以上的触发条件 | UNKNOWN -> PASS（`359ed484`） | 本机 DDL 压测没有复现，只有失败时段的慢日志，登记在 [TiDB 轮次复跑记录](2026-10-22-359ed484-sql-backend-rounds.md) |
| 其他真实库轮次、release、verify-all、reliability | SKIP | 不受本次改动影响 |
