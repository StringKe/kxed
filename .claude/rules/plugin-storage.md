---
paths:
  - "crates/plugins/**"
  - "crates/ledger/**"
  - "crates/spreadsheet/**"
  - "crates/kxed/Cargo.toml"
  - "crates/kxed/src/plugins/**"
  - "crates/core/src/topology.rs"
description: 有状态/存储/缓存类插件四基准后端与集群隔离规范
---
新增有状态、存储或缓存类官方插件时，默认支持 `memory`、`sql`、`redis`、`valkey` 四种基准后端。领域不适用的后端要在对应[插件手册](../../crates/plugins/docs/README.md)说明。接入前先读[存储与插件约定](../../crates/core/docs/PLUGIN.md)，部署差异见[多实例说明](../../docs/how-to/SCALING.md)。

排查存储切换时用同一业务键核对写入、读取与后台消费使用的表或键前缀。启用自定义适配器后，确认哪些配置仍由内置后端读取。可参考[检索同步](../../crates/plugins/docs/SEARCH-SYNC.md)和[业务状态机](../../crates/plugins/docs/STATE-MACHINE.md)。

- **命名与底座**：trait 命名 `<Domain>Store`，实现为 `Memory`/`Sql`/`Redis<Domain>Store`；SQL 复用 `SeaOrmPlugin`，Redis/Valkey 复用 `RedisPlugin`（`RedisPool`），不自建平行连接池。`BackendKind` 的 `sql`/`valkey` 别名与禁 `KEYS *` 由 `cargo xtask code-shape` 强制。
- **隔离与 Cluster**：Redis 键前缀默认经 `AppConfig::redis_prefix("<segment>")` 派生（显式 `key_prefix` 优先）；多键 Lua/事务须附加相同非空 `{...}` Cluster hash tag 并转义动态键中的 `{`/`}`/`%`，禁用 Redis/Valkey 不通用的专有命令。
- **预检与门面**：内存后端须登记 `ProcessLocalSurface`（`docs-check` 核对 `docs/how-to/SCALING.md`），并在 `crates/kxed/Cargo.toml`、`crates/kxed/src/plugins/` 与 `about.rs` 同步转发 feature。
