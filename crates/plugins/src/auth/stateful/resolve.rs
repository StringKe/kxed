use super::AuthSessions;
use crate::auth::guards::AuthGuards;
use kxed_core::access::Initiator;
use kxed_core::{AppErr, Identity};
use kxed_runtime::procedure::{Credential, IdentityResolution};
use std::sync::Arc;

impl AuthSessions {
    /// 核验页面或桌面端持有的 `credential` 并从认证记录还原完整 `Identity`（客户端发起时推进活动时间）；记录失效或属性不匹配返回 401，存储不可用返回 503。
    pub async fn resolve(
        &self,
        credential: &Credential,
        initiator: Initiator,
    ) -> Result<Identity, AppErr> {
        if credential.guard != self.guard {
            return Err(AppErr::unauthorized());
        }
        let touch = initiator == Initiator::Client;
        let record = self
            .valid_record(&credential.auth_session, touch)
            .await
            .map_err(|_| AppErr::authentication_unavailable())?
            .ok_or_else(AppErr::unauthorized)?;
        let identity = record
            .identity()
            .map_err(|_| AppErr::authentication_unavailable())?
            .with_auth_session(credential.auth_session.as_ref())
            .map_err(AppErr::internal)?;
        let matches = identity.subject() == credential.subject.as_ref()
            && identity.tenant() == credential.tenant.as_deref();
        if !matches {
            return Err(AppErr::unauthorized());
        }
        Ok(identity)
    }
}

impl AuthGuards {
    /// 发布给 procedure 流水线的凭据核对，按凭据所属 guard 的认证记录判定；没有这个 guard 时 401。
    pub(crate) fn resolution(guards: &Arc<Self>) -> IdentityResolution {
        let guards = guards.clone();
        IdentityResolution::new(move |credential, initiator| {
            let guards = guards.clone();
            async move {
                let sessions = guards
                    .get(credential.guard.as_str())
                    .ok_or_else(AppErr::unauthorized)?;
                sessions.resolve(&credential, initiator).await
            }
        })
    }
}
