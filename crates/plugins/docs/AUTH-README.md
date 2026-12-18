# 接入认证

先确定谁签发凭据、哪里保存身份，以及失效后应该阻止哪类请求。认证通过后，仍要用 [Cedar](AUTHZ.md) 检查动作与资源。

| 业务目标 | 主包 feature | 接入入口 |
| --- | --- | --- |
| 自有账号 API | `auth` | [可撤销令牌](AUTH.md#签发与使用)、[个人访问令牌](AUTH.md#个人访问令牌) |
| 浏览器登录 | `auth-session` | [Cookie 会话](SESSION.md)、[未登录跳转](#服务端渲染页面的未登录跳转) |
| 接受外部 JWT | `auth` | [签发方、公钥、受众与过期校验](#jwt-验签) |
| 邮件验证码、动态口令或通行密钥 | `auth-otp`、`auth`、`auth-passkey` 分别启用 | [一次性验证码](OTP.md)、[TOTP](#json-两步登录)、[Passkey](#通行密钥) |
| 用外部账号登录本地应用 | `auth-oauth` | [OAuth 客户端和账号绑定](OAUTH.md) |
| 让其他客户端登录本系统 | `auth-oauth-provider` | [OAuth、OIDC 服务端与设备码](OAUTH-PROVIDER.md) |
| 多个后台共享权限 | `auth-sync` | [应用清单、权限快照与远程验签](AUTH-SYNC.md) |

## 快速接入

以自有账户表和 SQLite 为例。先配置 `database.url`，再注册 `SeaOrmPlugin` 和 `AuthPlugin`。需要 Cookie 登录时开启 `auth-session`、配置 `app.key` 并注册 [SessionPlugin](SESSION.md)。

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = [
    "auth",
    "auth-session",
    "seaorm-sqlite",
] }
```

<!-- 不编译：由业务账户服务实现 AuthSessionValidator 后传入 -->
```rust,ignore
use kxed::plugins::auth::{AuthPlugin, AuthSessionValidator};

fn authentication(accounts: impl AuthSessionValidator) -> AuthPlugin {
    AuthPlugin::new().with_database(accounts).with_sessions()
}
```

在受保护接口调用 `ctx.require_identity().await?`。未登录应返回 401，登录后返回对应的身份。撤销后再次请求应被拒绝。详见[认证教程](../../../docs/guide/07-auth.md)。

## 常用业务场景

### SeaORM 账户表

业务表保存用户、密码哈希和安全戳。实现 `AuthSessionValidator`，在每次复查时核对账户状态、租户成员资格和安全戳。`with_database` 使用 SeaORM 连接池保存[认证记录](AUTH.md#存储与生命周期)。

### 账户 JSON 路由

应用自行定义注册、登录、登出和改密接口。只有注册、登录和挑战校验等确需匿名访问的入口才标记 `public`。参考[账户教程](../../../docs/guide/08-accounts.md)。

### 自有账户表接入与「记住我」

- 用 `ctx.auth_sessions()?` 取得默认 guard 的会话管理器。其他 guard 用 `ctx.auth_sessions_of(name)?`。
- 登录时传入 `LoginOptions`。可记录设备名、`ctx.client_ip()` 和 User-Agent。
- Cookie 登录时，`remember = true` 使用 `auth.stateful.remember_lifetime`，默认免除闲置超时。Bearer token 使用此选项会返回 `AuthError::Invalid`。同时登录设备数和淘汰规则见[登录策略](AUTH.md#同时登录的设备和令牌)。

### JSON 两步登录

1. 密码校验成功后，调用 `ctx.two_factor_login()?.challenge(&principal)?`。挑战由 `app.key` 签名，5 分钟内有效。
2. 客户端提交挑战和动态码或恢复码。应用实现 `TwoFactorAccounts`，调用 `open(challenge)?.verify(&accounts, code).await?`。
3. 校验成功后才用返回的 `AuthPrincipal` 签发 token 或建立会话。

挑战过期、跨 guard 或安全戳失效时，重新登录。用 `advance_totp` 原子推进时间步，用 `consume_recovery_code` 一次性消费恢复码。验证失败返回 401，多次失败触发 429。多实例共享[限流计数](SECURITY.md#集群共享限流)。

### JSON 应用的 TOTP 管理

实现 `TotpAccounts`，通过 `ctx.totp_setup(accounts)?` 获取管理器。每个入口都要[确认密码](#确认密码)。

| 方法 | 成功结果 | 失败处理 |
| --- | --- | --- |
| `begin` | 返回 10 分钟有效的绑定信息 | 已启用时返回 409 |
| `confirm` | 验证首码并返回 8 个一次性恢复码 | 绑定信息或首码无效时返回 422 |
| `disable` | 停用动态码 | 同事务更新安全戳 |
| `regenerate_recovery_codes` | 替换恢复码 | 尚未启用时返回 409 |

### 确认密码

改密、解绑和销户前调用 `ctx.recent_auth()?.confirm(&identity, password, stored)`。客户端用 `x-password-confirmation` 传回确认令牌，表单应用可写入会话键 `RECENT_AUTH_SESSION_KEY`。

Procedure 标记 `recent_auth = "15m"`，原生路由挂载 `require_recent_auth(Duration)`。确认令牌绑定当前记录，重新登录后需重新确认。密码错误返回 422，确认缺失或过期返回 403。

### 通行密钥

通行密钥用设备或密码管理器保存的密钥对完成 WebAuthn 验证。Livecell 内置页面用浏览器原生的 WebAuthn JSON 接口编解码，要求 Chrome 129、Firefox 119 或 Safari 18.4 以上。更低版本隐藏 passkey 入口，应用要保留其他登录方式。自建登录页面需要处理浏览器挑战和响应，`auth-passkey` 提供验证配置与凭据存储。Fly 账户可用 [`FlyAccounts::with_passkeys`](../src/livecell/fly/session/shell.rs) 接入内置页面。

1. 用 `PasskeyConfig::new(rp_id, rp_origin)` 设置站点域名与来源，额外受信来源用 `with_allowed_origin` 声明。启动时调用 `build_webauthn` 检查配置。用 `user_uuid_for_subject` 为同一主体生成稳定的用户 ID。
2. 注册挑战通过后，用 `PasskeyCredential::from_webauthn` 构造记录，调用 `PasskeyStore::save`。凭据 ID 必须唯一，重用返回 `DuplicateCredential`。名称去掉首尾空白后须为 1 到 64 个字符，不含控制字符。
3. 验证时按 `find_by_credential_id` 找回凭据，转回 `to_webauthn_passkey`。验证成功后调用 `touch_used` 一起更新签名计数、序列化状态和使用时间。
4. 按主体用 `list_by_subject` 查看记录，删除时同时传 ID 和主体。自建页面须自行检查剩余登录方式和数量上限，`MAX_PASSKEYS_PER_SUBJECT` 为 32。

本机用 `MemoryPasskeyStore`，多实例或需要保留注册结果时，启用 SQL 驱动并配置 `SqlPasskeyStore` 或业务实现的共享存储。见[存储接口](../src/auth/passkey/mod.rs)。

### 服务端渲染页面的未登录跳转

用 `with_login_page("/login")` 登记登录页。未登录的 HTML 导航会收到 302，API 请求仍返回 401。登录成功后用 `take_intended(&session)` 取回原地址。

用 `return_path` 过滤站外地址，通过 `with_account_routes` 排除登出路径。表单使用 [CSRF 令牌](SESSION.md#csrf-token)。

### 登录时升级哈希

账户不存在时向 `verify_and_upgrade` 传入 `None`，仍执行密码计算，减少通过耗时识别账户的风险。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::SecretString;
use kxed_plugins::auth::{PasswordCheck, PasswordVerifier, PasswordVerifyError};

async fn check_password(
    passwords: &PasswordVerifier,
    password: SecretString,
    stored: Option<String>,
) -> Result<(bool, Option<String>), PasswordVerifyError> {
    Ok(match passwords.verify_and_upgrade(password, stored).await? {
        PasswordCheck::Invalid => (false, None),
        PasswordCheck::Valid => (true, None),
        PasswordCheck::Rehashed(hash) => (true, Some(hash)),
    })
}
```

写回新哈希时以旧哈希作 `WHERE password_hash = :old` 条件更新，防止并发改密被覆盖；并发名额满时自动退回 `Valid`，不阻塞本次登录。

### 认证事件与审计落库

见[认证事件](AUTH.md#认证事件)。

## Config

路径、guard 和有效期见[认证配置](AUTH.md#配置)。以下参数控制密码哈希资源用量。

| key | default | contract |
|---|---:|---|
| `auth.password.max_concurrency` | `4` | 同时执行的 Argon2 任务上限，范围 `1..=32` |
| `auth.password.max_password_bytes` | `1024` | 输入密码最大字节数，范围 `1..=16384` |
| `auth.password.max_hash_bytes` | `2048` | PHC 哈希字符串最大字节数，范围 `64..=16384` |
| `auth.password.max_memory_kib` | `65536` | 验密接受的最大内存开销，范围 `8..=262144` KiB |
| `auth.password.max_iterations` | `10` | 验密接受的最大迭代轮数，范围 `1..=64` |
| `auth.password.max_parallelism` | `16` | 验密接受的最大并行度，范围 `1..=32` |
| `auth.password.hash_memory_kib` | `19456` | 生成新哈希的内存开销（OWASP 推荐 19 MiB），范围 `8 * hash_parallelism..=max_memory_kib` |
| `auth.password.hash_iterations` | `2` | 生成新哈希的迭代轮数，范围 `1..=max_iterations` |
| `auth.password.hash_parallelism` | `1` | 生成新哈希的并行度，范围 `1..=max_parallelism` |

并发数乘单次内存上限不能超过 524288 KiB，再乘迭代次数上限不能超过 4194304 KiB-passes。

### JWT 验签

| key | default | contract |
|---|---:|---|
| `auth.jwt.enabled` | `false` | 是否开启无状态 JWT 验签 |
| `auth.jwt.secret` | `null` | 单把 HS256 密钥简写（标准 Base64 `SecretString`），与 `auth.jwt.keys` 二选一 |
| `auth.jwt.guard` | `null` | JWT 身份归属的 guard；默认 guard 带有 AuthStore 时必须显式指定独立 guard，见 [身份合同](AUTH.md#身份合同) |
| `auth.jwt.issuers` | `[]` | 允许的 `iss` 列表，最多 16 个唯一值 |
| `auth.jwt.audiences` | `[]` | 允许的 `aud` 列表，最多 16 个唯一值 |
| `auth.jwt.clock_skew` | `"60s"` | 时钟偏移容忍度，范围 `0s..=300s`（整秒） |
| `auth.jwt.reject_expiring_in_less_than` | `"0s"` | 拒绝剩余寿命短于该值的 token，范围 `0s..=300s` |
| `auth.jwt.require_expiration` | `true` | 是否强制要求 `exp` 声明 |
| `auth.jwt.validate_not_before` | `true` | 存在 `nbf` 时是否校验生效时间 |
| `auth.jwt.require_not_before` | `false` | 是否强制要求 `nbf` 声明 |
| `auth.jwt.require_type` | `false` | 是否强制要求 JWT Header `typ=JWT` |
| `auth.jwt.tenant_claim` | `null` | 提取租户 ID 的声明字段名；缺失得无租户身份，非空字符串以外类型拒绝认证 |
| `auth.jwt.metadata_claims` | `[]` | 拷入 `Identity` metadata 的声明映射，最多 16 项 |
| `auth.jwt.keys` | `[]` | 多密钥或非对称公钥列表（最多 32 把，支持 HS/RS/PS/ES/EdDSA，多把须唯一 `kid`） |
| `auth.jwt.keys[].guard` | `null` | 单把密钥覆盖归属的 guard；不同 `issuer` 的密钥禁止共用同一 guard |

## 运行期边界、协议与指标

### HTTP 认证阶段与公开路径

`AuthPlugin` 挂载在 `HttpStage::Authentication`，统一保护 HTTP 与 WebSocket 升级请求：

- **公开 Procedure 自动放行**：标注 `public` 的 `#[query]` / `#[mutation]` / `#[subscription]` 及其 REST 路由、`POST /_rpc/{name}`、`/_rpc/_client.js` 与 `/_rpc/ws` 自动按对应 HTTP 方法匿名放行；`auth.required_paths` 可显式收紧覆盖。
- **异常状态码映射**：缺少身份或无效 `Bearer` 返 `401`（非 Bearer scheme 视作无凭据）；路径含非法转义、重复 Bearer 或同 guard 同时带 Cookie 与 Bearer 返 `400`；认证存储或会话存储故障返带 `Retry-After: 1` 的 `503`。

### token abilities 与授权上限

`LoginOptions::abilities` 限定 token 可用的动作 ID。Cedar 会拒绝范围外的操作。默认 `["*"]` 沿用账户权限，详见[签发与使用](AUTH.md#签发与使用)。

### feature 与密码学后端

`auth` 使用 Argon2id 哈希密码，以 ring 提供 JWT 验签。Cookie 登录用 `auth-session`，Redis 用 `auth-redis`，SQL 驱动可选 `auth-sqlite`、`auth-postgres`、`auth-mysql`。

### 指标与运维命令

| 指标 | 含义 |
| --- | --- |
| `kxed_auth_decisions_total{guard,outcome}` | HTTP 认证裁决计数，`outcome` 取 `authenticated`、`anonymous`、`unauthorized`、`conflict`、`bad_request`、`unavailable` |
| `kxed_auth_unavailable_total{reason}` | 按 `UnavailableCause` 细分的 503 存储或依赖不可用次数 |
| `kxed_auth_store_timeout_total{guard,source}` | 认证存储超时次数，`source` 区分 `request` 与 `background` |
| `kxed_auth_renew_failure_total` | 异步活动续期写库失败次数（不影响当次请求放行） |
| `kxed_auth_store_pool_exhaustion_total` | 业务连接池满载、改由独立探测连接完成健康检查的次数 |
| `kxed_auth_observer_drop_total` | 认证事件异步队列满（1024 条）导致的丢弃次数 |
| `kxed_auth_login_limit_saturation_total{limit}` | 触发每账户登录上限（`account`）或两步验证上限（`two_factor`）的次数 |

`auth session list <subject>` 查看有效会话与来源设备，`auth session revoke <subject>` 按全部、`--session`、`--device` 或 `--except` 下线，以及 `auth session prune` 分批清理过期记录。

### 密码验证失败

- **输入与参数防线**：超 `max_password_bytes` 返回 `InputTooLong`；PHC 字符串不符合 Argon2id v19 或内存/轮数/并行度超出 `max_*` 配置上限时返回 `PasswordVerifyError::HashRejected`。
- **过载与停机语义**：超出 `auth.password.max_concurrency` 或插件 1024 个受管任务配额时立即返回 `Busy`（503）；进程进入停机排空（drain）后返回 `Unavailable`，已开始计算的同步哈希受硬内存与轮数上限保护直至收尾完成。
