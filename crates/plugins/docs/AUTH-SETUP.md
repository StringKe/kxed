# 接入认证

[官方插件](README.md)

先确定谁签发凭据、哪里保存身份，以及失效后应该阻止哪类请求。认证通过后，仍要用 [Cedar](AUTHZ.md) 检查动作与资源。

本页讲怎么选方案、怎么接登录流程。令牌和会话的规则、全部配置键、指标与排错见[登录凭据与会话](AUTH.md)。

| 业务目标 | 主包 feature | 接入入口 |
| --- | --- | --- |
| 自有账号 API | `auth` | [可撤销令牌](AUTH.md#签发与使用)、[个人访问令牌](AUTH.md#个人访问令牌) |
| 浏览器登录 | `auth-session` | [Cookie 会话](SESSION.md)、[未登录跳转](#服务端渲染页面的未登录跳转) |
| 接受外部 JWT | `auth` | [签发方、公钥、受众与过期校验](AUTH.md#jwt-验签) |
| 邮件验证码、动态口令或通行密钥 | `auth-otp`、`auth`、`auth-passkey` 分别启用 | [一次性验证码](OTP.md)、[TOTP](#json-两步登录)、[Passkey](#通行密钥) |
| 用外部账号登录本地应用 | `auth-oauth` | [OAuth 客户端和账号绑定](OAUTH.md) |
| 让其他客户端登录本系统 | `auth-oauth-provider` | [OAuth、OIDC 服务端与设备码](OAUTH-PROVIDER.md) |
| 多个后台共享权限 | `auth-sync` | [应用清单、权限快照与远程验签](AUTH-SYNC.md) |
| 一个用户有多种登录方式，要统一管理账号 | `identity`，存数据库时换成 `identity-sqlite`、`identity-postgres` 或 `identity-mysql` | [统一身份](IDENTITY.md) |

`auth` 用 Argon2id 哈希密码。登录记录要给多个实例共用时，Redis 选 `auth-redis`，数据库按驱动选 `auth-sqlite`、`auth-postgres` 或 `auth-mysql`。

## 快速接入

以自有账户表和 SQLite 为例。先配置 `database.url`，再注册 `SeaOrmPlugin` 和 `AuthPlugin`。需要 Cookie 登录时开启 `auth-session`、配置 `app.key` 并注册 [SessionPlugin](SESSION.md)。

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = [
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

挑战过期、跨 guard 或安全戳失效时，重新登录。用 `advance_totp` 原子推进时间步，用 `consume_recovery_code` 一次性消费恢复码。验证失败返回 401，多次失败触发 429。多实例共享[限流计数](HTTP-SECURITY.md#集群共享限流)。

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

写回新哈希时，用 `WHERE password_hash = :old` 做条件更新，避免覆盖并发的改密。重算哈希失败时方法返回 `Valid`，例如并发名额已满。本次登录照常完成。

密码长度、哈希开销和并发上限见[密码配置](AUTH.md#密码哈希)。
