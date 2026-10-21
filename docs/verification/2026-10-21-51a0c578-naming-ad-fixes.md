# 2026-10-21 本机命名统一第 ad 批推送前审查确认的 11 条问题修复后定向验证

| 项 | 结论 |
| --- | --- |
| 11 条问题的修复提交 | 见「改动」，每类问题一个提交，另有一个 UPGRADING 回填提交 |
| fmt、全量 `cargo check`、受影响包 clippy、xtask 测试、code-shape、docs-check | PASS |
| 受影响包的定向测试 | PASS：点名 3 个 LEAK，单独 `--stress-count 10` 为 0 次，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| `vp check`、`vp test`、`vp run bundle` 与 `browser-regression` | PASS |
| pg、mysql、tidb 上的 seaorm | PASS：首跑 mysql 时本机没起 compose 的 `pg` 与 `mysql`，用例连接失败，起服务后复跑通过；最终 mysql 与 tidb 在 `51a0c578` 上再跑一次 PASS |
| `--affected 2f3d799f` 选出的 12 个轮次（含 pg 上的 fly） | PASS |
| `verify-all --only readme-consumer` | UNKNOWN -> PASS：本轮 HEAD 未推送；推送后在 `a492ff4a` 上 PASS，见 [readme-consumer 记录](2026-10-21-a492ff4a-verify-all-readme-consumer.md) |
| 未运行 | 见「未运行」表 |

## 改动

本记录覆盖 `42a9aa0c` 之后的 9 个提交。

