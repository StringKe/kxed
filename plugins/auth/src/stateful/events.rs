use super::{AuthError, AuthSessions, AuthStore, RevokeScope};
use crate::AuthEvent;
use kxed_core::audit::Actor;
use kxed_core::{AppErr, Identity};

impl AuthSessions {
    /// 撤销了至少一条记录时发 `AuthEvent::Revoked`。
    pub async fn revoke(&self, subject: &str, scope: RevokeScope) -> Result<u64, AuthError> {
        let revoked = self.revoke_records(subject, scope).await?;
        if revoked != 0 {
            self.events.emit(|actor| AuthEvent::Revoked {
                guard: self.guard.clone(),
                subject: subject.to_owned(),
                revoked,
                actor,
            });
        }
        Ok(revoked)
    }

    pub(crate) async fn revoke_records(
        &self,
        subject: &str,
        scope: RevokeScope,
    ) -> Result<u64, AuthError> {
        let audit = self.audit(None)?;
        let revoked = self.store.revoke(subject, scope.clone(), &audit).await?;
        self.connections.after_revoke(subject, &scope);
        Ok(revoked)
    }

    /// 撤销成功时发 `AuthEvent::LoggedOut`。
    pub async fn revoke_current(&self, identity: impl AsRef<Identity>) -> Result<bool, AuthError> {
        let identity = identity.as_ref();
        let id = identity.auth_session().ok_or(AuthError::Invalid)?;
        if identity.guard() != &self.guard {
            return Err(AuthError::Invalid);
        }
        let scope = RevokeScope::Session(id.to_owned());
        let revoked = self.revoke_records(identity.subject(), scope).await? != 0;
        if revoked {
            self.logged_out(identity.subject());
        }
        Ok(revoked)
    }

    /// 没有登录用户时签发者是被签发的账户自己，与认证记录审计列同一口径。
    pub(crate) fn issuer(&self, actor: Actor, subject: &str) -> Actor {
        match actor.is_system() {
            true => Actor::new(self.guard.as_str(), subject).unwrap_or(actor),
            false => actor,
        }
    }

    pub(crate) fn logged_out(&self, subject: &str) {
        self.events.emit(|actor| AuthEvent::LoggedOut {
            guard: self.guard.clone(),
            subject: subject.to_owned(),
            actor,
        });
    }

    /// 账户与失败计数不在 auth 里的登录入口（Fly 的账户页与 `FlyTwoFactor`）按这次登录的失败发事件，与 `with_accounts()` 同一口径：
    /// 401 发 `AuthEvent::LoginFailed`，429 发 `AuthEvent::LoginRateLimited`，其余状态不是认证结论，不发。`subject` 是已知的账户 id，密码一步不透露账户是否存在时传 `None`。
    pub fn record_login_rejection(&self, error: &AppErr, subject: Option<&str>) {
        self.events.rejected(&self.guard, error, subject);
    }

    /// 签发被账户 validator 拒绝：停用、删除或安全戳已换。
    pub(crate) fn login_failed(&self, subject: Option<&str>) {
        self.events.emit(|actor| AuthEvent::LoginFailed {
            guard: self.guard.clone(),
            subject: subject.map(str::to_owned),
            actor,
        });
    }
}
