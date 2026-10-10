# 2026-10-10 本机第 34 轮收口定向验证

本记录收录第 34 轮改动的定向验证：`TaskId`、`CronScheduleId`、`CronOccurrenceId` 在人读格式里按文本进出，`lookup_task` 与 `lookup_schedule` 收 id 或文本；死信按页重放的一轮边界改由存储时钟定下，`DeadLetterCursor` 改为不透明字符串；`CallRetry::run` 返回 `Result<T, E>`，计次改用 `run_counted`；`every_process` 订阅里 emit 被拒时报错写明改法；`.within` 同一次发布只查一次库身份的计数用例；`FlyAccountPlugin::database` 一个 plugin 接好 Session 与 Auth，账户表迁移改为 `SeaOrmAccountService::migrations()`，新增 `SessionPlugin::database()`、`AuthPlugin::with_database` 与 `Plugin::embedded_plugins()`；跨进程声明名在预检报告、公开类型与指标里统一叫 name；`#[handles]` 错误类型不符时首条报错给出改法；Search 启动补建索引改为 single-flight；dispatch 信封 fuzz target `dispatch_envelope`；task-queues 改用 `subtle` 做常量时间比较；以及合同、教程、示例、CHANGELOG 与 UPGRADING 的同步。

| 项 | 结论 |
| --- | --- |
| 编译与静态检查 | fmt（含 fuzz workspace）、两组 `cargo check --workspace --all-targets`（首轮 1 处 FAIL 修正后 PASS）、workspace all-features clippy、code-shape（首轮 1 处 FAIL 修正后 PASS）、manifest-check、docs-check（首轮 13 处 FAIL 修正后 PASS）、advisory |
| 测试 | 定向 nextest 3064 个 PASS，`kxed-core` 与 `kxed-plugin-livecell` lib 移动代码后复跑 502 个 PASS，macro_ui 20 个 PASS（1 份快照以 `TRYBUILD=overwrite` 重写并核对首条），doctest PASS，xtask 482 个（首轮 1 个 FAIL 修正后 PASS） |
| gate 单步 | fuzz-check、examples（PASS）、guide-check（首轮 FAIL 修正后 PASS）、smoke-build、cluster-smokes PASS |
| fuzz | 种子测试与 replay PASS，`dispatch_envelope` 60s 运行 PASS |
| 真实库轮次 | task-sql PostgreSQL 344 个、MySQL 338 个，search-db、session-sql、auth、fly 在 PostgreSQL 上，session-sql、search-db、search-sync 在 MySQL 上，全部 PASS |
| 多进程 | mixed-cluster、rooms-cluster、fly-cluster PASS |
| 部署静态检查 | promtool 规则与规则测试 PASS；kubeconform 因本机工具未配置没有执行，UNKNOWN |
| 未运行 | 完整 gate、release、perf-smoke、bench-gate、AWS、reliability、长 fuzz、`browser-*` 步骤、TiDB 轮次、task-kv、部署运行时 smoke；UNKNOWN |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `2203678d` 之后到 `43db2ccc` 的 21 个提交（`73a50c66..43db2ccc`）；上表与下表的测试在拆分前的工作区运行，复核修正后的定向复跑见「复核修正后复跑」一节，树与 `43db2ccc` 相同 |
| 主机 | macOS，arm64，Mac17,6（Apple M5 Max），18 逻辑核 |
| 工具链 | rustc 1.98.1，cargo-nextest 0.9.143；fuzz 用 `nightly-2026-10-01` |
| 服务 | 仓库根 `compose.yaml`（project `kxed-test`）的 pg、mysql；轮次结束后停止 |

