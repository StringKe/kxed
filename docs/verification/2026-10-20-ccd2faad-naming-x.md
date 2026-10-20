# 2026-10-20 本机命名统一第 x 批 ccd2faad 合入后完整 gate、release 定向步骤、真实库轮次与界面走查

| 项 | 结论 |
| --- | --- |
| gate 各步骤 | FAIL -> PASS：首跑的树（修复并入前）browser-check 与 browser-regression FAIL，修复见「修复」第一至三项，其余步骤一次 PASS，test 步点名 1 个 LEAK。修复并入并 autosquash 后在 `ccd2faad` 上重跑受修复影响的步骤 PASS，test 步点名 1 个 LEAK；两条 LEAK 各单独运行 10 次为 0，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| release `deploy-static`、`license`、`package`、`rustdoc` | PASS：四步在修复并入前的树上运行，package 与 rustdoc 在 `ccd2faad` 上重跑；`deploy-template` 为 SKIP，本批只改了 `deploy/ec2/README.md` 的链接，没有改示例二进制名 |
| 中间提交单独检出 | PASS：四个组提交各自的 docs-check 与改动包 clippy 都通过，见「结果」 |
| `--affected 9d3cfc0ba` 选出的 25 个轮次（各用第一个后端），mysql 与 tidb 上的 fly，valkey 上的 cache | PASS |
| `livecell-cluster-smoke`、fly-cluster host 与 partition | PASS |
| `cargo xtask fuzz lock`、fuzz-check、fuzz 的 `seeds` 用例、`cargo xtask fuzz replay` | PASS |
| tests/ui 快照 | PASS：`TRYBUILD=overwrite` 在 all-features 与默认 feature 下都没有改动快照，随后正常运行 PASS；`crates/macros/README.md` 的 `Result<(), ()>` 段落与 `config_section_derive.stderr` 的首行一致 |
| ego lite 走查 livecell-foundation 与 fly-tenant 中英文，1440 与 375 宽 | PASS：见「界面走查」；锁定 `FileUpload` 已有文件的行有了浏览器证据，KNOWN-ISSUES 的 `locked-file-upload-browser` 一行改为 PASS 并保留锚点，原因见 [该行](../KNOWN-ISSUES.md#locked-file-upload-browser) |
| `verify-all --only readme-consumer` | UNKNOWN -> PASS：本轮 HEAD 未推送；推送后在 `d6e09d29` 上 PASS，见 [readme-consumer 记录](2026-10-20-d6e09d29-verify-all-readme-consumer.md) |
| 未运行 | 见「未运行」表 |

## 改动

本记录覆盖 `9d3cfc0ba` 之后批 x 的全部提交。

| 组 | 提交 | 记录 |
| --- | --- | --- |
| X1-cache-lock-identity | `e8e21920` feat(cache)：锁记录与缓存值分开存放并新增 run_exclusive | 本记录 |
| X3-sdui-size-locked | `585e3ec0` fix(sdui)：Size::Xs 与 sm 同档，disabled 与 readonly 统一锁定 | 本记录；并入「修复」第一至四项 |
| X2-fly-members-ops | `739dfad9` feat(fly-accounts)：改角色与移出拆成带 ManagerGuard 的两个方法 | 本记录 |
| X4-docs-glossary | `ccd2faad` docs(glossary)：补入口条目，UNKNOWN 句只链 KNOWN-ISSUES 行锚点 | 本记录；并入「修复」第五项 |
| 文档 | `e487e4f7` docs(upgrading)：三个新小节回填引入提交 | 本记录 |

## 修复

| 问题 | 修复 | 并入 |
| --- | --- | --- |
| browser-check 首跑报 `e2e/sizes.test.mjs` 格式不合规 | `plugins/livecell/engine` 下 `vp check --fix` | `585e3ec0` |
| browser-regression 首跑 `components.test.mjs` 的 `readonly and disabled text, markdown and rich text fields share one locked look per state` 报 `frozen_body toolbar buttons are locked`：服务端给锁定的 RichText 工具栏键都写了 `disabled`，Trix 的 `refreshActionButtons` 按动作是否可用改写带 `data-trix-action` 的键（链接、缩进、撤销、重做），只读与禁用编辑器上这些键被重新启用，样式按键自身的 `[disabled]` 取禁用色，所以显示为可点 | `plugins/livecell/sdui/src/fields/rich_text/toolbar.rs` 在工具栏锁定时不写 `data-trix-action`，Trix 不再改写这些键；`rich_text/tests.rs` 的禁用与只读用例断言没有 `data-trix-action`；e2e 用例改为核对工具栏的全部键 | `585e3ec0` |
| 上一项修复后的 browser-regression 报 `sizes.test.mjs` 的 `spin width` xs 33.976051 大于 sm 33.976047：Spin 的点在旋转，`getBoundingClientRect` 量到的外接盒随角度变化 | 量尺寸前取消被量元素及其子树的动画 | `585e3ec0` |
| 走查：`examples/livecell-foundation/src/pages/sizes.rs` 头注释写「sm 不大于 md」，与用例逐档严格变大的断言不符 | 改为「xs 不大于 sm，sm、md、lg 逐档变大」 | `585e3ec0` |
| X1 notes 要求入口索引写出 `run_exclusive` 的配方与底层原语：`docs/README.md` 的「跨进程互斥」一行只写 `try_lock` | 改为命令单实例与防重复提交用 `run_exclusive`，锁跨越闭包表达不了的流程时用底层原语 `try_lock` 与 `CacheLock` | `ccd2faad` |

GLOSSARY 的 cache 锁条目已按 X1 notes 写成 `run_exclusive` 是配方、`try_lock` 与 `CacheLock` 是底层原语；全仓（不含验收记录）已没有「管理者」，统一为「管理员」；cache README、SPEC 与 SCALING 只写锁要求 `noeviction`，没有改回 `volatile-*`。

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | 代码身份 `ccd2faad`（`ccd2faad421c42ad5f196047993888d1b47b39b4`）；工作区干净，之后的 `e487e4f7` 与本记录只改文档。gate 首跑各步运行在组提交合入后、修复并入前的 `b2d9991e` 与其后的 fixup 提交上；修复第一至三项之后的树上运行 release 四步、真实库轮次、集群场景、fuzz 与走查。修复并入并 autosquash 后（autosquash 前后树相同）：在 `ccd2faad` 上重跑 gate 除 msrv、advisory、fuzz-check 外的全部步骤（这三步不受修复影响：没有改工具链、锁文件与 fuzz 入口）、release 的 package 与 rustdoc；最后逐个检出四个组提交跑 docs-check 与改动包 clippy |
| 主机 | macOS 27.0.1，arm64，OrbStack docker，ego lite |
| 工具链 | rustc 1.98.1；fuzz-check、fuzz `seeds` 与 fuzz replay 用 `nightly-2026-10-01` |
| 服务 | 仓库根 `compose.yaml` 的 `pg`、`mysql`、`redis`、`task-redis`、`task-valkey`、`rustfs`、`tidb` 与 search profile 的五个引擎，redis-cluster 与 redis-sentinel 由轮次自己起停；fly-cluster partition 用 `kxed-test-netfilter:local`；用完按服务名 `docker compose stop`，`gw-*` 容器未动 |
| 走查 | ego lite TaskSpace 161，页面 `p1` 复用，以 `finish({ keep: [] })` 结束。宽度用 `Emulation.setDeviceMetricsOverride`；语言用应用自己的 `POST /_livecell/locale` 在 `zh-CN` 与 `en` 之间切换，最后切回 `zh-CN`，没有清除 cookie；运维账户用 `localhost` 主机名登录，与 `127.0.0.1` 上的 alice 会话互不相干。fly-tenant 绑 `127.0.0.1:18080`，用 `/tmp` 下的临时 SQLite 库，`migrate up` 与 `db seed --force` 之后运行；livecell-foundation 绑 `127.0.0.1:18082` |

## 结果

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo xtask gate --only <step>`：msrv、fmt、xtask-test、code-shape、manifest-check、docs-check、advisory、fuzz-check | PASS | 修复并入前的树：xtask-test 758 个；code-shape 5137 个代码文件；docs-check 86s；advisory 9s；fuzz-check 11s |
| 同上：clippy、clippy-default、clippy-backends、test-build | PASS | 修复并入前的树：31s、25s、7s、76s；test-build 的 warning 是 macOS ld 的 `__eh_frame section too large` 链接提示，不是编译告警 |
| 同上：test | PASS | 修复并入前的树：6749 个 PASS、398 个 skipped，140s，点名 1 个 LEAK，见下一行与 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| 上一行点名的 LEAK | LEAK | `kxed-presence tests::preemption::single_connection_gate_closes_the_superseded_connection_in_the_same_process`；按约定单独 `--stress-count 10`，0 次，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| 同上：doctest、examples、guide-check | PASS | 修复并入前的树：52s、20s、271s |
| 同上：browser-check | FAIL -> PASS | 「修复」第一项，并入 `585e3ec0` |
| 同上：browser-test、browser-bundle、browser-assets-clean | PASS | browser-test 312 个，8s |
| 同上：smoke-build、cluster-smokes | PASS | 104s；default-process 4s、livecell-cluster 4s、task-cluster 26s |
| 同上：browser-regression | FAIL -> PASS | 首跑 127 个 PASS、1 个 FAIL（「修复」第二项），`MORPH_RATIO 5.66 limit 8 p99 2.50ms`；收窄用例选择器的中间尝试 128 个 PASS（`MORPH_RATIO 5.53`），这个改法只让断言通过、没有修产品，已被第二项的修复取代；第二项修复后 127 个 PASS、1 个 FAIL（「修复」第三项，`MORPH_RATIO 5.65`）；第三项之后 128 个 PASS，`MORPH_RATIO 5.70 limit 8 p99 2.30ms`，120s；第二、三项并入 `585e3ec0` |
| 在 `ccd2faad` 上 `cargo xtask gate --only` fmt、xtask-test、code-shape、manifest-check、docs-check | PASS | xtask-test 758 个；code-shape 5137 个代码文件；docs-check 88s |
| 同上：clippy、clippy-default、clippy-backends、test-build、test、doctest | PASS | 25s、14s、49s、49s；test 6749 个 PASS、398 个 skipped，95s，点名 1 个 LEAK，见下一行与 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak)；doctest 38s |
| 上一行点名的 LEAK | LEAK | `kxed::residents shutdown_budget_matrix::a_remote_dispatch_whose_cancel_is_lost_leaves_the_resident_budget`；按约定单独 `--test residents --stress-count 10`，0 次，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| 同上：examples-and-guides、browser-check、browser-test、browser-bundle、browser-assets-clean、smoke-build、cluster-smokes、browser-regression | PASS | examples 13s、guide-check 117s；browser-test 312 个；browser-assets-clean 证明入库的 `runtime.js` 与源码一致；smoke-build 60s；default-process 4s、livecell-cluster 4s、task-cluster 27s；browser-regression 128 个（含 X2 改名的 `fly-users.test.mjs`、X3 新增的 `sizes.test.mjs` 与 `components.test.mjs` 的锁定用例），`MORPH_RATIO 5.89 limit 8 p99 2.40ms`，111s |
| `cargo xtask release --only <step>`：deploy-static、license、package、rustdoc | PASS | 修复并入前的树：15s、1s、188s、387s |
| 在 `ccd2faad` 上 `cargo xtask release --only package`、`--only rustdoc` | PASS | 103s、388s；修复改了 SDUI 源码 |
| `TRYBUILD=overwrite cargo test --locked -p kxed --all-features --test macro_ui` 与不带 `--all-features` 的同一命令，随后各正常运行一次 | PASS | 快照没有差异；28 个与 27 个 |
| `cargo xtask fuzz lock`；`cargo xtask fuzz replay`；`rustup run nightly-2026-10-01 cargo test --test seeds`（`fuzz/` 下） | PASS | `fuzz/Cargo.lock` 没有差异；回放 `fuzz/regressions/` 的 16 个样本；seeds 2 个用例 |
| 单独检出 `e8e21920`：`cargo xtask docs-check`；改动包 `cargo clippy --locked -p <包> --all-targets --all-features -- -D warnings` | PASS | kxed-core、kxed、kxed-plugin-cache |
| 单独检出 `585e3ec0`：同上两项 | PASS | kxed-example-livecell-foundation、kxed-livecell、kxed-livecell-fly、kxed-livecell-sdui、xtask |
| 单独检出 `739dfad9`：同上两项 | PASS | kxed-example-fly-tenant、kxed-livecell、kxed-livecell-fly、kxed-plugin-livecell、xtask |
| 单独检出 `ccd2faad`：同上两项 | PASS | xtask |
| 单独检出 `e487e4f7`：docs-check | PASS | 只改 Markdown |
| `cargo xtask services rounds --affected 9d3cfc0ba --list` | 25 个轮次 | 全部由 `crates/core/src/audit/mod.rs` 触发 |
| `services rounds --sql pg --only <round>`：task-sql、task-sql-pause、task-sql-clock、task-sql-blackhole、resident-sql、seaorm | PASS | 90s（390 个）、56s、4s、9s、48s、16s |
| 同上：auth、auth-sql-pause、auth-sql-blackhole、fly、session-sql、search-db、search-sync | PASS | 22s、13s、11s、25s、15s、15s、31s；fly 的 `shared_database_account_service` 含 X2 的 `update_member` 与 `remove_member` 的 `LastManager`、`concurrent_changes_keep_a_manager`（两个管理员并发互相降级或移出只生效一次）、`create_tenant_with_member` 在账户已删除时回滚 |
| 同上：notify、session、redis、security-shared、plugin-stack、event-durable、redis-cluster、redis-sentinel、search-engines | PASS | 13s、9s、3s、5s、24s、29s、61s、63s、56s（278 个） |
| `--kv redis --only task-kv` | PASS | 344s，140 个 |
| `--kv redis --only cache`、`--kv valkey --only cache` | PASS | 18s、17s；含 X1 的 `scripts_run_by_sha1_and_reload_after_a_flush`、`primitives::a_lock_ignores_time_to_idle_and_invalidation`、`primitives::a_failed_release_keeps_the_result_of_run_exclusive` 与改了锁 key 的 `a_lock_admits_one_process_and_only_its_holder_releases_it` |
| `--sql mysql --only fly`、`--sql tidb --only fly` | PASS | 19s、12s；同一组共享库用例，含 `create_tenant_with_member` 对账户行的 `FOR UPDATE` 与 `guarded_change` 的锁顺序 |
| `--s3 rustfs --only upload-s3` | PASS | 12s |
| `cargo xtask livecell-cluster-smoke` | PASS | 17s |
| `cargo xtask fly-cluster host` | PASS | C3 N=1 与 N=3，14s |
| `cargo xtask fly-cluster partition`，`KXED_FLY_CLUSTER_NETFILTER_IMAGE=kxed-test-netfilter:local` | PASS | 单机 docker，367s |

除上面点名的两条外，各步骤、轮次与集群场景的输出里没有 LEAK。`MORPH_RATIO` 测的是 `/` 计数页，本批没有改它的渲染路径，读数在上限之内，只记录。

## 界面走查

| 项 | 结果 | 说明 |
| --- | --- | --- |
| 尺寸档位 | PASS | `/sizes` 在 1440 与 375 宽下取消动画后量得：Badge 与 Tag 高 18、18、22、26px，Avatar 宽 26、26、38、56px，Spin 点宽 27、27、45、55px，线型 Progress 轨道高 4、4、8、12px，环形与仪表盘 Progress、RingProgress 宽 80、80、120、160px，Descriptions 行距 8、8、16、24px，依次为 xs、sm、md、lg，xs 与 sm 同档、之后逐档变大；`Size` 只有这四档，没有 xl；两个宽度都没有横向溢出 |
| Markdown、RichText 与只读输入的锁定外观 | PASS | `/components` 上只读的 TextInput、MarkdownEditor、RichText 外框都是 `--kxed-readonly` 底 `rgb(241, 243, 245)`，只读 KeyValue 的两格输入框同色；禁用的三者都是 `--kxed-disabled` 底 `rgb(233, 236, 239)`；Markdown 两个编辑器各 10 个工具栏键、RichText 两个编辑器各 13 个键全部 disabled，颜色都是禁用色 `rgb(173, 181, 189)`，含链接、缩进与撤销重做（「修复」第二项之后） |
| JsonView 复制键 | PASS | 不悬停时可见，opacity 1，muted 文字色 |
| 锁定 `FileUpload` 已有文件的行 | PASS | 禁用的 `locked_files` 显示 contract.pdf、2.0 KB application/pdf 与「Download」链接，没有可见且可点的删除、重排或上传按钮，文件选择框 disabled；1440 与 375 宽一致 |
| 页面 id | PASS | `/components` 在 1440 与 375 宽都没有重复 id |
| 成员页角色显示名 | PASS | alice 的 `/t/acme/members` 角色列中文显示「管理员」「成员」，英文显示「Administrator」「Member」，不是 admin 与 member；改角色弹窗的下拉选项同样是显示名（值仍是 admin 与 member）；alice（你）这一行没有改角色与移出键 |
| 用户菜单头像 | PASS | 顶栏用户菜单的头像是 sm 档 Avatar，宽 26px，整块 `aria-hidden`，没有图片时显示首字母「A」；olivia 的页面同样 26px。用户菜单头里不显示角色文字，X2 notes 说明这一项不在本批范围 |
| 侧栏导航名与确认句式 | PASS | alice 的侧栏「概览」「订单」「成员」（en「Overview」「Orders」「Members」）；olivia 登录后落在 `/t/ops/orders`，侧栏「概览」「用户」，`/t/ops/users` 标题「用户」（en「Users」）；订单删除确认「删除这个订单？」，en「Delete this Order?」，英文模板与「New Order」「Order details」一样保留资源名原有的大小写；移出确认「把这个成员移出租户？」 |
| 成员页改角色与移出 | PASS | 改 dave 的角色弹窗显示「修改这个成员的角色」「请选择角色」与说明「不能高于你自己的角色」，选「管理员」后 dave 变为管理员，服务日志写出 target `kxed::livecell::admin` 的 `action="member.update"` 一条；「移出」先显示「把这个成员移出租户？」，确认后 dave 从列表消失 |
| 拒绝移出最后一个管理员 | PASS | 页面上自己那一行没有改角色与移出键，最后一个管理员只能经命令或并发改动触及：dave 移出后 `fly member remove acme alice --force` 以 1 退出，提示 `user alice is the last member of tenant acme holding admin; nothing was changed, pass --allow-no-manager to leave the tenant without a manager`；两个管理员并发互相降级或移出时的 `LastManager` 由 fly 轮次里的 `concurrent_changes_keep_a_manager` 在 pg、mysql 与 tidb 上覆盖 |
| 中英文与两个宽度 | PASS | 成员页、订单页与用户页在 `zh-CN` 与 `en` 下、1440 与 375 宽都没有横向溢出与重复 id |

## 未运行

| 项 | 状态 | 原因 |
| --- | --- | --- |
| `cargo xtask verify-all --only readme-consumer` | UNKNOWN -> PASS | 本轮 HEAD 未推送；推送后在 `d6e09d29` 上 PASS，见 [readme-consumer 记录](2026-10-20-d6e09d29-verify-all-readme-consumer.md) |
| `cargo xtask release --only deploy-template` | SKIP | 本批只改了 `deploy/ec2/README.md` 的链接，没有改示例二进制名 |
| `cargo xtask protocol-smoke` | UNKNOWN | 它连接已部署的 full-backend，由 verify-all 的部署 smoke 驱动，本轮没有部署拓扑，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#release-and-verify-all) |
| mysql 上的 task-sql、task-sql-pause、task-sql-clock、task-sql-blackhole、resident-sql、seaorm、auth、auth-sql-pause、auth-sql-blackhole、session-sql、search-db、search-sync、event-durable；tidb 上的 task-sql、seaorm、auth、session-sql、search-db、search-sync、notify、event-durable；valkey 上的 task-kv、event-durable；redis 上的 event-durable | UNKNOWN | 由核心文件触发、只跑了第一个后端；本批改了 Fly 账户 SQL（已在 mysql 与 tidb 补跑 fly）与 Cache 的 Redis 锁和脚本（已在 valkey 补跑 cache），没有改 Task、Resident、auth、session、search 与 Event 的存储，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds) |
| mysql 上的 session | SKIP | 这个轮次只在 pg 上运行 |
| tidb 上的 task-sql-pause、task-sql-clock、task-sql-blackhole、resident-sql、auth-sql-pause、auth-sql-blackhole | SKIP | 这些轮次只在 pg 与 mysql 上运行 |
| `cargo xtask db-outage` | UNKNOWN | 本批没有运行，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#release-and-verify-all) |
| `cargo xtask release` 的 compose、perf-smoke，部署与 container smoke，完整 verify-all 与 reliability | UNKNOWN | 按本轮时间约束不运行，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#release-and-verify-all) |
| `cargo xtask upgrade-mix` | UNKNOWN | 单次运行超过 10 分钟，按本轮时间约束不运行，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#upgrade-mix-envelope-format) |
| 性能复测 | UNKNOWN | 按本轮时间约束不运行，登记在 [结构重构之后的性能](../KNOWN-ISSUES.md#perf-after-restructure) |
| fuzz 变异运行 | UNKNOWN | 只运行了 fuzz-check、seeds 与回放，登记在 [长时间 fuzz](../KNOWN-ISSUES.md#long-fuzz) |
| Linux 上的 LEAK 复核 | UNKNOWN | 本机只有 macOS，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |

## 入库复核

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo xtask docs-check`、`cargo xtask code-shape` | PASS | 在本记录、索引、KNOWN-ISSUES 与故障矩阵的改链写定、入库前的工作区上运行，与入库提交的树相同：code-shape 5137 个代码文件；故障矩阵里由本批 test 步、轮次、集群场景与 browser-regression 重跑过的 34 个格子改链到本记录 |
