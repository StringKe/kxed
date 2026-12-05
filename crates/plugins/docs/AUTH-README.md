# 认证

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

为应用提供服务端可撤销 Bearer token、Cookie 会话登录、内建用户与两步验证表、可选无状态 JWT 验签以及有界 Argon2id 密码哈希。完整安全协议见 [认证合同](AUTH.md)，分步实战见 [认证教程](../../../docs/guide/07-auth.md)。

## 快速接入

在 `Cargo.toml` 开启主包 `kxed` 的认证与数据库特性（独立组装时可直接依赖 `kxed-plugins = { version = "0.0.19-alpha", features = ["auth", "auth-session", "seaorm-sqlite"] }`）：

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = [
    "auth",
    "auth-session",
    "seaorm-sqlite",
] }
```

在应用配置文件中设置应用主密钥与数据库连接：

```toml
[app]
key = "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="

[database]
url = "sqlite://data/app.db?mode=rwc"
```

使用内建账户表与 JSON 路由（自动挂载 `/api/auth/register`、`/api/auth/login`、`/api/auth/logout` 等接口），并在业务 Procedure 中读取当前登录身份：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::auth::{AccountApiPlugin, AuthPlugin};
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::prelude::*;

#[query(name = "account.me", get = "/api/me")]
async fn me(ctx: &AppCtx) -> Result<String, AppErr> {
    let who = ctx.require_identity().await?;
    Ok(who.subject().to_owned())
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SeaOrmPlugin::new())
        .plugin(AuthPlugin::new().with_accounts())
        .plugin(AccountApiPlugin::new("/api/auth").with_registration())
        .run()
        .await
}
```

请求与后台任务读取认证句柄的两个常用入口：

- **获取会话与密码服务**：`use kxed::prelude::*;` 已引入 `AppCtxAuth`，直接调用 `ctx.auth_sessions()?`、`ctx.password_verifier()?` 或 `ctx.accounts()?`（非默认 guard 用 `_of(guard)` 变体）。
- **后台任务拼装用户标识**：Task、Cron 与事件订阅只持有用户主键时，调用 `Uid::of(&ctx.default_guard()?, id)` 或 `Recipient::user_of(&ctx.default_guard()?, id)`，避免硬编码 guard 名。

## 常用业务场景

### SeaORM 账户表

不使用 Fly 管理后台的 JSON API 或移动端后端，可直接调用 `AuthPlugin::new().with_accounts()` 启用内建的 `kxed_users` 与 `kxed_user_recovery_codes` 表，免去手写用户表、密码升级与限流逻辑：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr, ExposeSecret, SecretString};
use kxed_plugins::auth::{AppCtxAuth, AuthPlugin, LoginOptions, LoginStep};

fn authentication() -> AuthPlugin {
    AuthPlugin::new().with_accounts()
}

async fn register(ctx: &AppCtx, username: &str, password: SecretString) -> Result<String, AppErr> {
    let principal = ctx.accounts()?.register(username, password).await?;
    let issued = ctx.auth_sessions()?.issue_token(principal, LoginOptions::default()).await?;
    Ok(issued.token.expose_secret().to_owned())
}

