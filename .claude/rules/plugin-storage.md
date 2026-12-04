---
paths:
  - "crates/plugins/**"
  - "crates/kxed/Cargo.toml"
  - "crates/kxed/src/plugins/**"
  - "crates/core/src/topology.rs"
description: 有状态/存储/缓存类插件四基准后端（memory/sql/redis/valkey）与命名、隔离、集群、门面导出规范
---
新增官方有状态、持久化或缓存类插件默认支持 `memory`、`sql`、`redis` 与 `valkey` 四种基准后端（仅在领域语义天然不适配某类存储时在插件文档说明排除理由）：

- **抽象与命名**：存储 trait 统一命名为 `<Domain>Store`，内置实现命名为 `Memory<Domain>Store`、`Sql<Domain>Store` 与 `Redis<Domain>Store`（兼容 Valkey）。后端配置枚举命名为 `<Domain>BackendKind`：`Database` 变体加 `#[serde(alias = "sql")]`，`Redis` 变体加 `#[serde(alias = "valkey")]`，避免用户在 `sql`/`database` 与 `redis`/`valkey` 间踩配置歧义。
- **底座复用**：SQL 后端复用 `SeaOrmPlugin` 的 `DatabaseConnection` 与 `sea-orm-migration`；Redis/Valkey 后端复用 `RedisPlugin` 提供的 `RedisPool`（底层 `fred`），不自建平行连接池或自定义客户端。
- **多应用隔离**：Redis/Valkey 键前缀默认经 `AppConfig::redis_prefix("<segment>")` 派生，按 `app.slug`（回退 `app.name`）自动隔离多应用共享实例；未配置 slug 时保持 `kxed:<segment>` 向后兼容，用户显式配置 `key_prefix` 时优先采用显式值。
- **Cluster 与命令兼容**：任何多键 Lua `EVAL`/`EVALSHA` 或多键事务必须为同组键附加相同的非空 Redis Cluster hash tag `{...}`（并对动态键名中的 `{`/`}`/`%` 做安全转义），防止 `CROSSSLOT`；严禁使用 `KEYS *` 与 Redis/Valkey 不通用的专有扩展命令。
- **集群预检与门面转发**：默认内存后端必须在 `crates/core/src/topology.rs` 登记对应 `ProcessLocalSurface` 变体、实现 `Plugin::process_local_surfaces` 并同步 `docs/SCALING.md` 进程内数据面表；所有后端 feature（如 `<domain>-sql`、`<domain>-redis`）须同步在 `crates/kxed/Cargo.toml` 转发、在 `crates/kxed/src/plugins/<domain>.rs` 正确守卫导出，并补入 `crates/kxed/src/app/cli/builtin/about.rs` 的 `FEATURES` 清单。