## 结果

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `stdagent sync --strict`、`stdagent status`、`stdagent budget --rendered` | PASS | 0 written；claude-code 与 codex drift 0；budget 只有既有的 SOFT 提示 |
| `cargo update --workspace`、`cargo xtask fuzz lock` | 锁刷新 | 根锁只补 workspace 成员的依赖边（`kxed-plugin-session` 与 `kxed-plugin-livecell` 新增 `kxed-plugin-seaorm`、`kxed-livecell-fly` 新增 `sea-orm-migration`、task-queues 新增 `subtle`），没有新包与版本变化；`fuzz/Cargo.lock` 随之派生 |
| `cargo fmt --all`、`cargo fmt --all -- --check`、`cargo fmt --manifest-path fuzz/Cargo.toml -- --check` | PASS | fuzz workspace 首次检查有 2 处未格式化（`fuzz/src/text.rs` 新增断言与 `fuzz/src/wire.rs` 的既有断言），格式化后 PASS |
| `cargo check --locked --workspace --all-targets --all-features` | FAIL -> PASS | 首轮 `crates/kxed/tests/ui/pass/module_paths.rs` 仍 import `DeclaredIdentity`、`IdentityKind`，改为 `DeclaredName`、`NameKind` 后无 warning |
| `cargo check --locked --workspace --all-targets` | PASS | 无 warning |
| `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` | PASS | `Plugin::embedded_plugins` 修复与 graph 模块拆分后复跑 PASS |
| `cargo test --locked -p xtask` | FAIL -> PASS | 首轮 `docs_check::upgrading_links_tests::every_removed_name_has_a_current_section` FAIL：本轮登记进 `removed_names.rs` 的 7 个旧名没有在 `upgrading_links.rs` 登记现行小节，补登 `declared-names-report` 与 `fly-account-database` 后 482 个 PASS |
| `cargo xtask code-shape` | FAIL -> PASS | 首轮 `crates/core/src/plugin/graph/mod.rs` 356 行，把预检用的三个只读方法移到同目录 `preflight.rs` 后 PASS |
| `cargo xtask gate --only manifest-check` | PASS | |
| `cargo xtask gate --only docs-check` | FAIL -> PASS | 首轮 13 处：`docs/SPEC.md` 导出表仍写 `DeclaredIdentity`、`IdentityKind`；UPGRADING 五个历史小节提到旧名而没有链接 `declared-names-report`。改正后 PASS |
| `TRYBUILD=overwrite cargo test --locked -p kxed --all-features --test macro_ui` | 快照重写 | 只重写 `fail/resident_error_mismatch.stderr`；首条是 `` `handle` returns `OrderError`, but the Resident's error type is `LedgerError` ``，note 写明改法并点名其后的 E0271，第二条是 rustc 的 E0271；其余 19 份快照不变 |
| `cargo test --locked -p kxed --all-features --test macro_ui`（不设 `TRYBUILD`） | PASS | 20 个 |
| `cargo nextest run --locked --no-fail-fast --all-features --all-targets -p kxed-task -p kxed-core -p kxed -p kxed-resident -p kxed-plugin-search -p kxed-livecell-fly -p kxed-plugin-livecell -p kxed-plugin-auth -p kxed-plugin-session -p kxed-plugin-seaorm -p kxed-macros -p kxed-example-task-queues -p kxed-example-full-backend -p kxed-example-result-dispatch -p kxed-example-fly-tenant -p kxed-example-livecell-foundation -E 'not binary(macro_ui)'` | PASS | 首轮 3062 个，`Plugin::embedded_plugins` 修复后 3064 个，含 `identity::tests` 文本与二进制字节、`service::dead::cursor`、`dead_letter_replay` 五个（含存储时钟落后一小时）、`durable_event::identity_once`、`exposure_policy::an_implicit_local_overlay_fails_the_check_and_start_alike`、`fly::tests::database` 四个、`fly_accounts::database` 两个、`startup_index::concurrent_first_writes_share_one_index_creation` 与 `call_retry_resends_an_activation_that_did_not_reach_the_handler` |
| `cargo nextest run --locked --no-fail-fast --all-features -p kxed-core -p kxed-plugin-livecell --lib` | PASS | 502 个，graph 模块拆分后复跑 |
| `cargo nextest run --locked --no-fail-fast --all-features -p kxed --test integration` | PASS | 331 个，graph 模块拆分后复跑，含 `config_check`、`fly_accounts::database` 与 `exposure_policy` |
| `RUSTDOCFLAGS=-D warnings cargo doc --locked -p kxed-core --no-deps` | PASS | 核对 `preflight.rs` 新写的 intra-doc link |
| `cargo xtask gate --only doctest` | PASS | 修复前后各一次 |
| `cargo xtask gate --only advisory` | PASS | 根锁有变化 |
| `cargo xtask gate --only fuzz-check` | PASS | 修复前后各一次 |
| `cargo test --manifest-path fuzz/Cargo.toml`（nightly） | PASS | 种子与 target 表一致，含新登记的 `dispatch_envelope` 与 `config_values` 新增的死信游标种子 |
| `cargo xtask fuzz replay` | PASS | |
| `cargo xtask fuzz run --target dispatch_envelope --seconds 60` | PASS | 45 万次执行，cov 199，corp 76 |
| `cargo xtask gate --only examples-and-guides` | FAIL -> PASS | 首轮 examples PASS；guide-check 在 FLY-GUIDE 第 7 节启动失败：`config sections are read by plugins this App does not register: session (SessionPlugin)`。`FlyAccountPlugin::database` 内含 Session 与 Auth，但 section 归属检查只认已注册的 `PluginId`；fly 组的 `fly::tests::database` 走 `PluginHarness`，不经 App 级 owner 检查，所以没有发现。修法是新增类型级 `Plugin::embedded_plugins()`，`FlyAccountPlugin` 在 `fly-database` 下列出 `SessionPlugin` 与 `AuthPlugin`，预检与 `start` 都按类型把它们算作 section 读者，并补 App 级用例 `fly_accounts::database`（`App::plugin` 与 `App::plugins_with` 两条路径的预检与启动都通过，`FlyAccountPlugin::new` 缺 SessionPlugin 时两条路径都报缺 capability）。同一轮还暴露 `plugins/session/src/plugin.rs` 在不开 `storage-sql` 的独立构建下有 unused 参数 warning，已修正。复跑 examples 13s、guide-check 142s PASS。这次复跑在 graph 模块拆分之前，拆分后同一条 section 归属检查由 cluster-smokes 的 fly-tenant 预检、fly-cluster 与 `fly_accounts::database` 覆盖 |
| `cargo xtask gate --only smoke-build` | PASS | |
| `cargo xtask gate --only cluster-smokes` | PASS | default-process（含 fly-tenant 预检）、livecell-cluster、task-cluster |
| `cargo xtask services rounds --sql pg --only task-sql` | PASS | 344 个 |
| `cargo xtask services rounds --sql mysql --only task-sql` | PASS | 338 个 |
| `cargo xtask services rounds --sql pg --only search-db` | PASS | |
| `cargo xtask services rounds --sql pg --only session-sql` | PASS | 只覆盖 `SqlSessionStore`；`SessionPlugin::database()` 的建表与作用域判定由 SQLite 上的 `fly::tests::database` 与 `fly_accounts::database` 覆盖 |
| `cargo xtask services rounds --sql pg --only auth`、`--only fly` | PASS | |
| `cargo xtask services rounds --sql mysql --only session-sql`、`--only search-db`、`--only search-sync` | PASS | 解除 KNOWN-ISSUES「其余真实库轮次」一行 |
| `cargo xtask mixed-cluster` | PASS | C6 N=3 对节点 1、2 各做 SIGSTOP 与 SIGKILL |
| `cargo xtask rooms-cluster` | PASS | C2 N=1 冻结与重启，N=3 SIGSTOP、SIGCONT 与 SIGKILL |
| `cargo xtask fly-cluster` | PASS | `FlyAccountPlugin::database` 接线后的 fly-tenant |
| `cargo xtask release --only deploy-static` | 部分 PASS，整体 UNKNOWN | promtool 检查 4 个规则文件与 11 个规则测试文件 PASS，覆盖改名后的 `KxedTaskUnregisteredNameRecords` 与 `kxed_task_unregistered_name_records`；随后的 kubeconform 因本机 mise shim 没有设版本（`No version is set for shim: kubeconform`）没有执行，步骤以非零退出 |

