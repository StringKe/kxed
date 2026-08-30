# kxed-plugin-redis

`kxed-plugin-redis` 是基于 Fred 的官方 Redis 与 Valkey plugin，管理 pool、timeout、reconnect、health probe 和 shutdown。

```toml
[dependencies]
kxed-core = "0.1"
kxed-plugin-redis = { version = "0.1", features = ["rustls-ring"] }
```

可选 features 包含 `rustls`、`rustls-ring`、`sentinel`、`replicas` 和 `unix-sockets`。`rediss` 与 `valkeys` scheme 在没有编译 TLS feature 时启动失败，不能退化为明文连接。应用可直接注册 `RedisPlugin`，`kxed::plugins::redis` 只是便利 re-export。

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
| `redis.max_command_buffer_len` | `10000` | 每个 client `1..=65536` |
| `redis.reconnect_max_attempts` | `0` | Fred 的 `0` 表示持续重连 |
| `redis.reconnect_min_delay_ms` | `100` | `1..=300000` |
| `redis.reconnect_max_delay_ms` | `30000` | `1..=300000`，且不小于最小 delay |
| `redis.reconnect_backoff_base` | `2` | `2..=16` |

`pool_size * max_command_buffer_len` 不得超过 `1048576`，防止两个独立合法值组合成失控的 process command backlog。

## State 与 lifecycle

Plugin start 建立并验证 Fred `RedisPool`，成功后才发布 state。连接失败、timeout 或 state 冲突都在同一 startup 预算内退出并收回 connection task。ready 阶段执行首次 `PING`，随后由 managed health task 周期探测；失败使 readiness fail closed，恢复后重新 ready。

shutdown 在 framework 剩余 deadline 内发送 quit 并 join connection task；emergency drop 会先 abort owner，避免 Fred reconnect task 脱离应用生命周期。直接 package consumer 从 `AppState` 取得公开的 `RedisPool`，命令编码、reconnect 和 protocol 行为继续由 Fred 提供。

API 文档：https://docs.rs/kxed-plugin-redis
