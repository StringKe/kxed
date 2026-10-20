# 2026-10-21 本机命名统一第 ac 批推送前审查确认的 10 条问题修复后定向验证

| 项 | 结论 |
| --- | --- |
| 10 条问题的修复提交 | 见「改动」，每类问题一个提交 |
| fmt、全量 `cargo check`、受影响包 clippy、xtask 测试、code-shape、docs-check | PASS |
| 受影响包的定向测试 | PASS，见「结果」 |
| `browser-regression` | PASS |
| `--sql pg --only seaorm`、`--sql mysql --only seaorm` | PASS：tenant 合同含新增的两个冲突场景 |
| `--affected 274fd283` 选出的 12 个轮次与 mysql 上的 fly | PASS：auth 首跑时本机没起 compose 的 `redis`，用例连接被拒，起服务后在同一代码上复跑通过；其余一次通过 |
| `verify-all --only readme-consumer` | UNKNOWN -> PASS：本轮 HEAD 未推送；推送后在 `2b4df4d9` 上 PASS，见 [readme-consumer 记录](2026-10-21-2b4df4d9-verify-all-readme-consumer.md) |
| 未运行 | 见「未运行」表 |

## 改动

本记录覆盖 `bba3d39a` 之后的 10 个修复提交。

| 问题 | 提交 | 修复 |
| --- | --- | --- |
| 冲突处理跳过写入时 `TenantInsert::exec` 回 500 `database_failed`（`Indeterminate`） | `420f5216` fix(seaorm)：租户插入冲突跳过写入时 exec 回 409 database_unique_violation | `exec` 与 `exec_with_returning` 把 `RecordNotInserted` 与 RETURNING 0 行映射为 409 `database_unique_violation`（`Settled`，未执行）；MySQL 按主键回读到别的租户的行时同样 409；新增 `tests/tenant/conflicts.rs` 两个场景，README、UPGRADING `seaorm-tenant-write-builders` 与 CHANGELOG 同步 |
| AUTH.md 说非 ASCII 登录页可用，Fly 的非 ASCII 账户 base 却 404 | `b971e8fc` fix(fly-accounts)：账户 base 与 home 只收 ASCII，非 ASCII 时构造报错 | `FlyAccounts::new` 拒绝非 ASCII 的 base 与 home 并说明原因；AUTH、FLY 与 CHANGELOG 限定范围；新增 `account_paths_accept_only_ascii` |
| `LOGIN_PATH` 没编码 `\`、`|`、`^`、`[`、`]` | `43b62680` fix(auth)：登录页地址补编码反斜杠等 RFC 3986 path 不能直写的字符 | 编码集补齐到注释所述，单测加反斜杠等字符的断言，CHANGELOG 同步。签名 URL 的 `PATH` 集按 WHATWG path 编码集定义，与注释一致，不改 |
| CHANGELOG 与 UPGRADING `config-error-settled` 写 webhook 退出码 78 不变 | `d72356b8` docs(upgrading)：写明 webhook 配置错误在命令进程里的退出码改为 78 | UPGRADING 单列 webhook 一行：退出码由 1 改为 78；CHANGELOG 同步 |
| 数据库教程说 `soft_delete` 只填 `deleted_*` | `35966e64` docs(guide)：数据库教程写明 soft_delete 同时更新 updated_* | 中英文教程改为与实现和 seaorm README 一致 |
| tests/deploy/README.md 的 split public 描述只写空 seeds | `df72ea9d` docs(deploy)：split public 冒烟写明改用进程内后端，只验证代理与端口 | 补三个后端改 `memory` 与 `fabric.allow_process_local`，写明只验证代理与端口 |
| 按下位移过渡把 SegmentedControl 未选项的 mid ease-in-out 改成 fast ease-out | `5b4698bb` fix(sdui)：分段选项保留 mid ease-in-out 过渡，按下位移过渡不再覆盖它 | 分段项移出 `buttons.css` 的过渡组，`segmented.css` 的 transition 末尾追加 transform；SDUI「交互状态」同步 |
| 快照耗时改按纳秒后没有测试证明单位与导出秒数 | `f2d7986f` test(livecell)：证明上传耗时快照按纳秒累计并按秒导出 | handler 停留 20ms，断言 `upload_handler_nanos_total` 不低于它，渲染的秒数与纳秒换算相差不超过 1e-6 |
| 「请求无效」标题改用 `fly-invalid-request-title` 没有测试 | `1185f547` test(fly)：证明请求无效结果页的标题是短状态名 | 资源页终局 `Invalid` 的结果页在 en 与 zh-CN 下渲染，断言标题与说明；KNOWN-ISSUES 对应行改写测试来源 |
| `member_role`、参考实现 `user_id` 与示例 `scope` 不核对 guard | `5e80ac40` fix(fly-accounts)：member_role 与参考实现按 viewer 取账户 id 时核对 guard | `FlyAccounts::account_of` 统一核对 guard，`member_role` 与 `actor_of` 共用；新增 `SeaOrmAccountService::with_guard`，`FlyAccountPlugin::seaorm` 自动设好；fly-tenant 的 `scope` 先取 `member_role` 再解析 id，单测显式写 guard 并补别的 guard 的断言；FLY、CHANGELOG 与 UPGRADING `fly-accounts-entry` 同步 |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | 代码身份 `5e80ac40`（`5e80ac407a42d11ae7bc0f80b8f43688070291c0`），工作区干净，之后只有本记录的提交。两轮 seaorm 在 `420f5216` 的树上运行，之后的提交没有改 `plugins/seaorm`；browser-regression 在 `5b4698bb` 的改动之后、提交之前的树上运行，之后的提交没有改 CSS 与浏览器 runtime；其余命令在 `5e80ac40` 上运行 |
| 主机 | macOS 27.0，arm64，OrbStack docker |
| 工具链 | rustc 1.98.1 |
| 服务 | 仓库根 `compose.yaml` 的 `pg`、`mysql`、`redis` 与 storage profile 的 `rustfs`，用完按服务名 `docker compose stop`，`gw-*` 容器未动 |

## 结果

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo fmt --all -- --check` | PASS | |
| `cargo check --locked --workspace --all-targets --all-features` | PASS | |
| `cargo clippy --locked -p kxed-plugin-seaorm -p kxed-plugin-auth -p kxed-plugin-livecell -p kxed-livecell-fly -p kxed-example-fly-tenant --all-targets --all-features -- -D warnings` | PASS | |
| `cargo test --locked -p xtask` | PASS | 770 个 |
| `cargo xtask code-shape` | PASS | 5160 个代码文件 |
| `cargo xtask docs-check` | PASS | 47 条规则，98s |
| `cargo test --locked -p kxed-plugin-seaorm --features sqlite --test tenant` | PASS | 24 个，含 `skipped_inserts_are_settled_conflicts` 与 `cross_tenant_upserts_are_settled_conflicts` |
| `cargo test --locked -p kxed-plugin-auth --all-features --lib login_page` | PASS | 19 个 |
| `cargo test --locked -p kxed-plugin-livecell --all-features` | PASS | lib 340 个与集成测试，含 `account_paths_accept_only_ascii`、`upload_handler_time_is_counted_in_nanos_and_exported_in_seconds` 与 seaorm 入口的 guard 断言 |
| `cargo test --locked -p kxed-livecell-fly --all-features` | PASS | 210 个，2 个 ignored；含 `an_invalid_request_titles_the_result_with_a_short_status` |
| `cargo test --locked -p kxed-example-fly-tenant` | PASS | 12 个与 commands 14 个 |
| `cargo test --locked -p kxed-plugin-object-store --all-features` | PASS | 79 个，5 个 ignored；含 `tests/integration/local_dir.rs` |
| `vp check`（`plugins/livecell/engine`） | PASS | |
| `cargo xtask gate --only browser-regression` | PASS | 170s |
| `services rounds --sql pg --only seaorm` | PASS | 15.5s；`shared_database_tenant_contract` 含两个冲突场景，PG 上 `exec` 回 409 |
| `services rounds --sql mysql --only seaorm` | PASS | 15.5s；MySQL 上 do nothing 的 `exec` 察觉不到冲突，按主键回读到别的租户的行时 409 |
| `cargo xtask services rounds --affected 274fd283 --list` | 12 个轮次 | 由 seaorm 租户 builder、auth 登录页、Fly 测试与 Fly 入口的改动触发 |
| `services rounds --affected 274fd283`：resident-sql、seaorm、auth-sql-pause、auth-sql-blackhole、fly、session-sql、search-db、search-sync、notify、plugin-stack（pg）与 upload-s3（rustfs） | PASS | 43s、14s、13s、14s、24s、17s、16s、31s、15s、24s、18s |
| 同上：auth（pg） | PASS | 首跑 `shared_redis_account_login_counts_the_source_in_redis` 连 `127.0.0.1:25379` 被拒，本机只起了 `pg` 与 `mysql`；`docker compose up -d --wait redis` 后 `--sql pg --only auth` 复跑通过，7s，代码身份同为 `5e80ac40`，没有改代码 |
| `services rounds --sql mysql --only fly` | PASS | 19s；参考实现 `with_guard` 的改动在 MySQL 上的 Fly 合同 |

