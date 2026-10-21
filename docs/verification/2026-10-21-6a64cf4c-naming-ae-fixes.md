# 2026-10-21 本机命名统一第 ae 批推送前审查确认的 4 条 medium 修复后定向验证

| 项 | 结论 |
| --- | --- |
| 4 条问题的修复提交 | 见「改动」，每条一个提交 |
| fmt、受影响包 clippy、xtask 测试、code-shape、docs-check | PASS |
| 受影响包的定向测试 | PASS |
| mysql 上的 search-sync、search-db 与 seaorm | PASS |
| `--affected 95eca5a0` 选出的 12 个轮次（pg） | PASS：首跑 search-engines 时本机没起 `search` profile，引擎用例连接失败，起服务后复跑通过 |
| `verify-all --only readme-consumer` | UNKNOWN -> PASS：本轮 HEAD 未推送；推送后在 `981ecfaa` 上 PASS，见 [readme-consumer 记录](2026-10-21-981ecfaa-verify-all-readme-consumer.md) |
| 未运行 | 见「未运行」表 |

## 改动

本记录覆盖 `95eca5a0` 之后的 4 个提交。

| 问题 | 提交 | 修复 |
| --- | --- | --- |
| CHANGELOG 写 search 的 claim 索引删掉后下次启动重建，MySQL 与 TiDB 上不成立 | `3bc19707` fix(search)：MySQL 与 TiDB 启动时补建已有表上缺失的 outbox 索引 | `sync/schema.rs` 的 `create` 在 MySQL 族上按 `information_schema.statistics` 逐个查 outbox 与 dead letter 的索引，缺的执行 `CREATE INDEX`；并发补建时后到者报错，再查一次存在即成功，与 `add_previous_column` 同一写法。新增 `a_dropped_claim_index_is_rebuilt`，各后端删掉 `kxed_search_outbox_claim` 后迁移把它建回；CHANGELOG 补一句 MySQL 与 TiDB 同样补建。notify 的表由只跑一次的迁移建立，CHANGELOG 已写手动 `CREATE INDEX`，口径不变 |
| docs-check 的 `with_code(path::CONST)` 解析不到常量 | `be650d74` fix(xtask)：错误码检查解析 with_code 的带路径常量实参 | `with_code` 分支先取到第一个非标识符、非 `:` 字符为止的实参，再按 `::` 取最后一段交给 `constant_name`；新增 `a_path_qualified_constant_is_resolved`，`with_code(super::admin::TENANT_GONE_CODE)` 收集到常量的值 |
| http-client README、CHANGELOG 写 8 位十六进制串都按令牌处理，与 `path_template` 不符 | `136376ed` docs(http-client)：路径脱敏说明改为与十六进制段的实际判定一致 | README、CHANGELOG 与 SECURITY.md 改为只有字母与数字多次交错的十六进制串按令牌处理，全字母（如 `deadbeef`）、全数字（如 `20251021`）与字母数字只切换一次的十六进制串原样保留；判定不变 |
| `exec_with_returning` 不经 `statement`，MySql 后端在 `support_returning` 为真时发出丢掉租户条件的 ON DUPLICATE KEY UPDATE | `6a64cf4c` fix(seaorm)：exec_with_returning 在 MySql 后端同样使用带租户条件的 upsert | `Conflict::keyed` 改为只按 `DbBackend` 选写法，MySql 上总是用逐列 `CASE` 的 `keyed`；`TenantInsert` 与 `TenantInsertMany` 的四个执行方法都先经 `statement(backend)` 再执行。新增 `tenant/insert_tests.rs` 的 `mysql_upserts_keep_the_tenant_condition`，单行与批量 upsert 在 MySql 后端生成的语句都含 `ON DUPLICATE KEY UPDATE` 与 `CASE` |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | 代码身份 `6a64cf4c`（`6a64cf4c45a962edc6f822465869a825ba65e499`），工作区干净，之后只有本记录的提交。clippy、mysql 上的三个轮次与 SQLite 定向测试在 rustfmt 并入各提交之前的树上运行，两者只差格式；xtask 测试、code-shape、seaorm tenant 单测、fmt 与 pg 上的受影响轮次在 `6a64cf4c` 上运行 |
| 主机 | macOS 27.0，arm64，OrbStack docker |
| 工具链 | rustc 1.98.1 |
| 服务 | 仓库根 `compose.yaml` 的 `mysql`、`pg`、`redis` 与 `search` profile，用完按服务名 `docker compose stop`，`gw-*` 容器未动 |

