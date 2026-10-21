# 2026-10-21 本机命名统一第 ah 批 ceba93cc 合入后完整 gate、release 定向步骤与真实库轮次

| 项 | 结论 |
| --- | --- |
| gate 各步骤 | PASS：逐步 `--only` 一次通过，没有修复提交；test 步报 3 条 LEAK，各单独运行 10 次为 0，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| release `deploy-static`、`license`、`package`、`rustdoc` | PASS |
| release `deploy-template` | SKIP：本批没有改 deploy、示例二进制名与 `Cargo.lock`，示例目录只改了 `examples/fly-tenant/README.md` |
| 中间提交单独检出 | PASS：四个组提交各自的 docs-check 与 workspace 全 feature clippy 都通过，见「结果」 |
| `--affected c51f23fe2` 选出的 23 个轮次（各用第一个后端），mysql 与 tidb 上的 task-sql，valkey 上的 cache | PASS：一次通过；tidb 首跑前 `tidb` 服务没有启动，用例连不上（`PoolTimedOut`），起好后复跑通过；mysql 的 task-sql 报 1 条 LEAK，单独运行 10 次为 0，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| `verify-all --only readme-consumer` | UNKNOWN -> PASS：本轮 HEAD 未推送；推送后在 `87dc4828` 上 PASS，见 [readme-consumer 记录](2026-10-21-87dc4828-verify-all-readme-consumer.md) |
| 未运行 | 见「未运行」表 |

## 改动

本记录覆盖 `c51f23fe2` 之后批 ah 的全部提交。

| 组 | 提交 | 记录 |
| --- | --- | --- |
| H4-docs-tests | `6b323e05` docs(seaorm)：排障行日志特征与事务内回读、fly-tenant curl 种子密码、task 注入用例 untimed_host | 本记录 |
| H3-ui-geometry | `aed92a17` fix(sdui)：顶栏与抽屉头按 border-box、Card 标题单行截断、必填 Select 占位禁选 | 本记录 |
| H2-api-naming | `e66fd513` refactor(metrics)：计数 getter 统一 _total，Fly 守卫 actor 与 GuardBinding 撤回后拒绝 | 本记录；合入时的标题有 111 个字符，超过 72 个，改短，树不变；合入时把故障矩阵里 Security 共享后端与 Cache Redis 的 3 格改为 UNKNOWN，本轮轮次通过后改回 PASS，并删除对应的 KNOWN-ISSUES 行 |
| H1-xtask-upgrading-glossary | `ceba93cc` feat(docs-check)：核对引入提交追加、扩展术语表覆盖、拦截公开旧名与改名表链式条目 | 本记录；随 H2 改标题重新拣选，树不变 |
| 文档 | `97f0d860` docs(upgrading)：回填计数 getter、Fly 守卫 actor 与 Cache 内存小节的引入提交 | 本记录 |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | 代码身份 `ceba93cc`（`ceba93cc6`）；工作区干净，之后的 `97f0d860` 与本记录只改文档。本轮没有 fixup；gate、release、单独检出与轮次运行在 H2 改标题之前的提交上，改标题后 H2 与 H1 两个提交的树与改前相同，H1 的树都是 `7610237e` |
| 主机 | macOS 27.0，arm64，OrbStack docker |
| 工具链 | rustc 1.98.1；fuzz-check 用 `nightly-2026-10-01` |
| 服务 | 仓库根 `compose.yaml` 的 `pg`、`mysql`、`redis`、`tidb`、`rustfs`，task-redis、task-valkey、redis-cluster、redis-sentinel 与故障轮次的容器由轮次自己起停；用完按服务名 `docker compose stop`，`gw-*` 容器未动 |

