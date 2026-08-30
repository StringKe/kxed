# kxed-plugin-cache

`kxed-plugin-cache` 是基于 Moka 的官方有界本地 cache plugin。key 和 value 使用共享 allocation，容量与 expiry 由 typed `cache` 配置控制，shutdown 会清空并完成 pending maintenance。

```toml
[dependencies]
kxed-core = "0.1"
kxed-plugin-cache = "0.1"
```

应用可直接把 `CachePlugin` 注册到 `kxed-core` lifecycle，也可以启用 `kxed` 的 `cache` feature 后使用 `kxed::plugins::cache` 便利 re-export。

## Config

| key | default | contract |
|---|---:|---|
| `cache.max_capacity_bytes` | `67108864` | `1..=1073741824`，按 key 与 value payload bytes 加权 |
| `cache.max_entries` | `65536` | `1..=1048576`，限制低 payload 条目的数量 |
| `cache.time_to_live_secs` | `300` | `null` 或 `1..=31536000000` |
| `cache.time_to_idle_secs` | `null` | `null` 或 `1..=31536000000` |

每条记录至少按 `ceil(max_capacity_bytes / max_entries)` 计重，因此空 key/value 也不能绕过 entry 上限；超过 byte budget 的单条记录由 Moka 拒绝。Moka 的 expiry 最大值是 1000 年，typed config 在构建 cache 前拒绝更大值，因此配置错误不会变成 startup panic。

## State 与 lifecycle

Plugin start 发布 `LocalCache`，handler 或其他 plugin 可从 `AppState` 取得 `Arc<LocalCache>`。`CacheKey` 是 `Arc<str>`，`CacheValue` 是 `Arc<[u8]>`；读取和 fan-out 只增加引用计数，不复制 payload。

shutdown 先 `invalidate_all`，再在 framework 剩余 deadline 内执行 Moka pending maintenance。该 cache 是单进程资源，不提供跨进程一致性或持久性。

API 文档：https://docs.rs/kxed-plugin-cache
