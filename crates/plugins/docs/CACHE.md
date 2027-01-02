# 缓存与互斥锁

[官方插件](README.md)

通过 `cache.backend` 选择存储。单进程用内存，多进程共享数据用 `cache-redis` 或 `cache-sql`。SQL 还需启用数据库驱动。

## 快速接入

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["cache", "cache-redis"] }
```

单机默认使用内存。多个进程共享 Redis 时，在 `config` 目录下分别配置连接和缓存后端。

```toml
# config/redis.toml
url = "redis://127.0.0.1:6379"
```

```toml
# config/cache.toml
backend = "redis"
time_to_live = "5m"
```

在应用中注册 `CachePlugin::new()`，并在业务 Procedure 中调用 `ctx.cache()?` 进行 JSON 读穿缓存：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::cache::CachePlugin;
use kxed::plugins::redis::RedisPlugin;
use kxed::prelude::*;
use std::time::Duration;

#[derive(Serialize, Deserialize, Validate, ToSchema)]
pub struct GreetingInput {
    #[garde(length(min = 1))]
    pub user: String,
}

#[query(name = "users.greeting", get = "/api/greeting/{user}")]
pub async fn greeting(ctx: &AppCtx, input: GreetingInput) -> Result<String, AppErr> {
    let user = input.user;
    let key = format!("greeting:{user}");
    ctx.cache()?
        .get_or_compute_json(key, Duration::from_secs(60), || async {
            Ok::<_, AppErr>(format!("Hi, {user}"))
        })
        .await
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(RedisPlugin::new())
        .plugin(CachePlugin::new())
        .run()
        .await
}
```

## 读写缓存与并发控制

### `Cache` 句柄

通过 `ctx.cache()?` 获取句柄，所有错误变体均可直接用 `?` 转为 `AppErr`：

| 场景分类 | 方法 | 行为说明 |
| --- | --- | --- |
| 基础读写与失效 | `get(key)`、`insert(key, val)`、`insert_with_ttl(key, val, ttl)`、`touch(key, ttl)`、`invalidate(key)`、`invalidate_all()` | 读写字节切片或调整存活期；`invalidate_all()` 在 Redis 上递增代次键让旧键失效，其他节点最多经过 `cache.redis.generation_refresh_interval`（默认 1 秒）读到新代次 |
| 读穿与旧值后台刷新 | `get_or_compute(key, ttl, f)`、`get_or_compute_json(key, ttl, f)`、`get_or_compute_stale(key, fresh, stale, f)` | 未命中时执行闭包回填（缓存后端故障时自动降级直算返回，不阻断读请求）；`get_or_compute_json` 遇到无法解码的旧结构时仅条件替换读到的那一份，计算期间已被并发覆盖的新值会保留并返回，被删除时不会回写旧结果；`stale` 在 `fresh..stale` 窗口内立即返回旧值并单飞后台异步重算 |
| 按标签批量失效 | `tags(&["user:7", ..])` | 返回 `TaggedCache`（含 `get`、`insert`、`get_or_compute_json` 与 `invalidate()`），调用 `invalidate()` 使该标签下全部缓存失效 |
| 原子计数与条件占位 | `increment(key, delta, ttl)`、`insert_if_absent(key, val, ttl)`、`once(&hook, future)` | 固定窗口限额计数、表单时间窗防重提交，以及按 `VerifiedWebhook` 自动去重执行一次（失败自动回滚占位） |
| 互斥锁 | `run_exclusive(key, ttl, work)`、`try_lock(key, ttl)`、`block(key, ttl, wait)` | 同一 key 同一时刻仅运行一份任务（如 CLI 命令单实例执行）；`CacheLock` 支持 `release()` 或跨内部通道 `into_owner` / `restore_lock` |

常用模式代码示例（固定窗口配额、JSON 读穿、单实例互斥与防表单双击重复提交）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppErr, StatusCode};
use kxed_plugins::cache::{Cache, CacheError};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Serialize, Deserialize)]
struct Plan {
    name: String,
    seats: u32,
}

async fn take_quota(cache: &Cache, user: &str, limit: i64) -> Result<bool, CacheError> {
    let used = cache.increment(format!("quota:{user}"), 1, Duration::from_secs(60)).await?;
    Ok(used <= limit)
}

async fn load_plan(cache: &Cache, account: &str) -> Result<Plan, AppErr> {
    cache
        .get_or_compute_json(format!("plan:{account}"), Duration::from_secs(300), || async {
            Ok(Plan { name: format!("{account}-team"), seats: 5 })
        })
        .await
}

