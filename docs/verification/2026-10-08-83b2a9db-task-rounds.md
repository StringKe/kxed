# 2026-10-08 83b2a9db task-sql 与 task-kv 定向轮次

## 结论

| 轮次 | 命令 | 结果 |
| --- | --- | --- |
| PostgreSQL task-sql | `cargo xtask services rounds --sql pg --only task-sql` | PASS：320 个用例全部通过，189 个按筛选跳过，nextest 48.976s，整轮 62.7s |
| MySQL task-sql | `cargo xtask services rounds --sql mysql --only task-sql` | PASS：314 个用例全部通过，195 个按筛选跳过，nextest 47.158s，整轮 47.6s |
| Redis task-kv | `cargo xtask services rounds --kv redis --only task-kv` | PASS：`storage_redis` 93 个用例全部通过，测试 281.13s，整轮 290.8s |
| Valkey task-kv | `cargo xtask services rounds --kv valkey --only task-kv` | PASS：`storage_redis` 93 个用例全部通过，测试 280.34s，整轮 283.7s |
| task-sql-blackhole | `cargo xtask services rounds --sql <pg\|mysql> --only task-sql-blackhole` | UNKNOWN：本次未运行，`storage_redis/blackhole.rs` 已在两轮 task-kv 中通过，SQL 侧的 `faults::blackhole_release` 仍缺当前代码上的运行 |

两轮 task-sql 各有 1 个用例超过 20s 的 SLOW 提示：`faults::scheduling::partial_claims_fill_idle_execution_slots_before_the_next_storage_poll`，结果通过。nextest 另报 PostgreSQL 4 个、MySQL 1 个 `LEAK` 提示，这些用例本身通过，nextest 不据此判失败。

## 覆盖对象

`f44105c8` 把 `capabilities/task/tests/storage_sql/` 下 18 个文件（`faults/*`、`graph_store/*`、`store_contract/dead_letter.rs`、`retention.rs`、`retry_release.rs` 等）与 `capabilities/task/tests/storage_redis/blackhole.rs` 的等待改为 `STORAGE_SETTLE` 与 `EVENT_LIMIT`。这些用例带 `#[ignore]`，只在 `cargo xtask services rounds` 中运行；此前最新的定向记录 [8beae8d0](2026-10-08-8beae8d0-task-sql-rounds.md) 在 `f44105c8` 之前。

## 环境

本机 macOS，Rust `1.98.1`，命令以 `env -u RUSTUP_TOOLCHAIN` 运行。容器为仓库 `compose.yaml` 的专用测试容器：task-sql 用 `kxed-test-pg` 与 `kxed-test-mysql`，task-kv 每轮重建 `kxed-task-test-redis` 与 `kxed-task-test-valkey`（AOF `always`、`noeviction`）。

## 代码身份

`83b2a9db` 加第 11 轮未提交改动。