## 结果

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo xtask gate --only <step>`：msrv、fmt、xtask-test、code-shape、manifest-check、docs-check、advisory、fuzz-check | PASS | xtask-test 805 个；code-shape 5187 个代码文件；docs-check 50 条规则，114s；advisory 9s；fuzz-check 8s |
| 同上：clippy、clippy-default、clippy-backends、test-build | PASS | 38s、27s、5s、91s |
| 同上：test | PASS | 6866 个 PASS、402 个 skipped，98s；LEAK 3 条：`kxed::residents` 的 `resident_shutdown_result::drain_lets_an_in_flight_handle_finish_and_deactivate`、`kxed-example-full-backend` 的 `tests::compute_serves_the_documented_budget_of_1024_cjk_characters`、`kxed-task::integration` 的 `remote_admission::an_affine_target_that_is_busy_does_not_fall_back_locally`，各以 `--stress-count 10` 单独运行，复现 0 次，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| 同上：doctest、examples、guide-check | PASS | 53s、18s、319s |
| 同上：browser-check、browser-test、browser-bundle、browser-assets-clean | PASS | 1s、8s、0s、0s |
| 同上：smoke-build、cluster-smokes | PASS | 106s；default-process 5s、livecell-cluster 4s、task-cluster 27s |
| 同上：browser-regression | PASS | 148s，对 `kxed-example-livecell-foundation` 与 `kxed-example-fly-tenant` |
| `cargo xtask release --only <step>`：deploy-static、license、package、rustdoc | PASS | 15s、1s、136s、626s |
| 单独检出 `6b323e05`：`cargo xtask docs-check`；`cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` | PASS | docs-check 50 条规则；clippy 覆盖改动包 kxed-task、kxed-plugin-seaorm |
| 单独检出 `aed92a17`：同上两项 | PASS | 改动包 kxed-livecell-sdui |
| 单独检出 `e66fd513` 的同树提交：同上两项 | PASS | 改动包含 kxed、kxed-presence、kxed-bench、kxed-plugin-auth、kxed-plugin-authz、kxed-plugin-cache、kxed-plugin-security、kxed-plugin-session、kxed-livecell-fly、kxed-plugin-livecell |
| `ceba93cc` 的同树提交（当时的 HEAD）：同上两项 | PASS | 即 gate 的 docs-check 与 clippy 步；改动包 xtask |
| `cargo xtask services rounds --affected c51f23fe2 --list` | 23 个轮次 | 由 task 的 `storage_sql/faults/cron.rs`、core 的 `ctx.rs`、seaorm 的 `tenant/conflict.rs`、auth、session、security、cache 与 Fly 的改名触发 |
| `services rounds --sql pg --only <round>`：task-sql、task-sql-pause、task-sql-clock、task-sql-blackhole、resident-sql | PASS | 85s（390 个）、56s、7s、12s、54s |
| 同上：seaorm、auth、auth-sql-pause、auth-sql-blackhole、fly、session-sql、search-db、search-sync、notify、session | PASS | 18s、23s、15s、12s、29s、16s、15s、31s、15s、6s |
| 同上：security-shared、plugin-stack、event-durable、redis-cluster、redis-sentinel | PASS | 5s，含 `shared_redis_backend_outage_fails_closed_and_recovers_without_restart`；28s、8s、64s、64s |
| `--kv redis --only <round>`：task-kv、cache | PASS | 353s（140 个）、53s，cache 含 `a_lost_server_surfaces_as_unavailable` |
| `--kv valkey --only cache` | PASS | 20s，含 `a_lost_server_surfaces_as_unavailable` |
| `--s3 rustfs --only upload-s3` | PASS | 21s |
| `--sql mysql --only task-sql` | PASS | 74s（384 个）；LEAK 1 条 `kxed-task::storage_sql` 的 `admission::a_corrupt_row_is_skipped_and_the_next_row_is_claimed`，整轮复跑 61s 没有 LEAK，该用例以 `--stress-count 10` 单独运行复现 0 次，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| `--sql tidb --only task-sql` | PASS | 68s，385 个；在此之前的一次运行没有先启动 `tidb` 服务，11 个用例 `PoolTimedOut` 后退出，不是代码问题，`docker compose up -d --wait tidb tidb-init` 之后运行得到本行结果 |

故障矩阵里本轮重跑过的格改链到本记录：Security 限流共享后端的 Redis 格，Cache Redis 后端的 Redis、Valkey 格（对应的 KNOWN-ISSUES 行已删除），Task 存储冻结、黑洞与时钟跳变的 PostgreSQL 格和冻结的 Redis 格，Cron 多进程场景的 SQLite、PostgreSQL、MySQL、TiDB 与 Redis 格，event-durable、resident-sql、auth-sql 两轮的 PostgreSQL 格，upload-s3 一行，redis-cluster 与 redis-sentinel，browser-regression 的命令无结论一行；没有在 mysql 与 valkey 上重跑的 Task 存储格写出所链运行的 revision 并链到 [first-backend-rounds](../KNOWN-ISSUES.md#first-backend-rounds)。本批没有改 `Cargo.lock`，没有运行 `fuzz lock`。

## 未运行

| 项 | 状态 | 原因 |
| --- | --- | --- |
| `cargo xtask verify-all --only readme-consumer` | UNKNOWN -> PASS | 本轮 HEAD 未推送；推送后在 `87dc4828` 上 PASS，见 [readme-consumer 记录](2026-10-21-87dc4828-verify-all-readme-consumer.md) |
| `cargo xtask release --only deploy-template` | SKIP | 本批没有改 deploy、示例二进制名与 `Cargo.lock` |
| mysql 与 tidb 上的 seaorm、auth、fly、session-sql、search-db、search-sync、notify、event-durable，mysql 上的 task-sql-pause、task-sql-clock、task-sql-blackhole、resident-sql、auth-sql-pause、auth-sql-blackhole，valkey 上的 task-kv | UNKNOWN | 只由测试用例、错误提示文案与计数 getter 改名触发，只跑了第一个后端，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds) |
| tidb 上的 task-sql-pause、task-sql-clock、task-sql-blackhole、auth-sql-pause、auth-sql-blackhole、resident-sql | SKIP | 这些轮次只在 pg 与 mysql 上运行 |
| mysql 与 tidb 上的 plugin-stack、session、security-shared、redis-cluster、redis-sentinel、upload-s3 | SKIP | 这些轮次只在 pg 上运行或不分 SQL 后端 |
| `cargo xtask protocol-smoke`、Compose 五个拓扑、container 与 ec2-proxy smoke | UNKNOWN | 本批没有改部署资产，按本轮时间约束不运行，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#release-and-verify-all) |
| `cargo xtask fuzz replay` 与变异运行 | UNKNOWN | 本批没有新增解码入口，按本轮时间约束不运行，登记在 [长时间 fuzz](../KNOWN-ISSUES.md#long-fuzz) |
| `cargo xtask release` 的 compose、perf-smoke，完整 verify-all 与 reliability | UNKNOWN | 按本轮时间约束不运行，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#release-and-verify-all) |
| `cargo xtask upgrade-mix` | UNKNOWN | 单次运行超过 10 分钟，按本轮时间约束不运行，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#upgrade-mix-envelope-format) |
| 性能复测 | UNKNOWN | 按本轮时间约束不运行，登记在 [结构重构之后的性能](../KNOWN-ISSUES.md#perf-after-restructure) |
| AWS 参考环境 | SKIP | 本批没有改 Fabric 与放置路径 |

## 入库复核

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo xtask docs-check`、`cargo xtask code-shape` | PASS | 在本记录、索引、故障矩阵与 KNOWN-ISSUES 写定、入库前的工作区上运行，与入库提交的树相同 |
