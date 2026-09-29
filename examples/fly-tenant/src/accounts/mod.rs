//! `AccountService` 的 SQLite 实现。所有计数、一次性码与安全戳都用单条条件 UPDATE 原子推进，
//! 多个进程共用同一文件时不会各自放行同一次尝试。

mod enroll;
mod login;
mod password;
mod profile;
#[cfg(test)]
mod tests;

use crate::db::{self, Db};
use kxed::plugins::auth::sea_orm::DbErr;
use kxed::plugins::livecell::fly::account::{
    AccountChallenge, AccountError, AccountFuture, AccountLogin, AccountPrincipal, AccountProfile,
    AccountService, AccountTenant, TotpEnrollment,
};
use kxed::plugins::livecell::Viewer;
use password::Passwords;
pub use password::{hash_blocking, MIN_PASSWORD_CHARS};

/// 同一账户在窗口内最多失败的次数；登录与二次验证各自计数。
pub const MAX_FAILURES: i64 = 5;
pub const FAILURE_WINDOW_SECONDS: i64 = 300;

pub struct TenantAccounts {
    db: Db,
    passwords: Passwords,
}

impl TenantAccounts {
    pub fn new(db: Db) -> Result<Self, AccountError> {
        Ok(Self {
            db,
            passwords: Passwords::new()?,
        })
    }
}

pub fn unavailable(error: DbErr) -> AccountError {
    tracing::warn!(%error, "account store query failed");
    AccountError::Unavailable
}

pub fn user_id(viewer: &Viewer) -> Result<i64, AccountError> {
    viewer
        .subject()
        .and_then(|subject| subject.parse().ok())
        .ok_or(AccountError::Denied)
}

/// 成员角色是租户与行级授权的唯一依据；没有成员关系返回 `None`。
pub async fn role(db: &Db, user: i64, tenant: &str) -> Result<Option<String>, DbErr> {
    let row = db::one(
        db,
        "SELECT role FROM fly_memberships WHERE user_id = ? AND tenant_id = ?",
        vec![user.into(), tenant.into()],
    )
    .await?;
    row.map(|row| row.try_get::<String>("", "role")).transpose()
}

impl AccountService for TenantAccounts {
    fn login<'a>(
        &'a self,
        username: &'a str,
        password: &'a str,
    ) -> AccountFuture<'a, AccountLogin> {
        Box::pin(self.sign_in(username, password))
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
