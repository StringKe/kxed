# 2026-10-24 本机 e3a898ee db-outage 五个格子、Fly 仪表盘卡片库中断与 Linux 上的 lingering close 和 LEAK 复核

| 项 | 结论 |
| --- | --- |
| `cargo xtask db-outage` pg、mysql（含新增的 Fly 仪表盘一步） | PASS |
| `cargo xtask db-outage` redis、valkey（含维护状态一步） | PASS |
| `cargo xtask db-outage` tidb（含 notify、维护状态与 fly-tenant） | 复跑 PASS；主机高负载下的首跑有 3 格失败，登记在 [tidb-db-outage-under-load](../KNOWN-ISSUES.md#tidb-db-outage-under-load) |
| Linux 上的 `tcp_lingering_close` | PASS |
| Linux 上并发运行 `shutdown_budget_matrix::` 与 `livecell` 用例各 20 轮的 LEAK | PASS，0 次，见 [nextest-leak](../KNOWN-ISSUES.md#nextest-leak) |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `e3a898ee`。各项运行在拣选进 main 之前的分支提交上，那时的基点比 `99c55eb2` 少 3 个只改 SDUI 表格样式、features 命令帮助文案与 Task 用例的提交；main 上同一批拣选进来的其他提交（http-client、Task 转发执行的检查点、Security 请求体上限、Fly 导入页与通知中心等）不在这些运行里。db-outage pg 运行时 tidb 接入 notify 与仪表盘一步还没提交，工作区的 `tools/xtask/` 与拣选后的 `e3a898ee` 一致；Linux 两项运行在这两项提交之前，`.config/nextest.toml` 已删掉两组 `leak-timeout` 放宽名单（与本记录同一提交落地），两者之间只改了 `tools/xtask/` 与文档 |
| 主机 | macOS 27.0.1，Apple M5 Max，18 逻辑核，128 GiB；其他会话同时编译、运行真实库轮次与容器 smoke |
| 容器 | OrbStack 2.2.4，Docker 29.8.2；数据源镜像 `postgres:18.6-alpine`、`mysql:8.4.11`、`pingcap/tidb:v8.5.8`、`redis:8.10.1-alpine`、`valkey/valkey:9.0.4-alpine` 经 `KXED_SERVICES_REGISTRY` 镜像源，黑洞用 `kxed-test-netfilter:local`（`KXED_DB_OUTAGE_NETFILTER_IMAGE`） |
| Linux | OrbStack 机器 `kxed-linux`，内核 7.2.9-orbstack，aarch64，17 核，27 GiB；rustc 1.98.1，cargo-nextest 0.9.149，构建目录 `/root/kxed-target` |

## 结果

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo xtask db-outage pg` | PASS，282s | full-backend N=1 与 N=3 的停机、冻结、黑洞各一次，维护状态与 notify 各 6 格，Redis 停机 2 格，`task_commit_unknown landed=12 replaced=12`；fly-tenant 6 格与其维护状态 6 格；Fly 仪表盘 6 格 |
| `cargo xtask db-outage mysql` | PASS，284s | 同 pg 的各步，没有提交未知一步；Fly 仪表盘 6 格 |
| `cargo xtask db-outage` 的 Fly 仪表盘一步（pg、mysql） | PASS | 每格故障中刷新回执 6 块卡片都带 `data-state="error"`，耗时 10006ms 至 10009ms（上限 12s），pg N=1 停机一格为 5009ms；单块重试 5007ms 至 5017ms（上限 7s）；恢复后 14ms 至 146ms 取到读数 |
| `cargo xtask db-outage redis` | PASS，69s | Task、session 与共享限流在 Redis 上，N=1 与 N=3 各三种故障，维护状态 6 格 |
| `cargo xtask db-outage valkey` | PASS，69s | 同 redis，后端为 Valkey |
| `cargo xtask db-outage tidb` 首跑（已带 tidb 接入 notify，还没有仪表盘一步） | FAIL | 主机同时运行 Linux 并发用例、其他会话的真实库轮次与容器 smoke，含等锁共 3913s；fly-tenant 没有走到。full-backend 6 格里 3 格失败：N=1 黑洞恢复后一个 Task 的结果读持续 503 超过 5s；N=3 停机期间节点 2 的一次 Task 提交返回 200；N=1 停机一格的 Redis 停机一步读到 410 `task_result_expired`，该进程 `kxed_task_storage_clock_jump_total{direction="forward"}` 为 1。N=3 冻结与黑洞两格 PASS，但报告 `clock_offset=-1468.256s`。worktree 没有 `.env`，结算现场取 TiDB 行用的 `mysql:8.4.11` 不在本机，行没有落盘。登记在 [tidb-db-outage-under-load](../KNOWN-ISSUES.md#tidb-db-outage-under-load) |
| `cargo xtask db-outage tidb` 复跑 | PASS，168s | 主机空闲；full-backend N=1 与 N=3 三种故障，维护状态与 notify 各 6 格，Redis 停机 2 格，`read_not_found` 全为 0，`clock_offset` 不超过 0.001s；fly-tenant 6 格与其维护状态 6 格 |
| Linux 上 `cargo nextest run --locked -p kxed --all-features --test integration -E 'test(/tcp_lingering_close/)'` | PASS | 1 个用例，1.035s |
| Linux 上并发运行 residents 的 `shutdown_budget_matrix::`（7 个）与 integration 的 `livecell`（74 个）各 20 轮 | PASS，0 次 LEAK | 先 `cargo nextest archive` 打包两个测试二进制，每轮从归档同时起两组 `cargo nextest run --no-fail-fast`，用缺省 `leak-timeout`；用例失败见下一节，与 LEAK 无关；LEAK 的来源与点名约定见 [nextest-leak](../KNOWN-ISSUES.md#nextest-leak) |

## Linux 并发运行中的用例失败

20 轮里 residents 有 2 轮、livecell 有 8 轮出现用例失败，没有 LEAK。两组同时在 17 核的机器上运行，主机上另有 db-outage 与其他会话的编译，失败都出现在期限或计数断言上：

| 用例 | 失败轮数 | 断言 |
| --- | --- | --- |
| `livecell_fanout::recipient::a_relayed_notification_lands_on_the_recipients_local_pages` | 7 | `recipient.rs:230` 的指标计数 |
| `livecell_forward::unsettled::an_unanswered_write_is_outcome_unknown_while_an_unanswered_query_stays_retryable` | 1 | `unsettled.rs:107`，query 到达 owner 的次数为 2，期望 1 |
| `livecell_expiry::an_idle_local_websocket_keeps_its_page_past_both_ttls` | 1 | `livecell_expiry.rs:156` |
| `shutdown_budget_matrix::a_remote_dispatch_whose_cancel_is_lost_leaves_the_resident_budget` | 2 | `remote_caller.rs:52` |
| `shutdown_budget_matrix::every_phase_stalled_at_once_still_fits_the_window` | 1 | `mod.rs:235`，停机得到 `Relocated` 以外的 `Shutdown` 结局，Mailbox drain 超时 |

之后在同一台 Linux 机器上从同一归档用 `--stress-count 10` 逐个单独运行这 5 个用例，各 10 次全部通过。这些失败登记在 [linux-concurrent-test-failures](../KNOWN-ISSUES.md#linux-concurrent-test-failures)。

## 未运行

| 项 | 状态 | 原因 |
| --- | --- | --- |
| `cargo xtask services rounds` | SKIP | 本记录只运行 db-outage 与两项 Linux 用例，改动只在 `tools/xtask/`、fixture 与文档 |
| gate 与 release | SKIP | 只跑了 `cargo test --locked -p xtask`、`code-shape`、`manifest-check` 与 `docs-check` |
</content>
</invoke>
