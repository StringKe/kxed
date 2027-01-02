//! 模拟登录：在共享 Cookie 上切换为目标账户的认证记录并搁置真实操作者记录；操作者记录失效时模拟会话同步失效，退出模拟时直接绑回原操作者记录。

use super::cookie_store_broken;
use crate::auth::stateful::{AuthStore, Impersonation, now};
use crate::auth::{
    AuthError, AuthEvent, AuthPrincipal, AuthSessionInfo, AuthSessions, LoginOptions, RevokeScope,
};
use crate::session::Session;
use kxed_core::auth::{AuthContext, AuthzRequest, EntityUid, PrincipalUid};
use kxed_core::{AppCtx, AppErr, StatusCode};
use std::collections::BTreeMap;

const ACTION: &str = "Auth::Action::\"Impersonate\"";

impl AuthSessions {
    /// 经统一 `Authorizer` 对 `Auth::Action::"Impersonate"` 动作授权后，将当前 Cookie 上的本 guard 登录切换为模拟 `target`，保留真实操作者审计关联；越权、嵌套模拟或模拟自身均返回 403 `auth_impersonation_denied`。
    pub async fn impersonate(
        &self,
        ctx: &AppCtx,
        session: &Session,
        target: AuthPrincipal,
    ) -> Result<AuthSessionInfo, AppErr> {
        Box::pin(self.impersonate_inner(ctx, session, target)).await
    }

    async fn impersonate_inner(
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
        let principal_type = resolve_principal_type(ctx, self.guard.as_str(), actor.subject());
        let actor_uid =
            PrincipalUid::new(principal_type.as_str(), actor.subject()).map_err(|_| denied())?;
        let target_uid = EntityUid::new(principal_type.as_str(), target.subject.as_str())
            .map_err(|_| denied())?;
        let mut auth_ctx = AuthContext::from_identity(&actor);
        if auth_ctx.tenant.is_none() {
            auth_ctx.tenant = target.tenant.clone();
        }
        let req = AuthzRequest::new(actor_uid, ACTION)
            .with_resource(target_uid, BTreeMap::new())
            .with_context(auth_ctx);
        let decision = ctx.auth().inspect_request(&req).await?;
        if !decision.is_allowed() {
            return Err(denied());
        }
        let remaining = current.info.expires_at.saturating_sub(now()?).max(1) as u64;
        let options = LoginOptions {
            device: current.info.device.clone(),
            ip: current.info.ip,
            user_agent: current.info.user_agent.clone(),
            amr: current.info.amr.clone(),
            lifetime_secs: Some(remaining.min(self.config.session_lifetime.as_secs())),
            ..LoginOptions::default()
        };
        target.impersonation = Some(Impersonation {
            operator: Box::new(current.principal),
            session: current.info.id,
        });
        Ok(self.establish(session, target, options, true).await?)
    }

    /// 结束模拟登录：撤销模拟记录并将搁置的操作者记录重新绑回当前 Cookie；非模拟会话返回 `Invalid`，搁置记录已失效时登出本 guard 并返回 `Unauthorized`。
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

fn resolve_principal_type(ctx: &AppCtx, guard: &str, subject: &str) -> String {
    #[cfg(feature = "livecell-fly")]
    if let Some(accounts) = ctx.state::<crate::livecell::FlyAccounts>()
        && let Some(pt) = accounts.resolved_principal_type(Some(guard))
    {
        return pt;
    }
    if let Some(guards) = ctx.state::<crate::auth::AuthGuards>()
        && let Some(pt) = guards.principal_type()
    {
        return pt.to_owned();
    }
    let same_primary = ctx
        .request_context()
        .and_then(|req| req.identity())
        .is_some_and(|primary| primary.guard().as_str() == guard && primary.subject() == subject);
    if same_primary && let Some(principal) = ctx.auth().principal().filter(|p| p.id() == subject) {
        return principal.entity_type().to_owned();
    }
    guard.to_owned()
}

fn denied() -> AppErr {
    AppErr::new(StatusCode::FORBIDDEN, "impersonation is not allowed")
        .with_code("auth_impersonation_denied")
}
