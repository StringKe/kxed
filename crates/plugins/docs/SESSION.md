# 会话管理

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

为 HTTP 管线提供安全的会话管理，支持服务端存储（仅落盘会话 ID 的 SHA-256 摘要）与无服务端 AEAD 加密 Cookie 会话（`session.backend = "cookie"`），内置一次性闪存（Flash）、表单校验失败回显、同步器 CSRF 令牌、并发会话锁及基于 `app.name`/`app.slug` 的统一前缀隔离。实战配合见 [认证教程](../../../docs/guide/07-auth.md)。

## 快速接入

在 `Cargo.toml` 开启主包 `kxed` 的 `session` 特性（生产多实例共享可选 `session-redis` 或任一 `seaorm-*` 数据库特性；独立组装可依赖 `kxed-plugins = { version = "0.0.19-alpha", features = ["session"] }`）：

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["session", "session-redis", "redis"] }
```

在应用配置文件中选择存储后端（单机开发默认 `memory`，无需额外配置；多实例切换 `backend` 即可，业务代码零改动）：

```toml
[redis]
url = "redis://127.0.0.1:6379"

[session]
backend = "redis"
```

在应用中注册 `SessionPlugin::new()`，并在路由 handler 中直接提取 `Session` 读写类型化数据：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::redis::RedisPlugin;
use kxed::plugins::session::{Session, SessionPlugin};
use kxed::prelude::*;

async fn visit(session: Session) -> Result<String, AppErr> {
    let views = session.get::<u64>("views").await?.unwrap_or(0) + 1;
    session.insert("views", views).await?;
    Ok(format!("views: {views}"))
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(RedisPlugin::new())
        .plugin(SessionPlugin::new())
        .routes(|router| {
            router.route("/visit", get(visit));
        })
        .run()
        .await
}
```

子 crate 独立接入最小示例：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::AppErr;
use kxed_plugins::session::{Session, SessionPlugin};

fn sessions() -> SessionPlugin {
    SessionPlugin::new()
}

async fn handler(session: Session) -> Result<String, AppErr> {
    let count = session.get::<u64>("count").await?.unwrap_or(0);
    session.insert("count", count + 1).await?;
    Ok(count.to_string())
}
```

四种内置存储后端对照：

| `session.backend` | 存储实现 | 所需主包 feature 与前置插件 |
|---|---|---|
| `memory`（默认） | 进程内有界双池 `MemorySessionStore`（自动隔离已登录与匿名容量） | `session`（开箱即用，仅限单实例） |
| `redis` | `RedisSessionStore`，复用 `RedisPlugin` 连接池（配 `app.name`/`app.slug` 时键前缀自动用 `<slug>:session:`） | `session-redis`（或 `cluster-backends`），注册 `RedisPlugin` 并配 `redis.url` |
| `database` | `SqlSessionStore`，复用 `SeaOrmPlugin` 连接池并在启动期自动建表 | `session` 加任一 `seaorm-*`，注册 `SeaOrmPlugin` |
| `cookie` | 无服务端存储，AES-256-GCM 加密客户端 Cookie 会话（受 4 KiB 限制） | `session`，须配置 `app.key` 或 `session.cookie.protection.key` |

若连接不归 `SeaOrmPlugin` 管理或需接入自定义存储，可分别调用 `SessionPlugin::sql(store)` 或 `SessionPlugin::backend(custom)`（此时不得在配置文件中再写 `session.backend`）。

## 常用业务场景

### 闪存与表单回显

闪存数据只保留到下一次访问会话的请求结束（静态资源与健康探针不碰会话、不消耗闪存），非常适合服务端渲染（SSR）站点的操作提示与表单错误回填：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use axum::response::Redirect;
use kxed_core::{AppErr, Form, StatusCode};
use kxed_plugins::session::{FlashedInput, Session};

#[derive(serde::Deserialize, serde::Serialize)]
struct Signup {
    username: String,
}

async fn submit(session: Session, Form(input): Form<Signup>) -> Result<Redirect, AppErr> {
    if input.username.len() < 3 {
        let error = AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid input")
            .with_field_error("username", "length is lower than 3");
        session.flash_input(&input, &error).await?;
        return Ok(Redirect::to("/signup"));
    }
    session.flash("notice", "welcome aboard").await?;
    Ok(Redirect::to("/"))
}

async fn signup_page(session: Session) -> Result<String, AppErr> {
    let flashed: Option<FlashedInput<Signup>> = session.take_input().await?;
    Ok(match flashed {
        Some(FlashedInput { input, errors }) => format!("{} {:?}", input.username, errors.get("username")),
        None => String::new(),
    })
}
```

