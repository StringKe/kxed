# 2026-10-21 本机命名统一第 af 批 a11dc5bf 合入后完整 gate、release 定向步骤、真实库轮次与界面走查

| 项 | 结论 |
| --- | --- |
| gate 各步骤 | FAIL -> PASS：test 步首跑 `pool_close` 一例失败，修复并入 `7ba95d9d` 后复跑 PASS；其余步骤逐步 `--only` 一次 PASS。test 步两次各报 3 个 LEAK，单独复跑为 0，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| release `deploy-static`、`license`、`package`、`rustdoc` | PASS |
| release `deploy-template` | SKIP：本批没有改 deploy、示例二进制名与 `Cargo.lock` |
| 中间提交单独检出 | PASS：四个组提交各自的 docs-check 与改动包 clippy 都通过，见「结果」 |
| `--affected 8bb37df5e` 选出的 13 个轮次（各用第一个后端），mysql 与 tidb 上的 seaorm、fly、auth、session-sql、search-db、search-sync 与 notify，mysql 上的 auth-sql-pause 与 auth-sql-blackhole | PASS：seaorm 在三个后端上都含 F2 新加的错误码断言 |
| `fly-cluster host` 与 `partition`、`livecell-cluster-smoke` | PASS |
| ego lite 走查 livecell-foundation，1440 与 375 宽 | PASS：Card 带 extra 按钮的头部与不带时同高，表单对话框标题与选择控件缺省占位正确；示例只有英文，中文 SKIP；不写标题的表单对话框没有可达页面，记 UNKNOWN，见「界面走查」 |
| `verify-all --only readme-consumer` | UNKNOWN：本轮 HEAD 未推送，推送后由主会话补跑，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#release-and-verify-all) |
| 未运行 | 见「未运行」表 |

## 改动

本记录覆盖 `8bb37df5e` 之后批 af 的全部提交。

| 组 | 提交 | 记录 |
| --- | --- | --- |
| F4-naming-glossary-docs | `7ba95d9d` docs(naming)：GLOSSARY 补新名，结局计数器判据自洽，renames 不误报 Fabric 的 `MemberFacts`，登记 tidb 缺证据，不可达地址的测试改用端口 0 | 本记录；并入「修复」第一项 |
| F2-data-errors-perf | `f4ef36e7` fix(seaorm)：后端不支持的拒绝统一为 `database_backend_unsupported`，补排障表与 claim 索引的扫描代价 | 本记录 |
| F1-fly-actor-upgrading | `14621205` refactor(fly)：`ManagerGuard::with_actor` 改收 `FlyActor`，停机时卸载不因取 service 失败跳过 | 本记录；并入「修复」第二项 |
| F3-ui-size-copy | `a11dc5bf` fix(sdui)：统一选择占位与表单对话框标题，Card 头部不被 extra 撑高，分档 token 带 `-md` 后缀 | 本记录 |
| 文档 | `2984153b` docs(upgrading)：回填四个小节的引入提交 | 本记录 |

## 修复

| 问题 | 修复 | 并入 |
| --- | --- | --- |
| gate test 步：`plugins/seaorm/tests/pool_close.rs` 改连 `127.0.0.1:0` 后，macOS 上 connect 得 EADDRNOTAVAIL，`min_connections` 维护任务不重试，`pool.size()` 一直是 0，用例在 `EVENT_LIMIT` 上失败 | 用 `tokio::net::TcpSocket` 只 bind 不 listen 占住一个端口，连接被拒且端口不会被并行用例重新监听；单独运行与 test 步复跑 PASS。stat_remote 与 http-client 的同类改动只要求连不上，两种错误码都满足，test 步 PASS，没有改 | `7ba95d9d` |
| 跨组收尾：GLOSSARY 多义词 actor 一节仍写 `FlyActor`「只由 `actor_of` 取得」，与 F1 新增的 `FlyActor::trusted` 不一致 | 改为 handler 里由 `actor_of` 取得、没有 `From<i64>`，运维命令、Seeder 与测试用 `FlyActor::trusted(id)`，与 FLY.md 的写法一致 | `14621205` |

