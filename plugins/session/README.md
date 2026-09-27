# kxed-plugin-session

`kxed-plugin-session` 把 Tower Sessions 接入 framework lifecycle 与 `HttpStage::Session`。应用可以直接依赖这个 package、选择内置 store 或传入任意 `SessionStore`，不要求经过 `kxed` facade。直接使用 `kxed-core` 的 `PluginManager` 时，boot 前要调用 `provide_framework_state(ProcessTopology::single_process())`（集群进程改为 `ProcessTopology::cluster()`）；缺少这份 state 时 plugin start 失败，不按 N=1 猜测。facade 自动注入。

```toml
[dependencies]
kxed-core = "0.1"
kxed-plugin-session = { version = "0.1", features = ["memory-store"] }
```

`memory-store` 是默认 feature，`SessionPlugin::new()` 使用带自动 record expiry 的 Moka store。`SessionPlugin::with_store(store)` 接受任何 `SessionStore`，不额外要求 `Clone`；plugin 在 startup 把 store 放入共享 adapter，route graph clone 只增加 `Arc` 引用计数。使用 Redis 时启用 `redis` feature，注册 `kxed-plugin-redis::RedisPlugin` 后使用 `SessionPlugin::redis()`，session store 会复用已建立的官方 Redis pool。

`kxed::plugins::session` 只是同一 package 的便利 re-export。

Plugin start 同时发布 `SessionStoreHandle`。`read(session_id, key)` 从同一受容量约束的 store 读取未过期记录里的一个值，记录不存在或到期返回 `None`。长连接可以用它重新确认 session 是否仍有效，不必沿用 upgrade 时的身份快照。该句柄不创建、延长或恢复 session；读错误必须拒绝依赖此身份的操作。

## Config

| key | default | contract |
|---|---:|---|
| `session.cookie.name` | `id` | 1..=128 bytes 的 HTTP cookie token |
| `session.cookie.domain` | `null` | 最多 253 bytes 的 canonical DNS labels，不接受前导或结尾 `.` |
| `session.cookie.path` | `/` | 最多 1024 bytes 的绝对 cookie path |
| `session.cookie.same_site` | `strict` | `strict`、`lax` 或 `none` |
| `session.cookie.secure` | `true` | `SameSite=None` 时必须为 `true` |
| `session.cookie.http_only` | `true` | 是否禁止 JavaScript 读取 cookie |
| `session.cookie.protection.mode` | `plaintext` | `plaintext`、`signed` 或 `private` |
| `session.expiry.kind` | `on_inactivity` | `on_session_end`、`on_inactivity` 或 `at_unix_timestamp` |
| `session.expiry.seconds` | `86400` | inactivity expiry 为 `1..=31536000` |
| `session.expiry.unix_timestamp` | `null` | 只在 `kind=at_unix_timestamp` 时接受，必须位于未来一年内 |
| `session.max_record_bytes` | `16384` | 每条 serialized `Record` 为 `256..=1048576` bytes |
| `session.memory.max_capacity` | `16384` | Moka memory store 的 record 数为 `1..=1000000` |
| `session.always_save` | `false` | 未修改 record 是否也写回并刷新 cookie |
| `session.allow_process_local_in_cluster` | `false` | `true` 时不再对 N>1 的进程内 store 发降级告警 |

`session.expiry` 与 `session.cookie.protection` 的随附字段必须与各自的 `kind` 和 `mode` 匹配：`expiry.unix_timestamp` 只在 `kind=at_unix_timestamp` 时接受，两个子树里任何拼错的 key 都在 section 解析期报错，不被静默忽略。

绝对 expiry 必须位于 startup 之后一年内。`__Secure-` cookie 强制 `secure=true`；`__Host-` cookie 还强制 `path=/` 且禁止 domain。signed 与 private key 使用标准 Base64，encoded material 最多 4096 bytes，decoded key 至少 64 bytes。无效 key 在 HTTP transform 注册前失败，错误不会输出 secret。

`plaintext` cookie 只携带随机 opaque session id，session data 始终保存在 server-side store。需要 cookie 完整性或机密性时使用 `signed` 或 `private`。默认同时启用 `Secure`、`HttpOnly` 与 `SameSite=Strict`。

## Record 与 memory 边界

