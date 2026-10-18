//! 不用 Fly 的 JSON 应用的账户表：注册、登录、改密、停用与两步验证的持久化，对应 Laravel Fortify 的 users 表与 actions。
//! `AuthPlugin::with_accounts()` 在 start 时建表、发布账户表句柄并用它检查每次认证；handler 与运维命令经 `ctx.accounts()?` 取。

mod admin;
mod entity;
mod limits;
mod login;
mod rekey;
mod schema;
mod two_factor;

pub use entity::{user_recovery_codes, users};
pub use limits::{ACCOUNT_LOGIN_QUOTA, LOGIN_QUOTA, SOURCE_QUOTA};
pub use login::{AccountLogin, MIN_PASSWORD_CHARS};
pub use rekey::TotpRekey;
#[cfg(test)]
pub(crate) use schema::drop_tables;

use crate::stateful::store::db_error_cause;
use crate::{
    AuthConfig, AuthError, AuthGuard, AuthPlugin, AuthSessionValidator, AuthSessions,
    PasswordVerifier, StoredAuthSession, UnavailableCause,
};
use kxed_core::crypto::{AppConfig, Crypto, Signer};
use kxed_core::plugin::{PluginError, PluginResult, PluginRun, ProcessLocalProbe};
use kxed_core::{AppErr, GuardName, Identity};
use kxed_plugin_security::RateLimiter;
use sea_orm::{DatabaseConnection, EntityTrait};
use std::future::Future;
use std::net::IpAddr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use subtle::ConstantTimeEq;

/// SeaORM 账户表：`ctx.accounts()?` 每次取一份，带着缺省 guard、`PasswordVerifier`、登录失败计数用的限流器与请求来源。
/// 它同时是两步登录第二步的 `TwoFactorAccounts` 与 `ctx.accounts()?.totp_setup()` 绑定的 `TotpAccounts`；除启动时调用的 `migrate` 返回 `AuthError` 外，公开方法的错误都是 `AppErr`。
/// 方法命名与 Fly 的 `FlyAdmin` 相同：作用于当前登录者的收 `impl AsRef<Identity>` 并按 guard 判定，按账户 id 操作的收 `i64`、账户不存在时返回 `None` 或 `false`。
#[derive(Clone)]
pub struct SeaOrmAccounts {
    table: Arc<AccountTable>,
    passwords: Arc<PasswordVerifier>,
    limiter: RateLimiter,
    sessions: Arc<AuthSessions>,
    signer: Signer,
    guard: String,
    source: Option<IpAddr>,
}

/// start 时建好并发布的连接与 TOTP 密钥加密；校验认证记录只用它。
/// `current` 只含 `app.key`，它解不开而 `crypto` 解得开的密文要按当前 key 重新加密；`identity` 供 `delete_user_within` 比对调用方事务的库。
pub(crate) struct AccountTable {
    db: DatabaseConnection,
    crypto: Crypto,
    current: Crypto,
    timeout: Duration,
    identity: Option<String>,
}

impl SeaOrmAccounts {
    pub(crate) fn new(
        table: Arc<AccountTable>,
        passwords: Arc<PasswordVerifier>,
        limiter: RateLimiter,
        sessions: Arc<AuthSessions>,
        signer: Signer,
    ) -> Self {
        let guard = sessions.guard().as_str().to_owned();
        Self {
            table,
            passwords,
            limiter,
            sessions,
            signer,
            guard,
            source: None,
        }
    }

    /// 登录计数的来源，按 `source_prefix` 规整：IPv4 取地址，IPv6 取 /64。
    pub(crate) fn with_source(mut self, source: Option<IpAddr>) -> Self {
        self.source = source.map(kxed_core::source_prefix);
        self
    }

    fn db(&self) -> &DatabaseConnection {
        &self.table.db
    }

    pub(crate) async fn bounded<T, E: From<AuthError>>(
        &self,
        call: impl Future<Output = Result<T, E>>,
    ) -> Result<T, E> {
        self.table.bounded(call).await
    }

    /// 按账户 id 查找，账户不存在时返回 `None`；停用的账户照常返回，由调用方看 `disabled`。
    pub async fn find_by_id(&self, id: i64) -> Result<Option<users::Model>, AppErr> {
        Ok(self.table.find_id(id).await?)
    }

