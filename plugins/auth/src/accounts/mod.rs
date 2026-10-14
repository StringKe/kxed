//! 不用 Fly 的 JSON 应用的账户表：注册、登录、改密、停用与第二因素的持久化，对应 Laravel Fortify 的 users 表与 actions。
//! `AuthPlugin::with_accounts()` 在 start 时建表、发布 [`SeaOrmAccounts`] 并用它检查每次认证。

mod entity;
mod login;
mod schema;
mod second_factor;

pub use entity::{user_recovery_codes, users};
pub use login::{AccountLogin, MIN_PASSWORD_CHARS};
#[cfg(test)]
pub(crate) use schema::drop_tables;

use crate::stateful::store::db_error_cause;
use crate::{AuthError, AuthPlugin, AuthSessionValidator, StoredAuthSession, UnavailableCause};
use kxed_core::crypto::{AppConfig, Crypto};
use kxed_core::plugin::{PluginError, PluginResult, PluginRun};
use sea_orm::{DatabaseConnection, EntityTrait};
use std::sync::{Arc, OnceLock};
use subtle::ConstantTimeEq;

/// SeaORM 账户表的句柄，克隆共享同一个连接池。`with_accounts()` 发布到 AppState，handler 用
/// `ctx.require_state::<SeaOrmAccounts>()?` 取；它同时是账户 validator、`SecondFactorAccounts` 与 `TotpAccounts`。
#[derive(Clone)]
pub struct SeaOrmAccounts {
    db: DatabaseConnection,
    crypto: Option<Crypto>,
}

impl SeaOrmAccounts {
    /// 自己管理连接时用：先 [`SeaOrmAccounts::migrate`]，再把它交给 `with_database` 或 `with_store` 作 validator。
    /// `crypto` 加密落库的 TOTP 密钥，取 `ctx.crypto()?` 或由 `app.key` 构造。
    pub fn new(db: DatabaseConnection, crypto: Crypto) -> Self {
        Self {
            db,
            crypto: Some(crypto),
        }
    }

    /// 账户不存在时返回 `None`；停用的账户照常返回，由调用方看 `disabled`。
    pub async fn find(&self, subject: &str) -> Result<Option<users::Model>, AuthError> {
        let Some(id) = user_id(subject) else {
            return Ok(None);
        };
        users::Entity::find_by_id(id)
            .one(&self.db)
            .await
            .map_err(unavailable)
    }

    /// 密钥与账户 id 一起加密，密文被挪到别的账户行时解出的 id 对不上。
    pub(crate) fn seal(&self, id: i64, secret: &str) -> Result<String, AuthError> {
        self.crypto()?
            .encrypt_json(&(id, secret))
            .map_err(|error| AuthError::unavailable_by(UnavailableCause::Entropy, error))
    }

    pub(crate) fn open(&self, id: i64, sealed: &str) -> Result<String, AuthError> {
        let corrupt = |reason: &dyn std::fmt::Display| {
            AuthError::unavailable_by(UnavailableCause::StoreCorrupt, reason)
        };
        let (owner, secret): (i64, String) = self
            .crypto()?
            .decrypt_json(sealed)
            .map_err(|error| corrupt(&error))?;
        if owner != id {
            return Err(corrupt(&"totp secret belongs to another account"));
        }
        Ok(secret)
    }

    fn crypto(&self) -> Result<&Crypto, AuthError> {
        self.crypto.as_ref().ok_or_else(|| {
            AuthError::unavailable_by(
                UnavailableCause::StoreCorrupt,
                "app.key is not configured, TOTP secrets cannot be sealed or opened",
            )
        })
    }
}

/// 没有安全戳的记录不是本表签出的，按失效处理；停用或改过密码的账户随即失效。
impl AuthSessionValidator for SeaOrmAccounts {
    async fn valid(&self, session: &StoredAuthSession) -> Result<bool, AuthError> {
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
    /// 缺省 guard 的认证记录与账户表都存进 `SeaOrmPlugin` 连接的库：start 时建表，发布 [`SeaOrmAccounts`]，
    /// 并用它作账户 validator。需要 `app.key` 才能启用 TOTP；缺 `SeaOrmPlugin` 时与 `with_database` 报同一条错误。
    #[cfg_attr(docsrs, doc(cfg(feature = "storage-sql")))]
    pub fn with_accounts(mut self) -> Self {
        self.default = std::mem::take(&mut self.default).with_accounts();
        self
    }
}

/// `with_accounts` 的 validator：start 填入账户句柄，认证总在 start 之后，未填入按存储不可用处理。
#[derive(Clone, Default)]
pub(crate) struct AccountSlot(Arc<OnceLock<SeaOrmAccounts>>);

impl AccountSlot {
    pub(crate) async fn install(&self, ctx: &PluginRun) -> PluginResult {
        let database = ctx.require_state::<DatabaseConnection>()?;
        SeaOrmAccounts::migrate(&database)
            .await
            .map_err(|error| PluginError::context("account table migration", error))?;
        let app = ctx.config::<AppConfig>()?;
        let mut keys = app.keys().cloned();
        let accounts = SeaOrmAccounts {
            db: (*database).clone(),
            crypto: keys
                .next()
                .map(|current| keys.fold(Crypto::new(current), Crypto::with_previous)),
        };
        self.0
            .set(accounts.clone())
            .map_err(|_| "AuthPlugin::with_accounts starts once per plugin instance".to_owned())?;
        ctx.provide(accounts)?;
        Ok(())
    }
}

impl AuthSessionValidator for AccountSlot {
    async fn valid(&self, session: &StoredAuthSession) -> Result<bool, AuthError> {
        match self.0.get() {
            Some(accounts) => accounts.valid(session).await,
            None => Err(AuthError::unavailable(UnavailableCause::ValidatorFailed)),
        }
    }
}

pub(crate) fn user_id(subject: &str) -> Option<i64> {
    subject.parse().ok()
}

pub(crate) fn unavailable(error: sea_orm::DbErr) -> AuthError {
    AuthError::unavailable_by(UnavailableCause::StoreQuery, db_error_cause(&error))
}

/// 16 字节随机数的十六进制；取不到系统随机数时不签出可预测的戳。
pub(crate) fn new_stamp() -> Result<String, AuthError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| AuthError::unavailable(UnavailableCause::Entropy))?;
    Ok(const_hex::encode(bytes))
}
