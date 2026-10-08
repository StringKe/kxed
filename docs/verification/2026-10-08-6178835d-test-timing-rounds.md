# 2026-10-08 6178835d 真实存储用例时序改写的定向轮次

## 结论

| 轮次 | 命令 | 结果 |
| --- | --- | --- |
| PostgreSQL task-sql | `cargo xtask services rounds --sql pg --only task-sql` | PASS：319 个用例全部通过，195 个按筛选跳过，nextest 48.968s，整轮 67.5s |
| PostgreSQL auth | `cargo xtask services rounds --sql pg --only auth` | PASS：lib 内 ignored 用例 6 个与 `shared_database_auth_contract` 全部通过，整轮 15.1s |
| Redis cache | `cargo xtask services rounds --kv redis --only cache` | PASS：lib 30 个、`tests/redis` 7 个用例全部通过，整轮 6.3s |
| Redis task-kv | `cargo xtask services rounds --kv redis --only task-kv` | PASS：`storage_redis` 92 个用例全部通过，`process::worker_entry` 按 `--skip` 排除，测试 281.26s，整轮 289.6s |
| MySQL task-sql、Valkey task-kv 与 cache | 同上换 `--sql mysql`、`--kv valkey` | UNKNOWN：本次只取每类后端一种，未运行 |

task-sql 有 1 个用例超过 20s 的 SLOW 提示：`faults::scheduling::partial_claims_fill_idle_execution_slots_before_the_next_storage_poll`，结果通过。cache 轮次第一次运行时 `kxed-task-test-redis` 尚未启动（它由随后的 task-kv 轮次创建），`tests::backend::redis::auto_selects_the_shared_redis_cache_when_a_pool_exists` 连接被拒；容器起来后重跑整轮 PASS，上表是重跑结果。

## 覆盖对象

- `plugins/cache/tests/redis/main.rs` 的 TTL、TTI 用例改为 `PEXPIRE` 立即触发并在 `STORAGE_SETTLE` 内轮询，不再用本机 sleep。
- `capabilities/task/tests/storage_sql/` 的 `activation.rs`、`cron_service.rs`、`process/cron.rs` 与 `metrics.rs` 改为按存储时钟 `until_async` 轮询；`process/worker.rs` 与 `capabilities/task/tests/storage_redis/process.rs` 的子进程入口 `worker_entry` 标 `#[ignore]`，缺变量时失败，task-sql 筛选新增 `!test(=process::worker::worker_entry)`，task-kv 新增 `--skip process::worker_entry`。
- `plugins/auth/src/tests/stateful/sql_writes.rs` 的短期 session 改为在 `STORAGE_SETTLE` 内轮询到全部过期，不再 sleep 2.1s。

## 环境

本机 macOS，Rust `1.98.1`，命令以 `env -u RUSTUP_TOOLCHAIN` 运行。容器为仓库 `compose.yaml` 的专用测试容器：`kxed-test-pg`、`kxed-test-redis`，task-kv 轮次重建 `kxed-task-test-redis` 与 `kxed-task-test-valkey`（AOF `always`、`noeviction`）；运行后全部停止。

## 代码身份

`6178835d` 加第 12 轮未提交改动。