async fn reconcile_once(cache: &Cache) -> Result<u64, AppErr> {
    let Some(done) = cache.run_exclusive("orders:reconcile", Duration::from_secs(3600), || async { Ok::<_, AppErr>(42) }).await? else {
        return Err(AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "already running").with_code("orders_reconcile_busy"));
    };
    Ok(done)
}

async fn prevent_double_submit(cache: &Cache, user: &str, token: &str) -> Result<(), AppErr> {
    if !cache.insert_if_absent(format!("submit:{user}:{token}"), &b""[..], Duration::from_secs(10)).await? {
        return Err(AppErr::new(StatusCode::CONFLICT, "duplicate submission").with_code("orders_submission_conflict"));
    }
    Ok(())
}
```

缓存锁独立于普通缓存项，容量淘汰和 `invalidate_all` 都不会释放它。持有者用 `renew(ttl)` 延长租约或用 `release()` 提前释放。返回 `false` 表示锁已过期或已被接管，停止依赖该锁的后续写入。

任务可能超过租期时，保留 `lock.spawn_renewal(ttl)` 返回的续租守卫。它每隔约三分之一租期续租一次，间隔至少 1 毫秒。用 `is_lost()` 或 `lost().await` 观察失锁，丢弃守卫即停止续租。锁本身没有递增的持有者编号。需要拒绝旧持有者迟到写入时，结合[数据库条件写入](SEAORM.md#接管后的条件写入)或行锁。

仅想在一段时间内抑制重复触发时，用 `cache.try_cooldown(key, duration)`。首次取得返回 `true`，冷却期内再次调用返回 `false`。用 `cooldown_remaining` 查看剩余时间，`clear_cooldown` 提前解除。需要分开管理多个业务空间时，使用 `cache.cooldown().with_namespace(...)`。

### 有序集合

`cache.sorted(name)`（或指定集群同槽分组的 `cache.sorted_in(group, name)`）返回排行榜句柄 `SortedSet`，在内存、Redis 与 SQL 三种内置后端（以及实现对应方法的自定义 `CacheBackend`）上提供一致的 `i64` 分数排序语义（高分在前，同分按成员名字典序升序）：

- **支持方法**：`add`、`add_many`、`replace_all`、`incr`、`top`、`range`、`rank`、`around`、`score`、`len`、`is_empty`、`remove`、`expire` 与 `clear`。排行榜键不带代次号，`Cache::invalidate_all` 清不掉它，清空榜单用 `SortedSet::clear`。

下面每分钟最多为一个成员记一次分，再取他前后各两名。

<!-- 不编译：放在处理函数里，member 是成员编号字符串 -->
```rust,ignore
let cache = ctx.cache()?;
let board = cache.sorted("weekly-points");
if cache.try_cooldown(&format!("points:{member}"), Duration::from_secs(60)).await? {
    board.incr(&member, 10).await?;
}
let neighbors = board.around(&member, 2).await?;
```

- `rank` 从 0 计数，`around` 返回的名次从 1 计数。
- `around` 在成员不在榜上时返回 `None`。
- 从数据库重算整张榜时用 `replace_all(&entries, ttl)`，读者不会看到写到一半的榜。`ttl` 传 `None` 会清掉原有期限。
- 冷却一旦取得就开始计时。后面的写入失败时，用 `clear_cooldown` 放行下一次。

进程内排行榜使用顺序统计 B+ 树维护排序与名次，支持对数时间的名次定位与邻域查询。首次写入把榜名计入容量，后续按新增成员的字节长度与固定开销增量维护 `memory_usage`。

### 缓存匿名 HTTP 响应

开启 `cache-http`。读路由挂 `response_cache(cache, config)`。需要主动失效时，先构造 `ResponseCache::new(cache, config)`，挂载它的 `layer()` 后保留控制句柄。

| 判定 | 默认行为 |
| --- | --- |
| 请求 | GET 与 HEAD 共用正文，HEAD 命中时只回响应头。携带 Authorization 或未声明可忽略的 Cookie 时绕过 |
| 缓存键 | 包含路径、查询条件和配置的请求头，默认区分 `Accept-Language`、`Accept-Encoding`。出现未知查询参数时绕过 |
| 响应 | 只缓存 200，正文上限 2 MiB，默认有效期 60 秒。含 `Set-Cookie`、私有或禁存指令、`Vary: *`、事件流时不存储 |
| 命中 | `X-Cache` 区分 `HIT`、`MISS`、`BYPASS` 和 `STALE`。已缓存内容支持 `ETag` 与 `If-None-Match` |

用 `allow_query_params` 把影响内容的参数纳入缓存键。仅对不影响内容的追踪参数使用 `ignore_query_params`。`ignore_cookies` 也只适合不参与身份、语言或页面个性化的 Cookie。其他影响内容的请求头通过 `vary_headers` 显式列出。

`ResponseCacheConfig::tags` 为一组页面关联标签，更新业务数据后用 `invalidate_tag` 使该组失效，或用句柄的 `invalidate_all` 清除整个响应命名空间。`stale_if_error` 允许上游失败时在指定时间窗口内使用旧内容。可对照[请求与响应边界测试](../src/cache/http/tests/mod.rs)。

### HTTP 路由级幂等中间件（`cache-http`）

写路由使用 `IdempotencyLayer` 或 `idempotency(cache, config)`。默认保护 POST、PUT、PATCH 和 DELETE。未带 `Idempotency-Key` 时默认继续执行，需要强制提供时开启 `with_require_key(true)`。键最长 256 字节。

| 判定 | 处理方式 |
| --- | --- |
| 首次执行 | 写入默认 60 秒的在途标记，执行处理器，默认保留已完成响应 24 小时 |
| 同键、同指纹、已完成 | 返回已缓存的响应，`Idempotency-Replayed: true` |
| 同键、同指纹、仍在执行 | 409 `cache_idempotency_in_flight_conflict`，默认返回 `Retry-After: 1` 与可用的操作编号 |
| 同键、不同指纹 | 409 `idempotency_conflict`。改动业务内容后要使用新的键 |
| 无法领取在途标记 | 存储错误默认返回 503。允许未去重执行时才考虑 `with_fail_open(true)` |

处理器可提取 `IdempotencyKey`、`Option<IdempotencyKey>` 或 `Extension<IdempotencyKey>`。用 `raw()` 读取原键，`scoped()` 读取隔离后的键，`operation_id()` 关联执行记录。首次执行和已完成重放会附带 `Idempotency-Operation-Id`。读到缺少编号的旧版记录时省略该头。

- 默认使用请求上下文中的身份隔离键。`with_key_scope_extractor` 可从可信的请求扩展中提取业务范围，返回 `None` 时回退到默认规则。自定义范围最长 512 字节，不允许纯空白或控制字符。
- 默认按请求方法、路径及查询串、完整正文计算 BLAKE3 指纹。用 `with_fingerprinter` 自定义时，应覆盖所有会改变业务结果的字段。仅比较正文长度无法区分不同金额的同长度请求。
- `with_conflict_formatter` 接收 `IdempotencyConflict::InFlight` 或 `PayloadMismatch`。可以按业务协议渲染错误，或调用 `default_response()` 保留默认响应。详见[自定义范围与冲突响应测试](../src/cache/idempotency/tests_custom.rs)。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::http::{Router, post};
use kxed_plugins::cache::{idempotency, Cache, IdempotencyConfig, IdempotencyKey};

fn routes(cache: Cache) -> Router {
    let config = IdempotencyConfig::new()
        .with_namespace("payments")
        .with_require_key(true);

    Router::new()
        .route(
            "/payments",
            post(|key: IdempotencyKey| async move {
                format!("operation={}", key.operation_id())
            }),
        )
        .layer(idempotency(cache, config))
}
```