## 结果

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo fmt --all -- --check` | PASS | 首跑报本轮 4 个文件的格式差异，格式化后并入对应提交再跑通过 |
| `cargo clippy --locked -p kxed-plugin-seaorm -p kxed-plugin-search -p xtask --all-targets --all-features -- -D warnings` | PASS | |
| `cargo test --locked -p xtask` | PASS | 773 个，含 `a_path_qualified_constant_is_resolved` |
| `cargo xtask code-shape` | PASS | 5174 个代码文件 |
| `cargo xtask docs-check` | PASS | 47 条规则，162s；首跑把 README 与 SECURITY.md 里的十六进制示例认作提交哈希，删掉这两个示例后通过 |
| `cargo test --locked -p kxed-plugin-seaorm --all-features --lib --test tenant` | PASS | lib 89 个、tenant 24 个，含 `mysql_upserts_keep_the_tenant_condition` |
| `cargo test --locked -p kxed-plugin-search --test integration sync::` | PASS | 91 个，SQLite 上含 `a_dropped_claim_index_is_rebuilt` |
| `services rounds --sql mysql --only search-sync` | PASS | 60s，含 `a_dropped_claim_index_is_rebuilt`：已有表上删掉的 claim 索引由迁移建回 |
| `services rounds --sql mysql --only search-db` | PASS | 91s |
| `services rounds --sql mysql --only seaorm` | PASS | 20s |
| `cargo xtask services rounds --affected 95eca5a08 --list` | 12 个轮次 | 由 `plugins/seaorm/src/tenant/conflict.rs` 与 `plugins/search/src/sync/schema.rs` 的改动触发 |
| `services rounds --affected 95eca5a08`：resident-sql、seaorm、auth、auth-sql-pause、auth-sql-blackhole、fly、session-sql、search-db、search-sync、notify、plugin-stack（pg） | PASS | 75s、29s、29s、14s、13s、38s、25s、18s、33s、19s、30s |
| `services rounds --only search-engines`（pg） | PASS | 45s，279 个；在 `--affected` 首跑里因本机没起 `search` profile 失败，`docker compose --profile search up -d --wait` 后在同一代码上复跑通过，没有改代码 |

## 未运行

| 项 | 状态 | 原因 |
| --- | --- | --- |
| `cargo xtask verify-all --only readme-consumer` | UNKNOWN -> PASS | 本轮 HEAD 未推送；推送后在 `981ecfaa` 上 PASS，见 [readme-consumer 记录](2026-10-21-981ecfaa-verify-all-readme-consumer.md) |
| 完整 `cargo xtask gate`、release、verify-all 与 reliability | UNKNOWN | 按本轮约束只跑定向命令，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#release-and-verify-all) |
| tidb 上的 search-sync、search-db 与 seaorm | UNKNOWN | 本轮只按约束跑 mysql；TiDB 走同一条 MySQL 族路径，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds) |
| 受影响轮次的 mysql、tidb 后端（search-sync、search-db 与 seaorm 之外） | UNKNOWN | 只跑了第一个后端，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds) |
| ego lite 界面走查 | SKIP | 本轮没有界面改动 |

## 入库复核

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo xtask docs-check` | PASS | 在本记录、索引与故障矩阵写定、入库前的工作区上运行，47 条规则，150s。故障矩阵里 resident-sql、auth-sql-pause 与 auth-sql-blackhole、Auth 账户表的 PostgreSQL 格与 search-engines 一格改链到本记录 |
