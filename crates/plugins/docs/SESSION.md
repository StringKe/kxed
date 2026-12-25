# Cookie 会话

浏览器需要保留登录态、表单输入或一次性提示时使用会话。多实例可选共享 Redis 或数据库。登录流程见[认证教程](../../../docs/guide/07-auth.md)。

## 快速接入

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["session", "session-redis", "redis"] }
```

单机默认使用内存。需要多实例共享会话时，分别配置 Redis 连接和会话后端。

```toml
# config/redis.toml
url = "redis://127.0.0.1:6379"
```

```toml
# config/session.toml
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

### 选择存储

| `session.backend` | 存储实现 | 所需主包 feature 与前置插件 |
|---|---|---|
| `memory`（默认） | 进程内有界双池 `MemorySessionStore`（自动隔离已登录与匿名容量） | `session`（开箱即用，仅限单实例） |
| `redis` | `RedisSessionStore`，复用 `RedisPlugin` 连接池，支持单机、主备、Sentinel 和 Cluster（配 `app.name`/`app.slug` 时命名空间自动用 `<slug>`） | `session-redis`（或 `cluster-backends`），注册 `RedisPlugin` 并配 `redis.url` |
| `database` | `SqlSessionStore`，复用 `SeaOrmPlugin` 连接池并在启动期自动建表 | `session` 加 `seaorm-postgres`、`seaorm-mysql` 或 `seaorm-sqlite` 之一，注册 `SeaOrmPlugin` |
| `cookie` | 无服务端存储，AES-256-GCM 加密客户端 Cookie 会话（受 4 KiB 限制） | `session`，须配置 `app.key` 或 `session.cookie.protection.key` |

若连接不归 `SeaOrmPlugin` 管理或需接入自定义存储，可分别调用 `SessionPlugin::sql(store)` 或 `SessionPlugin::backend(custom)`（此时不得在配置文件中再写 `session.backend`）。

## 读写会话与保护表单

### 闪存与表单回显

闪存数据只保留到下一次访问会话的请求结束（静态资源与健康探针不碰会话、不消耗闪存），非常适合服务端渲染（SSR）站点的操作提示与表单错误回填：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::http::response::Redirect;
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

