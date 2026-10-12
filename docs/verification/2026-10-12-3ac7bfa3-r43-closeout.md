# 2026-10-12 本机第 43 轮收口定向验证

本记录收录第 43 轮改动的定向验证。改动分三部分：

- 命令层：`Command::run` 的上下文按引用；plugin 阶段的配置类失败让 `serve` 与启动档命令以 78 退出；命令进程不带部署配置里的集群 PSK 与 advertise；`cron run` 按 id 直查、`cron list` 分页、`task dead purge --all` 设上界；文本模式下 `Output::Value` 清理控制字符；`MethodRoute::layer` 包住这条路由的全部方法，带 `layer` 的空组报 kxed 自己的错误。
- plugin：`migrate down` 指名没有 `down` 的迁移，Fly 账户迁移与四个示例迁移实现 `down`；`fly member remove` 对非成员报错，`fly tenant create` 输出 `changed`，`fly totp import` 成为破坏性命令；`search dead list` 分页；空 abilities 的 token 写一条 warn。
- 文档与门禁：docs-check 的段落上限收到 600 并计入行内代码，表格单元另设 350，范围扩到各目录 README；合同文档与 README 的超限段落拆开；DESIGN 的 `#[non_exhaustive]` 清单改成列表。

两组改动在未编译、未格式化的状态下合入工作区，下面的命令都在合入并修正后的工作区上运行。工作区随后拆成 24 个提交，逐提交检查见「拆分后的逐提交检查」。

| 项 | 结论 |
| --- | --- |
| 编译与静态检查 | fmt、两组 `cargo check --workspace --all-targets`（all-features 首轮 1 处编译错误，修正后 PASS）、workspace all-features clippy、code-shape、manifest-check、docs-check（首轮 2 处 FAIL 修正后 PASS）PASS |
| 测试 | 受影响 18 个包 all-features nextest 3318 个、macro_ui（`TRYBUILD=overwrite`）与 default features 24 个、xtask 537 个、doctest PASS |
| gate 单步 | fuzz-check、examples-and-guides、smoke-build、cluster-smokes、browser-regression PASS |
| 真实库轮次 | seaorm、task-sql、session-sql、auth、fly、search-db、search-sync 在 PostgreSQL 与 MySQL 上各一次，session、plugin-stack 各一次，task-kv 在 Redis 与 Valkey 上各一次，PASS |
| 多进程与部署 | fly-cluster、release 的 package、deploy-template、deploy-static PASS；按工作区构建 full-backend image 后 `tests/deploy/container-smoke.sh` PASS |
| 最终提交树 | `518e3ffb` 上复跑 clippy、受影响包 nextest、smoke、advisory、release 两步、真实库轮次与 perf-smoke，全部 PASS，见「最终提交树上的复跑」 |
| 未运行 | 见「未运行」表 |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `529302a0` 之后 `7e441031` 至 `3ac7bfa3` 的 24 个提交，最后一个代码提交 `3ac7bfa3`；测试在拆分前的工作区运行，它与 `3ac7bfa3` 的树只差本记录、验证索引的本行与已知问题里指向本记录的链接；「最终提交树上的复跑」一节在收录本记录的 `518e3ffb` 上运行 |
| 主机 | macOS 27.0，arm64 |
| 工具链 | rustc 1.98.1；fuzz-check 用 `nightly-2026-10-01` |
| 服务 | 仓库根 `compose.yaml` 的 pg、mysql、redis，task-kv 轮次自建的 task-redis 与 task-valkey；轮次结束后全部停止 |
| 镜像 | `kxed-full-backend:local`，Dockerfile 的 `# syntax` 前端与基础镜像经 `KXED_SERVICES_REGISTRY` 取，`KXED_REVISION` 为 HEAD 的完整哈希，内容是拆分前的工作区 |

## 合入时修正的问题

| 问题 | 修正 |
| --- | --- |
| `plugins/search/src/sync/dead_letter.rs` 的 `replay` 仍按三个实参调用加了 `after` 的 `list`，E0061 | 调用补 `None`，重放仍从头逐批读 |
| `crates/smoke/README.md` 新增的一句用了归 CONFIGURATION「配置预检」所有的识别文本 | 改写措辞，不重复该细节 |
| `docs/KNOWN-ISSUES.md` 链接到本记录时文件还不存在 | 建档 |

