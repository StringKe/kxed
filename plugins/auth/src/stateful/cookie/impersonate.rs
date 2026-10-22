//! 模拟登录：运维以另一个账户的身份进入，同一个 cookie 上换成目标账户的认证记录，操作者自己的记录搁置不撤销。
//! 撤销、停用或换戳操作者让搁置的记录失效，模拟会话随之失效；退出模拟把搁置的记录原样绑回，不签发新记录。

use super::cookie_store_broken;
use crate::stateful::{now, AuthStore, Impersonation};
use crate::{
    AuthError, AuthEvent, AuthPrincipal, AuthSessionInfo, AuthSessions, LoginOptions, RevokeScope,
};
use kxed_core::access::Decision;
use kxed_core::{AppCtx, AppErr, StatusCode};
use kxed_plugin_session::Session;

/// `ctx.inspect` 判定用的动作名，应用的 `Policy<AuthPrincipal>` 按它放行。
const ACTION: &str = "impersonate";

impl AuthSessions {
    /// 当前 cookie 上本 guard 的登录换成 `target`，返回新记录的摘要。准入由 `Policy<AuthPrincipal>` 对 `"impersonate"` 判定：
    /// `Deny` 与模拟会话再模拟、模拟自己都是 403 `auth_impersonation_denied`，`NotFound` 404，没登记 Policy 500；`ctx` 里本 guard
    /// 的身份不是这个 cookie 上的登录时 400。新记录不带「记住我」，期限不超过当前登录的剩余期限与 `session_lifetime`。
    pub async fn impersonate(
        &self,
        ctx: &AppCtx,
        session: &Session,
        mut target: AuthPrincipal,
    ) -> Result<AuthSessionInfo, AppErr> {
        let actor = ctx.require_identity_of(&self.guard).await?;
        let current = self
            .session_record(session)
            .await?
            .ok_or(AuthError::Unauthorized)?;
        if actor.auth_session() != Some(current.info.id.as_str())
            || actor.subject() != current.principal.subject
        {
            return Err(AuthError::Invalid.into());
        }
        if actor.impersonator().is_some()
            || current.principal.impersonation.is_some()
            || target.impersonation.is_some()
            || target.subject == current.principal.subject
        {
            return Err(denied());
        }
        match ctx.inspect_as(&actor, ACTION, &target).await? {
            Decision::Allow => {}
            Decision::Deny => return Err(denied()),
            Decision::NotFound => return Err(AppErr::not_found()),
            Decision::Unavailable => return Err(AppErr::authorization_unavailable()),
        }
        let remaining = current.info.expires_at.saturating_sub(now()?).max(1) as u64;
        let options = LoginOptions {
            device: current.info.device.clone(),
            ip: ctx.client_ip().or(current.info.ip),
            user_agent: current.info.user_agent.clone(),
            lifetime_secs: Some(remaining.min(self.config.session_lifetime.as_secs())),
            ..LoginOptions::default()
        };
        target.impersonation = Some(Impersonation {
            operator: Box::new(current.principal),
            session: current.info.id,
        });
        Ok(self.establish(session, target, options, true).await?)
    }

    /// 结束模拟：撤销模拟记录，把操作者搁置的记录绑回这个 cookie，期限、「记住我」与 abilities 都是进入模拟之前的值。
    /// cookie 上不是模拟会话时返回 `Invalid`；搁置的记录已撤销、过期或操作者被停用、换戳时本 guard 退出并返回 `Unauthorized`。
    pub async fn stop_impersonating(
        &self,
        session: &Session,
    ) -> Result<AuthSessionInfo, AuthError> {
        let current = self
            .session_record(session)
            .await?
            .ok_or(AuthError::Unauthorized)?;
        let Some(impersonation) = &current.principal.impersonation else {
            return Err(AuthError::Invalid);
        };
        let Some(mut parked) = self.parked(impersonation).await? else {
            self.logout(session).await?;
            return Err(AuthError::Unauthorized);
        };
        let from = parked
            .cookie_id
            .clone()
            .ok_or_else(|| cookie_store_broken("parked record has no cookie key"))?;
        let target = &current.principal.subject;
        self.revoke_records(target, RevokeScope::Session(current.info.id.clone()))
            .await?;
        self.logged_out(target);
        self.reset(session).await?;
        self.bind(session, &mut parked).await?;
        let to = parked.cookie_id.clone().unwrap_or_default();
        if !self
            .store
            .rebind(&parked.info.id, &from, &to, now()?)
            .await?
        {
            self.clear(session).await?;
            return Err(AuthError::Unauthorized);
        }
        self.attach(session, &parked.info.id).await?;
        let info = parked.info;
        self.events.emit(|actor| AuthEvent::LoggedIn {
            guard: self.guard.clone(),
            subject: info.subject.clone(),
            tenant: info.tenant.clone(),
            remember: info.remember,
            actor: self.issuer(actor, &info.subject),
        });
        Ok(info)
    }
}

fn denied() -> AppErr {
    AppErr::new(StatusCode::FORBIDDEN, "impersonation is not allowed")
        .with_code("auth_impersonation_denied")
}
