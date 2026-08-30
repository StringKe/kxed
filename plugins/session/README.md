# kxed-plugin-session

`kxed-plugin-session` 把 Tower Sessions 接入 framework lifecycle 与 `HttpStage::Session`。应用可以直接依赖这个 package、选择内置 store 或传入任意 `SessionStore`，不要求经过 `kxed` facade。

```toml
[dependencies]
kxed-core = "0.1"
kxed-plugin-session = { version = "0.1", features = ["memory-store"] }
```

`memory-store` 是默认 feature，`SessionPlugin::new()` 使用带自动 record expiry 的 Moka store。`SessionPlugin::with_store(store)` 接受任何 `SessionStore`，不额外要求 `Clone`；plugin 在 startup 把 store 放入共享 adapter，route graph clone 只增加 `Arc` 引用计数。使用 Redis 时启用 `redis` feature，注册 `kxed-plugin-redis::RedisPlugin` 后使用 `SessionPlugin::redis()`，session store 会复用已建立的官方 Redis pool。

`kxed::plugins::session` 只是同一 package 的便利 re-export。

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
| `session.max_record_bytes` | `16384` | 每条 serialized `Record` 为 `256..=1048576` bytes |
| `session.memory.max_capacity` | `16384` | Moka memory store 的 record 数为 `1..=1000000` |
| `session.always_save` | `false` | 未修改 record 是否也写回并刷新 cookie |

绝对 expiry 必须位于 startup 之后一年内。`__Secure-` cookie 强制 `secure=true`；`__Host-` cookie 还强制 `path=/` 且禁止 domain。signed 与 private key 使用标准 Base64，encoded material 最多 4096 bytes，decoded key 至少 64 bytes。无效 key 在 HTTP transform 注册前失败，错误不会输出 secret。

`plaintext` cookie 只携带随机 opaque session id，session data 始终保存在 server-side store。需要 cookie 完整性或机密性时使用 `signed` 或 `private`。默认同时启用 `Secure`、`HttpOnly` 与 `SameSite=Strict`。

## Record 与 memory 边界

所有内置或 custom store 都包在 record boundary adapter 中。create、save 与 load 会用无中间 serialized buffer 的 counting writer 检查 `session.max_record_bytes`；超限 write 返回 store encode error，Tower Sessions 将请求转换为 `500` 且不发送 session cookie。backend 返回的超限 record 以 decode error fail closed。

`SessionPlugin::new()` 的 Moka mode 还要求 `memory.max_capacity * session.max_record_bytes <= 268435456`。这个组合门禁限制可驻留的逻辑 payload 上界，避免两个单独合法值组合成失控的 process memory。Moka 根据每条 `Record.expiry_date` 清除过期项；它是单进程非持久 store。Redis 与 custom store 不读取 `memory.max_capacity`，但仍执行共同的 `session.max_record_bytes` 门禁。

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

API 文档：https://docs.rs/kxed-plugin-session
