# kxed-plugin-cache

`kxed-plugin-cache` 是官方 cache plugin。`CachePlugin::new()` 按 `cache.backend` 选择后端：进程内有界 Moka cache，或经 `kxed-plugin-redis` 连接池读写全集群共享的 Redis cache。两种后端发布同一个 `Cache` 句柄，业务代码换后端不改调用。

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-cache = { git = "https://github.com/StringKe/kxed.git", features = ["redis"] }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，并照抄[仓库 README 快速开始](../../README.md#快速开始)的 `[patch.crates-io]`。不需要 Redis 后端时去掉 `features`。

应用可直接把 `CachePlugin` 注册到 `kxed-core` lifecycle，也可以启用 `kxed` 的 `cache`（或 `cache-redis`）feature 后使用 `kxed::plugins::cache` 便利 re-export。直接使用 `kxed-core` 的 `PluginManager` 时，boot 前要调用 `provide_framework_state(ProcessTopology::single_process())`（集群进程改为 `ProcessTopology::cluster()`）；缺少这份 state 时 plugin start 失败，不按 N=1 猜测。facade 自动注入。

## 后端选择

| `cache.backend` | 行为 |
|---|---|
| `auto`（默认） | `AppState` 里有 `RedisPlugin` 提供的 `RedisPool` 时用 Redis 后端，否则用进程内 Moka 后端 |
| `memory` | 固定进程内 Moka 后端 |
| `redis` | 固定 Redis 后端；没有连接池时启动失败，报 `cache.backend = "redis" requires redis.url: register RedisPlugin and set redis.url`，没编入 `redis` feature 时报出 facade feature `cache-redis` |

在 `redis` feature 下，plugin 对 `RedisPlugin` 只声明排序软边（`after::<RedisPlugin>()`），不要求 `RedisCapability`；`redis.url` 为空串时 `RedisPlugin` 不提供连接池，`auto` 落到进程内后端。选中的后端由 `CacheBackendKind` 表示，后端对照见 [扩容指南](../../docs/SCALING.md#cache-后端对照)。

## `Cache` 句柄

Plugin start 发布 `Cache`，handler 用 `ctx.state::<Cache>()`、其他 plugin 用 `ctx.require_state::<Cache>()` 取得。

| 方法 | 行为 |
| --- | --- |
| `get(key)` | `Result<Option<CacheValue>, CacheError>`；未命中、过期或已失效返回 `Ok(None)` |
| `insert(key, value)` | key 接受 `&str`、`String`、`Arc<str>`，value 接受 `&[u8]`、`Vec<u8>`、`Arc<[u8]>` |
| `invalidate(key)` | 删除一个 key |
| `invalidate_all()` | 清空本 cache；Redis 后端对其他进程的可见延迟见下文 |
| `local_usage()` | 进程内后端跑完挂起的维护后返回条目数与加权字节；Redis 后端返回 `None` |

`CacheError` 有三种：`Unavailable`（Redis 不可达或返回错误，原因按进程每 10 秒至多写一条 `warn`）、`ValueTooLarge`（值超过后端上限）、`KeyTooLarge`（key 超过 `MAX_KEY_BYTES` = 1024 字节）。错误文本不回显 key 与值。超限写入返回 `ValueTooLarge` 时同一 key 的旧值随之失效，调用方不会继续读到被替换前的数据。进程内后端的方法只会返回后两种错误。

`CacheKey` 是 `Arc<str>`，`CacheValue` 是 `Arc<[u8]>`；进程内后端读取只增加引用计数，不复制 payload。

## Config

| key | default | contract |
|---|---:|---|
| `cache.backend` | `auto` | `auto`、`memory` 或 `redis`，见上文 |
| `cache.max_capacity_bytes` | `67108864` | `1..=1073741824`，进程内后端按 key 与 value payload bytes 加权 |
| `cache.max_entries` | `65536` | `1..=1048576`，进程内后端限制低 payload 条目的数量 |
| `cache.time_to_live` | `5m` | `null` 或 humantime 时长，范围 `1s`..=`31536000000s` |
| `cache.time_to_idle` | `null` | `null` 或 humantime 时长，范围 `1s`..=`31536000000s` |
| `cache.redis.prefix` | `default` | 1 到 64 字节可打印 ASCII，不含空白与 `:`；共用一个 Redis 的不同应用各用一个前缀，集群内必须一致 |
| `cache.redis.max_value_bytes` | `1048576` | `1..=16777216`，Redis 后端单值上限 |
| `cache.redis.generation_refresh` | `1s` | `100ms..=60s`，其他进程 `invalidate_all` 在本进程生效的最长延迟 |

环境变量按 `KXED__CACHE__REDIS__PREFIX` 这样的双下划线分层。未知键在 section 解析期报错。

进程内后端每条记录至少按 `ceil(max_capacity_bytes / max_entries)` 计重，空 key/value 也不能绕过 entry 上限；key 与 value 合计超过 `max_capacity_bytes` 的写入返回 `ValueTooLarge`。Moka 的 expiry 最大值是 1000 个 365 天，typed config 在构建 cache 前拒绝更大值，配置错误不会变成 startup panic。

## 进程内后端

Moka 0.12 没有后台线程，maintenance 只由 cache 调用顺带触发；写日志满时 insert 等待 maintenance 发出的就绪事件，而这一通知可能在等待者注册前发出，所有写者都在等时就没有调用方再触发 maintenance。plugin 因此在 start 时登记受管任务 `cache-maintenance`，每 300ms（与 Moka 内部的日志同步间隔相同）执行一次 pending maintenance，insert 的等待最长一个间隔；任务随 plugin stop token 结束。

两轮 drain 期间 cache 照常可读写。shutdown 先 `invalidate_all`，再在退出窗口的十分之一（至少 250ms，不超过剩余 deadline）内执行 pending maintenance；退出后仍持有 `Cache` 的组件读不到旧值，payload 随 maintenance 释放。

## Redis 后端

cache 的 Redis 连接、健康检查与关闭都由 `RedisPlugin` 负责。

- `time_to_live` 与 `time_to_idle` 至少配置一项，两者都为 `null` 时 start 失败：共享 Redis 上不允许无界写入。写入的 `PX` 取两者中较短的一个；设 `time_to_idle` 时每次命中用 `PEXPIRE` 续期，续期不越过写入时按 `time_to_live` 定下的绝对期限，语义与进程内后端相同。绝对期限按写入进程的墙钟计算，进程间的时钟偏差直接体现为期限偏差。
- 值 key 是 `kxed:cache:<prefix>:<generation>:<key>`，值前是 9 字节头：一字节标记（空值与未命中因此可以区分）加 8 字节绝对期限。读取用 `GETRANGE` 最多取头加上限再加一字节，超过本进程上限的值（别的进程按更大上限写入）按未命中处理，不整条读进内存。
- `invalidate_all` 对 `kxed:cache:<prefix>:gen` 执行 `INCR`，不 SCAN、不用 hash tag；旧代 key 靠过期自然消失。本进程立即采用新 generation，其他进程最迟在 `cache.redis.generation_refresh` 之后读到。
- 容量由 Redis 的 `maxmemory` 与淘汰策略承担，`max_capacity_bytes` 与 `max_entries` 不作用于 Redis 后端。
- 启动回滚与 shutdown 不删 Redis 里的数据：共享 key 属于整个集群，单个进程退出不能清空它。

## N>1 下的进程内 cache

Plugin start 同时发布 `CacheScope`，`locality()` 为 `ProcessLocal`（进程内后端）或 `Shared`（Redis 后端）。只有 `ProcessLocal` 且 `fabric.allow_process_local` 没有列出 `cache` 时：

| 时机 | 行为 |
| --- | --- |
| start 时 `ProcessTopology` 已 clustered（`fabric.seeds` 非空） | start 失败，错误指向 `redis.url` 与 `fabric.allow_process_local` |
| start 后才被远端成员加入 | 进程继续运行，readiness 不变；写一条 `tracing::warn`，`is_degraded()` 变为 `true`，`kxed_cache_degraded` 变为 1 |

运行期不摘 readiness：集群刚组成时全部进程会同时 unready。facade 的固定 renderer 把 `kxed_cache_degraded` 写进 `/metrics`。

API 文档在本地用 `cargo doc --locked -p kxed-plugin-cache --open` 生成。
