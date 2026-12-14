---
paths:
  - "crates/plugins/**"
  - "crates/kxed/Cargo.toml"
  - "crates/kxed/src/plugins/**"
  - "crates/core/src/topology.rs"
description: 有状态/存储/缓存类插件四基准后端与集群隔离规范
---
新增有状态/存储/缓存类官方插件默认支持 `memory`、`sql`、`redis`、`valkey` 四基准后端（领域天然不适配须在插件文档说明）：

- **命名与底座**：trait 命名 `<Domain>Store`，实现为 `Memory`/`Sql`/`Redis<Domain>Store`；SQL 复用 `SeaOrmPlugin`，Redis/Valkey 复用 `RedisPlugin`（`RedisPool`），不自建平行连接池。`BackendKind` 的 `sql`/`valkey` 别名与禁 `KEYS *` 由 `cargo xtask code-shape` 强制。
- **隔离与 Cluster**：Redis 键前缀默认经 `AppConfig::redis_prefix("<segment>")` 派生（显式 `key_prefix` 优先）；多键 Lua/事务须附加相同非空 `{...}` Cluster hash tag 并转义动态键中的 `{`/`}`/`%`，禁用 Redis/Valkey 不通用的专有命令。
- **预检与门面**：内存后端须登记 `ProcessLocalSurface`（`docs-check` 核对 `docs/how-to/SCALING.md`），并在 `crates/kxed/Cargo.toml`、`crates/kxed/src/plugins/` 与 `about.rs` 同步转发 feature。
