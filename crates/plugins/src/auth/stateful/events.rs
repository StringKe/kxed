use super::{AuthError, AuthSessions, AuthStore, RevokeScope};
use crate::auth::AuthEvent;
use kxed_core::audit::Actor;
use kxed_core::{AppErr, Identity};

impl AuthSessions {
    /// 按 `scope` 撤销 `subject` 的认证记录；实际撤销数非零时触发 `AuthEvent::Revoked`。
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

    /// 撤销 `identity` 当前持有的单条认证会话记录，撤销成功时触发 `AuthEvent::LoggedOut`。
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

    /// 供外部账户服务上报登录拒绝结果：401 触发 `AuthEvent::LoginFailed`，429 触发 `AuthEvent::LoginRateLimited`，其他状态忽略；不暴露账户存在性时 `subject` 传 `None`。
    pub fn record_login_rejection(&self, error: &AppErr, subject: Option<&str>) {
        self.events.rejected(&self.guard, error, subject);
    }

    /// 记录账户重新生成两步验证恢复码事件，触发 `AuthEvent::RecoveryCodesRegenerated`。
    pub fn record_recovery_codes_regenerated(&self, subject: &str) {
        self.events
            .emit(|actor| AuthEvent::RecoveryCodesRegenerated {
                guard: self.guard.clone(),
                subject: subject.to_owned(),
                actor,
            });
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