默认请求和响应缓冲各为 1 MiB。请求超限在进入业务处理器前返回 `cache_idempotency_body_too_large`。响应超限会释放在途标记并返回 500 `cache_idempotency_response_too_large`，此时业务可能已完成。默认 5xx 也不保存重放结果。先核对业务记录再重试。

将 `with_in_flight_ttl` 设得足以覆盖最慢的正常请求。多实例要使用共享存储。涉及扣款或发货时，仍需在业务表中按操作编号或业务唯一键检查重复。

## 配置

| 配置键 | 默认值 | 约束 |
|---|---:|---|
| `cache.backend` | `memory` | `memory`（进程内 Moka）、`database` / `sql`（需开启 `cache-sql` 并注册 `SeaOrmPlugin`）或 `redis` / `valkey`（需开启 `cache-redis` 并注册配置了 `redis.url` 的 `RedisPlugin`） |
| `cache.max_capacity_bytes` | `67108864` | 普通缓存与进程内排行榜各有此权重上限，默认各 64 MiB，范围 `1..=1073741824`。`memory_usage` 统计两者的权重之和，实际内存还包括索引等开销 |
| `cache.max_entries` | `65536` | 内存后端最大条目数上限，范围 `1..=1048576` |
| `cache.time_to_live` | `5m` | 默认绝对过期时间，`null` 或 `1s..=31536000000s`（Redis 后端下与 `time_to_idle` 至少配一项） |
| `cache.time_to_idle` | `null` | 空闲未访问过期时间，`null` 或 `1s..=31536000000s`（命中续期但不越过绝对 `time_to_live`） |
| `cache.redis.prefix` | `default` | Redis 键命名空间前缀（`1..=64` 字节不含 `:` 的可打印 ASCII，集群内各节点必须一致） |
| `cache.redis.max_value_bytes` | `1048576` | Redis 后端单条缓存值大小上限（默认 1 MiB），范围 `1..=16777216` |
| `cache.redis.generation_refresh_interval` | `1s` | 本机缓存 `invalidate_all` 全局代次号的刷新间隔，范围 `100ms..=60s` |

