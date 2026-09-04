# kxed-plugin-redis

`kxed-plugin-redis` 是基于 Fred 的官方 Redis 与 Valkey plugin，管理 pool、timeout、reconnect、health probe 和 shutdown。

```toml
[dependencies]
kxed-core = "0.1"
kxed-plugin-redis = { version = "0.1", features = ["rustls-ring"] }
```

可选 features 包含 `rustls`、`rustls-ring`、`sentinel`、`replicas` 和 `unix-sockets`。`replicas` 同时解锁 Fred 的 `Pool::replicas()` 读入口与 `redis.replica.*` 读偏好配置。`rediss` 与 `valkeys` scheme 在没有编译 TLS feature 时启动失败，不能退化为明文连接。应用可直接注册 `RedisPlugin`，`kxed::plugins::redis` 只是便利 re-export。

## Config

`redis.url` 使用 `SecretString`，startup、health 和 shutdown 错误不会输出 URL 或 credentials。

| key | default | contract |
|---|---:|---|
| `redis.url` | `""` | 启用 plugin 时必须是 Fred 支持且不超过 8192 bytes 的 URL |
| `redis.pool_size` | `8` | `1..=256` |
| `redis.startup_timeout_ms` | `10000` | `1..=300000`，覆盖 connect 和失败回滚预算 |
| `redis.connection_timeout_ms` | `5000` | `1..=300000` |
| `redis.command_timeout_ms` | `5000` | `1..=300000` |
| `redis.health_check_interval_secs` | `30` | `1..=86400` |
| `redis.health_check_timeout_ms` | `2000` | `1..=300000` |
| `redis.health_failure_threshold` | `3` | `1..=100`，连续失败达到该次数才降级 readiness |
| `redis.max_command_buffer_len` | `10000` | 每个 client `1..=65536` |
| `redis.reconnect_max_attempts` | `0` | Fred 的 `0` 表示持续重连 |
| `redis.reconnect_min_delay_ms` | `100` | `1..=300000` |
| `redis.reconnect_max_delay_ms` | `30000` | `1..=300000`，且不小于最小 delay |
| `redis.reconnect_backoff_base` | `2` | `2..=16` |
| `redis.replica.lazy_connections` | `true` | 仅 `replicas` feature；懒连接副本节点 |
| `redis.replica.primary_fallback` | `true` | 仅 `replicas` feature；无可用副本时回落主节点 |
| `redis.replica.ignore_reconnection_errors` | `true` | 仅 `replicas` feature；为 `true` 时要求 `primary_fallback=true` |

`pool_size * max_command_buffer_len` 不得超过 `1048576`，防止两个独立合法值组合成失控的 process command backlog。

## State 与 lifecycle

Plugin start 建立并验证 Fred `RedisPool`，成功后才发布 state。连接失败、timeout 或 state 冲突都在同一 startup 预算内退出并收回 connection task。ready 阶段执行首次 `PING`，随后由 managed health task 先探测再等待地周期检查。单次失败不改变 readiness：连续失败达到 `redis.health_failure_threshold` 才把本 plugin 的 readiness 转红，随后任意一次成功立即恢复 ready。降级只作用于 `/readyz`，不关闭进程 admission，也不把本进程移出 Resident 放置候选集，因此一次网络抖动只摘 LB 流量、不触发实体冷迁移；终局失败仍由 plugin 自身的 `fail` 路径关闭 admission。

shutdown 在 framework 剩余 deadline 内发送 quit，并逐个 join 每个 client 自己的 connection task；quit 失败、超时与 emergency drop 都逐个 abort，避免任何 Fred router task 脱离应用生命周期。直接 package consumer 从 `AppState` 取得公开的 `RedisPool`，命令编码、reconnect 和 protocol 行为继续由 Fred 提供。

API 文档：https://docs.rs/kxed-plugin-redis