另几条跨组收尾核对后没有改：

- F2 的 `keyed_title` 子串断言：合入时 `kxed-plugin-seaorm` lib 单测 90 个 PASS，test 步与三个后端的 seaorm 轮次 PASS，断言与 sea-query 实际输出一致。
- F1 的 `FlyActor` 跨 crate 移动：host adapter 以 `pub use kxed_livecell_fly::account::FlyActor` 再导出，`kxed::plugins::livecell::FlyActor` 与 SPEC 的导出列表不变，examples、guide-check 与 package 的 facade consumer PASS。
- F3 的测试名 `the_actor_is_checked_against_the_locked_rows` 描述的是实现方锁住的行，按 F3 备注保留。
- 两个组提交标题超过 72 个字符，改短了标题，正文补回被删去的信息，树不变。

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | 代码身份 `a11dc5bf`（`a11dc5bfb`）；工作区干净，之后的 `2984153b` 与本记录只改文档。两处修复以 fixup 并回组提交，autosquash 与改标题的 rebase 前后 `HEAD^{tree}` 都是 `2ec42101`。gate 的 msrv 至 test-build 运行在 GLOSSARY 修复之后、`pool_close` 修复之前的树上，两者之差只有这个测试文件；test 步复跑及之后的步骤、release 四步、轮次与走查都在最终树上运行 |
| 主机 | macOS 27.0，arm64，OrbStack docker，ego lite；运行期间有别的会话占用 CPU，load average 在 10 到 15 之间 |
| 工具链 | rustc 1.98.1；fuzz-check 用 `nightly-2026-10-01` |
| 服务 | 仓库根 `compose.yaml` 的 `pg`、`mysql`、`redis`、`tidb`、`rustfs` 与 search profile 的五个引擎，resident-sql 与 auth 冻结、黑洞轮次的容器由轮次自己起停；用完按服务名 `docker compose stop`，`gw-*` 容器未动 |
| 走查 | ego lite TaskSpace 47，页面 `p1` 复用，以 `finish({ keep: [] })` 结束。宽度用 `Emulation.setDeviceMetricsOverride`；livecell-foundation 绑 `127.0.0.1:18082` |