## 结果

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `stdagent sync --strict`、`stdagent status`、`stdagent budget --rendered` | PASS | 0 个文件被改写，两个启用目标 drift 0；budget 只有既有的 SOFT 提示 |
| `cargo fmt --all`，之后 `cargo fmt --all -- --check` | PASS | |
| `cargo check --locked --workspace --all-targets --all-features` | FAIL -> PASS | 首轮 1 处 E0061，修正见上表；复跑没有警告 |
| `cargo check --locked --workspace --all-targets` | PASS | |
| `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` | PASS | |
| `cargo nextest run --locked --no-fail-fast --workspace --exclude xtask --all-targets --all-features -E '<18 个包>'` | PASS | 3318 个，286 skipped（需要真实库的 ignored 用例），73s。包：kxed-core、kxed、kxed-smoke、kxed-task、kxed-resident、kxed-plugin-auth、kxed-plugin-session、kxed-plugin-seaorm、kxed-plugin-search、kxed-plugin-cache、kxed-livecell-fly、kxed-plugin-livecell 与示例 fly-tenant、mailer、plugin-stack、resident-sql、search、task-queues |
| 同一次运行里的新增用例 | PASS | `cli_fabric_identity` 1 个、`method_route_layer` 1 个、seaorm `migrate_command` 10 个、`check_tests` 20 个（启动档循环所在用例 0.25s）、`cli_emit` 3 个、伪终端上的 `echo` 4 个、fly-tenant `commands` 12 个、kxed-smoke `cli` 34 个（含两条 78 用例与 cron 分页）、search `sync::commands` 4 个、auth `stateful::commands` 2 个 |
| `TRYBUILD=overwrite cargo nextest run --locked -p kxed --all-features --test macro_ui -E 'test(/macro_contract_diagnostics/)'` | PASS | 2 个 trybuild 入口；overwrite 没有改写任何快照，`command_missing_impl.stderr` 的首条是 `` `ReplayOrder` derives Command but does not implement it ``，改法一行是 `async fn run(self, ctx: &AppCtx)` |
| `cargo test --locked -p kxed --test macro_ui` | PASS | default features 24 个 |
| `cargo nextest run --locked -p kxed --all-features --test integration -E 'test(/method_route_layer/)'` | PASS | 补了「同一路径登记成两条时中间件只在带它的那一条上」的断言之后单独复跑，UPGRADING 的迁移写法由它证明 |
| `cargo test --locked -p xtask` | PASS | 537 个，含 `paragraph_length` 与 `non_exhaustive` 的新用例 |
| `cargo xtask code-shape` | PASS | 4318 个代码文件 |
| `RollbackError` 加 `#[non_exhaustive]` 之后的复跑 | PASS | `kxed-plugin-seaorm` 与 `kxed` 的 all-features clippy、`kxed-plugin-seaorm` 的 nextest（91 个）、fmt、`cargo test --locked -p xtask`、code-shape、docs-check、guide-check 与 stdagent 三条；没有改 Task SQL 存储代码，task-sql 不重跑 |
| `cargo xtask gate --only manifest-check` | PASS | |
| `cargo xtask gate --only docs-check` | FAIL -> PASS | 首轮 2 处，见上表；段落上限的新口径下没有超限 |
| `cargo xtask gate --only doctest` | PASS | 37s，含 `MethodRoute::layer` 的示例 |
| `cargo xtask gate --only fuzz-check` | PASS | `fuzz/Cargo.lock` 与根锁一致 |
| `cargo xtask gate --only examples-and-guides` | PASS | examples 18s、guide-check 164s，教程 09 的 `run(self, ctx: &AppCtx)` 随之编译 |
| `cargo xtask gate --only smoke-build`、`--only cluster-smokes` | PASS | smoke-build 83s；default-process 3s、livecell-cluster 4s、task-cluster 26s |
| `cargo xtask fly-cluster` | PASS | 32s |
| `cargo xtask release --only package` | PASS | 138s，25 个 crate |
| `cargo xtask release --only deploy-template`、`--only deploy-static` | PASS | 27s、15s |
| `docker build -f examples/full-backend/Dockerfile ...`（经镜像源） | PASS | |
| `KXED_IMAGE=kxed-full-backend:local tests/deploy/container-smoke.sh` | PASS | 协议 smoke、指标、SIGTERM 退出 0；容器旁执行运维命令 stdout 只有一份 JSON；带与不带 `serve` 的 `--env` 启动都按所选环境预检；没有 overlay 的环境预检失败且服务不启动。本轮入口脚本没有改动，这一步覆盖的是启动退出码归类改动之后的镜像 |
| `cargo xtask gate --only browser-regression` | PASS | 32s |
| `cargo xtask services rounds --sql pg --only seaorm`、`--sql mysql --only seaorm` | PASS | lib 的 ignored 用例 pg 12 个、mysql 13 个，`audit` 各 1 个；两边都运行了 `migration_steps` 的 `a_migration_without_down_is_reported_by_name_and_stays_applied` 与 `steps_and_rollbacks_keep_records_and_tables_in_step` |
| `cargo xtask services rounds --sql pg --only task-sql`、`--sql mysql --only task-sql` | PASS | 349 个、343 个 |
| `cargo xtask services rounds --sql pg --only session-sql`、`--sql mysql --only session-sql` | PASS | 各 2 个 |
| `cargo xtask services rounds --sql pg --only auth`、`--sql mysql --only auth` | PASS | 各 7 个 |
| `cargo xtask services rounds --sql pg --only fly`、`--sql mysql --only fly` | PASS | 各 2 个，含账户迁移的 `down` |
| `cargo xtask services rounds --sql pg --only search-db`、`--sql mysql --only search-db` | PASS | |
| `cargo xtask services rounds --sql pg --only search-sync`、`--sql mysql --only search-sync` | PASS | |
| `cargo xtask services rounds --sql pg --only session` | PASS | lib 5 个与 `redis_blackhole` 1 个 |
| `cargo xtask services rounds --sql pg --only plugin-stack` | PASS | 示例迁移补 `down` 之后 |
| `cargo xtask services rounds --kv redis --only task-kv`、`--kv valkey --only task-kv` | PASS | 各 104 个 |
| `cargo xtask fuzz replay`、`cargo xtask fuzz run --target <新 target>` | SKIP | 本轮没有新增不可信输入的解码入口，`fuzz/` 没有改动 |
| `vp test`（`plugins/livecell/engine`） | SKIP | `plugins/livecell/engine` 没有改动 |