## 运行期边界与后端实现细节

### 错误分类（`CacheError`）

| 变体 | 触发条件 | HTTP 状态码与重试语义 |
| --- | --- | --- |
| `Unavailable` | 请求发出前连接中断/队列满，或进程内锁表（上限 65,536 把）已满 | 503 `cache_unavailable`，`NotExecuted`（未执行，可安全重发） |
| `LockTimeout` | `block(key, ttl, wait)` 等待期满仍未拿到互斥锁 | 503 `cache_lock_timeout`，`NotExecuted` |
| `Indeterminate` | `increment` 或 `insert_if_absent` 发出后超时断连，服务端可能已落盘 | 504 `cache_indeterminate`，`Indeterminate`（非幂等累加不要直接重发） |
| `KeyTooLarge` / `ValueTooLarge` | 键超过 `MAX_KEY_BYTES`（1024 字节）或值超过后端容量上限 | 400 `cache_key_too_large` / 413 `cache_value_too_large`，`Settled` |
| `NotACounter` | 对普通缓存值键调用 `increment` 或 `i64` 溢出 | 409 `cache_type_mismatch`，`Settled` |
| `InvalidArgument` | 操作收到无效参数，例如 SQL 后端的表名前缀不合法 | 400 `cache_invalid_argument`，`Settled` |

### 进程内后端与多实例检查

- `memory` 后端读取时返回 `Arc<[u8]>`，不复制数据。后台受管任务每 300ms 处理一次 Moka 维护队列。互斥锁单独存放在按到期时间排序的表里，不占普通缓存容量。不经 `kxed` 主包、直接用 `kxed-core` 搭建宿主时，要在启动前注入 `ProcessTopology`。
- 配置了 `fabric.discovery.mode` 或 `fabric.seeds` 启动多实例集群时，如果仍是 `cache.backend = "memory"`，且 `fabric.allow_process_local` 没有列出 `cache`，启动直接报错。运行期动态组网时不报错，框架把 `/metrics` 中的 `kxed_cache_degraded` 置 1 并写一条警告日志。后端对比见[扩容指南](../../../docs/how-to/SCALING.md#cache-后端对照)。

### Redis 后端

- `cache.backend = "redis"` 接受别名 `"valkey"`，支持单机、主备、Sentinel 和 Cluster 四类拓扑。若存互斥锁、Webhook 去重标记或排行榜有序集合，必须设置 `maxmemory-policy noeviction`。
  - `cache.redis.prefix` 经 `escape_hash_tag` 转义，避免前缀中的 `{}` 抢占 hash tag。
  - 读写、计数、锁、标签代次和 `invalidate_all` 均为单键操作；`increment` 使用单键原子 Lua 脚本（`SET NX PX` + `INCRBY` + 字符串读回保留 64 位整数精度），在 Cluster 下单次往返完成。`invalidate_all` 递增 `kxed:cache:<prefix>:gen`。仅 `sorted_in(group, name)` 用 `{group}` hash tag。
  - `GETRANGE` 限制读取字节数。版本不匹配的旧值视为未命中，计入 `kxed_cache_value_format_unknown_total`。
- **SQL 后端（`cache-sql`）**：`cache.backend = "database"`（别名 `"sql"`）复用 `SeaOrmPlugin` 连接，兼容 SQLite、PostgreSQL 与 MySQL；启动时自动幂等建表（`kxed_cache_entries`、`kxed_cache_locks`、`kxed_cache_meta`、`kxed_cache_sorted_sets`），也可将 `cache_migrations()` 并入应用 `Migrator::migrations()` 统一管理。`OtpPlugin` 与 `DeviceLeasePlugin` 复用 `Cache` 时天然支持 SQL 后端。