    /// 当前登录者的账户行，对应 Laravel 的 `$request->user()`；账户已删除或停用、身份属于别的 guard 时 401。
    /// `identity` 收 `&Identity` 与 `&ctx.require_identity().await?` 返回的 `Arc`，handler 里一行写完。
    pub async fn current(&self, identity: impl AsRef<Identity>) -> Result<users::Model, AppErr> {
        self.table
            .find(self.subject(identity.as_ref())?)
            .await?
            .filter(|user| !user.disabled)
            .ok_or_else(AppErr::unauthorized)
    }

    /// 当前登录者的账户 id；身份属于别的 guard 时 401，subject 不是本表签出的数字 id 时为 `None`。
    pub(crate) fn id_of(&self, identity: &Identity) -> Result<Option<i64>, AppErr> {
        Ok(user_id(self.subject(identity)?))
    }

    /// 账户只挂在缺省 guard 上，别的 guard 的身份按未登录处理，与 `TotpSetup` 同一判定。
    pub(crate) fn subject<'a>(&self, identity: &'a Identity) -> Result<&'a str, AppErr> {
        if identity.guard().as_str() != self.guard {
            return Err(AppErr::unauthorized());
        }
        Ok(identity.subject())
    }

    /// 密钥与账户 id 一起加密，密文被挪到别的账户行时解出的 id 对不上。
    pub(crate) fn seal(&self, id: i64, secret: &str) -> Result<String, AuthError> {
        self.table
            .crypto
            .encrypt_json(TOTP_SECRET_PURPOSE, &(id, secret))
            .map_err(|error| AuthError::unavailable_detailed(UnavailableCause::Entropy, error))
    }

    pub(crate) fn open(&self, id: i64, sealed: &str) -> Result<String, AuthError> {
        opened_by(&self.table.crypto, id, sealed).map_err(|reason| {
            AuthError::unavailable_detailed(UnavailableCause::StoreCorrupt, reason)
        })
    }

    /// 已配置的 key 都解不开时为 `false`；只做判定，不计存储损坏。
    pub(crate) fn readable(&self, id: i64, sealed: &str) -> bool {
        opened_by(&self.table.crypto, id, sealed).is_ok()
    }

    /// 只有 `app.previous_keys` 里的旧 key 解得开时返回按当前 key 重新加密的密文；已是当前 key 返回 `None`。
    pub(crate) fn reseal(&self, id: i64, sealed: &str) -> Result<Option<String>, AuthError> {
        if opened_by(&self.table.current, id, sealed).is_ok() {
            return Ok(None);
        }
        let secret = self.open(id, sealed)?;
        self.seal(id, &secret).map(Some)
    }
}

fn opened_by(crypto: &Crypto, id: i64, sealed: &str) -> Result<String, String> {
    let (owner, secret): (i64, String) = crypto
        .decrypt_json(TOTP_SECRET_PURPOSE, sealed)
        .map_err(|error| error.to_string())?;
    if owner != id {
        return Err("totp secret belongs to another account".to_owned());
    }
    Ok(secret)
}

impl AccountTable {
    /// 库冻结或黑洞时池里的空闲连接不报错，语句一直等回包；账户表的读写因此与认证记录同受 `operation_timeout` 约束。
    async fn bounded<T, E: From<AuthError>>(
        &self,
        call: impl Future<Output = Result<T, E>>,
    ) -> Result<T, E> {
        tokio::time::timeout(self.timeout, call)
            .await
            .unwrap_or_else(|_| {
                let detail = format!("{:?}", self.timeout);
                Err(AuthError::unavailable_detailed(UnavailableCause::StoreTimeout, detail).into())
            })
    }

    async fn find(&self, subject: &str) -> Result<Option<users::Model>, AuthError> {
        match user_id(subject) {
            Some(id) => self.find_id(id).await,
            None => Ok(None),
        }
    }

    async fn find_id(&self, id: i64) -> Result<Option<users::Model>, AuthError> {
        let query = users::Entity::find_by_id(id).one(&self.db);
        self.bounded(async { query.await.map_err(unavailable) })
            .await
    }
}

/// 没有安全戳的记录不是本表签出的，按失效处理；停用或改过密码的账户随即失效。
impl AuthSessionValidator for AccountTable {
    async fn is_valid(&self, session: &StoredAuthSession) -> Result<bool, AuthError> {
        let Some(signed) = &session.principal.security_stamp else {
            return Ok(false);
        };
        Ok(self
            .find(&session.principal.subject)
            .await?
            .is_some_and(|user| {
                !user.disabled
                    && bool::from(user.security_stamp.as_bytes().ct_eq(signed.as_bytes()))
            }))
    }
}

