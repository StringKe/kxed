# kxed-plugin-cache

`kxed-plugin-cache` 是官方 cache plugin。`CachePlugin::new()` 按 `cache.backend` 选择后端：进程内有界 Moka cache，或经 `kxed-plugin-redis` 连接池读写全集群共享的 Redis cache。两种后端发布同一个 `Cache` 句柄，业务代码换后端不改调用。

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-cache = { git = "https://github.com/StringKe/kxed.git", features = ["storage-redis"] }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，写法见[仓库 README 快速开始](../../README.md#快速开始)。不需要 Redis 后端时去掉 `features`。

应用可直接把 `CachePlugin` 注册到 `kxed-core` lifecycle，也可以启用 `kxed` 的 `cache`（或 `cache-redis`）feature 后使用 `kxed::plugins::cache` 便利 re-export。直接使用 `kxed-core` 的 `PluginManager` 时，boot 前要调用 `provide_framework_state(ProcessTopology::single_process())`（集群进程改为 `ProcessTopology::cluster()`）；缺少这份 state 时 plugin start 失败，不按 N=1 猜测。facade 自动注入。

## 后端选择

| `cache.backend` | 行为 |
|---|---|
| `memory`（缺省） | 进程内 Moka 后端；注册了 `RedisPlugin` 也不改变 |
| `redis` | Redis 后端，需要编入 `storage-redis` feature（facade 为 `cache-redis` 或 `cluster-backends`）并注册提供连接池的 `RedisPlugin`；没有连接池时预检与启动报 `cache.backend = "redis" requires redis.url: register RedisPlugin and set redis.url`，没编入 `storage-redis` feature 时报出 facade feature `cache-redis` |

在 `storage-redis` feature 下，plugin 对 `RedisPlugin` 只声明排序软边（`after::<RedisPlugin>()`），不要求 `RedisCapability`；`redis.url` 为空串时 `RedisPlugin` 不提供连接池。选中的后端由 `CacheBackendKind` 表示，后端对照见 [扩容指南](../../docs/SCALING.md#cache-后端对照)。

## `Cache` 句柄

Plugin start 发布 `Cache`，handler 用 `AppCtxCache` 的 `ctx.cache()?` 取得（facade prelude 在 `cache` feature 下引入），plugin start 里用 `ctx.require_state::<Cache>()?`，没注册 `CachePlugin` 时返回错误而不是 `None`。

| 方法 | 行为 |
| --- | --- |
| `get(key)` | `Result<Option<CacheValue>, CacheError>`；未命中、过期或已失效返回 `Ok(None)` |
| `insert(key, value)` | key 接受 `&str`、`String`、`Arc<str>`，value 接受 `&[u8]`、`Vec<u8>`、`Arc<[u8]>`；绝对期限取 `cache.time_to_live` |
| `insert_with_ttl(key, value, ttl)` | 本条的绝对期限改为 `ttl`，替代 `cache.time_to_live`（可以比它长）；`time_to_idle` 照常生效 |
| `insert_if_absent(key, value, ttl)` | key 不存在或已过期时写入并返回 `true`，否则不改动并返回 `false`；Redis 后端是 `SET NX PX` |
| `run_exclusive(key, ttl, work)` | 同一个 key 同一时刻只跑一份 `work`（Laravel 的 `Cache::lock(..)->get(fn)`）：取不到锁时返回 `Ok(None)`、不调用 `work`；取到时运行 `work`，释放锁后返回 `Ok(Some(..))` 包着的结果，`work` 的 `Err` 原样返回。`work` 返回 `Err`、panic 或被取消时锁同样释放；释放失败或锁在 `work` 结束前已到期只写一条 `warn`，不改写 `work` 的结果，锁最迟到 `ttl` 结束。`work` 的错误类型要实现 `From<CacheError>`，`AppErr` 已实现 |
| `try_lock(key, ttl)` | `run_exclusive` 底下的原语，锁要跨越一段闭包表达不了的流程时直接用：不等待地取锁，key 上没有未到期的锁时以随机生成的持有者令牌占住至多 `ttl`，返回 `Some(CacheLock)`，已被持有时返回 `None`；结局是 `Indeterminate` 时读回比对令牌，读回失败时返回读回的错误 |
| `CacheLock::release()` | 锁仍是自己的时删除并返回 `true`，已到期或已被别人取得时返回 `false`，不动别人的锁；比较与删除是一步，Redis 后端是一段按 SHA-1 发送的 `EVALSHA` 脚本。没有 `release` 就被丢弃的锁：进程内后端当场释放，Redis 后端在当前 tokio runtime 上补一次释放、不等结果 |
| `once(&hook, future)` | 入站 webhook 只处理一次：按 `VerifiedWebhook::replay_key()` 用 `insert_if_absent` 写 `WEBHOOK_PROCESSING_TTL`（60 秒）的处理中标记，第一次见到时运行 `future`，成功返回 `Some` 并把键改为保留 `replay_window()`；重放与处理中到达的同一份投递返回 `None`。`future` 返回 `Err`、panic 或被取消时撤销标记（只删仍是自己写的那个标记，Redis 后端用一段 Lua 脚本比较后删除，账号要有执行脚本的权限），对方原样重投会再处理；进程在处理途中崩溃时标记最长保留 `WEBHOOK_PROCESSING_TTL`，之后的重投再处理；处理超过 `WEBHOOK_PROCESSING_TTL` 时之后到达的重投会再处理一次，业务仍按事件 id 幂等；键的算法见 [crypto README](../../crates/core/src/crypto/README.md#webhook) |
| `increment(key, delta, ttl)` | 原子加 `delta` 并返回新值（`i64`）；key 不存在时从 0 开始并按 `ttl` 设期限，之后的累加不续期 |
| `get_or_compute(key, ttl, compute)` | 命中直接返回；未命中时调用 `compute`，经 `insert_if_absent` 写入并返回先写入者的值；`compute` 的错误类型要实现 `From<CacheError>`，`AppErr` 已实现 |
| `get_or_compute_json(key, ttl, compute)` | 同上，值是实现 `Serialize` 与 `DeserializeOwned` 的类型，经 `serde_json` 编解码后返回该类型 |
| `get_or_compute_stale(key, fresh, stale, compute)` | 值按 JSON 编解码；写入后 `fresh` 内直接返回；`fresh` 到 `stale` 之间返回旧值，并在 plugin 的受管任务里后台重算一次；超过 `stale` 或未命中时同步重算。`stale` 是从写入起算的总期限，`compute` 要 `Send + 'static`，错误类型要实现 `From<CacheError>` 与 `Display` |
| `touch(key, ttl)` | 把已有值的绝对期限改为从现在起 `ttl`（可以比原期限长）并返回 `true`；key 不存在、已到期或是计数时返回 `false`，已到期的值不会被救活；`time_to_idle` 照常生效 |
| `tags(&[tag, ..])` | 返回 `TaggedCache`，按标签读写与批量失效，见下文 |
| `invalidate(key)` | 删除一个 key |
| `invalidate_all()` | 清空本 cache；Redis 后端对其他进程的可见延迟见下文 |
| `memory_usage()` | `backend = "memory"` 时跑完挂起的维护后返回条目数与加权字节；Redis 后端返回 `None` |

`CacheError` 有五种，HTTP 状态与错误码见 [SPEC 3.2 节的错误映射表](../../docs/SPEC.md#32-官方插件和请求-pipeline)：

| 变体 | 含义 | 分类 |
| --- | --- | --- |
| `Unavailable` | 命令确定没有执行：读、`insert`、`invalidate` 失败，或计数与条件写在发出前就被拒绝（连接已断、命令队列满）；进程内后端的锁表已满时新 key 的 `try_lock` 与 `run_exclusive` | `NotExecuted`，503，可原样重发 |
| `Indeterminate` | `increment` 或 `insert_if_absent` 已发出后超时或断连，服务端可能已经执行 | `Indeterminate`，504，只有 `CallRetry::new(n).idempotent()` 重发 |
| `ValueTooLarge` | 值超过后端上限 | `Settled`，413 |
| `KeyTooLarge` | key 超过 `MAX_KEY_BYTES` = 1024 字节 | `Settled`，400 |
| `NotACounter` | `increment` 的 key 上是普通值，或结果超出 `i64` | `Settled`，409 |

Redis 失败的原因按进程每 10 秒至多写一条 `warn`，错误文本不回显 key 与值。`increment` 返回 `Indeterminate` 时计数可能已经加上，重发会多加一次；`insert_if_absent` 返回 `Indeterminate` 时租约可能已经写入，重发会得到 `false`，要按「可能持有」处理或等 `ttl` 结束。超限写入返回 `ValueTooLarge` 时同一 key 的旧值随之失效，调用方不会继续读到被替换前的数据；`insert_if_absent` 超限时不改动已有值。进程内后端的方法不会返回 `Indeterminate`，`Unavailable` 只在锁表已满时由取锁返回。

逐 key 的 `ttl` 截到 1ms 与 `MAX_TTL`（同 `cache.time_to_live` 上限）之间。两种后端的条件写、计数与 `get_or_compute` 语义相同，差别只在作用范围：Redis 后端全集群一致，进程内后端只在本进程内。

- 计数与普通值共用 key 空间：`get` 对计数 key 返回 `None`，`insert` 会覆盖计数，`invalidate` 与 `invalidate_all` 同样清掉计数。读当前计数用 `increment(key, 0, ttl)`。计数不参与 `time_to_idle` 续期。Redis 后端在一个 `MULTI` 里执行 `SET key 0 NX PX` 与 `INCRBY`，期限只在创建时设一次，不会留下没有期限的计数。
- `get_or_compute` 不做跨调用方的单飞：同一时刻未命中的调用方（同进程或不同进程）各自执行一次 `compute`，条件写落败的调用方读回并返回先写入的值；先写入的值在读回前已过期或被失效时，落败者返回自己算出的值，所以并发调用方不保证拿到同一个值。`compute` 出错时不写入，下次调用重新计算。计算昂贵且必须只算一次时，把计算与写入交给短期限的 `run_exclusive`，取到锁的调用方计算并写入，得到 `None` 的调用方退避后重读。
- `get_or_compute` 不让缓存故障变成读路径故障：读、条件写或读回返回 `Unavailable` 或 `Indeterminate` 时，照常调用 `compute` 并返回算出的值，原因已由后端写进限频 `warn`。`KeyTooLarge` 与 `ValueTooLarge` 是确定结论，照常返回错误。`get_or_compute_json` 读到解不开的值（类型结构改过）时按未命中计算并用 `insert_with_ttl` 覆盖；值无法编码成 JSON 时返回它但不写入。
- 跨进程互斥：`run_exclusive` 与 `try_lock` 适合命令单实例这类「同一时刻只跑一份」、偶发重复可以接受的场合。`run_exclusive` 在工作结束后立即释放锁，先后到达的两次重复提交会各执行一次，防重复提交因此按时间窗去重，写法见下文。Redis 后端全集群互斥，进程内后端只在本进程内，每个命令进程各有一份，启动档命令进程里第一次在进程内后端上取锁时写一条 `warn`，提示设 `cache.backend = "redis"`。锁与缓存值分开存放：只按自己的 `ttl` 到期，不受 `time_to_idle`、容量淘汰、`invalidate` 与 `invalidate_all` 影响，释放锁只有 `release`。`ttl` 只在进程崩溃、来不及释放时兜底。锁没有 fencing token：持有者停顿超过 `ttl` 后别人可以取得同一把锁，Redis 主节点故障切换或 `noeviction` 以外的淘汰策略也可能丢失锁（见 [Redis 后端](#redis-后端)）。正确性依赖互斥的场合（扣库存、单 owner 状态）用 Resident 单 owner 串行，或数据库的唯一约束与行锁。
- 按标签批量失效（对应 Laravel 的 `Cache::tags(..)->flush()`）：`cache.tags(&["user:7"])` 返回 `TaggedCache`，有 `get`、`insert`、`insert_with_ttl` 与 `get_or_compute_json`，`invalidate()` 一次失效这些标签下的全部值。每个标签在 cache 里存一份随机代次，读写的 key 内嵌所有标签的当前代次；`invalidate()` 给每个标签写一份新代次，旧代的 key 不再被读到，按各自的期限过期。标签的顺序与重复不影响结果；带标签与不带标签的 key 互不可见。代次的期限是 `TAG_GENERATION_TTL`（7 天），每次读写不续期；代次丢失（过期、容量淘汰、`time_to_idle`、`invalidate_all`）时重新生成，旧 key 随之不可见，只损失命中率，不会让已失效的值重新可见。因此标签下条目的期限超过 7 天时，命中率以 7 天为界。两种后端结论一致，Redis 后端对所有进程立即生效；每次读写要先读各标签的代次，标签越少越省。`invalidate()` 部分标签失败时返回错误，重试是幂等的；代次读不到时 `get_or_compute_json` 照常计算。清空整个 cache 用 `invalidate_all`。
- 过期后先返回旧值并后台刷新（对应 Laravel 的 `Cache::flexible`）用 `get_or_compute_stale`：值前带 8 字节新鲜期限，后端期限取 `stale`。读到旧值时，由 plugin 的受管任务组重算一次，drain 时等待它结束；同一个 key 同一时刻只有一份刷新，靠刷新锁 `stale:<key>`（`try_lock`，上限 60 秒，刷新结束立即释放，Redis 后端全集群一份）。刷新失败或 `compute` panic 只写 `warn` 并释放锁，不影响 plugin 健康，下一次读取重试；任务组不再接收任务时不刷新，旧值照常返回。不做请求内 memo。

`CacheKey` 是 `Arc<str>`，`CacheValue` 是 `Arc<[u8]>`；进程内后端读取只增加引用计数，不复制 payload。

按用户的固定窗口限额与读穿缓存一个结构的写法：

```rust
use kxed_core::AppErr;
use kxed_plugin_cache::{Cache, CacheError};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Serialize, Deserialize)]
struct Plan {
    name: String,
    seats: u32,
}

/// 每个用户每分钟至多 `limit` 次；`Indeterminate` 时计数可能已加上，不要原样重发。
async fn take_quota(cache: &Cache, user: &str, limit: i64) -> Result<bool, CacheError> {
    let used = cache.increment(format!("quota:{user}"), 1, Duration::from_secs(60)).await?;
    Ok(used <= limit)
}

async fn load_plan(account: &str) -> Result<Plan, AppErr> {
    Ok(Plan { name: format!("{account}-team"), seats: 5 })
}

async fn plan(cache: &Cache, account: &str) -> Result<Plan, AppErr> {
    let key = format!("plan:{account}");
    cache.get_or_compute_json(key, Duration::from_secs(300), || load_plan(account)).await
}
```

handler 里可以直接用 `?` 返回 `CacheError`，状态码按上表；同样的写法在 [plugin-stack 示例](../../examples/plugin-stack/src/cache_usage.rs)里有可运行的测试。

一段工作同一时刻只跑一份（命令单实例对应 Laravel 的 `Isolatable`）时，把工作交给 `run_exclusive`，`None` 就是已有一份在跑：

```rust
use kxed_core::{AppErr, StatusCode};
use kxed_plugin_cache::Cache;
use std::time::Duration;

async fn reconcile_orders() -> Result<u64, AppErr> {
    Ok(0)
}

async fn reconcile_once(cache: &Cache) -> Result<u64, AppErr> {
    let ttl = Duration::from_secs(3_600);
    let Some(reconciled) = cache.run_exclusive("orders:reconcile", ttl, reconcile_orders).await? else {
        return Err(AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "already running").with_code("orders_reconcile_busy"));
    };
    Ok(reconciled)
}
```

`ttl` 取这段工作的最长耗时；命令里返回 503 时以 69 退出，写法见 [运维命令教程](../../docs/guide/09-commands.md#写一条命令)。

HTTP 防重复提交（双击、客户端重发同一表单）按时间窗去重：用 `insert_if_absent` 写一个不主动删除的标记，`window` 内同一个键的后续提交得到 `false`。键里带上调用方身份与表单令牌，不同用户、不同表单互不影响：

```rust
use kxed_core::{AppErr, StatusCode};
use kxed_plugin_cache::Cache;
use std::time::Duration;

async fn admit_submission(cache: &Cache, user: &str, form_token: &str) -> Result<(), AppErr> {
    let key = format!("submit:{user}:{form_token}");
    if !cache.insert_if_absent(key, &b""[..], Duration::from_secs(10)).await? {
        return Err(AppErr::new(StatusCode::CONFLICT, "duplicate submission").with_code("orders_submission_conflict"));
    }
    Ok(())
}
```

标记在提交失败时也保留到 `window` 结束，失败后要允许立即重试时由调用方 `invalidate` 这个键。提交本身是 Task 时改用 Task 的幂等键，见 [幂等键请求头](../../docs/guide/02-http.md#幂等键请求头)。

## Config

| key | default | contract |
|---|---:|---|
| `cache.backend` | `memory` | `memory` 或 `redis`，见上文 |
| `cache.max_capacity_bytes` | `67108864` | `1..=1073741824`，进程内后端按 key 与 value payload bytes 加权 |
| `cache.max_entries` | `65536` | `1..=1048576`，进程内后端限制低 payload 条目的数量 |
| `cache.time_to_live` | `5m` | `null` 或 humantime 时长，范围 `1s`..=`31536000000s` |
| `cache.time_to_idle` | `null` | `null` 或 humantime 时长，范围 `1s`..=`31536000000s` |
| `cache.redis.prefix` | `default` | 1 到 64 字节可打印 ASCII，不含空白与 `:`；共用一个 Redis 的不同应用各用一个前缀，集群内必须一致 |
| `cache.redis.max_value_bytes` | `1048576` | `1..=16777216`，Redis 后端单值上限 |
| `cache.redis.generation_refresh_interval` | `1s` | `100ms..=60s`，其他进程 `invalidate_all` 在本进程生效的最长延迟 |

环境变量按 `KXED__CACHE__REDIS__PREFIX` 这样的双下划线分层。未知键在 section 解析期报错。

进程内后端每条记录至少按 `ceil(max_capacity_bytes / max_entries)` 计重，空 key/value 也不能绕过 entry 上限；key 与 value 合计超过 `max_capacity_bytes` 的写入返回 `ValueTooLarge`。Moka 的 expiry 最大值是 1000 个 365 天，typed config 在构建 cache 前拒绝更大值，配置错误不会变成 startup panic。

## 进程内后端

每条记录在写入时定下绝对期限（`insert` 取 `cache.time_to_live`，带 `ttl` 的方法取 `ttl`），`time_to_idle` 在命中时续期且不越过这个期限，与 Redis 后端同一语义；期限经 Moka 的逐条 `Expiry` 计算，不设全局 TTL。

`try_lock` 的锁不进 Moka，放在进程内一张单独的表里：不计入 `max_capacity_bytes`、`max_entries` 与 `memory_usage()`，不会被容量准入或淘汰丢掉。`release` 与 drop 当场删除；表按到期时刻另建有序索引，取锁时只弹出已到期的条目，不扫描全表。表至多 65536 把同时存活的锁，满时新 key 的 `try_lock` 与 `run_exclusive` 返回 `Unavailable`（503）并写一条 `warn`，已持有的 key 照常返回 `None`，有锁释放或到期后恢复。

Moka 0.12 没有后台线程，maintenance 只由 cache 调用顺带触发；写日志满时 insert 等待 maintenance 发出的就绪事件，而这一通知可能在等待者注册前发出，所有写者都在等时就没有调用方再触发 maintenance。plugin 因此在 start 时登记受管任务 `cache-maintenance`，每 300ms（与 Moka 内部的日志同步间隔相同）执行一次 pending maintenance，insert 的等待最长一个间隔；任务随 plugin stop token 结束。

两轮 drain 期间 cache 照常可读写。shutdown 先 `invalidate_all`，再在退出窗口的十分之一（至少 250ms，不超过剩余 deadline）内执行 pending maintenance；退出后仍持有 `Cache` 的组件读不到旧值，payload 随 maintenance 释放。

## Redis 后端

cache 的 Redis 连接、健康检查与关闭都由 `RedisPlugin` 负责。

- `time_to_live` 与 `time_to_idle` 至少配置一项，两者都为 `null` 时 start 失败：共享 Redis 上不允许无界写入。写入的 `PX` 取两者中较短的一个；设 `time_to_idle` 时每次命中用 `PEXPIRE` 续期，续期不越过写入时按 `time_to_live` 定下的绝对期限，语义与进程内后端相同。带 `ttl` 的写入以 `ttl` 代替 `time_to_live`，`PX` 取 `ttl` 与 `time_to_idle` 中较短的一个。绝对期限按写入进程的墙钟计算，进程间的时钟偏差直接体现为期限偏差。
- 值 key 是 `kxed:cache:<prefix>:<generation>:<key>`，值前是 9 字节头：一字节格式标记（当前格式是 `1`，空值与未命中因此可以区分）加 8 字节绝对期限。读取用 `GETRANGE` 最多取头加上限再加一字节，超过本进程上限的值（别的进程按更大上限写入）按未命中处理，不整条读进内存。
- 格式标记不是 `1`、或头不完整的值按未命中处理，并计入 counter `kxed_cache_value_format_unknown_total`（经 `CacheScope::render_metrics()` 输出，facade 写进 `/metrics`）；`increment` 的计数与不存在的 key 是正常的未命中，不计入。新旧版本混跑时（滚动升级期间两个版本的值格式不同），各自把对方写入的值当未命中：`get` 返回 `None`，`get_or_compute` 照常计算并返回本次的值，但 `insert_if_absent` 遇到已存在的 key 不写入，所以这些 key 的命中率在对方的值过期或被 `insert` 覆盖前下降，不会读到按错误布局解出的值；`touch` 对它们返回 `false`。这个 counter 在升级完成后仍持续增长，说明还有旧版本进程在写，或者另一个应用用同一个 `cache.redis.prefix` 写入了别的格式。
- 锁 key 是 `kxed:cache:<prefix>:lock:<key>`，不带 generation 与值头，值就是持有者令牌，`SET NX PX` 的 `PX` 只取锁的 `ttl`，不受 `time_to_idle` 截短；`invalidate` 与 `invalidate_all` 不碰锁 key。释放与 webhook 撤销标记用的比较后删除脚本按 SHA-1 发 `EVALSHA`，服务端没有缓存这段脚本（重启、`SCRIPT FLUSH`、Cluster 的另一个节点）时回 `NOSCRIPT`，改发一次 `EVAL`。
- `invalidate_all` 对 `kxed:cache:<prefix>:gen` 执行 `INCR`，不 SCAN、不用 hash tag；旧代 key 靠过期自然消失。本进程立即采用新 generation，其他进程最迟在 `cache.redis.generation_refresh_interval` 之后读到。
- `touch` 是一段按 SHA-1 发送的 Lua 脚本，只涉及值 key：读头、判断未到期、改头里的绝对期限与 `PEXPIRE` 在服务端一步完成；标签代次与刷新锁也是单 key 命令，不需要 hash tag。
- 容量由 Redis 的 `maxmemory` 与淘汰策略承担，`max_capacity_bytes` 与 `max_entries` 不作用于 Redis 后端。锁与缓存共用的 Redis 要求 `maxmemory-policy` 为 `noeviction`：内存满时新的写入报错，已有的锁、`insert_if_absent` 标记与 webhook 处理标记不会丢。锁 key 与缓存值都带 `PX`，`allkeys-*` 与 `volatile-*` 两类策略在内存满时都可能在 `ttl` 之前淘汰锁，另一个调用方随即取得同一把锁。
- Redis Cluster 与 Sentinel 都可用（`redis.url` 写法见 `kxed-plugin-redis` README）。每条命令只涉及一个 key，`increment` 的 `MULTI` 也只有同一个 key，generation key 与值 key 落在不同 slot 不影响读写与 `invalidate_all`。
- 主节点故障切换期间，以及应用进程与 Redis（Cluster 或 Sentinel 的全部节点）网络分区期间，调用在 `redis.command_timeout` 内返回 `Unavailable`（`increment` 与 `insert_if_absent` 可能是 `Indeterminate`），切换完成或分区解除后不重启即恢复。Redis 主从复制是异步的，即使用 `WAIT` 也不保证已确认的写入在故障切换后保留（[Redis replication](https://redis.io/docs/latest/operate/oss_and_stack/management/replication/)）：切换前刚写入的值、计数、`insert_if_absent` 的占位与 `try_lock` 的锁可能丢失，另一个调用方随后能再次取得同一把锁，`invalidate_all` 的 generation 也可能回退到旧值，让旧代的值重新可见到它们过期为止。
- 启动回滚与 shutdown 不删 Redis 里的数据：共享 key 属于整个集群，单个进程退出不能清空它。

## N>1 下的进程内 cache

Plugin start 同时发布 `CacheScope`，handler 用 `ctx.cache_scope()?` 取得，`locality()` 为 `ProcessLocal`（进程内后端）或 `Shared`（Redis 后端）。只有 `ProcessLocal` 且 `fabric.allow_process_local` 没有列出 `cache` 时：

| 时机 | 行为 |
| --- | --- |
| start 时 `ProcessTopology` 已 clustered（`fabric.seeds` 非空） | start 失败，错误指向 `cache.backend = "redis"` 与 `fabric.allow_process_local` |
| start 后才被远端成员加入 | 进程继续运行，readiness 不变；写一条 `tracing::warn`，`is_degraded()` 变为 `true`，`kxed_cache_degraded` 变为 1 |

运行期不摘 readiness：集群刚组成时全部进程会同时 unready。facade 的固定 renderer 把 `kxed_cache_degraded` 写进 `/metrics`。

API 文档在本地用 `cargo doc --locked -p kxed-plugin-cache --open` 生成。