async fn login(ctx: &AppCtx, username: &str, password: SecretString) -> Result<serde_json::Value, AppErr> {
    let accounts = ctx.accounts()?;
    Ok(match accounts.login(username, password).await? {
        LoginStep::Authenticated(principal) => {
            let issued = accounts.auth_sessions().issue_token(principal, LoginOptions::default()).await?;
            serde_json::json!({ "token": issued.token.expose_secret() })
        }
        LoginStep::Challenge(challenge) => serde_json::json!({ "two_factor": challenge }),
    })
}
```

内建账户表的常用方法与保障机制：

- **面向当前登录用户的操作**：`ctx.accounts()?` 提供 `current`、`confirm_password`、`change_password`、`delete_current`、`delete_current_within` 与 `totp_setup()`，改密或启停两步验证自动更换安全戳使旧凭据失效。
- **面向运维与 Seeder 的操作**：提供按 `i64` 主键调用的 `find_by_id`、`find_by_username`、`list_users`、`set_password`、`set_disabled`、`reset_totp`、`delete_user` 与 `rekey_totp`。
- **用户名规整与密码下限**：用户名经 NFKC 规整、转小写并去首尾空白（上限 191 字符，重名返 409 `username_taken`，非法字符返 422 `invalid_username`）；密码短于 12 字符（`MIN_PASSWORD_CHARS`）返 422 `password_too_short`。
- **防枚举与三维登录限流**：未知用户名执行等成本 Argon2id 占位运算并统一返 401 `invalid_credentials`；内置来源配额 `SOURCE_QUOTA`（60s 20 次，成功退回）、用户名配额 `LOGIN_QUOTA`（每分钟 5 次）与账户配额 `ACCOUNT_LOGIN_QUOTA`（300s 50 次）。
- **外键关联与同事务删户**：业务表可直接外键关联 `kxed::plugins::auth::users::Column::Id`（有引用时删户返 409 `account_referenced`）；需先清理业务数据时开启 `ctx.db()?.begin_write().await?` 事务并调用 `delete_current_within(&txn, &identity)`（跨库事务返 500 `account_transaction_database_mismatch`）。

### 账户 JSON 路由

不想手写认证接口时，叠加注册 `AccountApiPlugin::new("/api/auth")` 即可将内建账户表挂载为标准 JSON 端点（`with_issuer` 设置验证器 App 显示名，默认 `kxed`）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_plugins::auth::{AccountApiPlugin, AuthPlugin};

fn account_plugins() -> (AuthPlugin, AccountApiPlugin) {
    (
        AuthPlugin::new().with_accounts(),
        AccountApiPlugin::new("/api/auth")
            .with_registration()
            .with_issuer("Books API"),
    )
}
```

| 路由（均为 POST） | 请求体 | 成功响应 | 说明 |
| --- | --- | --- | --- |
| `/register` | `{username, password}` | `{token}` | 仅调用 `.with_registration()` 时挂载，否则 404；注册即签发 token |
| `/login` | `{username, password}` | `{token}` 或 `{two_factor}` | 启用 TOTP 的账户只返回 5 分钟有效的 challenge |
| `/login/two-factor` | `{challenge, code}` | `{token}` | 提交 6 位动态码或恢复码换取正式 token |
| `/logout` | 无 | 204 | 撤销当前 token，要求已认证身份 |
| `/confirm-password` | `{password}` | `{confirmation}` | 签发近期密码确认 token，供客户端放入 `x-password-confirmation` 请求头 |
| `/totp` | 无 | `{setup, secret, uri}` | 开始绑定 TOTP，要求 15 分钟内确认过密码 |
| `/totp/confirm` | `{setup, code}` | `{recovery_codes}` | 校验首码完成绑定并一次性返回 8 个恢复码，旧 token 同步失效 |

`/register`、`/login` 与 `/login/two-factor` 在构建期自动按精确路径登记匿名放行；改密、停用 TOTP 与删户接口可按业务需求用 `#[mutation(recent_auth = "15m")]` 声明（见 [用户账户与登录教程](../../../docs/guide/08-accounts.md)）。

### 自有账户表接入与「记住我」

应用自己维护用户表时，为账户服务实现 `AuthSessionValidator` 并交给 `with_database`（复用 `SeaOrmPlugin` 连接池并在启动时自动建认证记录表）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::SecretString;
use kxed_plugins::auth::{AuthPlugin, AuthSessionValidator, LoginOptions, PasswordVerifier, PasswordVerifyError};

fn authentication(accounts: impl AuthSessionValidator) -> AuthPlugin {
    AuthPlugin::new().with_database(accounts).with_sessions()
}