## 未运行

真实库轮次对照 `tools/xtask/src/services/rounds.rs` 的 `ROUNDS` 逐轮列出，没有运行的都记 UNKNOWN。

| 轮次或项 | 状态 | 原因 |
| --- | --- | --- |
| task-sql（tidb） | UNKNOWN | 本机只启动 pg、mysql 与 redis |
| task-sql-pause、task-sql-clock、task-sql-blackhole | UNKNOWN | 没有改冻结、时钟与回池路径；需要另外构建 faketime 与 netfilter 镜像 |
| seaorm、auth、fly、session-sql、search-db、search-sync（tidb） | UNKNOWN | 本机只启动 pg、mysql 与 redis；逐个回滚的 `down` 与 Fly 账户迁移的 `down` 在 TiDB 上没有运行 |
| redis、security-shared | UNKNOWN | redis 与 security 源码没改，没有运行 |
| cache | UNKNOWN | `plugins/cache` 只改了 `start` 里配置错误的归类，由进程内用例覆盖；Redis 与 Valkey 后端的轮次没有运行 |
| upload-s3 | UNKNOWN | 对象存储上传路径没改，没有运行 |
| search-engines、redis-cluster、redis-sentinel | UNKNOWN | 需要额外 compose profile，没有运行 |
| 完整 gate、不开默认 feature 的 clippy 与 nextest、workspace 全量 nextest | UNKNOWN | 本轮按要求只跑定向项 |
| release 其余步骤（license、rustdoc、compose） | UNKNOWN | 本轮按要求只跑 package、deploy-template、deploy-static 与 perf-smoke |
| Compose 五个拓扑、EC2 proxy smoke、k8s | UNKNOWN | 只运行了 container smoke |
| Linux 上 Fly 密码提示的关回显，含新增的两条伪终端用例 | UNKNOWN | 只在 macOS 上运行；full-backend image 不编入 Livecell |
| stdin 是终端而 stderr 被重定向时 Fly 提示的拒绝 | UNKNOWN | 只有 `prompting` 的单元用例，没有在真实终端上运行 |
| 顶层 `Router` 上写 `layer` 的 E0599 带改法 | SKIP | 没有改代码，排查表补了 `Router<Grouped>` 与 `RouteGroup` 的对应 |
| perf-smoke 之外的本机性能 | UNKNOWN | 只运行了一次 `cargo xtask perf-smoke`；bench-gate 的本机部分（完整 `kxed-gates`、N=10 `kxed-orchestrator`、`kxed-saturate all` 与 `kxed-surfaces all`）与锚点交替对照没有运行 |
| AWS、reliability、长 fuzz、verify-all | UNKNOWN | 本轮按要求不跑 |

