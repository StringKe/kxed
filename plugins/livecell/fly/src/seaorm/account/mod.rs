//! `AccountService` 的 SeaORM 参考实现，覆盖 SQLite、PostgreSQL、MySQL 与 TiDB。所有计数、一次性码与安全戳
//! 都用带条件的单条 UPDATE 或 DELETE 原子推进，多个进程共用同一个库时不会各自放行同一次尝试。

mod admin;
mod codes;
mod enroll;
mod limits;
mod login;
mod migration;
mod password;
mod profile;
mod secrets;
pub mod tables;

pub use admin::NewAccount;
pub use argon2::Params as PasswordParams;
pub use codes::{totp_code, STEP_SECONDS};
pub use limits::{
    MAX_ACCOUNT_FAILURES, MAX_CHALLENGE_FAILURES, MAX_PAIR_FAILURES, MAX_SOURCE_FAILURES,
};
pub use password::MIN_PASSWORD_CHARS;
pub use secrets::{InvalidTotpKey, TotpKey};

use super::error::log_cause;
use crate::account::{
    AccountChallenge, AccountError, AccountFuture, AccountLogin, AccountPrincipal, AccountProfile,
    AccountService, AccountTenant, TotpEnrollment,
};
use kxed_livecell_sdui::{Viewer, WarnWindow};
use password::Passwords;
use sea_orm::{DatabaseConnection, DbErr, EntityTrait};
use std::net::IpAddr;
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// 失败计数的窗口。窗口过后计数从头开始。
pub const FAILURE_WINDOW_SECONDS: i64 = 300;
/// 待启用的 TOTP 密钥只在这段时间内可以确认，过期后要重新开始启用。
pub const TOTP_ENROLLMENT_SECONDS: i64 = 600;

pub struct SeaOrmAccountService {
    db: DatabaseConnection,
    passwords: Passwords,
    totp_key: TotpKey,
    issuer: String,
    /// 满额 warn 的触发次数由攻击者控制，按调用点每窗口只写一条，省略次数随下一条带出。
    account_saturated_warnings: WarnWindow,
    challenge_saturated_warnings: WarnWindow,
}

impl SeaOrmAccountService {
    /// `issuer` 是验证器 App 里显示的服务名。表由 `migrate` 建出。
    pub fn new(
        db: DatabaseConnection,
        totp_key: TotpKey,
        issuer: impl Into<String>,
    ) -> Result<Self, AccountError> {
        Ok(Self {
            db,
            passwords: Passwords::new(PasswordParams::default())?,
            totp_key,
            issuer: issuer.into(),
            account_saturated_warnings: WarnWindow::default(),
            challenge_saturated_warnings: WarnWindow::default(),
        })
    }

    /// 新哈希使用的 argon2 参数，默认 `Params::default()`。已有哈希按各自记录的参数校验，换参数不影响旧密码。
    pub fn password_params(mut self, params: PasswordParams) -> Result<Self, AccountError> {
        self.passwords = Passwords::new(params)?;
        Ok(self)
    }

    async fn user(&self, id: i64) -> Result<tables::user::Model, AccountError> {
        tables::user::Entity::find_by_id(id)
            .one(&self.db)
            .await
            .map_err(unavailable)?
            .ok_or(AccountError::Denied)
    }

    /// 解不开说明密钥配置与写入时不一致，按存储不可用处理。
    fn open_secret(&self, id: i64, sealed: &str) -> Result<Vec<u8>, AccountError> {
        self.totp_key.open(id, sealed).ok_or_else(|| {
            if let Some(suppressed) = UNDECRYPTABLE_SECRETS.admit() {
                tracing::warn!(
                    user = id,
                    suppressed,
                    "stored TOTP secret could not be decrypted"
                );
            }
            AccountError::Unavailable
        })
    }
}

/// 库故障或密钥配置错误时每次登录请求都会走到这里，逐条 warn 会让日志量随请求速率增长。
static STORE_FAILURES: LazyLock<WarnWindow> = LazyLock::new(WarnWindow::default);
static UNDECRYPTABLE_SECRETS: LazyLock<WarnWindow> = LazyLock::new(WarnWindow::default);