async fn hash_new_password(passwords: &PasswordVerifier, password: SecretString) -> Result<String, PasswordVerifyError> {
    passwords.hash(password).await
}

fn remember_me_options(remember: bool) -> LoginOptions {
    LoginOptions { remember, ..LoginOptions::default() }
}
```

- **Cookie 会话与「记住我」**：链式调用 `.with_sessions()` 接入 `SessionPlugin`；`LoginOptions { remember: true, .. }` 将 Cookie 与认证记录延长至 `auth.stateful.remember_lifetime`（默认 `30d`）且免除闲置超时，登出与撤销照常即时生效（Bearer token 传 `remember` 返回 `AuthError::Invalid`）。
- **记录登录设备与来源**：在 `LoginOptions` 中传入 `device`、`ip: ctx.client_ip()` 与 `user_agent`，即可通过 `AuthSessions::sessions(subject)` 或 `auth session list` 展示在线设备列表。
- **自定义数据库连接**：连接不归 `SeaOrmPlugin` 管理时，先调 `SqlAuthStore::migrate(&db, audit.actor_id_kind()).await?` 与 `SqlAuthStore::new(db, "namespace").await?`，再传给 `AuthPlugin::new().with_store(store, validator)`。
- **多套独立用户体系（多 Guard）**：前台 `user` 之外，后台管理员可用 `AuthPlugin::guard(AuthGuard::new("admin")?.with_database(admins).with_sessions())` 独立隔离，详见 [认证合同的多用户体系](AUTH.md#多用户体系)。

### JSON 两步登录

开启 TOTP 两步验证的账户在密码校验通过后不直接签发凭据，而是先返回由 `app.key` 签名的 5 分钟 `challenge`；客户端提交 `challenge` 与 6 位动态码（或恢复码）通过第二步校验后才正式签发 token。

- **使用 `with_accounts()` 或 Fly 账户表**：如上文 `SeaOrmAccounts::login` 所示，直接匹配 `LoginStep::Challenge(challenge)`，第二步调用 `ctx.accounts()?.verify(challenge, code).await?`（Fly 对应 `ctx.fly_two_factor()?`）。
- **自管账户表实现 `TwoFactorAccounts`**：通过 `ctx.two_factor_login()?` 签发与核验挑战，只有在 `verify(&accounts, code)` 通过后才能拿到待签发的 `AuthPrincipal`：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr, ExposeSecret};
use kxed_plugins::auth::{AppCtxAuth, AuthError, AuthPrincipal, LoginOptions, StoredTotp, TwoFactorAccounts};

struct Accounts;

impl TwoFactorAccounts for Accounts {
    async fn security_stamp(&self, _subject: &str) -> Result<Option<String>, AuthError> {
        Ok(None)
    }
    async fn totp(&self, _subject: &str) -> Result<Option<StoredTotp>, AuthError> {
        Ok(None)
    }
    async fn advance_totp(&self, _subject: &str, _step: i64) -> Result<bool, AuthError> {
        Ok(false)
    }
    async fn consume_recovery_code(&self, _subject: &str, _code: &str) -> Result<bool, AuthError> {
        Ok(false)
    }
}

async fn finish_two_factor(ctx: &AppCtx, challenge: &str, code: &str) -> Result<String, AppErr> {
    let principal = ctx.two_factor_login()?.open(challenge)?.verify(&Accounts, code).await?;
    let issued = ctx.auth_sessions()?.issue_token(principal, LoginOptions::default()).await?;
    Ok(issued.token.expose_secret().to_owned())
}
```

两步验证的安全门禁：

- **防篡改与安全戳联动**：`challenge` 不落库且不可作 Bearer 使用；过期、跨 guard 或签发后账户改密/停用，调 `open` / `verify` 均返 401 `invalid_login_challenge`。
- **防重放与防爆破**：6 位码走 `advance_totp`（仅接受严格晚于 `totp_last_step` 的时间步），其余输入走 `consume_recovery_code`；错误或重放返 401 `invalid_two_factor`，每账户受 `TWO_FACTOR_QUOTA`（300s 5 次，超限 429 `rate_limited`）保护。多实例集群须启用 `security.rate_limit.backend = "redis"` 共享限流计数。