## 最终提交树上的复跑

24 个提交与本记录入库之后，在工作区干净的 `518e3ffb` 上复跑下面各项，退出码全部为 0。测试服务是仓库根 `compose.yaml` 的 pg、mysql、redis 与 task-kv 轮次自建的 task-redis、task-valkey，轮次结束后停止。上面「未运行」表列的其余项在这棵树上同样没有运行。

| 项 | 结果 | 说明 |
| --- | --- | --- |
| workspace all-features clippy | PASS | |
| 15 个受影响包的 all-features nextest | PASS | 3283 个，273 skipped（需要真实库的 ignored 用例），69 个测试二进制，69s |
| kxed-smoke 的 `cli` 用例 | PASS | 42 个 |
| `cli_command` 与 `command_conflict` | PASS | 4 个，2 个测试二进制 |
| `cargo xtask gate --only smoke-build`、`--only cluster-smokes` | PASS | smoke-build 58s；default-process 3s、livecell-cluster 4s、task-cluster 26s |
| `cargo xtask fly-cluster` | PASS | |
| `cargo xtask gate --only advisory` | PASS | 根 `Cargo.lock`、`fuzz/Cargo.lock` 与 `target/advisory/third-party.lock` 三份，12s |
| `cargo xtask gate --only fuzz-check` | PASS | |
| `cargo xtask release --only package`、`--only deploy-template` | PASS | 25 个 crate，35s；模板构建的应用 `/readyz` 200，21s |
| `cargo xtask services rounds --sql pg --only seaorm`、`--sql mysql --only seaorm` | PASS | lib 的 ignored 用例 pg 12 个、mysql 13 个，`audit` 各 1 个 |
| `cargo xtask services rounds --sql pg --only task-sql`、`--sql mysql --only task-sql` | PASS | 349 个、343 个 |
| `cargo xtask services rounds --sql pg --only session-sql`、`--sql mysql --only session-sql` | PASS | 各 2 个 |
| `cargo xtask services rounds --sql pg --only auth`、`--sql mysql --only auth` | PASS | 各 7 个 |
| `cargo xtask services rounds --sql pg --only fly`、`--sql mysql --only fly` | PASS | 各 2 个 |
| `cargo xtask services rounds --sql pg --only session` | PASS | lib 5 个与 `redis_blackhole` 1 个 |
| `cargo xtask services rounds --sql pg --only search-db` | PASS | 1 个；MySQL 上的 search-db 与两个后端的 search-sync、plugin-stack 没有复跑 |
| `cargo xtask services rounds --kv redis --only task-kv`、`--kv valkey --only task-kv` | PASS | 各 104 个 |
| `cargo xtask perf-smoke` | PASS | `PERF_SMOKE PASS`，17 项比值都在上限内，见 [`518e3ffb` perf-smoke 记录](2026-10-12-518e3ffb-perf-smoke.md) |

