use super::AppCtx;
use crate::auth::{IdentityRevalidation, Initiator};
use crate::handler::AppErr;
use crate::{Identity, IdentitySet, RequestContext};
use std::sync::Arc;
use std::time::Instant;

impl AppCtx {
    pub fn identity(&self) -> Option<Arc<Identity>> {
        self.request.as_ref()?.identity()
    }

    pub fn identity_of(&self, guard: impl AsRef<str>) -> Option<Arc<Identity>> {
        self.request.as_ref()?.identity_of(guard)
    }

    pub fn identities(&self) -> Option<&IdentitySet> {
        self.request.as_ref()?.identities()
    }

    /// primary guard 的身份；没有身份时返回 401，认证存储不可用导致身份缺席时返回 503。
    /// HTTP 请求直接返回准入时认证的身份；长连接上每次调用都按认证记录复查。
    pub async fn require_identity(&self) -> Result<Arc<Identity>, AppErr> {
        let identity = required(self.identity(), self.is_identity_unavailable())?;
        self.current(self.unexpired(identity)?).await
    }

    pub async fn require_identity_of(
        &self,
        guard: impl AsRef<str>,
    ) -> Result<Arc<Identity>, AppErr> {
        let guard = guard.as_ref();
        let identity = required(
            self.identity_of(guard),
            self.is_identity_unavailable_of(guard),
        )?;
        self.current(self.unexpired(identity)?).await
    }

    /// HTTP 请求的身份在准入时已查过到期，长连接上的身份可能在升级之后到期。
    fn unexpired(&self, identity: Arc<Identity>) -> Result<Arc<Identity>, AppErr> {
        if self.connection.is_some() && identity.is_expired_at(crate::clock::now()) {
            return Err(AppErr::unauthorized());
        }
        Ok(identity)
    }

    /// primary guard 的认证存储暂时不可用，身份因此缺席。
    pub fn is_identity_unavailable(&self) -> bool {
        self.request
            .as_ref()
            .is_some_and(RequestContext::is_identity_unavailable)
    }

    pub fn is_identity_unavailable_of(&self, guard: impl AsRef<str>) -> bool {
        self.request
            .as_ref()
            .is_some_and(|request| request.is_identity_unavailable_of(guard))
    }

    /// 本地到期已查过；长连接上带认证记录的身份再经认证 plugin 复查并记录活动，配置了复查间隔的连接在有效期内直接放行。
    async fn current(&self, identity: Arc<Identity>) -> Result<Arc<Identity>, AppErr> {
        let Some(connection) = &self.connection else {
            return Ok(identity);
        };
        let guard = identity.guard().as_str();
        let now = Instant::now();
        if connection.fresh(guard, now) {
            return Ok(identity);
        }
        if identity.auth_session().is_some() {
            let Some(revalidation) = IdentityRevalidation::for_context(self, &identity) else {
                return Err(AppErr::authentication_unavailable());
            };
            match revalidation
                .still_valid(identity.clone(), Initiator::Client)
                .await
            {
                Some(true) => {}
                Some(false) => {
                    connection.fail(guard);
                    return Err(AppErr::unauthorized());
                }
                None => return Err(AppErr::authentication_unavailable()),
            }
        }
        connection.pass(guard, now);
        Ok(identity)
    }
}

fn required(identity: Option<Arc<Identity>>, unavailable: bool) -> Result<Arc<Identity>, AppErr> {
    identity.ok_or_else(|| {
        if unavailable {
            AppErr::authentication_unavailable()
        } else {
            AppErr::unauthorized()
        }
    })
}