所有内置或 custom store 都包在 record boundary adapter 中。create、save 与 load 会用无中间 serialized buffer 的 counting writer 检查 `session.max_record_bytes`；超限 write 返回 store encode error，Tower Sessions 将请求转换为 `500` 且不发送 session cookie。backend 返回的超限 record 不交给调用方：adapter 从 backend 删除它并按 session 不存在处理，Tower Sessions 随后为该请求换发新 session id；删除失败时返回 store error。这样收紧 `session.max_record_bytes` 或滚动升级期间上限不一致时，受影响用户丢失旧 session 数据但可以重新登录，不会在 record 到期前持续失败。

`SessionPlugin::new()` 的 Moka mode 还要求 `memory.max_capacity * session.max_record_bytes <= 268435456`。这个组合门禁限制可驻留的逻辑 payload 上界，避免两个单独合法值组合成失控的 process memory。Moka 根据每条 `Record.expiry_date` 清除过期项；它是单进程非持久 store。达到容量后淘汰最久未访问的 session，新建的 session 总会写入，已下发的 cookie 不会读不到自己的记录。`MokaStore` 由本 crate 提供，构造方式与 `tower-sessions-moka-store` 相同，但固定使用 LRU 淘汰，不使用 Moka 默认的 TinyLFU 准入。Redis 与 custom store 不读取 `memory.max_capacity`，但仍执行共同的 `session.max_record_bytes` 门禁。

LRU 不区分匿名与已登录 session。任何会为无 cookie 请求新建 session 的路由（例如写入 CSRF token 的登录页）都让未认证客户端每请求占用一条记录；约 `memory.max_capacity` 次这样的请求就能把最近未访问的已登录 session 全部淘汰，这些用户随后按匿名处理，`kxed_session_evicted_total` 随之增长。Moka store 因此只适用于开发、测试和可接受这一风险的单进程部署。面向公网的生产部署使用 `SessionPlugin::redis()` 或其他按记录 expiry 保留、不按容量淘汰的共享 store，并在入口对新建 session 的路由限流。

## Metrics

Plugin start 发布 `SessionMetrics`。`kxed_session_evicted_total` 统计 `SessionPlugin::new()` 的 Moka store 因容量淘汰的 session，不含到期与显式删除；Moka 在后续读写的维护步骤里结算淘汰，计数随之推进。`SessionPlugin::with_store()` 与 `SessionPlugin::redis()` 的淘汰由各自 backend 负责，这个计数保持 0；直接使用 `MokaStore` 时可读 `MokaStore::evicted()`。`kxed_session_record_reject_total{op}` 统计 record boundary adapter 的拒绝：`op="write"` 是 create 或 save 超过 `session.max_record_bytes`，`op="load"` 是 backend 返回超限 record 并被删除。`render_metrics()` 输出这两个 family，零值也输出；启用 kxed facade 的任一 session feature 时固定 renderer 把它写进 `/metrics`。

## N>1 下的降级判定

Plugin start 发布 `SessionStoreScope`。`locality` 由构造入口决定：`SessionPlugin::new()` 是 `ProcessLocal`，`SessionPlugin::redis()` 是 `Shared`，`SessionPlugin::with_store()` 是 `CallerDefined`。只有 `ProcessLocal` 且框架注入的 `ProcessTopology` 为 clustered、且 `session.allow_process_local_in_cluster` 为 `false` 时 `is_degraded()` 才为 `true`，并发出一条 `tracing::warn`，说明请求落到别的进程会拿到空 session。改用集群可读 store，或把该开关置 `true` 承认每进程 session 是有意为之。

## Ownership 与 lifecycle

Session plugin 不创建脱离 framework 的后台 task。成功 startup 后，HTTP pipeline 共同拥有 store；startup 失败会直接丢弃尚未发布的 transform 与 store。composition host 必须按 core lifecycle 合同先停止 HTTP admission 并释放 route graph，再关闭 PluginManager。Redis connection task 与 pool 的 health、drain 和 shutdown 由 `RedisPlugin` 负责，capability dependency 负责 hook 排序。

handler 直接使用 Tower Sessions extractor 与 API：

```rust
use kxed_plugin_session::{tower_sessions, Session};

async fn handler(session: Session) -> Result<String, tower_sessions::session::Error> {
    let count = session.get::<u64>("count").await?.unwrap_or(0);
    session.insert("count", count + 1).await?;
    Ok(count.to_string())
}
```

Redis store 的签发、读回与 record 门禁是 ignored 测试：把 `KXED_TEST_SESSION_REDIS_URL` 指向专用 Redis 或 Valkey，运行 `cargo test --locked -p kxed-plugin-session --features redis -- --ignored`。

API 文档：https://docs.rs/kxed-plugin-session