- **通用闪存**：`session.flash(key, val)` 写入，`session.take_flash::<T>(key)` 取出并清除；若后续处理返回 5xx，本次会话不保存，闪存原样保留供用户刷新重试。
- **敏感字段自动脱敏**：`flash_input(&input, &error)` 自动剔除任何字段名含 `password`（忽略大小写，支持嵌套结构）的值，绝不把明文密码写进存储或回填到 HTML；其他敏感字段（如卡号）可用 `flash_input_except(&input, &error, &["card_number"])` 追加剔除。

### CSRF token

除 `SecurityPlugin` 默认提供的无状态 Origin / Fetch Metadata 防线外，需要隐藏表单字段同步器令牌时可直接使用 `CsrfToken`、`verify_csrf` 与 `RequireCsrfHeader`：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppErr, Form};
use kxed_plugins::session::{verify_csrf, CsrfToken, RequireCsrfHeader, Session};

async fn edit_page(CsrfToken(token): CsrfToken) -> String {
    format!(r#"<form method="post"><input type="hidden" name="csrf" value="{token}"></form>"#)
}

async fn submit(session: Session, Form(form): Form<std::collections::HashMap<String, String>>) -> Result<&'static str, AppErr> {
    verify_csrf(&session, form.get("csrf").map(String::as_str).unwrap_or_default()).await?;
    Ok("saved")
}

async fn api_write(_: RequireCsrfHeader) -> &'static str {
    "saved"
}
```

- **常量时间核验与错误码**：每个会话生成唯一的 64 位十六进制随机令牌存于 `kxed.csrf`；脚本请求也可放在 `X-CSRF-Token` 请求头由 `RequireCsrfHeader` 校验。缺失或不匹配返回 403 `csrf_token_mismatch`，存储或随机源故障返回 503 `csrf_unavailable`。
- **登录轮换与跨域注意**：用户登录后会话 ID 轮换并清空匿名数据，登录前页面渲染的旧表单令牌随之失效；跨域发送 `X-CSRF-Token` 时须确保 `security.cors.allow_headers` 保留 `"x-csrf-token"`。

### 会话锁

同一浏览器的并发请求默认各自读取并覆盖写回会话。购物车结算、分步向导等需要严格串行读写会话数据的路由，可挂载 `session_block(lease_duration, wait)` 中间件（内存、Redis 与 SQL 三种内置后端均原生支持）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::AppErr;
use kxed_plugins::session::{session_block, Session};
use std::time::Duration;

async fn add_to_cart(session: Session) -> Result<String, AppErr> {
    let count = session.get::<u64>("cart_items").await?.unwrap_or(0) + 1;
    session.insert("cart_items", count).await?;
    Ok(count.to_string())
}

let router = axum::Router::<()>::new().route(
    "/cart",
    axum::routing::post(add_to_cart).layer(session_block(Duration::from_secs(10), Duration::from_secs(5))),
);
```

- **等待与超限状态码**：携带 Cookie 的请求按 `SessionKey` 退避轮询获取租约，保存完毕（或超时取消/panic）立即释放；超出 `wait` 未拿到锁返回 429 `session_busy`（附 `Retry-After: 1`），后端故障返回 503 `session_unavailable`。
- **时长约束与可重入**：`lease_duration` 应大于该路由最大执行耗时（上限 1 小时，传 0 启动报错）；外层路由组与内层路由重复挂载 `session_block` 时自动识别重入放行，但切勿在 handler 内携带同一 Cookie 通过 HTTP 回调本应用另一条挂锁路由。

### 持久期限

调用 `persist_until(&session, until)` 可将当前会话记录与 Cookie `Max-Age` 固定维持到指定时刻，后续常规读写保存不会将其缩回 `session.expiry`（`AuthPlugin` 的「记住我」功能即基于此原语实现）。

### 统一应用前缀

同一主域部署多个 kxed 应用时，只需配置 `[app]` 的 `name` 或 `slug`（集群内须一致），框架自动派生确定性前缀并应用于 Cookie 与默认存储命名空间：

- **派生规则**：显式 `app.slug` 优先（`1..=32` 字节 `[a-z0-9_]`，首尾非 `_`）。仅配 `app.name` 时：纯 ASCII 转小写 `[a-z0-9_]` 并截断至 32 字节；中英混合截断 ASCII 片段至 23 字节再拼 `_<8位blake3>`；纯非 ASCII 派生 `app_<8位blake3>`，确保非英语应用名同域不碰撞。
- **Cookie 与 Redis 前缀**：未显式配置 `session.cookie.name` 时，自动生成 `<slug>_session`（均未配置保持 `id`）；显式配置原样保留。通用 Cookie 工具 `format_cookie_name` 与 `Cookies::scoped()` 返回的 `ScopedCookies` 会始终把 `__Host-` / `__Secure-` 保持在最前。`backend = "redis"` 时同步使用 `<slug>:session:` 与 `<slug>:session_lease:`（未配置保持 `kxed:session:`）。