| 问题 | 提交 | 修复 |
| --- | --- | --- |
| 匿名自助注册把访客加进 acme，等于公开 acme 的订单 | `9102c62c` fix(fly-tenant)：自助注册只开户不加入租户，补经真实路由的匿名与登录用例 | `register` 只调 `create_user`，删掉租户与角色常量；新账户登录后没有租户，由租户管理员经 invite 加入；`src/orders/tests/signup.rs` 断言注册后的账户在 acme 没有角色，列表、详情与汇总都是无权；FLY-GUIDE、FLY、SPEC 与示例 README 同步 |
| signup 先开户再加成员，失败时留下孤儿账户 | `9102c62c`（同上） | 注册只剩开户一步写入，没有第二步可失败，孤儿账户的路径随之消失；示例 README 写明 |
| 示例 README 仍写新增路由都要求登录，没提 `/api/signup` 与 `signup.rs` | `9102c62c`（同上） | README 补 `POST /api/signup` 一段：匿名路由、写在 `config/auth.toml`、只开户、按 `ClientIp` 限流与各结局；关键代码一节写明 `auth.toml` 只放行 `/api/signup` |
| signup 与 invite 的用例只调 handler 主体 | `9102c62c`（同上） | `main` 拆出 `build_app(loader)`，`src/tests.rs` 用 `TestApp` 启动完整应用：匿名 POST `/api/signup` 得 201 与账户 id，匿名 POST `/api/t/acme/invite` 得认证中间件的 401 `unauthorized` |
| `NUMBER` 收到文本参数时只写占位，不计入 `format_error_total` | `1bd0065f` fix(i18n)：NUMBER 收到文本参数时计入格式化出错，内置文案数字参数按数字传 | 目录注册包装过的 `NUMBER`，内建返回 `FluentValue::Error` 时按线程记一次，`Catalog::format` 据此计入格式化出错并写 warn；`badge.rs` 的计数能按数字原样还原时按 `MessageArg::Number` 传，`99+` 这类文本照旧；`check.rs` 的长度、数值与 size 参数及 `pin_input` 的 size 改为 `MessageArg::Number`，渲染文本不变；新增 `number_with_a_text_argument_renders_a_placeholder_and_is_counted`；catalog README、SPEC 与 CHANGELOG 写明 `NUMBER` 只接受数字参数 |
| 指标改名为 miss 后，供值的 `Catalog` 方法仍叫 missing | `e0f43e89` refactor(i18n)：Catalog::missing_total 改名 miss_total，与指标同一个结局词 | 方法改名并同步两处宿主 metrics、各测试、两份 README 与 rustdoc；`renames/metrics.rs` 登记，UPGRADING `miss-metric-names` 表加一行，CHANGELOG 同步；`51a0c578` docs(upgrading) 回填这一行的引入提交 |
| MySQL 上 `exec_with_returning` 的拒绝提示建议改调同样分不清冲突的 `exec_without_returning` | `c66ac638` fix(seaorm)：MySQL 冲突回读拒绝提示改为先 find_by_id 或直接插入匹配 409 | 提示改为先用 `find_by_id` 判断主键是否已存在，或去掉冲突处理直接插入并匹配 409；全仓没有别的同类提示 |
| MySQL 分支的用例证明不了「不发出语句」 | `06126f0a` test(seaorm)：MySQL 上用新行与新值证明 exec_with_returning 被拒时不发出语句 | `conflicts.rs` 在 MySQL 上用新 id 6 与 7 带 `on_conflict_do_nothing` 调单行与批量 `exec_with_returning`，被拒后库里没有这两行；`writes.rs` 的 `update_many` 赋不同的值 `returned` 调 `exec_with_returning`，被拒后行仍是 `bulk` |
| 教程把 `insertOrIgnore` 对应到 `on_conflict_do_nothing`，没写只忽略主键冲突 | `fc6c2fdf` docs(guide)：insertOrIgnore 对照行注明只忽略主键冲突并链到冲突结局 | 中英文 16-database.md 对照行注明只忽略主键冲突，PostgreSQL 与 SQLite 上其他唯一键冲突是 409，链到 seaorm README 的冲突结局一节 |
| Fly 表格行「更多」的 `.size(Size::Sm)` 让菜单项变成 sm 档，与页头「更多」不一致 | `68e8dfa7` fix(fly)：表格行「更多」菜单不设 size，菜单项与页头「更多」同档 | 行内菜单不设 size，触发按钮由 `tables.css` 的行内样式压到 compact 档；`rows_with_more_than_three_operations_fold_the_rest_into_a_menu` 断言菜单面板不带 `data-kxed-size`。全仓 `Menu::size` 调用点只剩 livecell-foundation 的尺寸演示页与 SDUI 测试，`ActionGroup` 带 size 的调用点为 0 |
| tree-leaving.ts 复制了 leaving.ts 的离场逻辑，离场中再次 morph 会截断动画 | `69a5256f` fix(livecell)：Tree 子层离场复用通知离场逻辑，离场中再次 morph 续播动画 | `leaving.ts` 导出 `startLeaving`、`leavingProgress` 与 `resumeLeaving`，通知与 Tree 共用；`holdCollapsedGroups` 同时收集正在离场的子层，morph 后放回并续上进度；`tree-leaving.test.mjs` 新增「离场中再次 morph」用例；`runtime.js` 与 source map 重新打包 |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | 代码身份 `51a0c578`（`51a0c578df3d88e5a984cd58e177da4c7505001e`），工作区干净，之后只有本记录的提交。首轮 pg、mysql、tidb 的 seaorm 在 `06126f0a` 上运行，之后的提交没有改 `plugins/seaorm`；`vp check`、`vp test` 与 `vp run bundle` 在 `69a5256f` 的改动提交之前的树上运行，之后把 Fly 用例并入 `68e8dfa7` 的 rebase 没有改 `plugins/livecell/engine`；其余命令在 `51a0c578` 上运行 |
| 主机 | macOS 27.0，arm64，OrbStack docker |
| 工具链 | rustc 1.98.1 |
| 服务 | 仓库根 `compose.yaml` 的 `pg`、`mysql`、`redis`，tidb profile 的 `tidb` 与 storage profile 的 `rustfs`，用完按服务名 `docker compose stop`，`gw-*` 容器未动 |