### JSON 应用的 TOTP 管理

需要自定义两步验证绑定、解绑与恢复码重置接口时，内建账户表调用 `ctx.accounts()?.totp_setup()`，自管账户表为同一类型实现 `TotpAccounts` 后调用 `ctx.totp_setup(Accounts)?`：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::auth::{AppCtxAuth, AuthError, StoredTotp, TotpAccounts, TotpEnrollment, TotpSecret, TwoFactorAccounts};

struct Accounts;

impl TwoFactorAccounts for Accounts {
    async fn security_stamp(&self, _: &str) -> Result<Option<String>, AuthError> { Ok(None) }
    async fn totp(&self, _: &str) -> Result<Option<StoredTotp>, AuthError> { Ok(None) }
    async fn advance_totp(&self, _: &str, _: i64) -> Result<bool, AuthError> { Ok(false) }
    async fn consume_recovery_code(&self, _: &str, _: &str) -> Result<bool, AuthError> { Ok(false) }
}

impl TotpAccounts for Accounts {
    async fn enable_totp(&self, _: &str, _: &TotpSecret, _: i64, _: Vec<String>) -> Result<bool, AuthError> { Ok(false) }
    async fn disable_totp(&self, _: &str) -> Result<(), AuthError> { Ok(()) }
    async fn replace_recovery_codes(&self, _: &str, _: Vec<String>) -> Result<bool, AuthError> { Ok(false) }
}

async fn begin_totp(ctx: &AppCtx) -> Result<TotpEnrollment, AppErr> {
    let identity = ctx.require_identity().await?;
    ctx.totp_setup(Accounts)?.begin(&identity, "Acme", identity.subject()).await
}
```

- **四步生命周期**：`begin` 返回 10 分钟有效的 `{setup, secret, uri}`（已启用返 409 `totp_enabled_conflict`）；`confirm(&identity, setup, code)` 校验首码后落库并返回 8 个一次性恢复码明文（`RECOVERY_CODE_COUNT`）；`disable(&identity)` 停用；`regenerate_recovery_codes(&identity)` 重生成恢复码（未启用返 409 `totp_disabled_conflict`）。
- **状态码与近期密码保护**：无效 `setup` 返 422 `totp_invalid_setup`，首码错误返 422 `totp_invalid_code`（与登录第二步共用 `TWO_FACTOR_QUOTA`）；四个入口都必须叠加 `recent_auth = "15m"` 或 `require_recent_auth` 保护。底层原语见 `TotpSecret`、`recovery_codes`、`hash_recovery_code` 与 `matches_recovery_code`（非法密钥返 500 `totp_invalid_secret`，缺随机源返 503 `random_unavailable`）。

### 确认密码

改密、绑定/停用两步验证、注销账号等高危操作要求用户在近期重新输入过密码（sudo mode）。确认入口调用 `ctx.recent_auth()?.confirm(&identity, password, stored)` 签发确认 token；受保护的业务 Procedure 直接标注 `recent_auth = "15m"`：

<!-- 不编译：应用侧 Procedure recent_auth 声明示意 -->
```rust,ignore
use kxed::prelude::*;