## 结果

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo xtask gate --only <step>`：msrv、fmt、xtask-test、code-shape、manifest-check、docs-check、advisory、fuzz-check | PASS | xtask-test 774 个；code-shape 5175 个代码文件；docs-check 47 条规则，119s；advisory 10s；fuzz-check 12s |
| 同上：clippy、clippy-default、clippy-backends、test-build | PASS | 47s、31s、6s、100s |
| 同上：test | FAIL -> PASS | 首跑 6865 个里 `kxed-plugin-seaorm::pool_close` 的 `closing_a_pool_abandons_the_min_connections_retry_against_a_refused_server` 失败，见「修复」第一项，修复并入 `7ba95d9d`；复跑 6865 个 PASS、402 个 skipped，96s |
| 上一行两次运行点名的 LEAK | LEAK | 都在 `kxed` 的 residents：首跑 `shutdown_budget_matrix::a_stalled_tcp_handler_is_dropped_by_the_shutdown_signal`、`a_stalled_udp_handler_is_cut_at_the_transport_slice`、`a_remote_dispatch_whose_cancel_is_lost_leaves_the_resident_budget`；复跑 `a_stalled_tcp_handler_is_dropped_by_the_shutdown_signal`、`an_endless_http_response_is_cut_at_the_transport_slice`、`a_stalled_task_leaves_the_resident_reserve`，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| 点名的五条各单独 `--stress-count 10` | PASS | 都是 0 次 LEAK，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| 同上：doctest、examples、guide-check | PASS | 52s、16s、342s |
| 同上：browser-check、browser-test、browser-bundle、browser-assets-clean | PASS | browser-test 317 个 |
| 同上：smoke-build、cluster-smokes | PASS | 105s；default-process 5s、livecell-cluster 4s、task-cluster 27s |
| 同上：browser-regression | PASS | 12 个用例文件、149 个，含 `sizes.test.mjs` 新增的 card-extra 四档头部高与带不带 extra 同高的用例、`fly-users.test.mjs`；`MORPH_RATIO 6.48 limit 8 p99 2.50ms`，159s |
| `cargo xtask release --only <step>`：deploy-static、license、package、rustdoc | PASS | 23s、1s、141s（28 个 crate）、583s |
| 单独检出 `7ba95d9d`：`cargo xtask docs-check`；改动包 `cargo clippy --locked -p <包> --all-targets --all-features -- -D warnings` | PASS | kxed、kxed-plugin-http-client、kxed-plugin-seaorm、xtask |
| 单独检出 `f4ef36e7`：同上两项 | PASS | kxed-plugin-notify、kxed-plugin-seaorm、kxed-plugin-search |
| 单独检出 `14621205`：同上两项 | PASS | kxed-livecell-fly、kxed-plugin-livecell |
| 单独检出 `a11dc5bf`：同上两项 | PASS | kxed-example-livecell-foundation、kxed-livecell、kxed-livecell-sdui、xtask |
| `cargo xtask services rounds --affected 8bb37df5e --list` | 13 个轮次 | 由 `stat_remote.rs`、seaorm 的 `conflict.rs`、Fly 的 `actor.rs`、notify 与 search 的 `schema.rs`、plugin 的 `audit.rs` 触发 |
| `services rounds --sql pg --only <round>`：resident-sql、auth-sql-pause、auth-sql-blackhole | PASS | 49s、15s、13s |
| 同上：seaorm、auth、fly、session-sql、search-db、search-sync、notify、plugin-stack | PASS | 首跑时本机 `pg` 没有启动，八轮连不上库；`docker compose up -d --wait pg mysql redis` 之后复跑，4s、7s、6s、6s、2s、31s、1s、2s；seaorm 含 `assert_refused` 新加的错误码断言 |
| `--s3 rustfs --only upload-s3`、`--only search-engines` | PASS | 16s、52s |
| `--sql mysql --only <round>`：seaorm、fly、auth、auth-sql-pause、auth-sql-blackhole、session-sql、search-db、search-sync、notify | PASS | 17s、20s、11s、15s、16s、11s、44s、30s、2s；seaorm 的 `exec_with_returning` 带冲突处理时得 500 `database_backend_unsupported` |
| `--sql tidb --only <round>`：seaorm、fly、auth、session-sql、search-db、search-sync、notify | PASS | 9s、14s、11s、1s、35s、28s、1s；seaorm 断言与 mysql 相同 |
| `cargo xtask fly-cluster host` | PASS | C3 N=1 与 N=3，41s |
| `cargo xtask fly-cluster partition`，`KXED_FLY_CLUSTER_NETFILTER_IMAGE=kxed-test-netfilter:local` | PASS | 单机 docker，376s；切断 owner 后旧页保存得 409，712ms 后在另一节点重挂 |

除上面点名的 LEAK 外，各步骤与轮次的输出里没有 LEAK。`MORPH_RATIO` 测的是 `/` 计数页，本轮一次读数 6.48，在上限之内，只记录。本批没有改 `Cargo.lock`，没有运行 `fuzz lock`。

## 界面走查

| 项 | 结果 | 说明 |
| --- | --- | --- |
| livecell-foundation `/sizes` 的 card-extra | PASS | 1440 与 375 宽读数相同：头部 `min-height` xs 40、sm 40、md 48、lg 56px，上下内边距 2px；带 Refresh 按钮（36px）与不带时头部外框同为 45、45、53、61px，按钮在头部之内；没有横向溢出。示例只有英文，中文 SKIP |
| livecell-foundation `/` 的 Edit profile 表单对话框 | PASS | 写了标题的表单对话框显示「Edit profile」，`aria-labelledby` 指向标题；375 宽下面板 19 到 356px，标题不折行，页面没有横向溢出 |
| 原生单选 Select 缺省占位 | PASS | `/` 的 plan、`/events` 的 choice、`/components` 的 frozen_status 首项都是空值的「Not selected」 |
| 不写标题的表单对话框取按钮文字 | UNKNOWN | 两个示例的对话框都自带标题，没有可达页面，由 `plugins/livecell/sdui/src/actions/tests/modal.rs` 在 en 与 zh-CN 下核对，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#sdui-default-confirm-headings-browser) |

## 未运行

| 项 | 状态 | 原因 |
| --- | --- | --- |
| `cargo xtask verify-all --only readme-consumer` | UNKNOWN | 本轮 HEAD 未推送，推送后由主会话补跑，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#release-and-verify-all) |
| 不写标题的表单对话框的浏览器走查 | UNKNOWN | 示例没有可达页面，见「界面走查」与 [KNOWN-ISSUES](../KNOWN-ISSUES.md#sdui-default-confirm-headings-browser) |
| livecell-foundation 的中文走查 | SKIP | 示例只有英文 |
| `cargo xtask release --only deploy-template` | SKIP | 本批没有改 deploy、示例二进制名与 `Cargo.lock` |
| mysql 上的 resident-sql | UNKNOWN | 只由 `stat_remote.rs` 的测试地址改动触发，只跑了第一个后端，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds) |
| mysql 与 tidb 上的 plugin-stack | SKIP | 这个轮次只在 pg 上运行 |
| tidb 上的 auth-sql-pause、auth-sql-blackhole、resident-sql | SKIP | 这些轮次只在 pg 与 mysql 上运行 |
| mysql 与 tidb 上的 search-engines、upload-s3 | SKIP | 这两轮不分 SQL 后端 |
| `cargo xtask protocol-smoke`、Compose 五个拓扑、container 与 ec2-proxy smoke | UNKNOWN | 本批没有改部署资产，按本轮时间约束不运行，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#release-and-verify-all) |
| `cargo xtask fuzz replay` 与变异运行 | UNKNOWN | 本批没有新增解码入口，按本轮时间约束不运行，登记在 [长时间 fuzz](../KNOWN-ISSUES.md#long-fuzz) |
| `cargo xtask release` 的 compose、perf-smoke，完整 verify-all 与 reliability | UNKNOWN | 按本轮时间约束不运行，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#release-and-verify-all) |
| `cargo xtask upgrade-mix` | UNKNOWN | 单次运行超过 10 分钟，按本轮时间约束不运行，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#upgrade-mix-envelope-format) |
| 性能复测 | UNKNOWN | 按本轮时间约束不运行，登记在 [结构重构之后的性能](../KNOWN-ISSUES.md#perf-after-restructure) |
| Linux 上的 LEAK 复核 | UNKNOWN | 本机只有 macOS，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| AWS 参考环境 | SKIP | 本批没有改 Fabric、放置与性能路径 |

## 入库复核

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo xtask docs-check`、`cargo xtask code-shape` | PASS | 在本记录、索引、KNOWN-ISSUES 与故障矩阵写定、入库前的工作区上运行，与入库提交的树相同：docs-check 47 条规则，code-shape 5175 个代码文件。故障矩阵里本轮重跑过的 resident-sql、auth-sql-pause、auth-sql-blackhole（pg 与 mysql）、upload-s3、search-engines、fly-cluster host 与 browser-regression 的格改链到本记录；KNOWN-ISSUES 的 `first-backend-rounds` 去掉 tidb 上已补跑的三轮，`sdui-default-confirm-headings-browser` 补上不写标题的表单对话框 |