fn unavailable(error: DbErr) -> AccountError {
    if let Some(suppressed) = STORE_FAILURES.admit() {
        warn_store_failure(&error, suppressed);
    }
    AccountError::Unavailable
}

pub(super) fn warn_store_failure(error: &DbErr, suppressed: u64) {
    let (kind, code) = log_cause(error);
    tracing::warn!(
        kind,
        code = code.as_deref(),
        suppressed,
        "account store query failed"
    );
}

fn user_id(viewer: &Viewer) -> Result<i64, AccountError> {
    viewer
        .subject()
        .and_then(|subject| subject.parse().ok())
        .ok_or(AccountError::Denied)
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64)
}

/// 安全戳、TOTP 密钥与恢复码共用同一随机源，取不到系统随机数时拒绝服务而不是退回弱随机。
fn random_bytes<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes)
}

fn new_stamp() -> Option<String> {
    random_bytes::<16>().map(const_hex::encode)
}

impl AccountService for SeaOrmAccountService {
    fn login<'a>(
        &'a self,
        username: &'a str,
        password: &'a str,
        source: Option<IpAddr>,
    ) -> AccountFuture<'a, AccountLogin> {
        Box::pin(self.sign_in(username, password, source))
    }

    fn challenge<'a>(
        &'a self,
        challenge: &'a AccountChallenge,
        code: &'a str,
    ) -> AccountFuture<'a, AccountPrincipal> {
        Box::pin(self.second_factor(challenge, code))
    }

    fn session_valid<'a>(
        &'a self,
        viewer: &'a Viewer,
        security_stamp: &'a str,
    ) -> AccountFuture<'a, bool> {
        Box::pin(self.valid(viewer, security_stamp))
    }

    /// 已选租户且仍是其成员即放行；按 Panel 或路径细分权限的应用自己实现 `AccountService`。
    fn allows<'a>(
        &'a self,
        _panel: &'a str,
        viewer: &'a Viewer,
        _path: &'a str,
    ) -> AccountFuture<'a, bool> {
        Box::pin(self.member(viewer))
    }

    fn profile<'a>(&'a self, viewer: &'a Viewer) -> AccountFuture<'a, AccountProfile> {
        Box::pin(self.read_profile(viewer))
    }

    fn update_profile<'a>(
        &'a self,
        viewer: &'a Viewer,
        display_name: &'a str,
    ) -> AccountFuture<'a, ()> {
        Box::pin(self.rename(viewer, display_name))
    }

    fn change_password<'a>(
        &'a self,
        viewer: &'a Viewer,
        current: &'a str,
        password: &'a str,
    ) -> AccountFuture<'a, ()> {
        Box::pin(self.replace_password(viewer, current, password))
    }

    fn tenants<'a>(&'a self, viewer: &'a Viewer) -> AccountFuture<'a, Vec<AccountTenant>> {
        Box::pin(self.memberships(viewer))
    }

    fn select_tenant<'a>(&'a self, viewer: &'a Viewer, tenant: &'a str) -> AccountFuture<'a, ()> {
        Box::pin(self.switch_tenant(viewer, tenant))
    }

    fn begin_totp<'a>(
        &'a self,
        viewer: &'a Viewer,
        password: &'a str,
    ) -> AccountFuture<'a, TotpEnrollment> {
        Box::pin(self.start_totp(viewer, password))
    }

    fn confirm_totp<'a>(&'a self, viewer: &'a Viewer, code: &'a str) -> AccountFuture<'a, ()> {
        Box::pin(self.activate_totp(viewer, code))
    }

    fn disable_totp<'a>(
        &'a self,
        viewer: &'a Viewer,
        password: &'a str,
        code: &'a str,
    ) -> AccountFuture<'a, ()> {
        Box::pin(self.remove_totp(viewer, password, code))
    }
}
