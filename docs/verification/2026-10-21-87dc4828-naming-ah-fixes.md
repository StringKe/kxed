# 2026-10-21 本机命名统一第 ah 批推送前审查确认的 6 条问题修复后定向验证

| 项 | 结论 |
| --- | --- |
| 6 条 low 问题与同类名字的修复提交 | 见「改动」 |
| fmt、check、改动包 clippy、xtask 测试、code-shape、advisory、docs-check | PASS |
| 改动包 nextest | PASS |
| 真实库轮次 | auth 在 pg 上 PASS |
| `verify-all --only readme-consumer` | PASS，在 `87dc4828` 上，见 [readme-consumer 记录](2026-10-21-87dc4828-verify-all-readme-consumer.md) |
| 未运行 | 见「未运行」表 |

## 改动

本记录覆盖 `41a77c93` 之后的 3 个提交。

| 提交 | 修复 |
| --- | --- |
| `28db219d` docs(seaorm)：冲突回读补 .one，排障行 mariadb 括号只修饰冲突处理调用 | seaorm README 与 UPGRADING 的事务内回读写成 `find_by_id(&ctx, id)?.one(&txn).await?`；排障行中英文写明打开 `mariadb-use-returning` 的连接只拒绝带冲突处理的 `exec_with_returning` |
| `220c7227` refactor(metrics)：计数 getter 检查扩到全部固有 impl，补改两处漏网名 | code-shape 的计数 getter 检查不再只看 `impl <X>Metrics`；`UnavailableCause::count` 改为 `unavailable_total`，`PresenceTable::admission_rejects` 改为 `admission_reject_total`，旧名登记进改名表；`AccountService::set_guard` 与 `clear_guard` 的 rustdoc 改为经 `account_id_of` 取账户 id |
| `87dc4828` fix(docs-check)：引入提交只认改代码的加行提交，改名小节接上旧标题 | UPGRADING 引入提交检查只把同时改了 `docs/` 与 `CHANGELOG.md` 之外文件的加行提交计入，标题改名的小节按相邻小节接上旧标题，配不上时报错；撤掉纯文档提交 `d72356b8` |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | 代码身份 `87dc4828`，工作区干净，之后只有本记录的提交 |
| 主机 | macOS 27.0，arm64 |
| 工具链 | rustc 1.98.1 |
| 服务 | 仓库根 `compose.yaml` 的 `pg`、`mysql`、`redis` |

## 结果

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo check --locked --workspace --all-targets --all-features` | PASS | |
| 改动包 `cargo clippy --locked --all-targets --all-features -- -D warnings` | PASS | kxed-plugin-auth、kxed-fabric、kxed-livecell-fly、xtask、kxed-bench |
| `cargo test --locked -p xtask` | PASS | 811 个 |
| `cargo nextest run --locked --all-features -p kxed-plugin-auth -p kxed-fabric -p kxed-livecell-fly` | PASS | 863 个通过，16 个 skipped |
| `cargo xtask gate --only code-shape`、`--only advisory`、`--only docs-check` | PASS | docs-check 在 `220c7227` 单独检出时也 PASS |
| `services rounds --sql pg --only auth` | PASS | 12 个 |

## 未运行

| 项 | 状态 | 原因 |
| --- | --- | --- |
| 完整 `cargo xtask gate`、release、verify-all 与 reliability | UNKNOWN | 本批只改名与文档，按本轮约束只跑定向命令，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#release-and-verify-all) |
| `services rounds --affected 41a77c93 --list` 选出的 `auth`（pg） | PASS | 见上表，12 个用例 |
| `auth-sql-pause`（pg） | UNKNOWN | 触发路径 `plugins/auth/`，本批只改名与测试调用，按定向验证约束不运行，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds) |
| `auth-sql-blackhole`（pg） | UNKNOWN | 同上，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds) |
| `fly`（pg） | UNKNOWN | 触发路径 `plugins/livecell/fly/src/account/service.rs`（只改 rustdoc），登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds) |
| 其余轮次（`resident-sql`、`plugin-stack`、`task-sql*`、`seaorm`、`session-sql`、`search-*`、`notify`、`session`、`redis`、`security-shared`、`task-kv`、`cache`、`event-durable`、`upload-s3`、`search-engines`、`redis-cluster`、`redis-sentinel`） | SKIP | 本记录覆盖的 `41a77c93..87dc4828` 没有改它们的触发路径。在后来的 HEAD 上运行同一命令还会选出 `resident-sql` 与 `plugin-stack`，触发路径是 `87dc4828` 之后的 `c9c3e03d`（`capabilities/resident/src/ctx.rs`）与 `4fba95b7`（`crates/kxed/src/app/cli/stat/aggregate.rs`），不属于本记录 |
| browser 步骤 | SKIP | 没有 CSS 与浏览器改动 |
