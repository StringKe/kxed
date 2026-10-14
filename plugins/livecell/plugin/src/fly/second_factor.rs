//! Fly 账户表接 JSON 两步登录：`ctx.two_factor_login()?` 的 `verify` 直接收 `FlySecondFactors`，
//! 应用不必为 `fly_users` 自己实现 `SecondFactorAccounts`。

use kxed_livecell_fly::account::AccountError;
use kxed_livecell_fly::seaorm::SeaOrmAccountService;
use kxed_plugin_auth::{AuthError, SecondFactorAccounts, StoredTotp, TotpSecret, UnavailableCause};

/// `FlyAccountPlugin::seaorm` 在 start 时发布到 AppState，handler 用 `ctx.require_state::<FlySecondFactors>()?` 取；
/// 自己构造 service 的应用用 [`FlySecondFactors::new`] 包一份同库的 `SeaOrmAccountService`。
pub struct FlySecondFactors(SeaOrmAccountService);

impl FlySecondFactors {
    pub fn new(service: SeaOrmAccountService) -> Self {
        Self(service)
    }

    /// 密码那一步用它的 `AccountService::login`，限流与网页登录共用同一组库内计数。
    pub fn service(&self) -> &SeaOrmAccountService {
        &self.0
    }
}

impl SecondFactorAccounts for FlySecondFactors {
    async fn security_stamp(&self, subject: &str) -> Result<Option<String>, AuthError> {
        self.0.security_stamp(subject).await.map_err(store_error)
    }

    async fn totp(&self, subject: &str) -> Result<Option<StoredTotp>, AuthError> {
        let Some(enrolled) = self.0.enrolled_totp(subject).await.map_err(store_error)? else {
            return Ok(None);
        };
        let secret = TotpSecret::from_bytes(&enrolled.secret)
            .map_err(|error| AuthError::unavailable_by(UnavailableCause::StoreCorrupt, error))?;
        Ok(Some(StoredTotp {
            secret,
            last_step: Some(enrolled.last_step),
        }))
    }

    async fn advance_totp(&self, subject: &str, step: i64) -> Result<bool, AuthError> {
        self.0
            .advance_totp_step(subject, step)
            .await
            .map_err(store_error)
    }

    async fn consume_recovery_code(&self, subject: &str, code: &str) -> Result<bool, AuthError> {
        self.0
            .consume_recovery_code(subject, code)
            .await
            .map_err(store_error)
    }
}

/// 这几个读写只会因库故障或 TOTP 密钥解不开失败，两者都按存储不可用 503。
fn store_error(error: AccountError) -> AuthError {
    AuthError::unavailable_by(UnavailableCause::StoreQuery, error)
}
