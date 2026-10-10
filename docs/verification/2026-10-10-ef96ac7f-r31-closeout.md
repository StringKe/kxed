# 2026-10-10 本机第 31 轮收口定向验证

本记录收录第 31 轮改动的定向验证：`ctx.emit` 返回的 `Emit` 与 `ctx.submit` 返回的 `Submit` 直接实现 `Future`，从未 poll 就丢弃时写 warn；带 `.within(&txn)` 时缺省与 `every_process` 订阅者在事务提交后才执行，提交后派发没有一方接纳时以 `event_committed_not_accepted` 退避重试；`kxed::event` 不再导出 `EventService` 与 `EventMetricsSnapshot`；`.within(&txn)` 的事务开在别的库上返回 `task_transaction_wrong_database`（500、`Settled`）；新增 `ctx.require_identity()`、`require_identity_for(guard)`、`ctx.environment()` 与 `IdempotencyKeyHeader` 提取器；配置预检解析 `KXED_LOG_FORMAT` 与 `RUST_LOG`，`otel` 默认日志按 App 的 loader 读取 `telemetry`；Dockerfile 模板默认面向不注册 `SecurityPlugin` 的应用，release 新增 `deploy-template` 步骤；docs-check 新增 UPGRADING 已删名字的链接规则，Event 发布与 push 的 UPGRADING 小节合并；protocol smoke 恢复 AuditEvent 投递断言；renewal 撤销用例与停机预算矩阵改为因果断言；测试工具冻结节点前在 macOS 上也检查 SQLite 写锁，修复 mixed-cluster N=3 房间结算停住；以及 SPEC、DESIGN、GLOSSARY、BENCH、KNOWN-ISSUES、CONFIGURATION、教程、CHANGELOG 与 UPGRADING 的同步。

| 项 | 结论 |
| --- | --- |
| 编译与静态检查 | fmt、两组 `cargo check --workspace --all-targets`、workspace all-features clippy、code-shape、manifest-check、docs-check（首轮 5 处 FAIL 修正后 PASS）、rustdoc lint（kxed、kxed-core、kxed-event、kxed-task） |
| 测试 | 受影响包定向 nextest 1656 个 PASS（含 kxed-task 全部 764 个与 `testing::freeze_tests`）、macro_ui 20 个 PASS（快照无变化）、doctest PASS、xtask 473 个（首轮 1 个 FAIL 修正后 PASS） |
| gate 与 release 单步 | fuzz-check、examples、guide-check、smoke-build、cluster-smokes、deploy-template PASS；deploy-static 经 xtask 运行 FAIL（本机 mise 的 kubeconform shim 没有选定版本），直接运行同一脚本 PASS |
| 真实库轮次 | task-sql 在 `cb11db6b` 上 PostgreSQL 336 个 PASS、MySQL 330 个中 1 个 FAIL（图 child 被锁跳过后等 idle poll）；`f7cb4634` 修复后在 `cb6942b8` 上 PostgreSQL 337 个、MySQL 331 个 PASS |
| mixed-cluster | 改前在 `c33cba23` 上连续 10 次：7 次 PASS、3 次 FAIL（房间 settled 停住）；根因是 macOS 上冻结节点前不检查 SQLite 写锁，修复后连续 6 次 PASS；Linux 上的冻结分支没有编译运行，UNKNOWN |
| 未运行 | 完整 gate、release 其余步骤、perf-smoke、bench-gate、AWS、reliability、fuzz run 与 replay、advisory、`browser-*` 步骤、部署运行时 smoke；UNKNOWN |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `c33cba23` 之后到 `ef96ac7f` 的 16 个提交（`29ab9fda` 至 `ef96ac7f`），本记录与引入提交的回填在其后单独提交（`cb11db6b`）；收口复跑发现的领取竞态修复与异库用例是 `f7cb4634`、`cb6942b8` |
| 主机 | macOS，arm64，Mac17,6（Apple M5 Max），18 逻辑核 |
| 工具链 | rustc 1.98.1，cargo-nextest 0.9.143 |
| 服务 | 仓库根 `compose.yaml`（project `kxed-test`）的 pg、mysql、redis；轮次结束后停止 |

