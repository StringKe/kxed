# kxed-plugin-cache

`kxed-plugin-cache` 是基于 Moka 的官方有界本地 cache plugin。key 和 value 使用共享 allocation，容量与 expiry 由 typed `cache` 配置控制，shutdown 会清空并完成 pending maintenance。

```toml
[dependencies]
kxed-core = "0.1"
kxed-plugin-cache = "0.1"
```

这是发布到 crates.io 之后的写法；发布前改用 git 依赖，见[仓库 README 快速开始](../../README.md#快速开始)。

应用可直接把 `CachePlugin` 注册到 `kxed-core` lifecycle，也可以启用 `kxed` 的 `cache` feature 后使用 `kxed::plugins::cache` 便利 re-export。直接使用 `kxed-core` 的 `PluginManager` 时，boot 前要调用 `provide_framework_state(ProcessTopology::single_process())`（集群进程改为 `ProcessTopology::cluster()`）；缺少这份 state 时 plugin start 失败，不按 N=1 猜测。facade 自动注入。

## Config

| key | default | contract |
|---|---:|---|
| `cache.max_capacity_bytes` | `67108864` | `1..=1073741824`，按 key 与 value payload bytes 加权 |
| `cache.max_entries` | `65536` | `1..=1048576`，限制低 payload 条目的数量 |
| `cache.time_to_live` | `5m` | `null` 或 humantime 时长，范围 `1s`..=`31536000000s` |
| `cache.time_to_idle` | `null` | `null` 或 humantime 时长，范围 `1s`..=`31536000000s` |
| `cache.allow_process_local_in_cluster` | `false` | `true` 时不再对 N>1 的进程内 cache 发降级告警 |

每条记录至少按 `ceil(max_capacity_bytes / max_entries)` 计重，因此空 key/value 也不能绕过 entry 上限。key 与 value 合计超过 `max_capacity_bytes` 的记录不会被保留：写入新 key 时 Moka 在下一次 maintenance 拒绝这一条；更新已有 key 时 Moka 先淘汰其余全部记录，最后淘汰这条记录。单值大小由调用方在写入前限制。Moka 的 expiry 最大值是 1000 个 365 天，typed config 在构建 cache 前拒绝更大值，因此配置错误不会变成 startup panic。整数或旧的 `time_to_live_secs`、`time_to_idle_secs` 在 section 解析期报错。

## State 与 lifecycle

Plugin start 发布 `LocalCache`，handler 或其他 plugin 可从 `AppState` 取得 `Arc<LocalCache>`。`CacheKey` 是 `Arc<str>`，`CacheValue` 是 `Arc<[u8]>`；读取和 fan-out 只增加引用计数，不复制 payload。

Moka 0.12 没有后台线程，maintenance 只由 cache 调用顺带触发；写日志满时 insert 等待 maintenance 发出的就绪事件，而这一通知可能在等待者注册前发出，所有写者都在等时就没有调用方再触发 maintenance。plugin 因此在 start 时登记受管任务 `cache-maintenance`，每 300ms（与 Moka 内部的日志同步间隔相同）执行一次 pending maintenance，insert 的等待最长一个间隔；任务随 plugin stop token 结束。

shutdown 先 `invalidate_all`，再在退出窗口的十分之一（至少 250ms，不超过剩余 deadline）内执行 Moka pending maintenance；退出后仍持有 `Arc<LocalCache>` 的组件读不到旧值，payload 随 maintenance 释放。该 cache 是单进程资源，不提供跨进程一致性或持久性。

## N>1 下的降级判定

Plugin start 同时发布 `CacheScope`。它读框架注入的 `ProcessTopology`：N>1 且 `cache.allow_process_local_in_cluster` 为 `false` 时 `CacheScope::is_degraded()` 为 `true`，并发出一条 `tracing::warn`，说明每个进程各存一份、命中率按进程数摊薄、失效不跨进程。把数据放到集群可读的 store，或把该开关置 `true` 承认每进程 cache 是有意为之。

API 文档：https://docs.rs/kxed-plugin-cache
