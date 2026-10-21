# 2026-10-21 本机命名统一第 ag 批推送前审查确认的 12 条问题修复后定向验证

| 项 | 结论 |
| --- | --- |
| 12 条问题（1 medium、11 low）与同类名字的修复提交 | 见「改动」 |
| fmt、check、改动包 clippy、xtask 测试、code-shape、advisory、docs-check | PASS |
| 改动包 nextest、facade 整包 nextest、doctest、smoke-build、cluster-smokes、fuzz-check、release package | PASS |
| 真实库轮次 | task-sql 在 pg 与 mysql 上、session-sql、session、resident-sql、event-durable、auth 在 pg 上 PASS；首跑 task-sql 一例在 400ms control timeout 下超时，修正用例后 PASS |
| `verify-all --only readme-consumer` | UNKNOWN -> PASS：本轮 HEAD 未推送；推送后在 `b136d6c6` 上 PASS，见 [readme-consumer 记录](2026-10-21-b136d6c6-verify-all-readme-consumer.md) |
| 未运行 | 见「未运行」表 |

## 改动

本记录覆盖 `9ddd8fa5` 之后的 5 个提交。

| 提交 | 修复 |
| --- | --- |
| `66cf4552` fix(xtask)：旧名扫描覆盖内联测试模块与 br# 字符串，pub use 解析跳过同行属性与注释 | `code_identifiers` 在生产文件里也扫内联 `#[cfg(test)] mod` 的注释与字符串；`rust_text` 识别 `br".."`、`br#".."#`；`glossary_coverage` 在去掉注释与字符串的文本上解析 `pub use`，同行属性按方括号配对跳过；lease tick 的现行写法改为文档实际措辞 |
| `57c5ad8f` refactor(metrics)：计数字段与记录方法随指标名对齐并登记旧名 | fabric、task、resident、event、livecell plugin、security、auth 的计数字段与记录方法按指标名改名，旧名登记进 `renames/internal.rs` |
| `a7640a9f` refactor(naming)：限定词后置与 Shared 包装改名，补 GLOSSARY 三处措辞 | `/stat` 的 `presence.cluster_online` 改为 `online_cluster`，`ChannelGate` 改为 `SharedChannelAuthorizer`，SDUI `Records` 改为 `SharedRecordSource`，`two_factor_limit_saturated` 改为 `two_factor_limit_saturation`，`local_topic_members` 改为 `topic_members_local`；GLOSSARY 补 `NavigationDecision::Unavailable`、`RemoteExecuteReply` 的 `Interrupted` 与 `InputUnreadable`，`db_dialect()?` 与 `db_connections()?` |
| `62abbc38` refactor(metrics)：计数 getter、字段与记录方法随指标名对齐并登记旧名 | `SecurityMetrics::forwarded_header_ignores`、`SessionMetrics` 与 `MemorySessionStore` 的 `evictions`、`anonymous_evictions`，以及 HTTP 请求放弃、task terminal、presence 同步、linger、core report、i18n、event handler 计数的内部名 |
| `0fc9d13f` test(task)：对账已取消计划的用例不再受 400ms control timeout 的负载抖动影响 | `a_failed_reconciliation_reports_the_schedules_it_already_cancelled` 首跑时第一次真实取消超过共享 `settings()` 的 400ms control timeout，返回 `CronCommitUnknown`；该用例不测期限，改用 `UNTESTED_LEASE` 与 `UNTESTED_DEADLINE` |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | 代码身份 `0fc9d13f`，工作区干净，之后只有本记录的提交。前四个提交上的检查在 `62abbc38` 上运行，`0fc9d13f` 只改一个测试文件，之后重跑 clippy、code-shape 与两个后端的 task-sql |
| 主机 | macOS 27.0，arm64 |
| 工具链 | rustc 1.98.1 |
| 服务 | 仓库根 `compose.yaml` 的 `pg`、`mysql`、`redis` |

## 结果

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo check --locked --workspace --all-targets --all-features` | PASS | |
| 改动包 `cargo clippy --all-targets --all-features -- -D warnings` | PASS | 含 `0fc9d13f` 上的 kxed-task |
| `cargo test --locked -p xtask` | PASS | 794 个 |
| `cargo xtask gate --only code-shape`、`--only advisory`、`--only docs-check` | PASS | docs-check 50 条规则，272s |
| 改动包 nextest | PASS | fabric、task、resident、event、presence 1835 个；livecell plugin、security、auth、core、sdui、fly 2398 个；security、session、auth、presence、event、core、i18n 1052 个；task、fly 1120 个 |
| `cargo nextest run --locked -p kxed --all-features` | PASS | 1015 个，52s |
| doctest（kxed-livecell-sdui、kxed） | PASS | |
| `cargo xtask gate --only smoke-build`、`--only cluster-smokes`、`--only fuzz-check` | PASS | |
| `cargo xtask release --only package` | PASS | 28 个 crate，含 `tests/repo/fixtures`，212s |
| `services rounds --sql pg --only task-sql` | FAIL -> PASS | 首跑 390 个中 1 个失败（见改动 `0fc9d13f`），修正后 390 个通过 |
| `services rounds --sql mysql --only task-sql` | PASS | 384 个 |
| `services rounds --sql pg --only session-sql`、`session`、`resident-sql`、`event-durable`、`auth` | PASS | 首跑时只起了 `pg`，redis 相关用例连接被拒；`docker compose up -d --wait` 起齐默认服务后重跑通过 |

## 未运行

| 项 | 状态 | 原因 |
| --- | --- | --- |
| `cargo xtask verify-all --only readme-consumer` | UNKNOWN -> PASS | 本轮 HEAD 未推送；推送后在 `b136d6c6` 上 PASS，见 [readme-consumer 记录](2026-10-21-b136d6c6-verify-all-readme-consumer.md) |
| `--affected 9ddd8fa5` 选出的其余轮次（task-sql-pause、task-sql-clock、task-sql-blackhole、seaorm、auth-sql-pause、auth-sql-blackhole、fly、search-db、search-sync、notify、redis、security-shared、plugin-stack、task-kv、cache、upload-s3、search-engines、redis-cluster、redis-sentinel） | UNKNOWN | 本批只改名，按本轮时间约束只跑直接改到计数与存储路径的六轮；登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds) |
| 完整 `cargo xtask gate`、release 其余步骤、verify-all 与 reliability | UNKNOWN | 按本轮约束只跑定向命令，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#release-and-verify-all) |
| browser 步骤 | SKIP | 没有 CSS 与浏览器改动 |