## 结果

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo fmt --all -- --check` | PASS | |
| `cargo check --locked --workspace --all-targets --all-features` | PASS | |
| `cargo clippy --locked -p kxed-i18n -p kxed-plugin-i18n -p kxed-livecell -p kxed-livecell-sdui -p kxed-livecell-fly -p kxed-plugin-livecell -p kxed-plugin-seaorm -p kxed-example-fly-tenant -p xtask --all-targets --all-features -- -D warnings` | PASS | |
| `cargo test --locked -p xtask` | PASS | 770 个 |
| `cargo xtask code-shape` | PASS | 5168 个代码文件 |
| `cargo xtask docs-check` | PASS | 47 条规则，103s |
| `cargo nextest run --locked` 上面 clippy 列出的 8 个非 xtask 包 `--all-features --no-fail-fast` | PASS | 2251 个，27 个 skipped；含 `number_with_a_text_argument_renders_a_placeholder_and_is_counted`、`a_signed_up_account_reads_no_orders_of_an_existing_tenant`、`signup_is_anonymous_and_invite_requires_sign_in` 与 seaorm 的 `tenant` 合同；点名 3 个 LEAK，见下一行与 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| 上一行点名的 LEAK | LEAK | `kxed-example-fly-tenant` 的 `config::tests::a_short_seed_password_fails_closed_without_echoing_it`、`invite::tests::a_tenant_admin_invites_and_everyone_else_is_refused` 与 `commands` 的 `a_command_process_does_not_migrate_until_asked`；三个一起 `--stress-count 10` 为 0 次，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| `cargo test --locked -p kxed-example-fly-tenant` | PASS | 16 个与 commands 14 个 |
| `cargo test --locked -p kxed-plugin-object-store --all-features` | PASS | 79 个，5 个 ignored；含 `tests/integration/local_dir.rs`，为故障矩阵 `upload-s3` 一行的进程内替身与本机目录两格复跑 |
| `vp check`（`plugins/livecell/engine`） | PASS | 168 个文件 |
| `vp test`（`plugins/livecell/engine`） | PASS | 58 个文件 317 个，含 `another morph while leaving puts the group back and resumes its animation` |
| `vp run bundle`（`plugins/livecell/engine`） | PASS | 只产出 `runtime.js` 与 source map，随 `69a5256f` 提交 |
| `cargo xtask gate --only browser-regression` | PASS | 147 个，166s |
| `services rounds --sql pg --only seaorm`（`06126f0a`） | PASS | 12s |
| `services rounds --sql mysql --only seaorm`（`06126f0a`） | PASS | 首跑 18 个后端用例 `PoolTimedOut`，本机没起 compose 的 `pg` 与 `mysql`；`docker compose up -d --wait` 后在同一代码上复跑通过，6s，没有改代码 |
| `services rounds --sql tidb --only seaorm`（`06126f0a`） | PASS | 8s |
| `services rounds --sql mysql --only seaorm`（`51a0c578`） | PASS | 9s；MySQL 上新 id 与新值被拒后库里状态不变 |
| `services rounds --sql tidb --only seaorm`（`51a0c578`） | PASS | 9s |
| `cargo xtask services rounds --affected 2f3d799f --list` | 12 个轮次 | 由 seaorm 租户插入提示与 Livecell i18n 测试的改动触发 |
| `services rounds --affected 2f3d799f`：resident-sql、seaorm、auth、auth-sql-pause、auth-sql-blackhole、fly、session-sql、search-db、search-sync、notify、plugin-stack（pg）与 upload-s3（rustfs） | PASS | 38s、3s、20s、13s、14s、24s、16s、12s、31s、13s、20s、15s；fly 含 fly-tenant 的自助注册改动 |

## 未运行

| 项 | 状态 | 原因 |
| --- | --- | --- |
| `cargo xtask verify-all --only readme-consumer` | UNKNOWN -> PASS | 本轮 HEAD 未推送；推送后在 `a492ff4a` 上 PASS，见 [readme-consumer 记录](2026-10-21-a492ff4a-verify-all-readme-consumer.md) |
| 完整 `cargo xtask gate`、release、verify-all 与 reliability | UNKNOWN | 按本轮约束只跑定向命令，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#release-and-verify-all) |
| mysql 与 tidb 上的 fly | UNKNOWN | 本轮只按约束跑 pg 上的 fly，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds) |
| 受影响轮次的 mysql、tidb 后端（seaorm 之外） | UNKNOWN | 只跑了第一个后端，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds) |
| ego lite 界面走查 | SKIP | 界面改动是 Fly 行内菜单的档位与 Tree 离场续播：前者由 Fly 用例断言面板不带尺寸，后者由 `vp test` 覆盖，browser-regression 跑过 fly-tenant 与 livecell-foundation |

## 入库复核

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo xtask docs-check` | PASS | 在本记录、索引与故障矩阵写定、入库前的工作区上运行，47 条规则，99s。故障矩阵里 resident-sql、auth-sql-pause 与 auth-sql-blackhole、Auth 账户表的 PostgreSQL 格，`upload-s3` 一行三格与 browser-regression 一格改链到本记录 |