let router = kxed_core::http::Router::new().route(
    "/cart",
    kxed_core::http::post(add_to_cart).layer(session_block(Duration::from_secs(10), Duration::from_secs(5))),
);
```

- **等待与超限状态码**：携带 Cookie 的请求按 `SessionKey` 退避轮询获取租约，保存完毕（或超时取消/panic）立即释放；超出 `wait` 未拿到锁返回 429 `session_busy`（附 `Retry-After: 1`），后端故障返回 503 `session_unavailable`。
- **时长约束与可重入**：`lease_duration` 应大于该路由最大执行耗时（上限 1 小时，传 0 启动报错）；外层路由组与内层路由重复挂载 `session_block` 时自动识别重入放行，但切勿在 handler 内携带同一 Cookie 通过 HTTP 回调本应用另一条挂锁路由。

### 持久期限

调用 `persist_until(&session, until)` 可将当前会话记录与 Cookie `Max-Age` 固定维持到指定时刻，后续常规读写保存不会将其缩回 `session.expiry`（`AuthPlugin` 的「记住我」功能即基于此原语实现）。

### 统一应用前缀

同一主域部署多个 kxed 应用时，只需配置 `app.toml` 的 `name` 或 `slug`（集群内须一致），框架自动派生确定性前缀并应用于 Cookie 与默认存储命名空间：

- **派生规则**：显式 `app.slug` 优先（`1..=32` 字节 `[a-z0-9_]`，首尾非 `_`）。仅配 `app.name` 时：纯 ASCII 转小写 `[a-z0-9_]` 并截断至 32 字节；中英混合截断 ASCII 片段至 23 字节再拼 `_<8位blake3>`；纯非 ASCII 派生 `app_<8位blake3>`，确保非英语应用名同域不碰撞。
- **Cookie 与 Redis 前缀**：未显式配置 `session.cookie.name` 时，自动生成 `<slug>_session`（均未配置保持 `id`）；显式配置原样保留。通用 Cookie 工具 `format_cookie_name` 与 `Cookies::scoped()` 返回的 `ScopedCookies` 会始终把 `__Host-` / `__Secure-` 保持在最前。`backend = "redis"` 时同步使用经 `escape_hash_tag` 转义的命名空间 `<ns>:session:{<session>}` 与 `<ns>:session_lease:{<session>}`（未配置时 `<ns>` 为 `kxed`），使同一会话的数据键与租约键落在同一 Cluster 槽位且不同会话均匀分片。

### Cookie 会话后端（`session.backend = "cookie"`）

轻量会话也可以保存在加密 Cookie 中。所有实例使用相同的应用密钥。示例只展示配置位置，实际密钥从环境变量或凭据文件注入。

```toml
# config/app.toml
name = "Acme Shop"
key = "<base64-encoded-64-byte-key>"
```

```toml
# config/session.toml
backend = "cookie"
```

配置 `app.key` 或 `session.cookie.protection.key`。Cookie 后端要求加密模式，显式选择 `plaintext` 或 `signed` 会在[配置预检](../../../docs/reference/CONFIGURATION.md#配置预检)或启动时报错。多实例需使用相同的密钥与 Cookie 名。

| 场景 | 行为 |
| --- | --- |
| 解密和过期 | 使用 AES-256-GCM，Cookie 名绑定到附加认证数据。解密后核对版本和 `exp`，篡改或改名后无法正常恢复 |
| 轮换密钥 | 配置 `app.previous_keys` 或 Cookie 保护的旧密钥列表后，旧 Cookie 仍可读取，并会用当前密钥重写 |
| 超出容量 | `max_record_bytes` 默认收紧到 2048，最多 2800。密文超过 3800 字节或完整 `Set-Cookie` 超过 4096 字节也会拒绝写入 |
| 写入失败 | 容量超限返回 500 `session_record_too_large`，增加 `kxed_session_record_reject_total{operation="write"}`。普通 5xx 不保存变更，保留之前的 Flash。登录已完成 ID 轮换时，5xx 或处理超时的 504 仍会下发轮换时已保存的 Cookie，避免其他 guard 掉线 |

Cookie 后端适合小型表单回显和短期状态。并发响应中最后写入浏览器的 Cookie 生效。服务端无法逐条撤销已经签发的 Cookie。仅切换当前密钥但保留旧密钥，旧 Cookie 仍可解密。需要即时撤销、集中统计或会话锁时，选择服务端后端。

配合 `AuthPlugin` 时，退出登录会撤销服务端的认证记录。长连接在握手时保留已验证的会话 ID 摘要和 Cookie 到期时间，复查时核对认证记录、账号状态和会话绑定。原 Cookie 到期、会话 ID 轮换或对应身份退出后，旧连接需重新认证。同一个 Cookie 登录多个守卫时，轮换 ID 会把仍有效的登录一并迁到新 ID。

`session_block` 依赖后端租约。Cookie 后端不支持该操作，运行时会得到 `SessionError::Unsupported`，映射为 500 `session_unsupported`。可对照[Cookie 后端操作测试](../src/session/tests/cookie_backend_ops.rs)。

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

- 服务端后端以 Cookie ID 的 SHA-256 摘要作为 `SessionKey`。SQL 与 Redis 不存原始 Cookie ID。`save` 只更新现有且未过期的记录，登出后到达的并发保存无法重新创建已删除的会话。SQL 记录一到期就无法读取。每个 `SqlSessionStore` 与它的克隆共享创建计数，每 32 次 `create` 调用在写入前清理一次，会话表和租约表各清理至多 64 行。
- **超限自愈与安全轮换**：写入超过 `session.max_record_bytes` 返 500 且不下发 Cookie；读取遇到超限或损坏 JSON 时自动删除脏记录并换发新会话，避免浏览器卡死在持续报错状态。底层提供 `cycle_id_keep_old` 供认证层先建新会话、迁移成功后再删旧会话，以及只读句柄 `ctx.session_reader()?` 供 WebSocket 长连接按摘要复查会话存活性。

### 多实例集群与运维命令

- **多实例集群进程内检查**：开启 `fabric.discovery.mode` 或配置 `fabric.seeds` 启动集群时，若仍使用 `memory` 或内存 SQLite 且未在 `fabric.allow_process_local` 列出 `session`，启动直接报错（运行期动态入群则置 `kxed_session_store_degraded` 为 1 并写 warn）。
- **运维命令 `session stat`**：查询当前共享后端类型与未过期会话总数（SQL 执行索引过滤 `COUNT(*)`，Redis 逐主节点执行 `SCAN`）。

### 监控指标

开启主包 `session` 特性后，`/metrics` 自动输出以下指标：

| 指标 | 计入条件 |
| --- | --- |
| `kxed_session_evict_total` | 进程内 `MemorySessionStore` 已登录池因容量满发生的淘汰次数 |
| `kxed_session_anonymous_evict_total` | 进程内 `MemorySessionStore` 匿名池因容量满发生的淘汰次数 |
| `kxed_session_record_reject_total{operation}` | 超出 `session.max_record_bytes` 被拒绝的写入（`write`）或清理的超限读取（`load`） |
| `kxed_session_backend_error_total{operation}` | 后端报错或超出 `session.backend_timeout` 的次数（`create`/`save`/`load`/`delete`/`lease`/`release`） |
| `kxed_session_sweep_failure_total` | `SqlSessionStore` 在新建会话前顺带清理过期行失败的次数（不阻断新建写入） |

### 资源与停机

`SessionPlugin` 使用对应存储插件的连接池。Redis 和 SQL 的健康探针、排空和关闭分别由 `RedisPlugin` 与 `SeaOrmPlugin` 管理，停机顺序与插件依赖顺序相反。需要按账号限制活跃设备时，另接入[设备租约](DEVICE-LEASE.md)。 需要底层 Tower Sessions 接口时，调用 `session.inner()`。