## 结果

task-sql、deploy-template、deploy-static、`tests/deploy/static.sh` 与 stdagent 各行在 `Submit` 改为 `Future` 与冻结写锁修复之前的工作区上运行，这两处改动不涉及 SQL 存储的语句、部署资产与 AI 配置；其余各行在代码与 `ef96ac7f` 相同的工作区上运行。

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `stdagent sync --strict`、`stdagent status`、`stdagent budget --rendered` | PASS | claude-code 与 codex drift 0；budget 只有既有的 SOFT 提示（verification-gates 规则 9253 字符、AGENTS.md 25471 字节） |
| `cargo fmt --all`、`cargo fmt --all -- --check` | PASS | |
| `cargo check --locked --workspace --all-targets --all-features` | PASS | 先按 benchmark 新增的 `kxed-event` 依赖更新根锁，`cargo xtask fuzz lock` 确认 `fuzz/Cargo.lock` 不变 |
| `cargo check --locked --workspace --all-targets` | PASS | |
| `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` | PASS | |
| `cargo nextest run --locked --no-fail-fast --all-features -p kxed-core -p kxed-event -p kxed-plugin-security` | PASS | 410 个 |
| `cargo nextest run --locked --no-fail-fast --all-features -p kxed-task` | PASS | 764 个，含 `submit::tests` 的两条（未 `.await` 丢弃写带 Task 名的 warn，`.await` 后不写）、`a_transaction_on_another_database_is_a_settled_wrong_database_error` 与 `a_rolled_back_transaction_leaves_no_task_behind` |
| `cargo nextest run --locked --no-fail-fast --all-features -p kxed --lib --test integration --test residents -E 'kind(lib) \| test(/durable_event\|event_\|startup_log\|shutdown_budget_matrix\|config_check\|task/)'` | PASS | 441 个，含 `after_commit`、`unawaited_tests`、`startup_log`、`the_config_check_rejects_the_log_filter_that_run_rejects` 与 `testing::freeze_tests` 的 6 个（macOS 上 `F_GETLK` 与 `proc_pidinfo` 分支） |
| `cargo nextest run --locked --no-fail-fast --all-features -p kxed-example-full-backend -p kxed-example-plugin-stack -p kxed-example-mailer` | PASS | 41 个 |
| `TRYBUILD=overwrite cargo test --locked -p kxed --all-features --test macro_ui` | PASS | 20 个，stderr 快照没有变化 |
| `cargo xtask gate --only doctest` | PASS | |
| `RUSTDOCFLAGS='-D warnings' cargo doc --locked -p kxed -p kxed-core -p kxed-event -p kxed-task --all-features --no-deps` | PASS | `crates/kxed/README.md` 的 Event 行改为 `event::AppCtxEvents`、`event::Emit`、`event::EmitError` 后链接有效 |
| `cargo test --locked -p xtask` | FAIL -> PASS | 首轮 guide-check 的仓库用例拒绝 `docs/guide/02-http.md` 关系数据库一节代码块前带文件路径的段落，拆出「新增与按 id 查询的写法：」一句（英文版同步）后 473 个 PASS |
| `cargo xtask code-shape` | PASS | |
| 逐提交检出 `cargo check --locked --workspace --all-targets --all-features`（独立 worktree，`29ab9fda` 至 `ef96ac7f`） | PASS | 16 个提交都能单独编译 |
| 逐提交检出 `cargo xtask gate --only docs-check`（同上） | FAIL | `29ab9fda` PASS；其余 15 个提交只报 UPGRADING 小节的「引入提交：Unreleased」尚未回填（干净检出时 docs-check 不放行它），没有其他规则失败；本记录所在提交回填后 PASS |
| `cargo xtask gate --only manifest-check` | PASS | |
| `cargo xtask gate --only docs-check` | FAIL -> PASS | 首轮 5 处：`docs/RELEASING.md` 第 5 步重复 verification-gates 规则的 release 步骤清单，改为链接本地门禁；02-http 与 07-events 三段超过 300 字，拆段（英文版同步）；14-http-extras 444 行超过 400，把路由分组与局部中间件、幂等键请求头两节移到 02-http，04-tasks、07-events 与 guide README 的链接与描述随之改到 02-http |
| `cargo xtask gate --only fuzz-check` | PASS | |
| `cargo xtask gate --only examples-and-guides` | PASS | examples 17s，guide-check 145s |
| `cargo xtask services rounds --sql pg --only task-sql` | FAIL -> PASS | 首轮测试服务没有启动，用例拿到 `Unavailable`；`docker compose up -d --wait pg mysql redis` 后 336 个 PASS |
| `cargo xtask services rounds --sql mysql --only task-sql` | FAIL -> PASS | 同上，330 个 PASS |
| `cargo xtask services rounds --sql pg --only task-sql`（`cb11db6b`） | PASS | 336 个 |
| `cargo xtask services rounds --sql mysql --only task-sql`（`cb11db6b`） | FAIL | 330 个中 `faults::graph::an_unknown_mapper_checkpoint_reply_retries_before_the_next_idle_poll` 超过 `EVENT_LIMIT`；同一工作区单独重复 20 次、整轮重复 3 次都 PASS |
| 根因 | 已定位 | 不是 `230f70d5` 的回退，它只改 `submit/`、`handle.rs` 与 Event 发布，不碰领取、dispatcher 与图执行。child 追加后的提示触发领取，图行此刻被 root 的封口或 map 检查点事务锁住，领取内 2ms 起的 3 次重领用完后返回空批次，提示已被消费，root 之后的事务不再发提示，child 等 idle poll（用例里 1200s）。新增 `faults::graph::a_child_skipped_behind_a_locked_graph_row_is_claimed_before_the_next_idle_poll` 在追加后用外部事务持图行锁 500ms，`cb11db6b` 上 PostgreSQL 与 MySQL 都 FAIL，root 停在 `WaitingChildren` |
| 修复 | 已改（`f7cb4634`） | `ClaimedTasks` 新增 `contended`，SQL 领取在仍有图被锁跳过且没领满时置位，dispatcher 据此在 `storage_retry_backoff` 后重领这条 lane；复现用例、checkpoint 用例与异库用例在 PostgreSQL、MySQL 上各连续 10 次 PASS |
| `cargo clippy --locked -p kxed-task --all-features --all-targets -- -D warnings`、`cargo fmt --all -- --check`（`cb6942b8`） | PASS | |
| `cargo nextest run --locked --no-fail-fast -p kxed-task --all-features`（`cb6942b8`，SQLite） | PASS | 764 个，含改名后的 `outbox::sqlite_a_transaction_on_another_database_is_a_settled_wrong_database_error` |
| `cargo xtask services rounds --sql pg --only task-sql`（`cb6942b8`） | PASS | 337 个，含新增的持锁复现用例与 `outbox::a_transaction_on_another_database_of_the_same_server_is_a_settled_wrong_database_error` |
| `cargo xtask services rounds --sql mysql --only task-sql`（`cb6942b8`） | PASS | 331 个，含同上两个用例 |
| `cargo test --locked -p xtask`、`cargo xtask code-shape`、`cargo xtask gate --only docs-check`（`cb6942b8`） | PASS | xtask 473 个 |
| `cargo xtask release --only deploy-template` | PASS | 镜像源取 `.env` 的 `KXED_SERVICES_REGISTRY`；`my-app` 构建、运行并在 106s 内得到 `9090/readyz` 200，容器与镜像已删除 |
| `KXED_DEPLOY_DOCKER=1 cargo xtask release --only deploy-static` | FAIL | 模板断言（`targets apps without SecurityPlugin`）PASS；之后本机 mise 的 kubeconform shim 没有选定版本，`command -v kubeconform` 命中 shim 而执行失败，与本轮改动无关 |
| `tests/deploy/static.sh`（`KXED_DEPLOY_DOCKER=1`，带 `.env` 的镜像源，PATH 前置已安装的 kubeconform 0.8.0） | PASS | 与上一行同一脚本，全部检查 PASS，没有 SKIP |
| `cargo xtask gate --only smoke-build` | PASS | |
| `cargo xtask gate --only cluster-smokes` | PASS | default-process（protocol smoke 含 AuditEvent 投递断言）、livecell-cluster、task-cluster |
| `cargo xtask mixed-cluster`，`c33cba23` worktree 连续 10 次（改前） | 7 PASS、3 FAIL | 第 1、3、8 次 FAIL：N=3 下房间 settled 计数停住，第 8 次日志里同期有 `resident_interrupted` 与 `task_storage_overloaded` |
| 根因 | 已定位 | 测试工具冻结节点的函数（`kxed::testing::TestCluster::stop` 与 xtask 的 `support/freeze.rs`）只在 Linux 上读 `/proc/locks` 避开 SQLite 写锁，macOS 上直接 SIGSTOP。冻结偶尔落在节点持有共享 SQLite 写锁的瞬间，其余节点的 Task 存储一直 `SQLITE_BUSY`，房间结算的 submit 失败，settled 计数停住；房间计分与 Resident 代码没有缺陷 |
| 修复 | 已改 | macOS 上 SIGSTOP 之后用 `proc_pidinfo` 等进程进入停止状态，再以 `fcntl(F_GETLK)` 读锁探测库文件及其 `-wal`、`-shm`，持写锁就 SIGCONT 片刻再冻结；Linux 分支仍读 `/proc/locks`，`capabilities/task/STORAGE.md` 同步 |
| `cargo xtask mixed-cluster`，同一 worktree 打上修复后连续 6 次 | PASS | 6 次全部 PASS，每次 228s 至 245s；第 5 次日志有一条 `sigstop pid=.. retried 1 times until it held no write lock`，即冻结检查遇到持锁节点并放行后再冻结。[已知问题](../KNOWN-ISSUES.md#缺少运行记录的验证项)「mixed-cluster N=3 房间结算偶发少计」随之删除 |

## 未运行

| 项 | 状态 | 原因 |
| --- | --- | --- |
| 完整 gate、release 其余步骤、perf-smoke、bench-gate、AWS、reliability | UNKNOWN | 本轮按要求只跑定向项，性能统一在 AWS 测 |
| `task-sql-pause`、`task-sql-clock`、`task-sql-blackhole`、task-kv | UNKNOWN | 本轮的 Task 改动在调用方连接的错误映射与领取的持锁重领上，没有运行这几轮；`task_transaction_wrong_database` 在 PostgreSQL 与 MySQL 上由 task-sql 的异库用例覆盖（MySQL 的 `ErrorCause.code` 是 SQLSTATE `42S02`） |
| TiDB 的 task-sql | UNKNOWN | 持锁重领与异库用例没有在 TiDB 上运行 |
| `browser-*` 步骤与 browser-regression | UNKNOWN | 本轮没有改 Livecell 浏览器代码 |
| 部署运行时 smoke（compose、container、EC2 proxy、k8s） | UNKNOWN | 多节点经代理的拓扑读不到可用的 `/metrics` 时，AuditEvent 投递只剩 accepted 检查 |
| Dockerfile 模板注册了 `SecurityPlugin` 时的改法 | UNKNOWN | `deploy-template` 只构建默认写法，见 [已知问题](../KNOWN-ISSUES.md#缺少运行记录的验证项) |
| Linux 上的冻结写锁检查（`/proc/locks` 分支） | UNKNOWN | 只在 macOS 上编译运行，Linux 分支只做过静态阅读，见 [已知问题](../KNOWN-ISSUES.md#缺少运行记录的验证项)「Linux 上冻结节点前的 SQLite 写锁检查」 |
| fuzz run 与 replay | UNKNOWN | 没有新增解码入口 |
| advisory | UNKNOWN | 根锁只增加 benchmark 到 `kxed-event` 的依赖边，没有新增或升级包 |