## 拆分后的逐提交检查

工作区按逻辑拆成 24 个提交。每个提交在独立 worktree `.claude/worktrees/mixed-loop`（自己的 `target/`）里 `git checkout --detach <提交>` 后运行 `cargo check --locked --workspace --all-targets --all-features` 与 `cargo xtask gate --only docs-check`，check 都没有警告。检查在 2026-10-12 运行。

| 提交 | 内容 | check | docs-check |
| --- | --- | --- | --- |
| `7e441031` | docs(design): non_exhaustive 清单改成按所属分行的列表，docs-check 随之读引导行与列表 | PASS | PASS |
| `2bcc3b37` | docs(spec): SPEC 的长段落按主题拆成段落、列表与表后说明 | PASS | PASS |
| `f32a1593` | docs(contracts): DESIGN、AUTH、LIVECELL、CONFIGURATION、RESIDENT、SDUI、BENCH、FABRIC-TRANSPORT、FLY、FLY-GUIDE、SECURITY 与 CONTRIBUTING 的长段落按主题拆开 | PASS | PASS |
| `9855754d` | docs(readme): task、macros、authz、full-backend 与 k8s 的 README 长段落拆成段落与列表 | PASS | PASS |
| `181a98dd` | docs(deploy): 打包自有应用先给两条最短路径，说明按主题分小节 | PASS | PASS |
| `d331508a` | docs(third-party): 三处补丁的删除条件改成编号步骤 | PASS | PASS |
| `f04a7895` | docs(fly): 命令表写退出码，管理面类型名统一为 AccountAdminRef，登记密码提示的限制 | PASS | PASS |
| `e5dc4f61` | docs(verification): 第 42 轮记录表头与索引的代码身份补上 da496dcc | PASS | PASS |
| `d6e49c80` | docs(guide): SPEC 模块表补 RouteGroup，写明 DatabaseCapability 的引入路径，WebSocket 教程片段可照抄 | PASS | PASS |
| `7fbd3ad6` | build(xtask): 段落上限收紧到 600 并计入行内代码，表格单元另设 350，范围扩到各目录 README | PASS | PASS |
| `3dde6227` | docs(bench): 登记命令进程判定与 WebSocket 身份复查之后的性能 UNKNOWN | PASS | PASS |
| `d9769bdc` | refactor(command): Command::run 的上下文改为按引用 | PASS | PASS |
| `3622b67b` | fix(runtime): plugin 阶段的配置类失败让 serve 与启动档命令以 78 退出 | PASS | PASS |
| `2084658b` | fix(runtime): 命令进程不带部署配置里的集群 PSK 与 advertise | PASS | PASS |
| `6feb4b17` | fix(http): MethodRoute::layer 包住这条路由的全部方法，带 layer 的空组报 kxed 自己的错误 | PASS | PASS |
| `147b8862` | fix(task): cron run 按 id 直查，cron list 分页，dead purge --all 设上界 | PASS | PASS |
| `9adbfb3c` | fix(livecell): fly member remove 对非成员报 404，tenant create 输出 changed，totp import 改为破坏性命令 | PASS | PASS |
| `2a7942a8` | feat(seaorm): migrate down 指名没有 down 的迁移，Fly 账户迁移与示例迁移实现 down | PASS | PASS |
| `9de2ecaf` | test(command): 命令测试辅助先执行 check，启动档上的 check、确认、命令体次序有用例 | PASS | PASS |
| `8117261a` | fix(cli): 文本模式下的 Output::Value 清理控制字符与双向控制符 | PASS | PASS |
| `dfca934e` | feat(auth): 空 abilities 的 token 被收掉全部授权时写一条 warn | PASS | PASS |
| `ffa3f646` | feat(search): search dead list 按 id 分页并给出 next | PASS | PASS |
| `9e2550ee` | test(event): 命令进程里 emit 的混合订阅 warn 与 .within 派发有用例 | PASS | PASS |
| `3ac7bfa3` | test(livecell): Fly 密码提示补预输入与操作者一侧关闭的 pty 用例 | PASS | PASS |
