//! 模拟登录：运维以另一个账户的身份进入，同一个 cookie 上换成目标账户的认证记录，记录里留着真实操作者。
//! 准入经应用登记的 `Policy<AuthPrincipal>` 判定；审计列与认证事件记真实操作者，目标或操作者改密、停用、撤销后模拟会话随之失效。

use crate::stateful::now;
use crate::{AuthError, AuthPrincipal, AuthSessionInfo, AuthSessions, LoginOptions};
use kxed_core::access::Decision;
use kxed_core::{AppCtx, AppErr, StatusCode};
use kxed_plugin_session::Session;

/// `ctx.inspect` 判定用的动作名，应用的 `Policy<AuthPrincipal>` 按它放行。
const ACTION: &str = "impersonate";

impl AuthSessions {
    /// 当前 cookie 上本 guard 的登录换成 `target`，记下当前登录者为模拟者，返回新记录的摘要。准入由 `Policy<AuthPrincipal>` 对
    /// `"impersonate"` 判定：`Deny` 与模拟会话再模拟、模拟自己都是 403 `auth_impersonation_denied`，`NotFound` 404，没登记 Policy 500；
    /// `ctx` 里本 guard 的身份不是这个 cookie 上的登录时 400。新记录不带「记住我」，期限不超过当前登录的剩余期限，其余同 `login`。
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
            || current.principal.impersonator.is_some()
            || target.impersonator.is_some()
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
            lifetime_secs: Some(remaining.min(self.config.session_lifetime.as_secs())),
            ..LoginOptions::default()
        };
        target.impersonator = Some(Box::new(current.principal));
        Ok(self.login(session, target, options).await?)
    }

    /// 结束模拟，同一个 cookie 换回真实操作者的登录；cookie 上不是模拟会话时返回 `Invalid`。操作者在模拟期间改密、停用或被删除时
    /// 本 guard 退出并返回 `Unauthorized`，要重新登录。
    pub async fn stop_impersonating(
        &self,
        session: &Session,
    ) -> Result<AuthSessionInfo, AuthError> {
        let current = self
            .session_record(session)
            .await?
            .ok_or(AuthError::Unauthorized)?;
        let Some(operator) = current.principal.impersonator else {
            return Err(AuthError::Invalid);
        };
        let options = LoginOptions {
            device: current.info.device,
            ..LoginOptions::default()
        };
        match self.login(session, *operator, options).await {
            Err(AuthError::Unauthorized) => {
                self.logout(session).await?;
                Err(AuthError::Unauthorized)
            }
            result => result,
        }
    }
}

fn denied() -> AppErr {
    AppErr::new(StatusCode::FORBIDDEN, "impersonation is not allowed")
        .with_code("auth_impersonation_denied")
}