impl AuthPlugin {
    /// 缺省 guard 的认证记录与账户表都存进 `SeaOrmPlugin` 连接的库：start 时建表，发布账户表句柄
    /// （handler 用 `ctx.accounts()?` 取）并用它作账户 validator。需要 `app.key` 加密 TOTP 密钥，缺失时预检与启动报同一条配置错误。
    #[cfg_attr(docsrs, doc(cfg(feature = "storage-sql")))]
    pub fn with_accounts(mut self) -> Self {
        self.default = std::mem::take(&mut self.default).with_accounts();
        self
    }
}

/// `kxed_users.totp_secret` 密文的用途；同一把 `app.key` 加密的其他字段贴到这一列上解不开。
const TOTP_SECRET_PURPOSE: &str = "auth totp secret";

const APP_KEY_MISSING: &str = "AuthPlugin::with_accounts needs app.key to encrypt TOTP secrets: set app.key (KXED__APP__KEY) to the output of `openssl rand 64 | base64 | tr -d '\\n'`";

/// 预检与 start 同一个判定：账户表没有 `app.key` 就无法加密 TOTP 密钥，拖到第一次启用 TOTP 才报会被当成存储故障。
pub(crate) fn require_app_key(default: &AuthGuard, probe: &ProcessLocalProbe) -> PluginResult {
    if default.uses_accounts() {
        crypto_of(&*probe.config::<AppConfig>()?)?;
    }
    Ok(())
}

/// 返回全部 key 与只含当前 key 的两份 `Crypto`。
fn crypto_of(app: &AppConfig) -> PluginResult<(Crypto, Crypto)> {
    let mut keys = app.keys().cloned();
    let current = keys
        .next()
        .ok_or_else(|| PluginError::config(APP_KEY_MISSING))?;
    let only_current = Crypto::new(current.clone());
    Ok((
        keys.fold(Crypto::new(current), Crypto::with_previous),
        only_current,
    ))
}

/// `with_accounts` 的 validator：start 填入账户表，认证总在 start 之后，未填入按存储不可用处理。
#[derive(Clone, Default)]
pub(crate) struct AccountSlot(Arc<OnceLock<Arc<AccountTable>>>);

impl AccountSlot {
    pub(crate) async fn install(&self, ctx: &PluginRun, guard: &GuardName) -> PluginResult {
        let database = ctx.require_state::<DatabaseConnection>()?;
        let (crypto, current) = crypto_of(&*ctx.config::<AppConfig>()?)?;
        let timeout = ctx
            .config::<AuthConfig>()?
            .stateful_for(guard.as_str())
            .operation_timeout;
        SeaOrmAccounts::migrate(&database)
            .await
            .map_err(|error| PluginError::context("account table migration", error))?;
        let identity = schema::identity(&*database).await.map_err(|error| {
            PluginError::context("account table database identity", unavailable(error))
        })?;
        let table = ctx.provide(AccountTable {
            db: (*database).clone(),
            crypto,
            current,
            timeout,
            identity,
        })?;
        self.0
            .set(table)
            .map_err(|_| "AuthPlugin::with_accounts starts once per plugin instance".to_owned())?;
        Ok(())
    }
}

impl AuthSessionValidator for AccountSlot {
    async fn is_valid(&self, session: &StoredAuthSession) -> Result<bool, AuthError> {
        match self.0.get() {
            Some(table) => table.is_valid(session).await,
            None => Err(AuthError::unavailable(UnavailableCause::ValidatorFailed)),
        }
    }
}

pub(crate) fn user_id(subject: &str) -> Option<i64> {
    subject.parse().ok()
}

pub(crate) fn unavailable(error: sea_orm::DbErr) -> AuthError {
    AuthError::unavailable_detailed(UnavailableCause::StoreQuery, db_error_cause(&error))
}

/// 16 字节随机数的十六进制；取不到系统随机数时不签出可预测的戳。
pub(crate) fn new_stamp() -> Result<String, AuthError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| AuthError::unavailable(UnavailableCause::Entropy))?;
    Ok(const_hex::encode(bytes))
}
