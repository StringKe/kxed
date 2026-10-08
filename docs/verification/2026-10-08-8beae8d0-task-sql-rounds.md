# 2026-10-08 8beae8d0 Cron 模板读取路径的 task-sql 定向轮次

## 结论

| 轮次 | 命令 | 结果 |
| --- | --- | --- |
| PostgreSQL task-sql | `cargo xtask services rounds --sql pg --only task-sql` | PASS：320 个用例全部通过，187 个按筛选跳过，用时 66.8s |
| MySQL task-sql | `cargo xtask services rounds --sql mysql --only task-sql` | PASS：314 个用例全部通过，193 个按筛选跳过，用时 51.3s |

两轮各有 13 个 `cron_upgrade`、`cron_model` 与 `faults::cron_claim` 用例通过。容器为仓库 `compose.yaml` 的专用 `kxed-test-pg` 与 `kxed-test-mysql`，运行后已停止。

## 覆盖对象

`81d086a5` 改了 Cron 持久模板的解析与认领路径：`capabilities/task/src/trigger/mod.rs` 的 `parse_with`、`parse_stored`、`shadows_crontab`，`capabilities/task/src/durable/cron/template.rs` 和 `capabilities/task/src/service/cron/admit.rs`。对应用例在 `capabilities/task/tests/storage_sql/` 的 `cron_upgrade.rs`、`cron_model/` 和 `faults/cron_claim.rs`，全部标为 `#[ignore]`，只在 task-sql 轮次运行。workspace 默认只覆盖 SQLite，PostgreSQL 与 MySQL 上格式 2、3、4 旧记录被 5 字段或 7 字段调用认领的行为只能靠这两轮证明。

## 代码身份

`8beae8d0` 加第 8 轮修复的未提交改动。`81d086a5` 是它的祖先；此前的索引记录 `d12a3841` 与 `305083b7` 都不包含 `81d086a5`。