#[mutation(name = "account.change_password", recent_auth = "15m", put = "/api/account/password")]
pub async fn change_password(ctx: &AppCtx, input: NewPassword) -> Result<(), AppErr> {
    let _who = ctx.require_identity().await?;
    let _ = input;
    Ok(())
}
```

原生路由与服务端渲染表单也可挂载 `require_recent_auth(Duration)` 中间件（客户端传请求头 `x-password-confirmation`，表单应用写入会话键 `RECENT_AUTH_SESSION_KEY`）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use axum::routing::{post, put};
use axum::{Json, Router};
use kxed_core::{AppCtx, AppErr, SecretString};
use kxed_plugins::auth::{require_recent_auth, AppCtxAuth};
use serde::Deserialize;
use std::time::Duration;

#[derive(Deserialize)]
struct Confirm {
    password: SecretString,
}

async fn confirm_password(ctx: AppCtx, Json(form): Json<Confirm>) -> Result<String, AppErr> {
    let identity = ctx.require_identity().await?;
    let stored_hash = "$argon2id$v=19$m=19456,t=2,p=1$...".to_owned();
    ctx.recent_auth()?.confirm(&identity, form.password, stored_hash).await
}

fn routes() -> Router {
    Router::new()
        .route("/account/confirm-password", post(confirm_password))
        .route("/account/password", put(|| async { "ok" }).layer(require_recent_auth(Duration::from_secs(900))))
}
```

- **频控与会话绑定**：输错密码返 422 `invalid_password`，每账户独立受 `PASSWORD_CONFIRMATION_QUOTA`（300s 5 次）约束；缺失或超期返 403 `auth_password_confirmation_required`（最长有效 `RECENT_AUTH_LIFETIME` 3 小时）。
- **防跨端复用**：确认 token 严格绑定当次认证记录 ID（JWT 绑定 `jti` 或整秒 `exp`，三者皆无返 500 `auth_password_confirmation_unsupported`）；重新登录或换账号后旧确认自动作废。

### 服务端渲染页面的未登录跳转

传统多页或混合渲染站点登记登录页后，未登录浏览器直接访问受保护页面会自动 302 跳转到 `/login?return_to=<原地址>`，登录成功后跳回原页面（API、`fetch` 与带 Bearer 请求仍返回 401 `unauthorized`）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use axum::response::Redirect;
use axum::Form;
use kxed_core::{AppCtx, AppErr, SecretString};
use kxed_plugins::auth::{AppCtxAuth, AuthPlugin, AuthPrincipal, AuthSessionValidator, LoginOptions};
use kxed_plugins::session::Session;
use serde::Deserialize;

fn authentication(accounts: impl AuthSessionValidator) -> AuthPlugin {
    AuthPlugin::new()
        .with_database(accounts)
        .with_sessions()
        .with_login_page("/login")
        .with_account_routes(["/logout"])
}

#[derive(Deserialize)]
struct Credentials {
    username: String,
    password: SecretString,
}

async fn verify(_ctx: &AppCtx, _form: &Credentials) -> Result<AuthPrincipal, AppErr> {
    Err(AppErr::unauthorized())
}

