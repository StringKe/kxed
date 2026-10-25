use super::AppCtx;
use crate::access::{Grants, GuardAccessRegistry, IdentityRevalidation, Initiator};
use crate::handler::AppErr;
use crate::{Identity, IdentitySet, RequestContext};
use std::sync::atomic::{AtomicBool, Ordering};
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

    /// primary guard 的身份；没有身份时返回 401，认证存储不可用导致身份缺席时返回 503，与 `grants()` 同一判定。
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

    /// primary guard 身份的角色与权限；没有身份时返回 401，认证存储不可用导致身份缺席时返回 503。
    pub async fn grants(&self) -> Result<Grants, AppErr> {
        self.identity_grants(self.require_identity().await?).await
    }

    pub async fn grants_of(&self, guard: impl AsRef<str>) -> Result<Grants, AppErr> {
        self.identity_grants(self.require_identity_of(guard).await?)
            .await
    }

    /// 本地到期已查过；长连接上带认证记录的身份再经认证 plugin 复查并记录活动，定了间隔的连接在间隔内不再复查。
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
            let Some(revalidation) = self.state::<IdentityRevalidation>() else {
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

    pub async fn require_role(&self, role: &str) -> Result<(), AppErr> {
        self.grants().await?.require_role(role)
    }

    pub async fn require_permission(&self, permission: &str) -> Result<(), AppErr> {
        self.grants().await?.require_permission(permission)
    }

    /// 定了复查间隔的连接在间隔内复用上次读到的结果，不再调用来源。
    async fn identity_grants(&self, identity: Arc<Identity>) -> Result<Grants, AppErr> {
        let checks = self.connection.as_deref();
        let guard = identity.guard().as_str();
        if let Some(known) = checks.and_then(|checks| checks.grants(guard, Instant::now())) {
            return Ok(known);
        }
        let grants = self.read_grants(&identity).await?;
        if let Some(checks) = checks {
            checks.remember(guard, Instant::now(), &grants);
        }
        Ok(grants)
    }

    pub(crate) async fn read_grants(&self, identity: &Identity) -> Result<Grants, AppErr> {
        let Some(registry) = self.state::<GuardAccessRegistry>() else {
            static LOGGED: AtomicBool = AtomicBool::new(false);
            if !LOGGED.swap(true, Ordering::Relaxed) {
                tracing::warn!(
                    guard = %identity.guard(),
                    "no authentication plugin publishes GuardAccess, so every require_role or require_permission is denied; register AuthPlugin with with_access, or use FlyAccountPlugin::seaorm(..).with_access when that entry owns authentication"
                );
            }
            return Ok(Grants::default());
        };
        registry.diagnose_grants(identity).await.map_err(|failure| {
            // 响应不带原因；只用 require_* 的应用靠这条日志看到是哪个 guard 的来源故障或数据不合规。
            let guard = identity.guard();
            if let Some(suppressed) = registry.admit_unavailable_log(guard.as_str()) {
                tracing::warn!(
                    guard = %guard,
                    error = %failure.error,
                    timed_out = failure.timed_out,
                    elapsed_ms = failure.elapsed.as_millis() as u64,
                    suppressed,
                    "authorization unavailable"
                );
            }
            AppErr::from(failure.error)
        })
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
