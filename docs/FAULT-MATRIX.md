# 故障矩阵

本页按能力、故障与后端列出故障场景的最近运行证据。PASS 链接运行记录，UNKNOWN 链接 [已知问题](KNOWN-ISSUES.md) 里的对应行，后端不支持该能力或该故障对它没有意义时写「不适用」。判据写在各自的轮次、命令与用例里，真实应用进程上的故障场景判据见 [故障与恢复场景](RELIABILITY.md)，本页只做索引。

新增故障场景、给轮次加后端或补齐证据时，在同一提交里改本页对应的格子。格子只写 PASS、UNKNOWN 或不适用：PASS 链到 `docs/verification/` 下的记录，并在链接后的括号里用行内代码写出实际运行的 revision（一份记录里的场景可能跑在文件名之外的提交上；括号里的 revision 必须出现在所链记录里，`docs-check` 逐个核对），UNKNOWN 链到已知问题表格里用 `<a id>` 标出的那一行，写明缺少的条件与解除方法。`cargo xtask docs-check` 的 `fault_matrix.rs` 核对这三种写法；`verification_index.rs` 还按首列行内代码里的步骤名（带连字符的小写词，如 `fly-cluster`、`task-kv`、`db-outage`）找更新的 PASS 记录。末列是「证据」的表，格子必须改链最新的那份；按后端分列的表，最新记录跑过这个后端时改链，没跑过时在链接后写出所链运行的 revision，并链到说明为何没重跑的已知问题行：`services rounds` 的轮次链 [first-backend-rounds](KNOWN-ISSUES.md#first-backend-rounds)，`db-outage` 这类单独运行的场景链 [release-and-verify-all](KNOWN-ISSUES.md#release-and-verify-all)。读者据此知道当前 HEAD 上这一格没有重跑。

PASS 格括号里第一个 revision 之后，用例被改写过，那次运行跑的就是旧用例体。`fault_matrix.rs` 因此用 `git diff` 核对首列与 PASS 格本身点名的用例：行内代码是已跟踪文件的路径，或是至少含两个下划线、能在已跟踪 Rust 文件里找到 `fn` 定义的用例名时，该文件在这个 revision 之后有提交改动，这一格就 FAIL。点名的用例名找不到定义（改名或删除），或以 `.rs` 结尾却不是从仓库根写起的已跟踪路径时，这一格同样 FAIL。重跑后改链；重跑之前改成链到已知问题行的 UNKNOWN。

运行所在的提交在 autosquash 后不可达时，括号里写记录「代码」一行给出的代码身份（autosquash 前后树相同），不写不可达的提交；记录里的说明是这样写的依据。首列只写单词轮次名（`cache`、`seaorm`）或用例名的行不在按步骤名找更新记录的核对里，改链靠人工对照；首列只写轮次名、步骤名或只含一个下划线的名字（`cron_process`、`presence_crash`）时，用例文件的改动也不在 `git diff` 核对里，改用例的提交要同时检查这些行。

`cargo xtask db-outage`、`reliability --only task-partition` 与 `upgrade-mix` 这类不属于 `services rounds` 的场景不会被 `--affected` 选中，要单独运行或随 `cargo xtask reliability`、verify-all 运行。它们的格子链的记录文件名带运行的 revision，这个 revision 落后 HEAD 时，这一格只证明那个 revision；全集最近一次运行与重跑条件见 [release-and-verify-all](KNOWN-ISSUES.md#release-and-verify-all)。

## 故障的做法

| 故障 | 做法 |
| --- | --- |
| 停机 | `docker stop` 数据源容器，之后再启动 |
| 冻结 | `docker pause` 数据源容器：连接保持，服务端不应答 |
| 黑洞 | iptables 丢弃发往数据源的包：连接不报错，也收不到回包 |
| 服务器时钟跳变 | faketime 镜像让数据源服务器的时钟前跳或后跳 |
| 慢盘、写满 | 冻结或写满 Task 库所在的卷 |
| 数据源分区 | 一个应用进程与数据源之间断开，其余进程照常 |
| 进程故障 | 对应用进程 SIGKILL、SIGSTOP 或在 drain 中途停止 |

## 存储与数据源

| 能力 | 故障 | SQLite | PostgreSQL | MySQL | TiDB | Redis | Valkey |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Task、Cron 与 durable 发布（应用层，`cargo xtask db-outage`；504 按原键重提这条判据没有触发过，见 [commit-unknown-resubmit-untriggered](KNOWN-ISSUES.md#commit-unknown-resubmit-untriggered)） | 停机、冻结、黑洞 | 不适用 | [PASS](verification/2026-10-19-0c8b1625-naming-s.md#结果)（`0c8b1625`） | [PASS](verification/2026-10-13-70dbdb63-r49-r5.md)（`70dbdb63`，之后见 [release-and-verify-all](KNOWN-ISSUES.md#release-and-verify-all)） | [PASS](verification/2026-10-13-70dbdb63-r49-r5.md)（`70dbdb63`，之后见 [release-and-verify-all](KNOWN-ISSUES.md#release-and-verify-all)） | [PASS](verification/2026-10-13-70dbdb63-r49-r5.md)（`70dbdb63`，之后见 [release-and-verify-all](KNOWN-ISSUES.md#release-and-verify-all)） | [PASS](verification/2026-10-13-70dbdb63-r49-r5.md)（`70dbdb63`，之后见 [release-and-verify-all](KNOWN-ISSUES.md#release-and-verify-all)） |
| Task 存储（存储层，`task-sql-pause` 与 `task-kv`） | 冻结 | 不适用 | [PASS](verification/2026-10-21-ceba93cc-naming-ah.md#结果)（`ceba93cc`） | [PASS](verification/2026-10-21-927ef98b-naming-ag.md#结果)（`927ef98b`，之后见 [first-backend-rounds](KNOWN-ISSUES.md#first-backend-rounds)） | [PASS](verification/2026-10-22-359ed484-sql-backend-rounds.md#结果)（`359ed484`） | [PASS](verification/2026-10-21-ceba93cc-naming-ah.md#结果)（`ceba93cc`） | [PASS](verification/2026-10-21-927ef98b-naming-ag.md#结果)（`927ef98b`，之后见 [first-backend-rounds](KNOWN-ISSUES.md#first-backend-rounds)） |
| Task 存储（存储层，`task-sql-blackhole`） | 黑洞 | 不适用 | [PASS](verification/2026-10-21-ceba93cc-naming-ah.md#结果)（`ceba93cc`） | [PASS](verification/2026-10-21-927ef98b-naming-ag.md#结果)（`927ef98b`，之后见 [first-backend-rounds](KNOWN-ISSUES.md#first-backend-rounds)） | [PASS](verification/2026-10-22-359ed484-sql-backend-rounds.md#结果)（`359ed484`） | 不适用 | 不适用 |
| Task 存储（`task-sql-clock` 与 `task-kv`） | 服务器时钟跳变 | 不适用 | [PASS](verification/2026-10-21-ceba93cc-naming-ah.md#结果)（`ceba93cc`） | [PASS](verification/2026-10-21-927ef98b-naming-ag.md#结果)（`927ef98b`，之后见 [first-backend-rounds](KNOWN-ISSUES.md#first-backend-rounds)） | [PASS](verification/2026-10-22-359ed484-sql-backend-rounds.md#结果)（`359ed484`） | [UNKNOWN](KNOWN-ISSUES.md#redis-task-clock-jump) | [PASS](verification/2026-10-21-927ef98b-naming-ag.md#结果)（`927ef98b`，之后见 [first-backend-rounds](KNOWN-ISSUES.md#first-backend-rounds)） |
| Task 存储（`cargo xtask slow-disk`） | 慢盘 | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果)（`c5e36da2`，之后见 [release-and-verify-all](KNOWN-ISSUES.md#release-and-verify-all)） | [UNKNOWN](KNOWN-ISSUES.md#sql-slow-disk) | [UNKNOWN](KNOWN-ISSUES.md#sql-slow-disk) | [UNKNOWN](KNOWN-ISSUES.md#sql-slow-disk) | [UNKNOWN](KNOWN-ISSUES.md#redis-slow-disk) | [UNKNOWN](KNOWN-ISSUES.md#redis-slow-disk) |
| Task 存储（`cargo xtask disk-full`） | 写满 | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果)（`c5e36da2`，之后见 [release-and-verify-all](KNOWN-ISSUES.md#release-and-verify-all)） | [UNKNOWN](KNOWN-ISSUES.md#non-sqlite-disk-full) | [UNKNOWN](KNOWN-ISSUES.md#non-sqlite-disk-full) | [UNKNOWN](KNOWN-ISSUES.md#non-sqlite-disk-full) | [UNKNOWN](KNOWN-ISSUES.md#non-sqlite-disk-full) | [UNKNOWN](KNOWN-ISSUES.md#non-sqlite-disk-full) |
| Task 存储（`kxed-task-orchestrator --datasource-partition`，单机 docker 放置） | 数据源分区 | 不适用 | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果)（`c5e36da2`，之后见 [release-and-verify-all](KNOWN-ISSUES.md#release-and-verify-all)） | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果)（`c5e36da2`，之后见 [release-and-verify-all](KNOWN-ISSUES.md#release-and-verify-all)） | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果)（`c5e36da2`，之后见 [release-and-verify-all](KNOWN-ISSUES.md#release-and-verify-all)） | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果)（`c5e36da2`，之后见 [release-and-verify-all](KNOWN-ISSUES.md#release-and-verify-all)） | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果)（`c5e36da2`，之后见 [release-and-verify-all](KNOWN-ISSUES.md#release-and-verify-all)） |
| Cron 多进程场景（`process::cron` 由 `task-sql` 与 gate 的 test 步运行，`cron_process` 由 `task-kv` 运行） | 进程故障 | [PASS](verification/2026-10-21-ceba93cc-naming-ah.md#结果)（`ceba93cc`） | [PASS](verification/2026-10-21-ceba93cc-naming-ah.md#结果)（`ceba93cc`） | [PASS](verification/2026-10-21-ceba93cc-naming-ah.md#结果)（`ceba93cc`） | [PASS](verification/2026-10-21-ceba93cc-naming-ah.md#结果)（`ceba93cc`） | [PASS](verification/2026-10-21-ceba93cc-naming-ah.md#结果)（`ceba93cc`） | [PASS](verification/2026-10-21-927ef98b-naming-ag.md#结果)（`927ef98b`，之后见 [first-backend-rounds](KNOWN-ISSUES.md#first-backend-rounds)） |
| durable Event（`event-durable` 的 `outage_` 一步） | 停机 | 不适用 | [PASS](verification/2026-10-21-ceba93cc-naming-ah.md#结果)（`ceba93cc`） | [PASS](verification/2026-10-16-56fa3a56-naming-b.md#结果)（`56fa3a56`，之后见 [first-backend-rounds](KNOWN-ISSUES.md#first-backend-rounds)） | [PASS](verification/2026-10-22-359ed484-sql-backend-rounds.md#结果)（`359ed484`） | [PASS](verification/2026-10-17-58cf2f45-naming-i.md#结果)（`58cf2f45`，之后见 [first-backend-rounds](KNOWN-ISSUES.md#first-backend-rounds)） | [PASS](verification/2026-10-17-0b371a0c-naming-h.md#结果)（`0b371a0c`，之后见 [first-backend-rounds](KNOWN-ISSUES.md#first-backend-rounds)） |
| Resident SQL 存储（`resident-sql`） | 停机、冻结、黑洞 | 不适用 | [PASS](verification/2026-10-22-46c474fc-naming-r93-fixes.md#结果)（`46c474fc`） | [PASS](verification/2026-10-16-56fa3a56-naming-b.md#结果)（`56fa3a56`，之后见 [first-backend-rounds](KNOWN-ISSUES.md#first-backend-rounds)） | [PASS](verification/2026-10-22-359ed484-sql-backend-rounds.md#结果)（`359ed484`） | 不适用 | 不适用 |
| Auth SQL 存储（`auth-sql-pause` 与 `auth-sql-blackhole`） | 冻结、黑洞、单实例分区 | 不适用 | [PASS](verification/2026-10-21-ceba93cc-naming-ah.md#结果)（`ceba93cc`） | [PASS](verification/2026-10-21-a11dc5bf-naming-af.md#结果)（`a11dc5bf`，之后见 [first-backend-rounds](KNOWN-ISSUES.md#first-backend-rounds)） | [PASS](verification/2026-10-22-359ed484-sql-backend-rounds.md#结果)（`359ed484`） | 不适用 | 不适用 |
| Auth 账户表（`AuthPlugin::with_accounts()`，`auth-sql-pause` 与 `auth-sql-blackhole` 的 `accounts::` 用例） | 冻结、黑洞 | 不适用 | [PASS](verification/2026-10-21-ceba93cc-naming-ah.md#结果)（`ceba93cc`） | [UNKNOWN](KNOWN-ISSUES.md#auth-accounts-blackhole-mysql) | [PASS](verification/2026-10-22-359ed484-sql-backend-rounds.md#结果)（`359ed484`） | 不适用 | 不适用 |
| Fly 业务库（`cargo xtask db-outage` 的 fly-tenant 格子） | 停机、冻结、黑洞 | 不适用 | [PASS](verification/2026-10-19-0c8b1625-naming-s.md#结果)（`0c8b1625`） | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果)（`5fbb48fc`，之后见 [release-and-verify-all](KNOWN-ISSUES.md#release-and-verify-all)） | [UNKNOWN](KNOWN-ISSUES.md#tidb-fly-tenant-outage) | 不适用 | 不适用 |
| Session Redis 存储（`cargo xtask db-outage`） | 停机、冻结、黑洞 | 不适用 | 不适用 | 不适用 | 不适用 | [PASS](verification/2026-10-13-70dbdb63-r49-r5.md)（`70dbdb63`，之后见 [release-and-verify-all](KNOWN-ISSUES.md#release-and-verify-all)） | [PASS](verification/2026-10-13-70dbdb63-r49-r5.md)（`70dbdb63`，之后见 [release-and-verify-all](KNOWN-ISSUES.md#release-and-verify-all)） |
| Session SQL 存储（`session.backend = "database"` 与 `FlyAccountPlugin::seaorm` 内嵌的同一个数据库 store，`cargo xtask db-outage` 的 fly-tenant 格子） | 停机、冻结、黑洞 | 不适用 | [PASS](verification/2026-10-19-0c8b1625-naming-s.md#结果)（`0c8b1625`） | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果)（`5fbb48fc`，之后见 [release-and-verify-all](KNOWN-ISSUES.md#release-and-verify-all)） | [UNKNOWN](KNOWN-ISSUES.md#tidb-fly-tenant-outage) | 不适用 | 不适用 |
| 维护状态（Task 存储或 `database.url` 业务库的共享控制行） | 停机、冻结、黑洞 | 不适用 | [UNKNOWN](KNOWN-ISSUES.md#maintenance-store-outage) | [UNKNOWN](KNOWN-ISSUES.md#maintenance-store-outage) | [UNKNOWN](KNOWN-ISSUES.md#maintenance-store-outage) | [UNKNOWN](KNOWN-ISSUES.md#maintenance-store-outage) | [UNKNOWN](KNOWN-ISSUES.md#maintenance-store-outage) |
| notify outbox | 业务库停机、冻结、黑洞 | 不适用 | [UNKNOWN](KNOWN-ISSUES.md#notify-database-outage) | [UNKNOWN](KNOWN-ISSUES.md#notify-database-outage) | [UNKNOWN](KNOWN-ISSUES.md#notify-database-outage) | 不适用 | 不适用 |
| webhook 去重（`Cache::once`，`crates/kxed/tests/integration/webhook_replay.rs`，进程内 cache 由 gate 的 test 步运行） | 处理返回错误、panic、处理中标记残留（stall 加时钟前移） | 不适用 | 不适用 | 不适用 | 不适用 | [PASS](verification/2026-10-20-79c7087b-naming-ab.md#结果)（`79c7087b`，`cache` 轮次） | [PASS](verification/2026-10-20-79c7087b-naming-ab.md#结果)（`79c7087b`，`cache` 轮次） |
| notify outbox（`relays_survive_kill_and_stop`） | relay 进程 SIGKILL 与 SIGSTOP | [PASS](verification/2026-10-20-79c7087b-naming-ab.md#结果)（`79c7087b`，gate 的 test 步） | [UNKNOWN](KNOWN-ISSUES.md#notify-process-faults) | [UNKNOWN](KNOWN-ISSUES.md#notify-process-faults) | [UNKNOWN](KNOWN-ISSUES.md#notify-process-faults) | 不适用 | 不适用 |
| Security 限流共享后端（`security-shared` 轮次的 `shared_redis_backend_outage_fails_closed_and_recovers_without_restart`） | 冻结（代理停止转发） | 不适用 | 不适用 | 不适用 | 不适用 | [PASS](verification/2026-10-21-ceba93cc-naming-ah.md#结果)（`ceba93cc`） | [UNKNOWN](KNOWN-ISSUES.md#security-rate-valkey-freeze) |
| Cache Redis 后端（`cache` 轮次的 `a_lost_server_surfaces_as_unavailable`） | 连接断开 | 不适用 | 不适用 | 不适用 | 不适用 | [UNKNOWN](KNOWN-ISSUES.md#goal-backlog-pending-record) | [UNKNOWN](KNOWN-ISSUES.md#goal-backlog-pending-record) |
| Cache 锁（Redis 后端，`cache` 轮次 `plugins/cache/tests/redis/exclusive.rs` 的 `a_panicking_work_releases_the_lock_for_another_process`、`a_cancelled_work_releases_the_lock_for_another_process` 与 `a_failed_release_keeps_the_result_and_the_lock_until_its_ttl`） | `run_exclusive` 的 work panic、被取消、释放失败 | 不适用 | 不适用 | 不适用 | 不适用 | [UNKNOWN](KNOWN-ISSUES.md#goal-backlog-pending-record) | [UNKNOWN](KNOWN-ISSUES.md#goal-backlog-pending-record) |
| 命令单实例（`cache` 轮次 `crates/kxed/tests/cli_exclusive_redis.rs` 的 `shared_redis_second_command_process_exits_69_while_the_first_holds_the_lock`） | 两个命令进程经 Redis 竞争同一把锁（竞争路径，不注入故障）：持锁期间第二个以 69 退出，释放后再运行成功 | 不适用 | 不适用 | 不适用 | 不适用 | [PASS](verification/2026-10-20-79c7087b-naming-ab.md#结果)（`79c7087b`） | [PASS](verification/2026-10-20-79c7087b-naming-ab.md#结果)（`79c7087b`） |
| 命令单实例（`cache` 轮次 `crates/kxed/tests/cli_exclusive_redis.rs` 的 `shared_redis_a_killed_lock_holder_blocks_the_next_command_until_its_ttl`） | 持锁的命令进程被 SIGKILL：锁留到 ttl 到期，租约未到期时下一次运行以 69 退出，另一把 1ms 租约的锁到期后以 0 退出；SIGSTOP 超过 ttl 没有用例 | 不适用 | 不适用 | 不适用 | 不适用 | [PASS](verification/2026-10-20-79c7087b-naming-ab.md#结果)（`79c7087b`） | [PASS](verification/2026-10-20-79c7087b-naming-ab.md#结果)（`79c7087b`） |
| Redis plugin 连接（`blackholed_connections_are_replaced_by_unresponsive_detection`，只在进程内 `FakeRedis` 上由 gate 的 test 步运行） | 黑洞 | 不适用 | 不适用 | 不适用 | 不适用 | [UNKNOWN](KNOWN-ISSUES.md#redis-plugin-blackhole-real) | [UNKNOWN](KNOWN-ISSUES.md#redis-plugin-blackhole-real) |
| SeaORM 业务库启动（`seaorm` 轮次的 `a_start_cancelled_during_dialect_detection_closes_its_pool_on_shutdown`） | 启动期连接挂起（代理扣住方言检测的回包）后取消 start | 不适用 | 不适用 | [PASS](verification/2026-10-20-79c7087b-naming-ab.md#结果)（`79c7087b`） | [PASS](verification/2026-10-20-79c7087b-naming-ab.md#结果)（`79c7087b`） | 不适用 | 不适用 |

SQLite 是本机文件，没有连接可停、可冻结或可断，停机、冻结、黑洞、时钟跳变与数据源分区对它不适用；它的故障由慢盘、写满与进程冻结覆盖。Redis 与 Valkey 上 Task 存储的黑洞不设存储层轮次，由第一行 db-outage 的应用层判据覆盖，所以存储层黑洞一行写不适用。

## 对象存储上传

| 故障 | 进程内替身存储 | RustFS（S3 协议） | 本机目录（`object_store.local.root`） |
| --- | --- | --- | --- |
| 请求体中途出错、请求被丢弃、存储停滞 | [PASS](verification/2026-10-20-79c7087b-naming-ab.md#结果)（`79c7087b`，gate 的 test 步，`plugins/object-store/tests/integration/upload/mod.rs`） | 不适用 | [UNKNOWN](KNOWN-ISSUES.md#goal-backlog-pending-record) |
| 正常路径的单次写入与分片上传（`upload-s3`） | [PASS](verification/2026-10-21-ceba93cc-naming-ah.md#结果)（`ceba93cc`，`kxed-plugin-object-store` 全部用例） | [PASS](verification/2026-10-21-ceba93cc-naming-ah.md#结果)（`ceba93cc`，`upload-s3`） | [PASS](verification/2026-10-21-ceba93cc-naming-ah.md#结果)（`ceba93cc`，`plugins/object-store/tests/integration/local_dir.rs`） |
| S3 端点在分片上传中途停机或冻结 | 不适用 | [UNKNOWN](KNOWN-ISSUES.md#object-store-multipart-outage) | 不适用 |
| 目录所在卷写满 | 不适用 | 不适用 | [UNKNOWN](KNOWN-ISSUES.md#goal-backlog-pending-record) |
| 目录失去写权限 | 不适用 | 不适用 | [UNKNOWN](KNOWN-ISSUES.md#goal-backlog-pending-record) |

本机目录列的三种故障由 `plugins/object-store/tests/integration/local_dir_faults.rs` 注入：失去写权限是把运行中的目录改成 0555，要求非 root 用户运行；写满是用 `hdiutil` 挂一个 2 MiB 的磁盘镜像作 `root`，不需要 root，用例只在 macOS 上编译，Linux 上的小 tmpfs 与 loop 设备都要 root，所以写满一格的证据只来自 macOS。

## 进程与集群

| 能力 | 故障 | 放置 | 证据 |
| --- | --- | --- | --- |
| Resident（`kxed-resident-orchestrator` 的 R0 至 R9） | 进程 crash 与 SIGSTOP | 单机 docker | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果)（`c5e36da2`，之后见 [release-and-verify-all](KNOWN-ISSUES.md#release-and-verify-all)） |
| Resident 滚动替换（`kxed-resident-orchestrator rolling` 的 R12，判据见 [BENCH 第 3.5 节](BENCH.md#35-resident-多进程门禁)） | 不设 `fabric.node_id` 的进程逐个摘除、SIGTERM 后以新身份拉起 | 单机 docker | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果)（`c5e36da2`，之后见 [release-and-verify-all](KNOWN-ISSUES.md#release-and-verify-all)） |
| Presence 成员跟踪（`presence_crash`） | 跟踪成员的进程被 SIGKILL，三个进程 | 本机真实进程（gate 的 test 步） | [UNKNOWN](KNOWN-ISSUES.md#goal-backlog-pending-record) |
| Presence 成员跟踪 | 同上，三个及以上进程与离开延迟上界 | 本机真实进程 | [UNKNOWN](KNOWN-ISSUES.md#goal-backlog-pending-record) |
| Task 全局并发（`crates/smoke/tests/cli/limits.rs` 的 `global_concurrency_limits_two_processes_to_one_execution_at_a_time`；名额授予失败交还租约见 `capabilities/task/tests/storage_sql/faults/limits.rs` 的 `sqlite_a_failed_slot_grant_returns_the_claimed_task_to_the_queue`） | 两个服务进程共用 Task 存储同时领取；领到记录后名额授予失败 | 本机真实进程与存储触发器注入（gate 的 test 步） | [UNKNOWN](KNOWN-ISSUES.md#goal-backlog-pending-record) |
| Event 尽力投递（`kxed-event-orchestrator` 的 restart、panic_isolation 与 drain） | 订阅进程被杀后重启、handler panic、drain 中途 | 本机真实进程 | [PASS](verification/2026-10-20-79c7087b-naming-ab.md#结果)（`79c7087b`） |
| Fabric 成员（`kxed-fabric-orchestrator` 的 O4 与 O4b） | 节点进程被杀后下线与重新加入，N=10 | 本机真实进程 | [PASS](verification/2026-10-20-79c7087b-naming-ab.md#结果)（`79c7087b`） |
| 跨进程 dispatch（`kxed-dispatch-orchestrator` 只测吞吐与结果正确，不注入故障） | 执行进程 SIGKILL 与 SIGSTOP | 本机真实进程 | [UNKNOWN](KNOWN-ISSUES.md#dispatch-process-faults) |
| Auth 多 guard 共用 session cookie（`stateful::outage` 的 `one_guard_outage_does_not_fail_anonymous_paths_of_the_shared_cookie`） | 一个 guard 的认证存储中断：匿名路径照常，要求该 guard 身份的路径 503 | 进程内注入（gate 的 test 步） | [PASS](verification/2026-10-20-79c7087b-naming-ab.md#结果)（`79c7087b`） |
| 登录页在 session 存储中断时（`plugins/auth/src/tests/login_page/session_writes.rs` 的 `a_failed_session_write_on_the_login_page_answers_503`） | 带 `return_to` 的登录页 GET 写原地址失败：回 503 `authentication_unavailable`；不带 `return_to` 的 GET 仍 200，POST 不回 503，bearer 请求 200 | 进程内注入（gate 的 test 步） | [PASS](verification/2026-10-20-79c7087b-naming-ab.md#结果)（`79c7087b`） |
| Channels 连接的身份复查（`crates/kxed/tests/integration/channels_revalidate.rs` 的 `brief_store_outages_keep_the_channels_connection_open`、`a_lasting_store_outage_closes_the_channels_connection_without_unauthorized` 与 `revoking_during_a_store_outage_still_says_unauthorized`） | 认证存储短暂中断、持续中断与中断期间撤销 | 进程内注入（gate 的 test 步） | [PASS](verification/2026-10-20-79c7087b-naming-ab.md#结果)（`79c7087b`） |
| Search 引擎查询与写入（`plugins/search/src/http/tests.rs`） | 回包中途断开 | 进程内脚本化回包（gate 的 test 步） | [PASS](verification/2026-10-20-79c7087b-naming-ab.md#结果)（`79c7087b`） |
| Search 引擎查询与写入 | 引擎容器停机、冻结与拒绝连接 | 单机 docker | [UNKNOWN](KNOWN-ISSUES.md#search-engine-outage) |
| Search 同步 relay（`search-engines` 轮次的 `sync_processes`，业务库 PostgreSQL） | relay SIGKILL 与 SIGSTOP、relay 与业务库或 Elasticsearch 分区、业务库停机与冻结 | 单机 docker | [PASS](verification/2026-10-21-927ef98b-naming-ag.md#结果)（`927ef98b`） |
| Search 同步 relay（`sync_processes`，业务库 MySQL 与 TiDB） | 同上 | 单机 docker | [UNKNOWN](KNOWN-ISSUES.md#search-relay-mysql-tidb) |
| Cache 与 Security 限流（`redis-cluster`、`redis-sentinel` 轮次的 `topology` 用例） | 两个进程共享读写与计数时 kill 主节点，故障切换期间有界失败、之后恢复 | 单机 docker | [PASS](verification/2026-10-21-ceba93cc-naming-ah.md#结果)（`ceba93cc`） |
| 游戏房间（`cargo xtask rooms-cluster`，判据见 [RELIABILITY 的 C2](RELIABILITY.md#c2-游戏房间)） | N=1 冻结与 SIGKILL 后重启，N=3 SIGSTOP 与 SIGKILL | 本机真实进程 | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果)（`c5e36da2`，之后见 [release-and-verify-all](KNOWN-ISSUES.md#release-and-verify-all)） |
| Fly 集群（`cargo xtask fly-cluster host` 与 `partition`，判据见 [RELIABILITY 的 C3](RELIABILITY.md#c3-fly-多租户后台)） | owner SIGKILL、SIGSTOP、SIGTERM drain 与 Fabric 分区；租户隔离断言非成员切换租户返回 404 `NotMember` | 单机 docker | [PASS](verification/2026-10-21-a11dc5bf-naming-af.md#结果)（`a11dc5bf`） |
| Fly 仪表盘卡片取数（`plugins/livecell/fly/src/dashboard/tests/loading.rs` 与 `plugins/livecell/fly/src/dashboard/tests/outcomes.rs`，判据见 [FLY 的仪表盘](FLY.md#仪表盘)） | 卡片取数一直不返回或失败：只有这一块显示加载超时或读取失败并带重试，排在它后面、超出并发上限的卡片照常取到读数，页面照常出页；整轮期限到期时在途与还没开始的卡片显示加载超时，还没开始的不再取数 | 进程内注入（gate 的 test 步） | [UNKNOWN](KNOWN-ISSUES.md#goal-backlog-pending-record)（真实库冻结时的首页见 [fly-dashboard-widget-faults](KNOWN-ISSUES.md#fly-dashboard-widget-faults)） |
| Fly Panel 导航裁决（`plugins/livecell/fly/src/panel/tests/deadlines.rs` 的 `a_stalled_panel_access_batch_is_a_retryable_unavailable_mount` 与 `a_stalled_resource_visibility_check_hides_only_its_entry`，判据见 [FLY 的 Panel](FLY.md#panel)） | `PanelAccess` 批量裁决或 Resource 可见性裁决一直不返回：整批到期回可重试的 503 且不计 mount 超时，单条到期只隐藏这一条 | 进程内注入（gate 的 test 步） | [UNKNOWN](KNOWN-ISSUES.md#goal-backlog-pending-record) |
| Fly Panel 期限随 `command_timeout` 收紧（同一文件的 `a_stalled_resource_and_stalled_cards_still_open_the_home_page` 与 `a_short_command_timeout_tightens_the_panel_deadlines`） | Resource 可见性与全部仪表盘卡片同时卡住，缺省与 4 秒命令期限下：首页照常出页，条目隐藏，卡片显示加载超时，不计 mount 超时 | 进程内注入（gate 的 test 步） | [UNKNOWN](KNOWN-ISSUES.md#goal-backlog-pending-record) |
| Livecell 浏览器命令无结论（`browser-regression` 的 `a save answered with 503 shows the offline banner and a retryable failure notice` 与 `a save the server never answers shows a waiting status, then a failure notice whose retry saves once`，判据见 [LIVECELL 第 7 节](LIVECELL.md#7-页面和状态生命周期)） | 服务端冻结（POST 不应答、WebSocket 连不上）、断线与 503：先出断线条与「仍在等待」，期限用尽后换成带重试的失败通知，恢复后重试只保存一次 | 本机 Chrome 加 `examples/livecell-foundation` 进程，Playwright 扣住请求与 WebSocket；`examples/fly-tenant` 另以 SIGSTOP 冻结走查，最近一次在 `431b021c` 上 | [PASS](verification/2026-10-21-ceba93cc-naming-ah.md#结果)（`ceba93cc`） |
| Livecell 按收件人会话通知的 relay（`plugins/livecell/plugin/src/notify/tests.rs` 的 tell 被拒与转义后超帧用例） | 对端拒收 tell、编码后超过单帧上限：按对端计 `rejected`，本机会话照常写入，调用不阻塞 | 进程内脚本化 mesh（gate 的 test 步） | [PASS](verification/2026-10-20-79c7087b-naming-ab.md#结果)（`79c7087b`） |
| Livecell 按收件人会话通知的 relay | 对端 SIGKILL、SIGSTOP 与分区；滚动混跑时旧节点按畸形帧丢弃 | 本机真实进程 | [UNKNOWN](KNOWN-ISSUES.md#livecell-notify-relay-faults) |
| 新旧版本混跑（`cargo xtask upgrade-mix`，含 cookie 登录、`LC_VERSION` 与 durable 投递） | 逐台替换与整批替换（`HELLO_VERSION` 或 `ENVELOPE_FORMAT` 不同） | 本机真实进程 | [UNKNOWN](KNOWN-ISSUES.md#upgrade-mix-envelope-format) |

## 网络分区

| 能力 | 放置 | 证据 |
| --- | --- | --- |
| Task Fabric 分区（`reliability --only task-partition`） | 单机 docker | [PASS](verification/2026-10-13-f81f68ee-r49-r2.md)（`f81f68ee`，之后见 [release-and-verify-all](KNOWN-ISSUES.md#release-and-verify-all)） |
| Task Fabric 分区（`reliability --only task-partition`） | 多机 ssh | [UNKNOWN](KNOWN-ISSUES.md#task-partition-ssh) |
| Resident 的 R10 五种分区与 R11（`kxed-resident-orchestrator`，场景见 [BENCH 第 3.5 节](BENCH.md#35-resident-多进程门禁)） | 单机 docker | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果)（`c5e36da2`，之后见 [release-and-verify-all](KNOWN-ISSUES.md#release-and-verify-all)） |