async fn login_submit(ctx: AppCtx, session: Session, Form(form): Form<Credentials>) -> Result<Redirect, AppErr> {
    let principal = verify(&ctx, &form).await?;
    let auth = ctx.auth_sessions()?;
    auth.login(&session, principal, LoginOptions::default()).await?;
    let target = auth.take_intended(&session).await?;
    Ok(Redirect::to(target.as_deref().unwrap_or("/dashboard")))
}
```

- **防开放重定向**：`return_to` 存取均经 `return_path` 与 `kxed_core::local_return_path` 过滤，拒绝站外域名、协议相对路径、控制字符以及 `with_account_routes` 登记的登出子树；表单 CSRF 配合见 [Session README](SESSION.md#csrf-token)。
- **插件发布登录页**：非默认 guard 使用 `AuthGuard::with_login_page`；自建认证页面插件可在 `Plugin::declare` 中发布 `LoginPageRegistration::new(guard, "/admin/sign-in")`。

### 登录时升级哈希

自管账户表校验密码统一使用 `PasswordVerifier::verify_and_upgrade`：账户不存在时传 `None` 执行同成本防枚举占位计算；未来调高或调低 `auth.password.hash_*` 参数后，存量用户下次登录会自动拿到 `PasswordCheck::Rehashed(new_hash)` 平滑升级：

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

调用 `AuthPlugin::with_audit_log()` 可将登录、签发、失败、限流、登出与撤销事件异步写入 `kxed_audit_log`；自定义监听可实现 `AuthObserver` 并通过 `AuthPlugin::with_observer(observer)` 注册，事件种类与字段见 [认证合同的认证事件](AUTH.md#认证事件)。

## Config

常规认证与 Argon2id 密码参数：

| key | default | contract |
|---|---:|---|
| `auth.backend` | `memory` | `with_backend` 使用的认证存储后端：`memory`、`redis`（别名 `valkey`）或 `database`（别名 `sql`） |
| `auth.redis_key_prefix` | 无 | `RedisAuthStore` 应用级键前缀（1..=64 ASCII 字符，默认取 `app.slug` 或 `kxed`） |
| `auth.default_guard` | `user` | `with_*` 声明的默认 guard 名 |
| `auth.guard_paths` | `[]` | `{ prefix, guard }` 列表，按最长前缀选择请求的 primary guard |
| `auth.guards.<guard>.stateful` | 无 | 指定 guard 的有状态配置，整体覆盖 `auth.stateful` |
| `auth.default_policy` | `required` | `anonymous` 或 `required`（默认保护新增路由） |
| `auth.anonymous_paths` | `[]` | 匿名放行的路径前缀，与 `required_paths` 合计最多 64 条、单条 <= 512 bytes |
| `auth.required_paths` | `[]` | 在公开前缀下重新收紧要求身份的子路径前缀（不含尾 `/`、查询串或片段） |
| `auth.max_bearer_bytes` | `8192` | Bearer 头最大字节数，范围 `128..=16384` |
| `auth.stateful.*` | 见认证合同 | token/session 有效期、闲置超时、每用户会话上限、读写超时与清理周期，见 [认证合同配置](AUTH.md#配置) |
| `auth.stateful.remember_lifetime` | `30d` | 「记住我」Cookie 登录有效期，范围 `session_lifetime..=365d`（整秒） |
| `auth.password.max_concurrency` | `4` | 同时执行的 Argon2 任务上限，范围 `1..=32` |
| `auth.password.max_password_bytes` | `1024` | 输入密码最大字节数，范围 `1..=16384` |
| `auth.password.max_hash_bytes` | `2048` | PHC 哈希字符串最大字节数，范围 `64..=16384` |
| `auth.password.max_memory_kib` | `65536` | 验密接受的最大内存开销，范围 `8..=262144` KiB |
| `auth.password.max_iterations` | `10` | 验密接受的最大迭代轮数，范围 `1..=64` |
| `auth.password.max_parallelism` | `16` | 验密接受的最大并行度，范围 `1..=32` |
| `auth.password.hash_memory_kib` | `19456` | 生成新哈希的内存开销（OWASP 推荐 19 MiB），范围 `8 * hash_parallelism..=max_memory_kib` |
| `auth.password.hash_iterations` | `2` | 生成新哈希的迭代轮数，范围 `1..=max_iterations` |
| `auth.password.hash_parallelism` | `1` | 生成新哈希的并行度，范围 `1..=max_parallelism` |

Argon2id 另设组合防爆预算：`max_concurrency * max_memory_kib <= 524288`，且再乘 `max_iterations` 不超过 `4194304` KiB-passes。

无状态 JWT 配置（默认关闭；业务可撤销登录态请使用上面的 token 或 session，JWT 适用于接入外部身份提供商）：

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

签发有状态 token 时可通过 `LoginOptions::abilities` 限制该令牌的权限子集（默认 `["*"]` 继承账户完整角色与权限）：

- **`TokenScope` 收窄**：`AuthGuards::token_scope(identity)` 对受限 token 返回 `Abilities(..)`；`GuardAccessRegistry` 自动将权限收窄为账户权限与 `abilities` 的交集且剥离全部角色，因此 `ctx.require_role`、Procedure `permission` 与 `AuthorizationPlugin` 自动遵守同一上限。
- **插件登记匿名路径**：依赖 `AuthCapability` 的插件可在 `Plugin::build` 向 `AnonymousPaths` 调用 `register(prefix)` 或 `register_exact(path)`（精确路径优先，如 `FlyAccountPlugin` 精确公开 11 条账户路由而不暴露其下子路径）。

### feature 与密码学后端

| package feature | facade feature | 引入能力 | 密码学后端 |
|---|---|---|---|
| 无 | `auth` | Argon2id、SHA-256、jsonwebtoken（仅 `use_pem`） | ring |
| `session` | `auth-session` | 接入 `kxed-plugins` Cookie 登录 | ring |
| `storage-sqlite` | `auth-sqlite` | `SqlAuthStore` 与内建账户表的 SQLite 驱动 | ring |
| `storage-postgres` | `auth-postgres` | `SqlAuthStore` 与内建账户表的 PostgreSQL 驱动 | ring |
| `storage-mysql` | `auth-mysql` | `SqlAuthStore` 与内建账户表的 MySQL / TiDB 驱动 | ring |

本插件使用 `ring` 实现 `jsonwebtoken` 的 `CryptoProvider`（覆盖 HS/RS/PS/ES/EdDSA），不编入 `aws-lc-rs` 或存在已知漏洞的 `rsa` 依赖；启动时调用 `install_crypto_provider()` 自动就位。

### 指标与运维命令

开启主包 `auth` feature 后，`/metrics` 自动输出以下指标（所有声明的 guard 从 0 初始化）：

| 指标 | 含义 |
| --- | --- |
| `kxed_auth_decisions_total{guard,outcome}` | HTTP 认证裁决计数，`outcome` 取 `authenticated`、`anonymous`、`unauthorized`、`conflict`、`bad_request`、`unavailable` |
| `kxed_auth_unavailable_total{reason}` | 按 `UnavailableCause` 细分的 503 存储或依赖不可用次数 |
| `kxed_auth_store_timeout_total{guard,source}` | 认证存储超时次数，`source` 区分 `request` 与 `background` |
| `kxed_auth_renew_failure_total` | 异步活动续期写库失败次数（不影响当次请求放行） |
| `kxed_auth_store_pool_exhaustion_total` | 业务连接池满载、改由独立探测连接完成健康检查的次数 |
| `kxed_auth_observer_drop_total` | 认证事件异步队列满（1024 条）导致的丢弃次数 |
| `kxed_auth_login_limit_saturation_total{limit}` | 触发每账户登录上限（`account`）或两步验证上限（`two_factor`）的次数 |

内建 CLI 运维子命令（共享数据库后端下可用，`--guard` 指定用户体系）：

- **会话管理**：`auth session list <subject>` 查看有效会话与来源设备，`auth session revoke <subject>` 按全部、`--session`、`--device` 或 `--except` 下线，以及 `auth session prune` 分批清理过期记录。
- **内建账户管理**（启用 `with_accounts()` 时自动注册）：`auth user create/show/list/password/disable/enable/delete` 与 `auth totp reset/rekey`（密钥轮换步骤见 [crypto 轮换](../../core/src/crypto/README.md#轮换)，命令详情见 [运维命令教程](../../../docs/guide/04-commands.md#内建命令)）。

### Password verification 与 lifecycle

`PasswordVerifier` 在受管阻塞线程池（`kxed-core` blocking worker）上运行 Argon2id v19：

- **输入与参数防线**：超 `max_password_bytes` 返回 `InputTooLong`；PHC 字符串不符合 Argon2id v19 或内存/轮数/并行度超出 `max_*` 配置上限时返回 `PasswordVerifyError::HashRejected`。
- **过载与停机语义**：超出 `auth.password.max_concurrency` 或插件 1024 个受管任务配额时立即返回 `Busy`（503）；进程进入停机排空（drain）后返回 `Unavailable`，已开始计算的同步哈希受硬内存与轮数上限保护直至收尾完成。