## 复核修正后复跑

复核修正了三处：CHANGELOG 死信条目改为「第一页按存储时钟定下这一轮并写进游标」；`tools/xtask/src/perf_smoke/verdict.rs` 注释写明 S9 上限的例外；预检把含 embedded 的列表只用于配置段读者判定，probe、`plugin_checks` 与公网暴露只看实际注册的条目，与 `start` 同一口径。

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo fmt --all`、`cargo fmt --all -- --check` | PASS | |
| `cargo clippy --locked -p kxed-core -p kxed --all-targets --all-features -- -D warnings` | PASS | |
| `cargo clippy --locked -p xtask --all-targets -- -D warnings` | PASS | |
| `cargo nextest run --locked -p kxed-core -p kxed --all-targets --all-features` | PASS | 1046 个，2 个 skipped |
| `cargo test --locked -p xtask` | PASS | 482 个 |
| `cargo xtask code-shape` | PASS | |
| `cargo xtask gate --only docs-check` | PASS | |
| `cargo xtask gate --only guide-check` | PASS | 147s |
| 21 个提交逐个检出跑 `cargo check --locked --workspace --all-targets --all-features` 与 `cargo xtask gate --only docs-check` | PASS | 在独立 worktree 里逐个 `git checkout --detach`，21 个全部 PASS；改根锁的 `394b34cb`、`24dc367c`、`7e1a37be` 上 `cargo xtask fuzz lock` 与提交的 `fuzz/Cargo.lock` 一致 |

## 未运行

| 项 | 状态 | 原因 |
| --- | --- | --- |
| 完整 gate、release、perf-smoke、bench-gate、AWS、reliability | UNKNOWN | 本轮按要求只跑定向项，性能统一在 AWS 测 |
| 长 fuzz | UNKNOWN | 新 target 只跑了 60s |
| TiDB 轮次 | UNKNOWN | 本机只启动 pg 与 mysql |
| task-kv、task-sql-pause、task-sql-clock、task-sql-blackhole | UNKNOWN | 本轮的 Task 存储改动只在 SQL 死信翻页与 id 的人读 serde，Redis 适配器与冻结、时钟、黑洞路径没有改 |
| `browser-*` 步骤与 browser-regression | UNKNOWN | livecell-foundation 新增的 Export notes 按钮只经编译与 examples 检查，没有在浏览器里点击 |
| 部署运行时 smoke（compose、container、EC2 proxy、k8s） | UNKNOWN | 部署清单没有变化，`deploy/` 只改说明与告警规则名 |
| deploy-static 的 kubeconform 及其后各项 | UNKNOWN | 见上表 `cargo xtask release --only deploy-static` 一行；本机 mise 没有给 kubeconform 设版本，k8s manifest 本轮没有改 |
