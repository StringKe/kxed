# 2026-10-09 83eece5a 命名 Cron、串行迁移与 cache 用例的定向轮次

## 结论

| 轮次 | 命令 | 结果 |
| --- | --- | --- |
| PostgreSQL seaorm | `cargo xtask services rounds --sql pg --only seaorm` | PASS：lib 内 ignored 用例 7 个（含 `backend_tests::migration::pools_migrating_together_apply_each_migration_once`）与 `shared_database_audit_contract` 全部通过，整轮 12.5s |
| MySQL seaorm | `cargo xtask services rounds --sql mysql --only seaorm` | PASS：lib 内 ignored 用例 8 个（含同名迁移用例）与 `shared_database_audit_contract` 全部通过，整轮 10.3s |
| PostgreSQL fly | `cargo xtask services rounds --sql pg --only fly` | PASS：`shared_database_standard_crud_queries_and_scopes` 与 `shared_database_account_service` 通过，整轮 19.7s |
| PostgreSQL plugin-stack | `cargo xtask services rounds --sql pg --only plugin-stack` | PASS：`notes_schema::concurrent_first_start_creates_the_notes_table_once` 通过，整轮 21.3s |
| PostgreSQL task-sql | `cargo xtask services rounds --sql pg --only task-sql` | PASS：321 个用例全部通过（含 `cron_named::` 两个用例），200 个按筛选跳过，nextest 49.105s，整轮 68.2s |
| Redis task-kv | `cargo xtask services rounds --kv redis --only task-kv` | PASS：`storage_redis` 93 个用例全部通过（含 `cron::cron_list_pages_active_schedules_of_one_declaration_by_id`），`process::worker_entry` 按 `--skip` 排除，测试 281.31s，整轮 290.5s |
| Redis cache | `cargo xtask services rounds --kv redis --only cache` | PASS：lib 30 个、`tests/redis` 7 个用例全部通过，整轮 8.1s |
| TiDB seaorm、MySQL task-sql、Valkey task-kv 与 cache、search-engines | 同上换 `--sql tidb`、`--sql mysql`、`--kv valkey`，`--only search-engines` | UNKNOWN：本次只取每类后端一种，未运行 |

task-sql 有 1 个用例超过 20s 的 SLOW 提示：`faults::scheduling::partial_claims_fill_idle_execution_slots_before_the_next_storage_poll`，结果通过。

## 覆盖对象

- `plugins/seaorm/src/migration.rs` 的 `migrate_serialized` 与 `SerializedMigration`：PostgreSQL 的 `pg_advisory_xact_lock`、MySQL 同一连接上的 `GET_LOCK` 与 `RELEASE_LOCK`，4 个连接池并发迁移只执行一次；`seaorm` 轮次从本轮起打开 `migration` feature。
- `examples/plugin-stack/src/notes/migration.rs` 改用 `migrate_serialized` 后的并发首启建表。
- `capabilities/task` 的 `TaskService::declare_cron`、`cron_schedules` 与 `CronStore::list_cron`：SQL 实现在 PostgreSQL 上，Lua `list` 在 Redis 上。
- `plugins/cache/tests/redis/main.rs` 的跨进程失效改为在 `STORAGE_SETTLE` 内 `until_async` 轮询。

## 环境

本机 macOS，Rust `1.98.1`，命令以 `env -u RUSTUP_TOOLCHAIN` 运行。容器为仓库 `compose.yaml` 的专用测试容器：`kxed-test-pg`（postgres 18.6）、`kxed-test-mysql`（mysql 8.4.11）、`kxed-test-redis`（redis 8.10.1），task-kv 轮次重建 `kxed-task-test-redis` 与 `kxed-task-test-valkey`（AOF `always`、`noeviction`）；运行后全部停止。

## 代码身份

`83eece5a` 加第 13 轮未提交改动。