### Cookie 会话后端（`session.backend = "cookie"`）

无需外部 Redis 或数据库即可在多实例间共享轻量会话状态：

```toml
[app]
name = "Acme Shop"
key = "<base64-encoded-64-byte-key>"

[session]
backend = "cookie"
```

- **启动期强校验**：强制要求 `app.key` 或 `session.cookie.protection.key` 存在；显式设置 `protection.mode = "plaintext"` 或 `"signed"` 会在[配置预检](../../../docs/CONFIGURATION.md#配置预检)与启动期拒绝启动。`max_record_bytes` 默认收窄为 `2048` 字节，显式配置上限为 `2800` 字节；集群拓扑下视为共享存储，无降级告警。
- **AEAD 加密与轮换**：复用 `kxed_core::crypto::Crypto`（AES-256-GCM），使用域隔离前缀 `kxed cookie session v1:` 并将 Cookie 名绑定至 AAD（篡改或跨 Cookie 名重放均解封失败）。密文载荷 `{ v: 1, id, exp, created, data }` 强制核验 `exp`；配置 `app.previous_keys` 或 `cookie.protection.previous_keys` 时，旧密钥解封后自动以新密钥重加密写回。
- **4 KiB 护栏与响应语义**：编码超 `max_record_bytes`、密文超 3800 字节或完整 `Set-Cookie` 超 4096 字节时拒绝写入，返回 `SessionError::RecordTooLarge`（500 `session_record_too_large`）并累加 `kxed_session_record_reject_total{operation="write"}`。未修改的 GET 请求不发 `Set-Cookie`，5xx 响应不写回以保留 Flash。
- **安全边界与适用场景**：无服务端即时吊销（改密或封禁后，旧 Cookie 在 `exp` 到期或密钥轮换前仍可解密）；并发写遵循 Last-Write-Wins，且不支持服务端租约锁（挂载 `session_block` 会在启动期或运行期被拒，返回 `SessionError::Unsupported` / 500 `session_unsupported`）。适合 SSR Flash、表单回显与小型无状态会话；需即时吊销的登录态请改用 `redis`/`database` 或搭配 `AuthPlugin` 服务端会话表。

## Config

| key | default | contract |
|---|---:|---|
| `session.backend` | `memory` | `memory`、`redis`、`database` 或 `cookie`（仅对 `SessionPlugin::new()` 生效） |
| `session.cookie.name` | `id` | Cookie 名称（`1..=128` 字节；未显式配置且设了 `app.name`/`app.slug` 时自动取 `<slug>_session`；`__Secure-`/`__Host-` 自动校验安全属性） |
| `session.cookie.domain` | `null` | Cookie 域名（最多 253 字节，不含首尾 `.`） |
| `session.cookie.path` | `/` | Cookie 绝对路径（最多 1024 字节） |
| `session.cookie.same_site` | `strict` | `strict`、`lax` 或 `none`（选 `none` 时 `secure` 必须为 `true`） |
| `session.cookie.partitioned` | `false` | 是否附加 CHIPS `Partitioned` 属性（为 `true` 时强制要求 `same_site = "none"` 且 `secure = true`） |
| `session.cookie.secure` | `true` | 是否仅经 HTTPS 发送 Cookie（未显式配置且 `app.url` 为 `http://` 时自动省略 `Secure`，`SameSite=None`/`partitioned`/`__Host-`/`__Secure-` 仍强制为 `true`） |
| `session.cookie.http_only` | `true` | 是否禁止前端 JavaScript 读取 Cookie |
| `session.cookie.protection.mode` | `plaintext` | `plaintext`（仅传随机 ID）、`signed`（HMAC 签名）或 `private`（AEAD 加密） |
| `session.cookie.protection.key` | `null` | 省略时自动从 `app.key` 派生；显式指定须为解码 >= 64 字节的标准 Base64 |
| `session.cookie.protection.previous_keys` | `[]` | 显式密钥轮换过渡期保留的旧验证密钥（最多 8 把，读到旧签自动重签升级） |
| `session.expiry.kind` | `on_inactivity` | `on_session_end`、`on_inactivity` 或 `at_unix_timestamp` |
| `session.expiry.duration` | `24h` | 闲置过期时长，范围 `1s..=1year` |
| `session.expiry.unix_timestamp` | `null` | 仅在 `kind = "at_unix_timestamp"` 时使用，须位于未来一年内 |
| `session.anonymous.ttl` | `1h` | 未登录匿名会话在任意后端的最大存活时间，范围 `1s..=1year` |
| `session.max_record_bytes` | `16384` | 单条序列化会话记录上限，范围 `256..=1048576` 字节（`backend = "cookie"` 时默认 `2048`、上限 `2800`） |
| `session.backend_timeout` | `5s` | 单次后端读写或租约操作超时，范围 `1ms..=5m` |
| `session.memory.max_entries` | `12288` | 内存后端已登录会话池容量上限，范围 `1..=1000000` |
| `session.memory.max_anonymous_entries` | `4096` | 内存后端匿名会话池容量上限，范围 `1..=1000000` |
| 内存总预算约束 | `(12288 + 4096) × 16384` | 内存模式下 `(max_entries + max_anonymous_entries) × max_record_bytes <= 268435456`（256 MiB） |
| `session.always_save` | `false` | 会话内容未变更时是否仍每次写回存储并刷新 Cookie |

## 运行期边界、存储协议与指标

### 已登录与匿名 record

框架保留 `kxed.` 前缀的会话键（业务键请勿以 `kxed.` 开头），并按 `kxed.session.authenticated` 将会话划分为两类：

- **防匿名流量冲垮登录用户**：`MemorySessionStore` 为已登录与匿名会话分设两个独立的 LRU 池，未登录爬虫或攻击流量刷满匿名池绝不会挤掉已登录用户；登录与登出时自动原地换池，且所有后端上的匿名会话寿命均受 `session.anonymous.ttl` 封顶。

### Record 与 memory 边界

`Session` 提取器的方法返回 `#[non_exhaustive]` 的 `SessionError`，用 `?` 转为 `AppErr` 时映射如下：存储后端故障返 503 `session_unavailable`；记录超限（`SessionError::RecordTooLarge`，`kind = record_too_large`）返 500 `session_record_too_large`；后端不支持的操作（`SessionError::Unsupported`，`kind = unsupported`）返 500 `session_unsupported`；其余编解码错误返 500 `session_invalid`。

- **只存摘要与防复活**：所有后端均以 Cookie ID 的 64 位十六进制 SHA-256 摘要 `SessionKey` 为主键，数据库与 Redis 中不落明文 Cookie；`save` 只更新未过期现存键，登出删除后迟到的并发保存不会复活会话（SQL 后端每次新建前顺带清理至多 64 条过期记录）。
- **超限自愈与安全轮换**：写入超过 `session.max_record_bytes` 返 500 且不下发 Cookie；读取遇到超限或损坏 JSON 时自动删除脏记录并换发新会话，避免浏览器卡死在持续报错状态。底层提供 `cycle_id_keep_old` 供认证层先建新会话、迁移成功后再删旧会话，以及只读句柄 `ctx.session_reader()?` 供 WebSocket 长连接按摘要复查会话存活性。

### 多实例集群与运维命令

- **多实例集群进程内检查**：开启 `fabric.discovery.mode` 或配置 `fabric.seeds` 启动集群时，若仍使用 `memory` 或内存 SQLite 且未在 `fabric.allow_process_local` 列出 `session`，启动直接报错（运行期动态入群则置 `kxed_session_store_degraded` 为 1 并写 warn）。
- **运维命令 `session stat`**：查询当前共享后端类型与未过期会话总数（SQL 执行索引过滤 `COUNT(*)`，Redis 逐主节点执行 `SCAN`）。

### Metrics

开启主包 `session` 特性后，`/metrics` 自动输出以下指标：

| 指标 | 计入条件 |
| --- | --- |
| `kxed_session_evict_total` | 进程内 `MemorySessionStore` 已登录池因容量满发生的淘汰次数 |
| `kxed_session_anonymous_evict_total` | 进程内 `MemorySessionStore` 匿名池因容量满发生的淘汰次数 |
| `kxed_session_record_reject_total{operation}` | 超出 `session.max_record_bytes` 被拒绝的写入（`write`）或清理的超限读取（`load`） |
| `kxed_session_backend_error_total{operation}` | 后端报错或超出 `session.backend_timeout` 的次数（`create`/`save`/`load`/`delete`/`lease`/`release`） |
| `kxed_session_sweep_failure_total` | `SqlSessionStore` 在新建会话前顺带清理过期行失败的次数（不阻断新建写入） |

### Ownership 与 lifecycle

`SessionPlugin` 不派生的后台孤儿线程；Redis 与 SQL 连接池的健康探针、排空与关闭分别由 `RedisPlugin` 和 `SeaOrmPlugin` 按插件拓扑逆序统一托管。需要底层 Tower Sessions 原始接口时可调用 `session.inner()`。
