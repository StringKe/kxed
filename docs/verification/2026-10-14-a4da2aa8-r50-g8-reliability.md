# 2026-10-14 本机第 50 轮 G8 维护文件、教程测试与 release 三步 a4da2aa8

第 50 轮审计的 G8 组：`./app down` 与 `up` 在没有打开 Task 存储的应用里经工作目录的 `kxed-maintenance` 文件生效，guide-check 执行教程工程的 `cargo test`，docs-check 覆盖 `third_party/README.md`，smoke 补运行中写下的队列暂停跨进程生效的因果见证，并实跑 release 的 license、rustdoc 与 package 三步。

| 项 | 结论 |
| --- | --- |
| 没有 Task 声明时的 `down` 与 `up` | PASS |
| 运行中写下的队列暂停跨进程生效 | PASS |
| 教程测试的执行（02-http、04-tasks、07-events） | PASS |
| `cargo xtask release` 的 license、rustdoc、package | PASS |
| docs-check | FAIL -> PASS（`a4da2aa8`） |
| 框架缺陷 | 没有发现 |
| 未运行 | 见「未运行」表 |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `a4da2aa8`（含 `f05072fd`）；运行时为提交前的工作区，源码与 `a4da2aa8` 一致 |
| 主机 | macOS 27.0.1，arm64 |
| 工具链 | rustc 1.98.1；cargo-deny 0.20.2；Docker 29.4.0（OrbStack） |
| 服务 | 仓库根 `compose.yaml` 的 `pg`，轮次结束后 `docker compose stop pg` |

## 结果

| 命令 | 结果 | 用时 | 说明 |
| --- | --- | --- | --- |
| `cargo fmt --all --check`、`cargo check --locked --workspace --all-targets --all-features`、`cargo check --locked --workspace --all-targets` | PASS | | |
| `cargo clippy --locked -p kxed-task -p kxed -p kxed-smoke -p xtask --all-targets --all-features -- -D warnings` | PASS | | |
| `cargo nextest run --locked -p kxed-task --all-features` | PASS | 26.2s | 875 个 PASS，含 `maintenance_file_tests` 两条：两个没有持久存储的服务经同一文件互通、订阅快照跟上写入与清除、损坏内容报 `CorruptRecord`；写不进去报 503 `task_storage_unavailable` |
| `cargo nextest run --locked -p kxed --all-features -E 'test(/maintenance\|storage\|config_check\|process_local\|cli\|command/)'` | PASS | 5.2s | 160 个 PASS；跑完后仓库里没有 `kxed-maintenance` 文件 |
| `cargo nextest run --locked -p kxed-smoke` | PASS | 12.6s | 47 个 PASS，含 `control::a_queue_paused_while_both_processes_run_holds_in_both_after_a_poll_interval`；同一过滤式只跑 `control::` 的首轮报 1 个 LEAK，从序号推断是 `control::a_retried_task_without_dead_letter_warns_in_the_check_and_at_start`，单独重跑 5 次与随后两轮都没有再出现，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| `cargo xtask gate --only default-process-smoke` | PASS | 40s | hello 在临时工作目录里 `down --force` 后出现 `kxed-maintenance`，`/` 回 503，`up` 后文件删除、`/` 回 200 |
| 手工运行 `kxed-example-hello` | PASS | | 服务进程先起：`/` 200；`down --force --message "back soon"` 退出 0；`/` 回 503 与 `{"error":"maintenance","message":"back soon"}`；`up` 退出 0 后 `/` 200，文件删除 |
| `cargo xtask guide-check --only docs/guide/02-http.md --only docs/guide/04-tasks.md --only docs/guide/07-events.md` | PASS | 49s | 三篇各在末节执行 `cargo test --offline`，各 1 个 PASS |
| `cargo xtask guide-check --only docs/guide/09-commands.md` | PASS | | |
| `cargo xtask release --only license` | PASS | 1s | `cargo deny --locked check licenses` 输出 `licenses ok` |
| `cargo xtask release --only rustdoc` | PASS | 39s | |
| `cargo xtask release --only package` | PASS | 278s | 打包 27 个 crate，facade 与直接依赖的 consumer 构建运行通过 |
| `cargo xtask services rounds --sql pg --only task-sql` | PASS | 67.1s | 371 个 PASS；首次运行时 `pg` 容器没有启动，13 个用例连不上库（`PoolTimedOut` 或 `Unavailable`），属于本机服务未启动、不涉及代码，`docker compose up -d --wait pg` 之后重跑 |
| `cargo xtask services rounds --sql pg --only plugin-stack` | PASS | 33.2s | |
| `cargo xtask services rounds --sql pg --only event-durable` | PASS | 32.9s | |
| `cargo test --locked -p xtask` | PASS | | 572 个 PASS |
| `cargo xtask code-shape`、`cargo xtask gate --only manifest-check` | PASS | | |
| `cargo xtask docs-check` | FAIL -> PASS（`a4da2aa8`） | | 首跑 2 处 FAIL：`third_party/README.md` 纳入逐篇规则后，fred 一节退场第 4 步与 chitchat 一节、sqlx-core 一节的删除条件与 fred 一节各有一段重复超过 50 字；两处改为引用前一节后 PASS |

## 未运行

`cargo xtask services rounds --affected c56ef1312 --list` 选出 task-sql、task-sql-pause、task-sql-clock、task-sql-blackhole、resident-sql、plugin-stack、task-kv 与 event-durable。

| 项 | 状态 | 原因 |
| --- | --- | --- |
| task-sql（mysql、tidb），pg 与 mysql 上的 task-sql-pause、task-sql-clock、task-sql-blackhole，pg 上的 resident-sql，redis 与 valkey 上的 task-kv | UNKNOWN -> PASS（`b373b681`） | 改动只在没有持久存储时生效；有持久存储时维护状态的读写仍经同一控制行，只把解码拆成按 payload 解码，存储协议与 SQL 方言没有变化，本轮只跑 pg 上的 task-sql、plugin-stack 与 event-durable；这些组合之后都 PASS，见 [第 52 轮记录](2026-10-14-b373b681-r52.md#结果) |
| mysql 上的 resident-sql | UNKNOWN | 原因同上一行；之后的轮次按第一个后端运行，最近一次在 `23be8e3d` 上 PASS，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds) |
| `cargo xtask release` 的 compose、deploy-static、deploy-template、perf-smoke | UNKNOWN | 本组只要求 license、rustdoc 与 package 三步，登记在 [release 与 verify-all](../KNOWN-ISSUES.md#release-and-verify-all) |
| 完整 `cargo xtask gate`、verify-all、reliability、AWS、长时间 fuzz | UNKNOWN | 按本轮时间约束只跑受影响的包、步骤与轮次；完整 gate 在 `9b5d6968` 上 PASS，见 [第 51 轮记录](2026-10-14-9b5d6968-r51.md)，其余登记在 [release 与 verify-all](../KNOWN-ISSUES.md#release-and-verify-all)、[结构重构之后的性能](../KNOWN-ISSUES.md#perf-after-restructure) 与 [长时间 fuzz](../KNOWN-ISSUES.md#long-fuzz) |
