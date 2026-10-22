# kxed-plugin-auth

`kxed-plugin-auth` 提供服务端可撤销 token、cookie session、可选 JWT 验证和有界 Argon2 密码验证。业务登录态使用 `AuthSessions` 管理，登出会撤销服务端认证记录。它直接实现 `kxed_core::plugin::Plugin`，可以独立于 facade 使用。

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-auth = { git = "https://github.com/StringKe/kxed.git", features = ["session", "storage-postgres"] }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，写法见[仓库 README 快速开始](../../README.md#快速开始)。`storage-sqlite`、`storage-postgres` 与 `storage-mysql` 打开 `kxed-plugin-seaorm` 的同名 driver feature；`storage-postgres` 与 `storage-mysql` 在编译期引用 `sqlx-core` 补丁副本的标记，开它们时要照抄[依赖补丁](../../README.md#依赖补丁)的 `[patch.crates-io]`，漏掉时编译失败。

`AuthPlugin` 在 `HttpStage::Authentication` 安装 middleware，在 `AppState` 发布 `PasswordVerifier`，配置 store 时同时发布 `AuthSessions`。handler、Task 与命令里用 `AppCtxAuth`（经 `kxed::prelude` 匿名引入）取它们：`ctx.password_verifier()?` 与 `ctx.auth_sessions()?`（缺省 guard；其他 guard 用 `ctx.auth_sessions_of(guard)?`），没有注册 `AuthPlugin` 时返回 500 `state_not_registered`。不在请求里的代码（Task、Cron、durable 订阅、命令）只有账户 id 时，用 `ctx.default_guard()?` 取 `auth.default_guard`，再拼 `Uid::of(&guard, id)` 或 notify 的 `Recipient::user_of(&guard, id)`，不写死 guard 名。`kxed::plugins::auth` 是同一 package 的 re-export。

全部名字平铺在 crate 根，`use` 只有一条路径。按用途分组如下：接入登录用前两行，账户表、确认密码与 TOTP 管理在 handler 用到时引入，账户校验与存储只在自实现存储时用：

| 用途 | 名字 |
|---|---|
| 接入与登录 | `AuthPlugin`、`AppCtxAuth`、`AuthSessions`、`AuthPrincipal`、`LoginOptions`、`RevokeScope`、`IssuedToken`、`AuthError` |
| 密码 | `PasswordVerifier`、`PasswordCheck`、`PasswordVerifyError` |
| 账户校验与存储 | `AuthSessionValidator`、`StoredAuthSession`、`AuthSessionInfo`、`TokenScope`、`AuthStore`、`SharedAuthStore`、`MemoryAuthStore`，SQL feature 下的 `SqlAuthStore` |
| 账户表（SQL feature） | `SeaOrmAccounts`、`TotpRekey`、`users`、`user_recovery_codes`、`MIN_PASSWORD_CHARS`、`LOGIN_QUOTA`、`ACCOUNT_LOGIN_QUOTA`、`SOURCE_QUOTA` |
| 未登录跳转 | `AuthPlugin::with_login_page`、`AuthGuard::with_login_page`、plugin 在 `declare` 里发布的 `LoginPageRegistration`，账户路由 `with_account_routes`，登录后回原页由认证层在登录页 GET 上存下、`take_intended` 取回（`session` feature），地址拼接 `login_url` |
| 确认密码 | `RecentAuth`、`require_recent_auth`、`RequireRecentAuth`、`RequireRecentAuthService`、`RECENT_AUTH_HEADER`、`RECENT_AUTH_SESSION_KEY`、`RECENT_AUTH_LIFETIME`、`PASSWORD_CONFIRMATION_QUOTA` |
| TOTP 管理 | `TotpSetup`、`TotpAccounts`、`TotpEnrollment`、`TOTP_SETUP_LIFETIME`、`RECOVERY_CODE_COUNT` |
| 两步登录 | `LoginStep`、`TwoFactorLogin`、`PendingLogin`、`TwoFactorAccounts`、`StoredTotp`、`TotpSecret`、`TotpError`、`recovery_codes`、`hash_recovery_code`、`matches_recovery_code`、`LOGIN_CHALLENGE_LIFETIME`、`TWO_FACTOR_QUOTA`、`TOTP_STEP_SECONDS` |
| 配置与观测 | `AuthConfig`、`AuthGuardConfig`、`PasswordConfig`、`JwtConfig`、`AuthPolicy`、`AuthMetrics`、`AuthAudit` 等，完整清单见 [SPEC 模块表](../../docs/SPEC.md) |

## 接入业务认证

框架不根据进程数量切换存储，各实例连同一个共享数据库就共享登录态。SQL 存储支持 PostgreSQL、MySQL、TiDB（自建；TiDB Cloud 已实现，真实环境验证 UNKNOWN，见 [已知问题](../../docs/KNOWN-ISSUES.md#tidb-cloud)）与 SQLite；SQLite 开启 `storage-sqlite`，MySQL 与 TiDB 都开启 `storage-mysql`。TiDB Cloud 连接串需带 `ssl-mode=VERIFY_IDENTITY`。

日常写法是同时注册 `SeaOrmPlugin`，认证记录存进它连接的库：

```rust
use kxed_plugin_auth::{AuthPlugin, AuthSessionValidator};

fn authentication(accounts: impl AuthSessionValidator) -> AuthPlugin {
    AuthPlugin::new().with_database(accounts).with_sessions()
}
```

`with_database` 要求注册 `SeaOrmPlugin`（经 facade 需要任一 `seaorm-*` feature，`auth-*` 单独不导出它），start 时在 `SeaOrmPlugin` 的库上按 `audit.actor_id_type` 执行 `SqlAuthStore::migrate`，并以 guard 名为 namespace 构造 `SqlAuthStore`。连接不归 `SeaOrmPlugin` 管理，或要自选 namespace 时，自己建表并构造存储，再交给 `with_store`：

```rust
use kxed_core::audit::AuditConfig;
use kxed_plugin_auth::{AuthError, AuthPlugin, AuthSessionValidator, SqlAuthStore};
use kxed_plugin_auth::sea_orm::DatabaseConnection;

async fn authentication(
    database: DatabaseConnection,
    audit: &AuditConfig,
    accounts: impl AuthSessionValidator,
) -> Result<AuthPlugin, AuthError> {
    SqlAuthStore::migrate(&database, audit.actor_id_kind()).await?;
    let store = SqlAuthStore::new(database, "business").await?;
    Ok(AuthPlugin::new().with_store(store, accounts).with_sessions())
}
```

这时 SQL 连接由应用创建和关闭，各实例使用相同 namespace。

`with_sessions()` 要求同时注册 `SessionPlugin`。生产环境为 cookie 数据提供共享 SessionStore，例如现有 Redis adapter；认证记录与 cookie 数据必须都可由接入实例读取。仅使用 bearer token 时省略 `with_sessions()`。`MemoryAuthStore::new(capacity)` 用于明确接受进程内语义的场景；N>1 下它与连到内存 SQLite 的 `SqlAuthStore` 需要 `fabric.allow_process_local` 列出 `auth`，否则带 seeds 启动的进程 start 失败，见 [进程内数据的判定](../../docs/SCALING.md#进程内数据的判定)。

`with_store` 的第二个参数是账户 validator，存储与它必须一起声明，见 [认证合同](../../docs/AUTH.md#身份方式)。`with_*` 声明默认 guard `user`。另一套用户体系用 `AuthPlugin::guard(AuthGuard::new("admin")?.with_store(..).with_sessions())` 追加，业务从 `AuthGuards::get("admin")` 取它的 `AuthSessions`。principal 的 subject 必须能转换成 `audit.actor_id_type`，默认是十进制主键。

业务验证密码或其他凭据后调用 `AuthSessions::issue_token` 或 `login`。token 原文只在签发结果的 `SecretString` 中返回一次；数据库只保存摘要。应用使用 `revoke_current`、`RevokeScope` 和 `logout` 撤销登录态，用 `AuthSessionValidator` 检查账户状态、租户资格与安全戳，它的 `valid` 直接写成 `async fn`。Fly 的 `FlyAccounts` 实现该 validator。

会话 API、撤销边界、SQL 并发合同及业务接入责任见 [认证合同](../../docs/AUTH.md)。

### 注册、改密与「记住我」

注册与改密用 `PasswordVerifier::hash` 生成哈希，登录用 `verify_and_upgrade` 校验（见下文 [登录时升级哈希](#登录时升级哈希)），两者共用 `auth.password` 的并发名额与受管阻塞 task，不在 async handler 里同步跑 Argon2：

```rust
use kxed_core::SecretString;
use kxed_plugin_auth::{LoginOptions, PasswordVerifier, PasswordVerifyError};

async fn register(passwords: &PasswordVerifier, password: SecretString) -> Result<String, PasswordVerifyError> {
    passwords.hash(password).await
}

fn sign_in_options(remember: bool) -> LoginOptions {
    LoginOptions { remember, ..LoginOptions::default() }
}
```

登录 handler 校验密码后把 `sign_in_options(form.remember)` 交给 `AuthSessions::login(&session, principal, options)`。`LoginOptions::remember` 对应登录页的「记住我」：认证记录的期限取 `auth.stateful.remember_lifetime`、不按 `session_idle_timeout` 闲置过期，session cookie 带同一到期时刻的 `Max-Age`，浏览器重启后仍保持登录；之后修改 session 的请求也不会把 cookie 缩回 `session.expiry`。它与普通 session 一样可撤销：`logout`、`revoke`（`RevokeScope::All` 让全部设备上的「记住我」失效）、安全戳变化与账户 validator 判失效都立即生效；每次登录都换新的 session ID。token 签发带 `remember` 时返回 `AuthError::Invalid`。

`LoginOptions::ip` 与 `user_agent` 记下登录来源：`ip` 传 `ctx.client_ip()`（与 `ClientIp` 同一结论），`user_agent` 传请求的 `User-Agent`，去掉控制字符后至多保留 256 字节，缺省不记。`AuthSessions::sessions(subject)` 与 `auth session list` 返回它们；这是个人信息，会话列表只给账户本人与运维看。

### TOTP 两步验证

`TotpSecret` 是 RFC 6238 的共享密钥（HMAC-SHA1、30 秒一步、6 位）：`generate()` 生成，`provisioning_uri(issuer, account)` 给出二维码内容，`verify(code, unix_secs, last_step)` 前后各容忍一步，只接受晚于 `last_step`（上次成功的 step）的码并返回命中的 step。应用按「已存 step 早于它」条件写回账户行，同一个码就只能用一次；密钥落库前用 `ctx.crypto()` 加密。`recovery_codes(n)` 生成恢复码明文，`hash_recovery_code` 得到逐条加盐的摘要落库，`matches_recovery_code` 常量时间比较、只判定不删除，用掉的恢复码由应用删除。`TotpError` 能用 `?` 转成 `AppErr`：密钥不合法 500 `totp_invalid_secret`，取不到随机数 503 `random_unavailable`。Fly 账户已经内置这一整套流程。

### JSON 两步登录

SPA 与移动端后端的登录分两步：密码验过、账户启用了 TOTP 时只给客户端一个 challenge，不签发 token；客户端再提交 challenge 与 6 位码或恢复码，验过才签发。

#### 账户表在 `with_accounts()` 或 Fly 里

`AuthPlugin::new().with_accounts()` 的账户表不必自己实现任何 trait：`ctx.accounts()?.login` 收用户名与 `SecretString` 密码，返回 `LoginStep`，第二步写 `verify(challenge, code)`，签发用 `accounts.auth_sessions()`。完整的注册、登录与 TOTP 管理接口见 [JSON API 教程](../../docs/guide/19-api.md)：

```rust
use kxed_core::{AppCtx, AppErr, ExposeSecret, SecretString};
use kxed_plugin_auth::{AppCtxAuth, AuthPrincipal, LoginOptions, LoginStep};

async fn token(ctx: &AppCtx, principal: AuthPrincipal) -> Result<serde_json::Value, AppErr> {
    let issued = ctx.accounts()?.auth_sessions().issue_token(principal, LoginOptions::default()).await?;
    Ok(serde_json::json!({ "token": issued.token.expose_secret() }))
}

/// `POST /login`：启用了 TOTP 的账户只拿到 `two_factor`。
async fn login(ctx: &AppCtx, username: &str, password: SecretString) -> Result<serde_json::Value, AppErr> {
    match ctx.accounts()?.login(username, password).await? {
        LoginStep::Authenticated(principal) => token(ctx, principal).await,
        LoginStep::Challenge(challenge) => Ok(serde_json::json!({ "two_factor": challenge })),
    }
}

/// `POST /login/two-factor`，body 是 `{"challenge": "..", "code": ".."}`。
async fn two_factor(ctx: &AppCtx, challenge: &str, code: &str) -> Result<serde_json::Value, AppErr> {
    let principal = ctx.accounts()?.verify(challenge, code).await?;
    token(ctx, principal).await
}
```

Fly 的 `SeaOrmAccountService` 同名同形：`ctx.fly_two_factor()?` 的 `login`、`verify` 与 `auth_sessions()` 写法相同，都按账户所属 guard 取，不另传 guard。只有 Fly 账户有租户，`FlyTwoFactor::login` 多收一个 `tenant`，取法见 [Fly 的账户与会话](../../docs/FLY.md#账户与会话)。`ctx.auth_sessions()?` 与 `accounts.auth_sessions()` 是缺省 guard 的同一个句柄。

#### 自管账户表时实现 `TwoFactorAccounts`

账户表由应用自己管理时用 `ctx.two_factor_login()?`：密码验过后 `challenge(&principal)` 返回 challenge 字符串，第二步 `open(challenge)` 还原待验证的登录，`verify(&accounts, code)` 验过才交出要签发的 `AuthPrincipal`，没有别的途径从待验证的登录拿到它。`accounts` 是应用实现的 `TwoFactorAccounts`：

```rust
use kxed_core::{AppCtx, AppErr, ExposeSecret};
use kxed_plugin_auth::{AppCtxAuth, AuthError, AuthPrincipal, LoginOptions, TwoFactorAccounts, StoredTotp};

struct Accounts;

impl TwoFactorAccounts for Accounts {
    async fn security_stamp(&self, _subject: &str) -> Result<Option<String>, AuthError> {
        // 读账户行的安全戳；账户已删除或停用时返回 None。不用安全戳的应用直接返回 None。
        Ok(None)
    }

    async fn totp(&self, _subject: &str) -> Result<Option<StoredTotp>, AuthError> {
        // 读账户行：用 ctx.crypto() 解密后的密钥与 totp_last_step；没启用 TOTP 时返回 None。
        Ok(None)
    }

    async fn advance_totp(&self, _subject: &str, _step: i64) -> Result<bool, AuthError> {
        // UPDATE users SET totp_last_step = :step WHERE id = :subject AND (totp_last_step IS NULL OR totp_last_step < :step)
        Ok(false)
    }

    async fn consume_recovery_code(&self, _subject: &str, _code: &str) -> Result<bool, AuthError> {
        // 事务内逐条 matches_recovery_code，删掉匹配的那一条，删到才返回 true。
        Ok(false)
    }
}

/// `POST /login`：密码已验过。启用了 TOTP 的账户只拿到 challenge。
async fn after_password(ctx: &AppCtx, principal: AuthPrincipal, totp_enabled: bool) -> Result<serde_json::Value, AppErr> {
    if totp_enabled {
        let challenge = ctx.two_factor_login()?.challenge(&principal)?;
        return Ok(serde_json::json!({ "two_factor": challenge }));
    }
    let issued = ctx.auth_sessions()?.issue_token(principal, LoginOptions::default()).await?;
    Ok(serde_json::json!({ "token": issued.token.expose_secret() }))
}

/// `POST /login/two-factor`，body 是 `{"challenge": "..", "code": ".."}`。
async fn two_factor(ctx: &AppCtx, challenge: &str, code: &str) -> Result<String, AppErr> {
    let principal = ctx.two_factor_login()?.open(challenge)?.verify(&Accounts, code).await?;
    let issued = ctx.auth_sessions()?.issue_token(principal, LoginOptions::default()).await?;
    Ok(issued.token.expose_secret().to_owned())
}
```

challenge 由 `app.key` 签名，5 分钟（`LOGIN_CHALLENGE_LIFETIME`）后过期，不进认证存储，bearer 认证不认它；被改过、过期或属于其他 guard 时 `open` 返回 401 `invalid_login_challenge`，客户端回到密码那一步。

challenge 带上 `principal` 签发时的安全戳。`verify` 先用 `security_stamp` 读账户当前的戳比对，签发之后改过密码、停用或删除的账户返回 401 `invalid_login_challenge`，不消费码；验过返回的 principal 原样带回这个戳与 challenge 里的租户，签发的 token 照常受换戳撤销。

戳一致后 `verify` 按账户计一次 `TWO_FACTOR_QUOTA`（300 秒 5 次），满额 429 `rate_limited`，验过清零。6 位数字按 TOTP 校验并经 `advance_totp` 推进 step，其他输入按恢复码交给 `consume_recovery_code`；码不符、重放或账户没启用 TOTP 都是 401 `invalid_two_factor`，`TwoFactorAccounts` 返回的 `AuthError` 按原映射（存储故障 503）。

计数用 `SecurityPlugin` 发布的 `RateLimiter`，与 HTTP 限流同一后端；没注册 `SecurityPlugin` 时用 `AuthPlugin` 在 start 发布到本 App 的进程内计数。这时缺省 guard 有认证存储的 `AuthPlugin` 报出进程内数据面 `rate_limit`：启动时已在集群里（配置了 `fabric.seeds`）而 `fabric.allow_process_local` 没有列出 `rate_limit` 时，`config check` 与 start 都失败，运行期才被加入集群只写 warn。多进程部署注册 `SecurityPlugin` 并设 `security.rate_limit.backend = "redis"`；只有不用账户表登录（`ctx.accounts()`）、两步登录、TOTP 启用（`TotpSetup`）与确认密码（`ctx.recent_auth()`）的应用才可以只列出 `rate_limit` 承认，否则 `SOURCE_QUOTA`、`LOGIN_QUOTA`、`ACCOUNT_LOGIN_QUOTA`、`TWO_FACTOR_QUOTA` 与 `PASSWORD_CONFIRMATION_QUOTA` 在 N 个进程上各算各的，同一来源与同一用户名每个窗口能猜 N 倍次数。

两种写法的两个入口都放在 `/login` 前缀下，另按来源的 `security.rate_limit.routes` 一并限速，口径见 [AUTH.md](../../docs/AUTH.md#应用责任)。

账户属于非缺省 guard 时用同名的 `_of` 入口：`ctx.two_factor_login_of("admin")?` 的 challenge 用途与失败计数都按 `admin` 区分，缺省 guard 的 `ctx.two_factor_login()?` 打不开它签出的 challenge；第二步验过后用 `ctx.auth_sessions_of("admin")?` 签发。guard 未声明或没有认证记录存储时与 `auth_sessions_of` 同一个 500 `auth_store_not_registered`。

### 登录时升级哈希

登录只有 `verify_and_upgrade` 这一种写法，对应 Laravel 的 `Hash::check` 加 rehash_on_login：账户不存在传 `None`，插件做一次同成本的占位运算并返回 `Invalid`；调高或调低 `auth.password.hash_*` 之后，旧账户的哈希在下一次登录时升级：

```rust
use kxed_core::SecretString;
use kxed_plugin_auth::{PasswordCheck, PasswordVerifier, PasswordVerifyError};

/// 返回密码是否正确，以及要写回账户行的新哈希。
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

存储哈希的 m、t、p 任一与当前配置不同就返回 `Rehashed`。写回时以旧哈希为条件：`UPDATE users SET password_hash = :new WHERE id = :id AND password_hash = :old`，登录期间用户改过密码时这条更新不生效，不会覆盖新密码。生成新哈希时名额已满或正在停机，结论退回 `Valid`，这次登录照常成立，下次登录再升级。

### 确认密码

改密、停用两步验证、删除账户这类操作，要求用户在最近一段时间内重新输入过密码，对应 Laravel 的 `password.confirm`。确认入口把当前账户行的密码哈希交给 `ctx.recent_auth()?.confirm(&identity, password, stored)`，它重新校验密码并签发确认 token；受保护的路由挂 `require_recent_auth(max_age)`：

```rust
use axum::routing::{post, put};
use axum::{Json, Router};
use kxed_core::{AppCtx, AppErr, SecretString};
use kxed_plugin_auth::{require_recent_auth, AppCtxAuth};
use serde::Deserialize;
use std::time::Duration;

#[derive(Deserialize)]
struct Confirm {
    password: SecretString,
}

/// 读当前账户行的密码哈希，查询从略。
async fn password_hash(_ctx: &AppCtx, _subject: &str) -> Result<String, AppErr> {
    Err(AppErr::not_found())
}

/// `POST /account/confirm-password`：返回 `{"confirmation": ..}`，客户端把它放进请求头 `x-password-confirmation`。
async fn confirm_password(ctx: AppCtx, Json(form): Json<Confirm>) -> Result<Json<serde_json::Value>, AppErr> {
    let identity = ctx.require_identity().await?;
    let stored = password_hash(&ctx, identity.subject()).await?;
    let confirmation = ctx.recent_auth()?.confirm(&identity, form.password, stored).await?;
    Ok(Json(serde_json::json!({ "confirmation": confirmation })))
}

fn account_routes() -> Router {
    Router::new()
        .route("/account/confirm-password", post(confirm_password))
        .route("/account/password", put(|| async { "changed" }).layer(require_recent_auth(Duration::from_secs(900))))
}
```

密码不符返回 422 `invalid_password`。`confirm` 按 guard 加 subject 计 `PASSWORD_CONFIRMATION_QUOTA`（每账户 300 秒 5 次），满额 429 `rate_limited`，确认成功清零；持有被盗会话的一方换来源也只能在这个额度内猜密码。计数与两步登录用同一个限流器（`SecurityPlugin` 发布的 `RateLimiter`，没注册时按进程计数），额度是单独的一份，确认成功不会清掉两步验证的失败计数。

客户端把确认 token 放进请求头 `x-password-confirmation`（`RECENT_AUTH_HEADER`）。layer 在确认时刻距今不到 `max_age` 时放行，token 自身最长 3 小时（`RECENT_AUTH_LIFETIME`，与 Laravel 缺省的 `password_timeout` 相同）。没有身份 401，确认缺失、被改、过期或属于别的登录 403 `auth_password_confirmation_required`，客户端据此弹出密码确认。token 由 `app.key` 签名，不写认证存储，多进程配同一把 `app.key` 即可。

token 绑定 guard、subject 与这次登录：token 与 cookie session 身份绑定认证记录，同一账户的另一次登录、别的账户与别的 guard 都用不了它，登出或撤销后身份本身失效，token 随之没用。JWT 没有认证记录，带非空字符串 `jti`（不超过 256 字节）时绑定 `jti`，否则绑定这张 JWT 的到期时刻（整秒）：`jti` 或到期时刻不同的另一张 JWT 用不了它；没有 `jti` 时，同一账户在同一秒签发、TTL 相同的两张 JWT 无法区分，需要区分多端登录的发行方应签发 `jti`。JWT 不能撤销，token 在 JWT 到期或 `max_age` 之前一直有效。身份既没有认证记录也没有 `jti` 与到期时刻（例如关掉 `auth.jwt.require_expiration` 后不带 `exp` 与 `jti` 的 JWT）时 `confirm` 返回 500 `auth_password_confirmation_unsupported`，不签发只绑 subject 的 token。

服务端渲染的表单应用发不了自定义请求头：注册了 `SessionPlugin`（auth 的 `session` feature）时，layer 在请求头缺失时读 session 里 `RECENT_AUTH_SESSION_KEY` 的值，确认入口把 token 存进去即可：

```rust
use axum::response::Redirect;
use axum::Form;
use kxed_core::{AppCtx, AppErr, SecretString};
use kxed_plugin_auth::{AppCtxAuth, RECENT_AUTH_SESSION_KEY};
use kxed_plugin_session::Session;
use serde::Deserialize;

#[derive(Deserialize)]
struct Confirm {
    password: SecretString,
}

/// 读当前账户行的密码哈希，查询从略。
async fn password_hash(_ctx: &AppCtx, _subject: &str) -> Result<String, AppErr> {
    Err(AppErr::not_found())
}

/// `POST /account/confirm-password` 的表单版本。
async fn confirm_form(ctx: AppCtx, session: Session, Form(form): Form<Confirm>) -> Result<Redirect, AppErr> {
    let identity = ctx.require_identity().await?;
    let stored = password_hash(&ctx, identity.subject()).await?;
    let token = ctx.recent_auth()?.confirm(&identity, form.password, stored).await?;
    session.insert(RECENT_AUTH_SESSION_KEY, token).await?;
    Ok(Redirect::to("/account"))
}
```

session 里的 token 同样按这次登录校验：同一浏览器换账户或重新登录后，旧的确认不再放行。确认入口另按来源在 `security.rate_limit.routes` 限速。

### 服务端渲染页面的未登录跳转

不用 Fly 的 cookie session 站点在 `AuthPlugin` 上登记登录页，对应 Laravel `auth` 中间件的 `redirectTo`：`auth.default_guard` 的 `required` 路径收到未登录的页面导航（`Accept` 含 `text/html` 的 GET 或 HEAD，不带 bearer token）时，认证层 302 到 `/login?return_to=<原路径与查询串>`；其余请求（`fetch`、curl、API 客户端与表单提交）仍是 401 `unauthorized`，认证存储不可用时是 503 `authentication_unavailable`，都不跳转。

登录后回到原页对应 Laravel 的 `redirect()->intended()`，由认证层自动记录：本 guard 未登录的浏览器 GET 登录页（不带 bearer token）时，认证层把查询参数 `return_to` 校验后按 guard 存进 session，不带或不合格时删掉上一次留下的值，登录页 handler 不必自己记；存下的值不变时不写 session，没有 cookie 又没有要记的地址的访客（爬虫、拨测）不新建 session 记录，要写而 session 存储写不进时这次 GET 回 503 `authentication_unavailable`；结果页的「Sign in to continue」链接与 302 都带同一个参数，两条路都经这里。登录 POST 在 `AuthSessions::login` 成功之后用同一个 guard 的 `take_intended(&session)` 取出并删除，表单不必回传它。

存入与取出都经 `return_path(raw, account_routes)` 校验：先过 `kxed_core::local_return_path`，站外、协议相对、反斜杠与带 TAB 或换行的地址都不接受，再排除登录页本身与 `with_account_routes` 登记的退出、注册等账户路由和它们之下的子路径，登录后跳回这些地址只会再次登录或立即退出。账户路由与登录页一起登记一次。原地址按 guard 存，一个 guard 的登录页存下的地址不会被另一个 guard 的登录取走。`AuthSessions::login` 会清空 session 里的匿名数据（CSRF token、购物车草稿等），本 guard 的原地址是唯一随登录保留的一项，所以 `take_intended` 写在 `login` 之后。完整往返（未登录 GET 被 302 到 `/login?return_to=..`，登录后 303 回原页）：

```rust
use axum::response::{Html, Redirect};
use axum::Form;
use kxed_core::{AppCtx, AppErr, SecretString};
use kxed_plugin_auth::{AppCtxAuth, AuthPlugin, AuthPrincipal, AuthSessionValidator, LoginOptions};
use kxed_plugin_session::Session;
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

/// `GET /login`：认证层已经存下 `return_to`，这里只给表单。
async fn login_page() -> Html<&'static str> {
    Html("<form method=\"post\" action=\"/login\">..</form>")
}

/// 校验用户名与密码，查询从略。
async fn verify(_ctx: &AppCtx, _form: &Credentials) -> Result<AuthPrincipal, AppErr> {
    Err(AppErr::unauthorized())
}

/// `POST /login`：登录之后取出原地址，没有时回到缺省页。
async fn login(ctx: AppCtx, session: Session, Form(form): Form<Credentials>) -> Result<Redirect, AppErr> {
    let principal = verify(&ctx, &form).await?;
    let auth = ctx.auth_sessions()?;
    auth.login(&session, principal, LoginOptions::default()).await?;
    let target = auth.take_intended(&session).await?;
    Ok(Redirect::to(target.as_deref().unwrap_or("/dashboard")))
}
```

示例省略了表单的 CSRF 校验，做法见 [Session README 的 CSRF token](../session/README.md#csrf-token)。登录页自动按精确路径匿名，不用写进 `auth.anonymous_paths`；它被 `auth.required_paths` 收紧、账户路由不是路径规则时 `config check` 与启动报同一个配置错误。`local_return_path` 的规则见 [AUTH 的签发与使用](../../docs/AUTH.md#签发与使用)。测试自己的登录页时用 `testing` feature 的 `kxed::testing::HOSTILE_RETURN_PATHS` 逐条作 `return_to` 打开登录页，断言登录后 `take_intended` 取不到它、跳回缺省页，见 [SPEC 的官方插件和请求 pipeline](../../docs/SPEC.md#32-官方插件和请求-pipeline)。

登录页按 guard 登记：其他 guard 的登录页写 `AuthGuard::with_login_page`，没有登录页的 guard 的页面仍回 401，不会被送到别的 guard 的登录页。这个 guard 的登录 POST 用 `ctx.auth_sessions_of("admin")?` 取它的 `AuthSessions`，`login` 与回原页都按它存取；`ctx.auth_sessions()?` 只给缺省 guard，用它登录会把身份与原地址记到缺省 guard 名下。guard 未声明或没有认证记录存储时 `auth_sessions_of` 返回 500 `auth_store_not_registered`。这个 guard 要两步登录与 TOTP 管理时同样用 `ctx.two_factor_login_of("admin")?` 与 `ctx.totp_setup_of("admin", accounts)?`，见 [JSON 两步登录](#json-两步登录)；`with_accounts()` 的账户表只挂在缺省 guard 上，非缺省 guard 的账户表由应用实现 `TwoFactorAccounts` 与 `TotpAccounts`。自己挂载登录页的 plugin 只在 `declare` 里发布一条登记，写法只有这一种：

```rust
use kxed_core::plugin::{Plugin, PluginDeclaration};
use kxed_core::GuardName;
use kxed_plugin_auth::{AuthCapability, LoginPageRegistration};

struct AdminLogin;

impl Plugin for AdminLogin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        let admin = GuardName::new("admin").expect("a valid guard name");
        declaration
            .require_capability::<AuthCapability>()
            .publish(LoginPageRegistration::new(Some(admin), "/admin/sign-in"));
    }
}
```

`AuthPlugin` 在 `check_config` 与启动里读出这些登记，与应用登记的登录页用同一个判定核对：登录页被 `auth.required_paths` 收紧、登记给未声明的 guard、同一 guard 两个不同的登录页时，`config check` 与启动报同一个配置错误，plugin 不必自己写预检。登记可带 `LoginPageRegistration::with_account_routes(..)`，同一登录页的几次登记合并账户路由。`FlyAccountPlugin` 这样登记账户所属 guard 的 `{base}/login`，账户路由是 `{base}`，登录页同样由认证层存下原地址、登录后 `take_intended` 取回。`AuthGuards::login_page(guard)` 读出某个 guard 的登录页，`login_url(login, target)` 拼出与认证层 302 相同形状的地址，Livecell 首屏结果页的登录出口用这两者。

### JSON 应用的 TOTP 管理

不用 Fly 的应用用 `TotpSetup` 让用户自己启用、停用 TOTP 与重新生成恢复码，对应 Fortify 的两步验证端点。它在取得时绑定账户表：[SeaORM 账户表](#seaorm-账户表) 用 `ctx.accounts()?.totp_setup()`，自己的账户表在 `TwoFactorAccounts` 之外再实现 `TotpAccounts` 的三个写入方法，用 `ctx.totp_setup(accounts)?` 取，账户属于非缺省 guard 时用 `ctx.totp_setup_of("admin", accounts)?`，只认这个 guard 的身份；路由由应用挂载：

```rust
use axum::routing::post;
use axum::{Json, Router};
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_auth::{require_recent_auth, AppCtxAuth, AuthError, StoredTotp, TotpAccounts, TotpEnrollment, TotpSecret, TwoFactorAccounts};
use serde::Deserialize;
use std::time::Duration;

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

impl TotpAccounts for Accounts {
    async fn enable_totp(&self, _subject: &str, _secret: &TotpSecret, _step: i64, _recovery_hashes: Vec<String>) -> Result<bool, AuthError> {
        // 事务内：UPDATE users SET totp_secret = :加密后的密钥, totp_last_step = :step WHERE id = :subject AND totp_secret IS NULL，
        // 更新到一行时再整组写入恢复码摘要并返回 true。
        Ok(false)
    }

    async fn disable_totp(&self, _subject: &str) -> Result<(), AuthError> {
        Ok(())
    }

    async fn replace_recovery_codes(&self, _subject: &str, _recovery_hashes: Vec<String>) -> Result<bool, AuthError> {
        Ok(false)
    }
}

/// `POST /account/two-factor`：返回 `{setup, secret, uri}`，`uri` 生成二维码；验证器 App 里显示的账户名这里取 subject。
async fn begin(ctx: AppCtx) -> Result<Json<TotpEnrollment>, AppErr> {
    let identity = ctx.require_identity().await?;
    Ok(Json(ctx.totp_setup(Accounts)?.begin(&identity, "Acme", identity.subject()).await?))
}

#[derive(Deserialize)]
struct Enable {
    setup: String,
    code: String,
}

/// `POST /account/two-factor/confirm`：返回恢复码明文，只给这一次。
async fn confirm(ctx: AppCtx, Json(form): Json<Enable>) -> Result<Json<Vec<String>>, AppErr> {
    let identity = ctx.require_identity().await?;
    Ok(Json(ctx.totp_setup(Accounts)?.confirm(&identity, &form.setup, &form.code).await?))
}

/// `DELETE /account/two-factor`。
async fn disable(ctx: AppCtx) -> Result<(), AppErr> {
    let identity = ctx.require_identity().await?;
    ctx.totp_setup(Accounts)?.disable(&identity).await
}

/// `POST /account/two-factor/recovery-codes`。
async fn regenerate(ctx: AppCtx) -> Result<Json<Vec<String>>, AppErr> {
    let identity = ctx.require_identity().await?;
    Ok(Json(ctx.totp_setup(Accounts)?.regenerate_recovery_codes(&identity).await?))
}

/// 四个入口都改这个账户的两步验证，一起挂在确认密码之后。
fn two_factor_routes() -> Router {
    Router::new()
        .route("/account/two-factor", post(begin).delete(disable))
        .route("/account/two-factor/confirm", post(confirm))
        .route("/account/two-factor/recovery-codes", post(regenerate))
        .layer(require_recent_auth(Duration::from_secs(900)))
}
```

`begin` 生成新密钥，不写账户行：待确认的密钥放在 `app.key` 签名的 `setup` token 里，10 分钟（`TOTP_SETUP_LIFETIME`）内有效；已启用的账户返回 409 `totp_enabled_conflict`，要换密钥先停用。`confirm` 用验证器 App 给出的第一个码确认，通过后经 `enable_totp` 写入密钥、命中的 step 与 8 条（`RECOVERY_CODE_COUNT`）恢复码摘要，这个码在登录第二步不能再用。`regenerate_recovery_codes` 让旧恢复码全部作废，没启用时 409 `totp_disabled_conflict`。别的 guard 的身份一律 401。

setup token 被改、过期或属于别的账户返回 422 `totp_invalid_setup`，码不符 422 `totp_invalid_code`。它与登录第二步的 401 `invalid_two_factor` 是两个 code：这里用户已登录，是表单校验失败，客户端不应回到登录页。确认与登录第二步共用同一份每账户 `TWO_FACTOR_QUOTA` 计数（300 秒 5 次），满额 429 `rate_limited`，确认成功清零。`disable` 与 `regenerate_recovery_codes` 本身不验密码也不做两步验证，所以四个入口像上面的 `two_factor_routes` 一样挂在 `require_recent_auth` 之后。

### SeaORM 账户表

不用 Fly 的 SPA 与移动端后端不必自己建用户表、写注册登录和上面两个 trait 的持久化，对应 Laravel Fortify 的 users 表与注册、登录 action。开任一 SQL 存储 feature（经 facade 是 `auth` 加任一 `seaorm-*`），注册 `SeaOrmPlugin`，把 `with_database(..)` 换成 `with_accounts()`：

```rust
use kxed_core::{AppCtx, AppErr, ExposeSecret, SecretString};
use kxed_plugin_auth::{AppCtxAuth, AuthPlugin, LoginOptions, LoginStep};

fn authentication() -> AuthPlugin {
    AuthPlugin::new().with_accounts()
}

/// `POST /register`：建账户并直接签发 token。
async fn register(ctx: &AppCtx, username: &str, password: SecretString) -> Result<String, AppErr> {
    let principal = ctx.accounts()?.register(username, password).await?;
    let issued = ctx.auth_sessions()?.issue_token(principal, LoginOptions::default()).await?;
    Ok(issued.token.expose_secret().to_owned())
}

/// `POST /login`：启用了 TOTP 的账户只拿到 challenge。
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

/// `POST /login/two-factor`：challenge 与验证码或恢复码交回同一张账户表。
async fn two_factor(ctx: &AppCtx, challenge: &str, code: &str) -> Result<String, AppErr> {
    let accounts = ctx.accounts()?;
    let principal = accounts.verify(challenge, code).await?;
    let issued = accounts.auth_sessions().issue_token(principal, LoginOptions::default()).await?;
    Ok(issued.token.expose_secret().to_owned())
}

/// `PUT /account/password`，挂在 `require_recent_auth` 之后：换哈希也换安全戳，返回给当前客户端的新 token。
async fn change_password(ctx: &AppCtx, password: SecretString) -> Result<String, AppErr> {
    let principal = ctx.accounts()?.change_password(&ctx.require_identity().await?, password).await?;
    let issued = ctx.auth_sessions()?.issue_token(principal, LoginOptions::default()).await?;
    Ok(issued.token.expose_secret().to_owned())
}

/// `POST /account/confirm-password`：返回交给 `require_recent_auth` 的确认 token。
async fn confirm_password(ctx: &AppCtx, password: SecretString) -> Result<String, AppErr> {
    let identity = ctx.require_identity().await?;
    ctx.accounts()?.confirm_password(&identity, password).await
}

/// `DELETE /me`，挂在 `require_recent_auth` 之后：账户行、恢复码与这个账户的全部 token 一起删掉。
async fn delete_me(ctx: &AppCtx) -> Result<(), AppErr> {
    ctx.accounts()?.delete_current(&ctx.require_identity().await?).await?;
    Ok(())
}
```

`with_accounts()` 在 start 时先照 `with_database` 建认证记录表，再执行 `SeaOrmAccounts::migrate` 建 `kxed_users`（`id` 的十进制文本就是 subject，用户名唯一，Argon2id 哈希、安全戳、`disabled`、加密的 TOTP 密钥与最近一次成功的 step）与 `kxed_user_recovery_codes`，结构完整时只读目录、不执行 DDL；缺表或缺索引时 PostgreSQL 在带 5s `lock_timeout` 的事务里建，用 advisory lock 串行多个进程的建表；MySQL 与 TiDB 在同一会话里设 `lock_wait_timeout = 5` 并用 `GET_LOCK('kxed_accounts_ddl', 5)` 串行，拿到锁后重新判定排序规则。写事务持锁超过上限时启动失败而不是排队。

建表之后发布账户表并用它作缺省 guard 的账户 validator；handler、seeder 与命令用 `ctx.accounts()?` 取 `SeaOrmAccounts`，没用 `with_accounts()` 时 500 `state_not_registered`。实体在 `kxed_plugin_auth::users` 与 `user_recovery_codes`，业务表可以按 `users::Column::Id` 关联。缺 `SeaOrmPlugin` 时预检与启动报 `AuthPlugin::with_database or with_accounts requires SeaOrmPlugin`；没配 `app.key` 时同样在预检与启动报配置错误，TOTP 密钥与确认 token 要用它。`SeaOrmAccounts` 的公开方法除启动时调用的 `migrate` 返回 `AuthError` 外都返回 `AppErr`，handler、Task 与命令里都直接用 `?`；它实现的 `TwoFactorAccounts` 与 `TotpAccounts` 是 trait 合同，仍返回 `AuthError`。

用户名先做 Unicode NFKC 规整，再转小写、去掉首尾空白，按这个结果存储与比较：只差大小写或全角半角的名字（`Alice`、`Ａlice`）是同一个账户，只差重音的（`jose`、`josé`）是两个账户。MySQL 与 TiDB 上 `kxed_users` 建成 `utf8mb4_bin`，比较只看规整后的字节，结论在 PostgreSQL、MySQL、TiDB 与 SQLite 上相同；`migrate` 遇到排序规则不是 `utf8mb4_bin` 的旧账户表时执行 `ALTER TABLE kxed_users CONVERT TO CHARACTER SET utf8mb4 COLLATE utf8mb4_bin`，已存的用户名不改写；转换期间账户表的写入受阻，大表在低峰期先手工执行这条 ALTER。`register` 在规整后的用户名为空、超过 191 个字符、含控制字符、双向控制符或零宽等不显示的字符（Unicode `Default_Ignorable_Code_Point`，规则与 Fly 的账户名一致）时 422 `invalid_username`，已被占用 409 `username_taken`，密码短于 12 个字符（`MIN_PASSWORD_CHARS`，与 Fly 相同）422 `password_too_short`；成功时返回带安全戳的 principal。

`login` 对用户名不存在、密码不符与账户已停用都返回 401 `invalid_credentials`，账户不存在时照样做一次同成本的 Argon2id 运算；存储哈希的参数过时时按 [登录时升级哈希](#登录时升级哈希) 以旧哈希为条件写回，登录期间改过的密码不被覆盖。启用了 TOTP 的账户得到 `LoginStep::Challenge`，challenge 与 `ctx.two_factor_login()?` 签出的同一种，`verify(challenge, code)` 的错误与额度同上文的 `PendingLogin::verify`。

`login` 在校验密码之前计额度，按 Fly 登录限流的（用户名, 来源）、来源、账户三维做法。来源是 `ctx.accounts()` 取句柄时请求的 `ClientIp`，按 `source_prefix` 规整（IPv4 取地址，IPv6 取 /64）；没有 HTTP 请求的上下文共用一个来源。查库之前先原子地占一次来源额度 `SOURCE_QUOTA`：同一来源 60 秒内没成功的尝试已满 20 次时直接 429 `rate_limited`，不再占用连接池，同一来源同时发出的一批失败尝试也只有 20 个走到查库；登录成功用 `RateLimiter::refund` 原子地退回自己占的这一次，与并发的失败尝试不互相覆盖，同一出口地址后面的多个真实用户不互相挤占。Fly 的来源额度是 300 秒 20 次，窗口不同。

已存在的用户名按 guard、规整后的用户名与来源计 `LOGIN_QUOTA`（每分钟补 5 次、最多连续 5 次），满额 429 `rate_limited` 且不再校验密码；另按账户计 `ACCOUNT_LOGIN_QUOTA`（300 秒 50 次），满额时不整体拒绝，每个来源每 300 秒仍放行一次，同时写 `account-wide login failures reached the limit` warn（每进程每 60 秒至多一条，其余计入 `suppressed`）并计入 `kxed_auth_login_limit_saturation_total{limit="account"}`。登录成功清零这个（用户名, 来源）与账户的计数。外人从一个来源连错只锁住自己，真实用户换个来源照常登录。

不存在的用户名不按用户名计，只计入这个来源共用的一份同样 5 次的额度，随机用户名因此撑不大进程内计数表。计数表（每个额度 65,536 个键）满了以后，需要新键的登录 503 `rate_limit_unavailable`，不在不计数的情况下放行；已在表里的来源照常计数。来源按 /64 计，一个 IPv6 /48 含 65,536 个 /64，控制一个 /48 的攻击者轮换 /64 就能让表持续是满的，期间真实用户第一次登录得到 503；缓解是在入口的反向代理按 IPv6 /48 限流，或用 `security.rate_limit.backend = "redis"` 让计数不受进程内表容量限制。剩余风险：没配按来源分档时，同一来源对不存在的用户名先拿到 429，能据此区分用户名是否存在，注册的 409 `username_taken` 同样透露这一点；控制 K 个来源的攻击者每 300 秒能对一个账户猜约 50 + K 次，密码哈希成本是另一层约束。

计数与两步登录用同一个限流器：注册了 `SecurityPlugin` 时用它的后端，没注册时按进程计数，集群里按进程内数据面 `rate_limit` 判定。`security.rate_limit.routes` 的缺省是空表，登录与注册入口按来源与路径的分档要应用自己配，写法见 [JSON API 的用户账户与登录](../../docs/guide/19-api.md#用户账户与登录)。

账户表的每次读写受缺省 guard 的 `auth.stateful.operation_timeout`（缺省 5s）约束：库冻结或连接黑洞时，登录、注册、改密、停用、删除、两步验证与 TOTP 重新加密的读写在这个期限后按存储不可用返回 503 `unavailable`，不会挂到 handler 期限。超时的写入可能已经提交，`register` 得到 503 后再注册同名可能得到 409 `username_taken`。

方法按参数分两类，名字与 Fly 的 `FlyAdmin` 相同：面向当前登录者的 `current`、`confirm_password`、`change_password`、`delete_current`、`delete_current_within` 与 `totp_setup()` 的四个入口都收 `impl AsRef<Identity>`，`&ctx.require_identity().await?` 可以直接内联，身份属于别的 guard 时一律 401；按账户 id 操作的方法收与 `users::Model::id`、命令的 `--id` 同类型的 `i64`，不看 guard，只留给运维命令与 seeder：`find_by_id(id)`、`set_password(id, password)`、`set_disabled(id, disabled)`、`reset_totp(id)`、`delete_user(id)` 与 `delete_user_within(&txn, id)`。

按 id 操作的方法遇到不存在的账户一律不报错：`find_by_id` 与 `set_password` 返回 `None`，其余返回 `false`，调用方按返回值判断；面向当前登录者的入口遇到已删除的账户时 401（`delete_current` 与 `delete_current_within` 返回 `false`）。`find_by_username`、`list_users` 与 `rekey_totp` 不定位单个账户，不分这两类。

token 与 session 记下签发时的安全戳。`change_password(&identity, password)`、`set_password` 与 `set_disabled` 都换新戳，这个账户已签出的 token 与 session 在下一次认证时失效；改密返回带新戳的 principal，供当前客户端重新签发。`current(&identity)` 读当前登录者的账户行，对应 Laravel 的 `$request->user()`，账户已删除或停用时 401。改密路由挂在 [确认密码](#确认密码) 的 `require_recent_auth` 之后，确认入口调 `confirm_password(&identity, password)`：它读当前账户行的哈希交给 `RecentAuth::confirm`，账户已删除或停用时 401，其余错误码与额度同 `RecentAuth::confirm`。`find_by_username` 按规整后的用户名读账户行，`list_users(after, limit)` 按 id 分页。

`delete_current(&identity)` 与 `delete_user(id)` 在一个事务里删掉账户行与它的恢复码，提交后按 `RevokeScope::All` 撤销这个账户的认证记录，用户名随即可以重新注册；账户不存在返回 `false`。业务表经外键引用这个账户时返回 409 `account_referenced`，账户不动：先删业务表里按 `users::Column::Id` 引用它的行，再删账户。删除账户的路由同样挂在 `require_recent_auth` 之后，写法见上面的 `delete_me`。

要让两边一起提交，handler 用 `delete_current_within(&txn, &identity)`，运维与 seeder 按 id 用 `delete_user_within(&txn, id)`：在应用自己开的事务里删账户行与恢复码，事务回滚时账户仍在，账户不存在返回 `false`。事务与 Task 的 `.within` 同一写法，用 `ctx.db()?.begin_write().await?` 开；事务开在别的库上时返回 500 `account_transaction_database_mismatch`。这两个方法不撤销认证记录，提交后 validator 查不到账户，这些 token 与 session 在下一次认证时失效。

同库按 `kxed_users` 表的[库身份](../../docs/GLOSSARY.md#db-identity)判定，与 Task 的 `.within` 同一比法：MySQL 连接没选库时按别的库拒绝；经代理把同一个连接池分到多台 MySQL 主库时两侧的 `server_uuid` 可能不同，随机按别的库拒绝，要固定连到同一台主库。PostgreSQL 的连接角色被收回 `pg_control_system()` 的执行权限时，取身份的查询报错：启动时 auth 账户表启动失败（`account table database identity`），运行期 `delete_current_within` 与 `delete_user_within` 返回 503，修法见 [排查表](../../docs/guide/troubleshooting.md)。

TiDB 没有可查的集群标识，两个 TiDB 集群上的同名库按同样迁移顺序建表时 `TIDB_TABLE_ID` 可能相同、无法区分，删除会落在事务所在的那个集群上，这一点由部署保证：业务事务与账户表连着同一个集群。

`SeaOrmAccounts` 实现 `TwoFactorAccounts` 与 `TotpAccounts`，两步登录的第二步直接收 `&ctx.accounts()?`，[JSON 应用的 TOTP 管理](#json-应用的-totp-管理) 的四个入口经 `ctx.accounts()?.totp_setup()` 取，不必另传账户表。TOTP 密钥用 `app.key` 加密并与账户 id 绑定，复制到别的账户行后解不开，按存储损坏返回 503；`app.previous_keys` 里的旧密钥照常解开，本人通过两步验证时密钥按当前 `app.key` 重新加密写回。轮换 `app.key` 后从 `previous_keys` 删旧 key 之前，运行 `auth totp rekey`（`SeaOrmAccounts::rekey_totp`）把其余账户一并重新加密，输出 `unreadable 0` 后再删，步骤见 [crypto 的轮换](../../crates/core/src/crypto/README.md#轮换)。step 按「已存 step 早于它」条件更新，恢复码按 id 删除，同一个码并发提交只有一个成立；停用 TOTP 后恢复码一律不认。

账户只挂在缺省 guard 上。运维用 `auth user` 与 `auth totp` 命令建、查看、停用、删除与恢复账户，见 [运维命令](#运维命令)。`migrate fresh` 只删业务表，`kxed_users` 是 `kxed_` 前缀的框架表，不随它清空：注册账户的 seeder 要先 `find_by_username` 再 `register`，写法见 [迁移与演示数据](../../docs/guide/20-migrations.md#演示数据)。测试里用 `kxed::testing` 的 `TestApp::create_account(username, password)` 造账户，它返回带安全戳的 principal，直接交给 `acting_as`；不带安全戳的 `AuthPrincipal::new(..)` 会被账户表拒绝。

### 认证事件

`AuthPlugin::with_observer(observer)` 登记实现 `AuthObserver` 的观察者，登录、签发、失败、登出、撤销与限流各发一个 `AuthEvent`，经有界队列异步交给它；`with_audit_log()` 是写 `kxed_audit_log` 的现成观察者，要求注册 `SeaOrmPlugin`。时机、字段与丢弃计数见 [AUTH 认证事件](../../docs/AUTH.md#认证事件)。

## HTTP authentication

middleware 接受可撤销 bearer token、已登录 cookie session 和显式开启的 JWT。JWT 使用固定 issuer、audience、algorithm 与 verification key 校验，再将 claims 编译为 `Identity`。JWT 保持无状态，`logout` 不撤销 JWT。HTTP 与 WebSocket upgrade 使用同一 path policy。最长匹配规则获胜，`/api` 只匹配 `/api` 与 `/api/...`，不匹配 `/apix`。

`default_policy` 默认为 `required`，未声明的路径都要求身份。登录等公开入口用 `anonymous_paths` 列出；`required_paths` 在公开前缀下再划出要求身份的子路径。required 路由缺少 primary guard 的身份时返回 `401`；任何路由上 `Bearer` 凭据无效都返回 `401`。`Basic` 等其他 scheme 的 `Authorization` 不是本层凭据，按无凭据交给路径策略，反向代理转发的 Basic 认证头不会让公开路由失败。路径规则按 percent-decode 后的路径匹配，配置须写解码后的形式，不满足 `kxed_core::is_path_rule` 的规则在启动前拒绝，完整规则见 [AUTH.md](../../docs/AUTH.md#身份合同)；无法唯一解码的请求路径返回 `400`。重复 bearer header、同一 guard 的 cookie 与 bearer 并存、已有 identity 与新凭据冲突时返回 `400`。认证存储、validator 或请求上下文不可用时返回带 `Retry-After: 1` 的 `503`；响应不带原因，原因类别见 [AUTH.md](../../docs/AUTH.md#存储与生命周期)。非 required 路由上 cookie 登录的某个 guard 存储故障时请求照常执行，该 guard 的身份缺席并带不可用标记，authz、`Authenticated<G>` 与 `AppCtx::require_*` 读到它时返回 `503` 而不是 `401`，规则见 [AUTH.md](../../docs/AUTH.md#身份合同)。

start 发布 `AuthMetrics`，把 HTTP authentication stage 的每个请求计为 `kxed_auth_decisions_total{guard,outcome}`。guard 是请求路径的 primary guard；路径无法解码或缺少请求上下文时记在默认 guard 下。

| 请求结果 | `outcome` |
| --- | --- |
| 带 primary guard 身份放行 | `authenticated` |
| 无身份放行 | `anonymous` |
| 401 | `unauthorized` |
| 凭据冲突的 400 | `conflict` |
| 路径无法唯一解码的 400 | `bad_request` |
| 503 | `unavailable` |

所有声明的 guard 每个 outcome 都从 0 输出，失败原因（验签、过期、撤销）不进标签。`count(guard, outcome)` 读单个计数。

`render_metrics()` 同时输出下表的进程内计数，语义与日志限流见 [AUTH.md](../../docs/AUTH.md)。启用 kxed facade 的 `auth` feature 时固定 renderer 把 `render_metrics()` 写进 `/metrics`。

| 指标 | 计入条件 |
| --- | --- |
| `kxed_auth_unavailable_total{reason}` | 每个 `UnavailableCause` 都从 0 输出 |
| `kxed_auth_store_timeout_total{guard,source}` | 每个带 AuthStore 的 guard，按 `source="request"` 与 `source="background"` 区分 |
| `kxed_auth_renew_failure_total` | 续期写入失败但认证仍成功 |
| `kxed_auth_store_pool_exhaustion_total` | `SqlAuthStore` 健康探测取不到业务池连接、由探测连接应答 |
| `kxed_auth_observer_drop_total` | 认证事件队列已满，事件没交给 `with_observer` 登记的观察者就丢弃 |
| `kxed_auth_login_limit_saturation_total{limit}` | `limit="account"`：`with_accounts()` 账户表登录撞上账户维度额度 `ACCOUNT_LOGIN_QUOTA`；`limit="two_factor"`：两步登录第二步或 TOTP 确认撞上 `TWO_FACTOR_QUOTA`，同时写 `two-factor failures reached the limit` warn（带 `user`、`limit` 与 `suppressed`，每进程每 60 秒至多一条）。每个请求计 1 |

请求热路径借用 `RequestContext`，并用 `has_identity()` 检查身份存在性，不 clone context 或 identity。JWT payload 大小先受 `max_bearer_bytes` 限制；claim 字符串随后受 framework `Identity` 的 subject、tenant 与 metadata 上限约束。

## Config

| key | default | contract |
|---|---:|---|
| `auth.default_guard` | `user` | `with_*` 声明的 guard 名 |
| `auth.guard_paths` | `[]` | `{ prefix, guard }`，最长前缀选择 primary guard |
| `auth.guards.<guard>.stateful` | 无 | 该 guard 的认证配置，整体覆盖 `auth.stateful` |
| `auth.default_policy` | `required` | `anonymous` 或 `required` |
| `auth.anonymous_paths` | `[]` | 与 required path 合计最多 64 条，每条最多 512 bytes |
| `auth.required_paths` | `[]` | 绝对 path prefix，不含 query、fragment 或结尾 `/` |
| `auth.max_bearer_bytes` | `8192` | `128..=16384` |
| `auth.stateful.*` | 见认证合同 | 有效期、闲置超时、会话容量、存储期限与清理预算 |
| `auth.password.max_concurrency` | `4` | `1..=32` |
| `auth.password.max_password_bytes` | `1024` | `1..=16384` |
| `auth.password.max_hash_bytes` | `2048` | `64..=16384` |
| `auth.password.max_memory_kib` | `65536` | 每次验证 `8..=262144` KiB |
| `auth.password.max_iterations` | `10` | `1..=64` |
| `auth.password.max_parallelism` | `16` | `1..=32` |
| `auth.password.hash_memory_kib` | `19456` | `PasswordVerifier::hash` 的 memory，`8 * hash_parallelism..=max_memory_kib` |
| `auth.password.hash_iterations` | `2` | `1..=max_iterations` |
| `auth.password.hash_parallelism` | `1` | `1..=max_parallelism` |
| `auth.stateful.remember_lifetime` | `30d` | 「记住我」登录的有效期，`session_lifetime..=365d`，整秒 |

`hash_*` 的缺省值是 OWASP 对 Argon2id 的推荐值（19 MiB、2 轮、1 路），必须落在 `max_*` 之内，否则新生成的哈希自己验不过，section 校验直接拒绝。Argon2 还执行两个组合门禁：`max_concurrency * max_memory_kib <= 524288`，并且再乘 `max_iterations` 后不得超过 `4194304` KiB-passes。这样多个单独合法值不能组合成不受控的 process memory 或 CPU work。

JWT 默认关闭。`auth.jwt.enabled = true` 时必须同时配置至少一个 issuer、audience 与密钥。只用一把 HS256 密钥时写 `auth.jwt.secret`（环境变量 `KXED__AUTH__JWT__SECRET`），`AuthPlugin::new()` 不需要其他代码；RS256、EC、EdDSA 或要轮换密钥时改写 `auth.jwt.keys`：

| key | default | contract |
|---|---:|---|
| `auth.jwt.enabled` | `false` | 打开 JWT 验证 |
| `auth.jwt.secret` | `null` | 单把 HS256 密钥的简写，`SecretString`，标准 Base64；与 `auth.jwt.keys` 二选一，同时设置时启动失败；只服务一个 issuer，`issuers` 多于一个时改用 `keys` |
| `auth.jwt.guard` | `null` | JWT 身份所属 guard，未设置时为 `auth.default_guard`；启用 JWT 且有 key 由此缺省落入带 AuthStore 的默认 guard 时启动失败，见 [身份合同](../../docs/AUTH.md#身份合同) |
| `auth.jwt.issuers` | `[]` | 最多 16 个唯一值，每个最多 512 bytes |
| `auth.jwt.audiences` | `[]` | 最多 16 个唯一值，每个最多 512 bytes |
| `auth.jwt.clock_skew` | `"60s"` | `0s..=300s`，整秒 |
| `auth.jwt.reject_expiring_in_less_than` | `"0s"` | `0s..=300s`，整秒 |
| `auth.jwt.require_expiration` | `true` | 要求 `exp` claim |
| `auth.jwt.validate_not_before` | `true` | 校验已有 `nbf` claim |
| `auth.jwt.require_not_before` | `false` | 为 `true` 时同时要求开启校验 |
| `auth.jwt.require_type` | `false` | 为 `true` 时要求 header `typ=JWT` |
| `auth.jwt.tenant_claim` | `null` | identity tenant 取自的 claim；JWT 缺少该 claim 时身份没有 tenant，claim 不是非空字符串时拒绝，见 [AUTH.md](../../docs/AUTH.md#身份方式) |
| `auth.jwt.metadata_claims` | `[]` | 最多 16 个唯一 name 与 claim mapping |
| `auth.jwt.keys` | `[]` | 最多 32 把 key；多 key 时每把都要唯一 `kid`；`issuers` 多于一个时每把都要设置 `issuer` |
| `auth.jwt.keys[].guard` | `null` | 这把 key 验出的身份所属 guard，覆盖 `auth.jwt.guard` |

每把 key 的 `issuer` 必须出现在 `auth.jwt.issuers` 中，该 key 只接受 `iss` 等于它的 token；只有一个 issuer 时 `issuer` 可省略。`Identity` 只由 guard 与 `sub` 确定，不含 issuer，所以不同 issuer 的 key 必须落在不同 guard（key 的 `guard`，未设置时为 `auth.jwt.guard`），否则启动失败。这样合作方签发的 `sub = "admin"` 属于合作方 guard，不会得到内部 guard 中 `admin` 的身份与授权；同一 issuer 的轮换 key 可以共用 guard。

HMAC key 使用标准 Base64，encoded material 最多 8192 bytes，HS256、HS384、HS512 的 decoded key 分别至少为 32、48、64 bytes（RFC 7518 第 3.2 节），解码失败或长度不足在配置加载时拒绝，错误只写算法与下限。RSA、EC 与 EdDSA key 使用最多 65536 bytes 的 PEM。algorithm 与 material format 必须匹配。所有已配置 key 即使 JWT 当前关闭，也会在 plugin startup 解析；错误只返回稳定类别，不输出 secret。

## feature 与密码学后端

| package feature | facade feature | 带进的依赖 | 密码学后端 |
|---|---|---|---|
| 无 | `auth` | jsonwebtoken（只开 `use_pem`）、Argon2、SHA-256 | ring |
| `session` | `auth-session` | `kxed-plugin-session` | ring |
| `storage-sqlite` | `auth-sqlite` | sea-orm SQLite | ring（sea-orm 的 rustls） |
| `storage-postgres` | `auth-postgres` | sea-orm PostgreSQL | ring（sea-orm 的 rustls） |
| `storage-mysql` | `auth-mysql` | sea-orm MySQL 与 TiDB | ring（sea-orm 的 rustls） |

jsonwebtoken 不开启它自带的 `aws_lc_rs` 或 `rust_crypto` 后端。框架的 TLS 依赖已经编译 ring，再编译 aws-lc-rs 只会多一套 C 构建；`rust_crypto` 依赖的 `rsa` crate 有尚无修复版本的 RUSTSEC-2023-0071。本 package 用 ring 实现 jsonwebtoken 的 `CryptoProvider`（`RING_PROVIDER`），覆盖 HS256/384/512、RS256/384/512、PS256/384/512、ES256/384 与 EdDSA 的签名和验签，不支持 JWK 辅助函数。

jsonwebtoken 的后端是进程级设置，第一次签名或验签时确定，之后不能更换。AuthPlugin 启动时调用 `install_crypto_provider()` 安装 ring 后端；`kxed_plugin_auth::jsonwebtoken` 是上游 crate 的再导出，其中 `encode` 与 `decode` 先做同样的安装，可以在 plugin 启动前使用。应用直接依赖 jsonwebtoken 并在 AuthPlugin 启动前签发 JWT 时，先调用 `install_crypto_provider()`；应用已经安装了自己的后端时，这个调用保留应用的选择。

## token abilities 与授权上限

`LoginOptions::abilities` 是有状态 token 的权限上限。`AuthGuards::token_scope(identity)` 给出 `TokenScope`：session、JWT 与 abilities 含 `*` 的 token 为 `Account`，其余 token 为 `Abilities(..)`，认证记录不存在、与身份的 guard、subject、tenant 不符或账户被 validator 判为失效为 `Revoked`。`AuthPlugin` 为带认证记录存储的 guard 注册到 `GuardAccessRegistry` 的来源按这个范围收窄：受限 token 只得到 `GuardAccess` 权限与 abilities 的交集（两侧各取被对方覆盖的更窄模式），没有角色；`Revoked` 得到空 grants。`AppCtx::require_role`、`require_permission` 与 `AuthorizationPlugin` 因此都按 token 上限裁决，`AuthorizationPlugin` 的完整规则见其 README。`AuthSessions::allows(identity, ability)` 仍可在 handler 里检查单个 ability。

`LoginOptions::default()` 的 abilities 是 `["*"]`：这样签出的 token 带账户的全部角色与权限。要收窄时显式列出可用的权限；写空表的 token 不带账户的任何角色与权限，`require_role` 与 `require_permission` 一律 403。

`AuthGuards::requires_identity(path)` 按 `auth.required_paths`、`auth.anonymous_paths`、经 `AnonymousPaths` 登记的前缀与精确路径以及 `auth.default_policy` 判定原始路径是否要求身份，与 HTTP layer 一样先 `canonical_path`，无法唯一解码时返回 `None`。不经过 HTTP router 的路径（Livecell 站内导航、重挂与页面命令）据此与首屏使用同一策略。`AuthConfig::requires_identity(path, registered)` 是同一判定，`registered` 是 `&[AnonymousRule]`（`Prefix` 或 `Exact`），供其他 plugin 的预检使用。

必须匿名可达的 plugin 路由用 `AnonymousPaths` 登记：`AuthPlugin` 在 build 期把它放进 `AppState`，依赖 `AuthCapability` 的 plugin 在自己的 `Plugin::build` 里调用 `register(prefix)` 或 `register_exact(path)`。`register` 覆盖前缀自身与段边界下的子路径；`register_exact` 只覆盖这一个路径，不含子路径与尾斜杠形式，先于全部前缀规则生效。`AuthPlugin::start` 把登记的规则与 `auth.anonymous_paths` 合并后封存，start 之后再登记返回错误；与 `auth.required_paths` 中某一条同名的登记让启动失败，精确路径也计入 64 条上限。`FlyAccountPlugin` 用 `register_exact` 逐条登记自己挂载的 9 个账户路由，挂在账户路由之下的应用路由（例如 `/account/profile/export`）仍要求登录。完整规则见 [AUTH](../../docs/AUTH.md)。

## 运维命令

应用 binary 带三条命令，`--guard <name>` 选 guard，缺省是 `auth.default_guard`：`auth session list <subject>` 列出仍有效的 token 与 session，`auth session revoke <subject>` 撤销全部或用 `--session`、`--device`、`--except` 缩小范围（破坏性命令，非 TTY 下要带 `--force`），`auth session prune` 清理过期与保留期已过的记录，一次至多 10000 条，按该 guard 的 `cleanup_batch_size` 分块删除，每块一个事务、各自计 `operation_timeout`，某块不满时停下，输出 `pruned` 与 `more`，`more` 为 true 表示停在上界、可能还有，重跑同一条命令接着清。命令只作用于共享 `AuthStore`（如 `with_database`）；`MemoryAuthStore` 的记录只在服务进程内存里，命令按服务不可用拒绝执行。

用了 `with_accounts()` 时另有账户命令：`auth user create/show/list/password/disable/enable/delete` 与 `auth totp reset/rekey`，指定账户用用户名或 `auth user list` 给出的 `--id <ID>`，逐条语义见 [运维命令](../../docs/guide/09-commands.md#内建命令)。写法与 Fly 的 `fly user`、`fly totp` 相近，两边都能按用户名或 `--id` 删除账户，外键引用时都报 409 `account_referenced`，破坏性命令的确认提示都写出解析到的账户 id 与库里存的用户名。差异有三处：这里没有租户，所以没有 `member` 命令；这里的 `delete_user` 在方法内撤销认证记录、账户不存在时返回 `Ok(false)`，Fly 的 `AccountAdmin::delete_user` 只删表、不存在时返回 `Denied`，撤销由 `fly user delete` 在提交后做；这里没有 `totp import` 命令。从旧系统迁入已绑定的 TOTP 密钥时，在应用自己的迁移或 seeder 里对 `ctx.accounts()?` 调 `TotpAccounts::enable_totp`，密钥用 `TotpSecret::from_base32` 读入：迁入是一次性的批量数据迁移，经公开 API 一次写完，不另设逐个账户的命令。完整对照见 [LAYOUT 的两套账户表对照](../../docs/LAYOUT.md#两套账户表对照)。

## 默认值的取舍

`default_policy` 默认 `required`，新增路由默认受保护。token 默认及最大有效期 7 天。`with_store` 必须同时给出 `AuthSessionValidator`。三项的理由见 [认证合同](../../docs/AUTH.md#配置)。

## Password verification 与 lifecycle

`PasswordVerifier::hash` 按 `auth.password.hash_*` 生成 Argon2id v19 的 PHC 哈希，每次随机 salt；输入超过 `max_password_bytes` 返回 `InputTooLong`，名额与停机的判定与校验相同。

`PasswordVerifier::verify` 接收拥有所有权的 `SecretString` 与 PHC hash。只接受 Argon2id v19，解析完整 `Params`，对 memory、iteration 与 parallelism 应用 framework 上限，再由 Argon2 校验 output、salt 和其余 PHC 结构。正确 password 返回 `Ok(true)`，错误 password 返回 `Ok(false)`，畸形或超限 hash 返回 `PasswordVerifyError::HashRejected`。

登录时用 `verify_and_upgrade(password, Option<String>)`：账户不存在传 `None`，插件按最近一次校验通过上限检查的真实哈希参数（之前没有时取 Argon2 缺省参数 m=19456、t=2、p=1）做一次同成本的 Argon2id 运算并返回 `Ok(PasswordCheck::Invalid)`，名额、长度与停机的判定与真实校验相同；进程内第一次真实校验之前按缺省参数运算，应用调高了参数时这段时间里耗时会暴露账户是否存在。`auth.password.max_concurrency` 已满、plugin 的托管任务数已满（cookie 旧 ID 的退避重试至多占其中 64 个，见 `docs/AUTH.md`）或进程级 blocking 队列已满时立即返回 `Busy`，drain 或 shutdown 开始后返回 `Unavailable`。

Argon2 在 `kxed-core` 的 process-scoped bounded blocking worker 上运行。drain 和 shutdown 会关闭新验证，但 Rust 无法抢占已经开始的同步 Argon2。caller 被取消后，plugin task group 仍持有该 work；manager deadline 可以停止等待并报告 lifecycle error，process worker 会继续到受上述 memory 与 work 硬上限约束的计算自行完成。应用不得把这些上限配置成超出自身 shutdown 与资源预算的值。

API 文档在本地用 `cargo doc --locked -p kxed-plugin-auth --open` 生成。