## 未运行

| 项 | 状态 | 原因 |
| --- | --- | --- |
| `cargo xtask verify-all --only readme-consumer` | UNKNOWN -> PASS | 本轮 HEAD 未推送；推送后在 `2b4df4d9` 上 PASS，见 [readme-consumer 记录](2026-10-21-2b4df4d9-verify-all-readme-consumer.md) |
| 完整 `cargo xtask gate`、release、verify-all 与 reliability | UNKNOWN | 按本轮约束只跑定向命令，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#release-and-verify-all) |
| tidb 上的 seaorm 与 fly | UNKNOWN | 本轮只跑 pg 与 mysql，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds) |
| 受影响轮次的 mysql、tidb 后端（fly 与 seaorm 之外） | UNKNOWN | 只跑了第一个后端，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds) |
| ego lite 界面走查 | SKIP | 本轮的界面改动只有分段项过渡时长，由 browser-regression 覆盖 |

## 入库复核

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo xtask docs-check` | PASS | 在本记录、索引、故障矩阵与 KNOWN-ISSUES 写定、入库前的工作区上运行，47 条规则，99s。故障矩阵里 resident-sql、auth-sql-pause 与 auth-sql-blackhole 的 PostgreSQL 格、`upload-s3` 一行三格与 browser-regression 一格改链到本记录；KNOWN-ISSUES 的 `fly-invalid-result-page-browser` 一行改写测试来源 |
