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
        Ok(self.checked_identity().await?.0)
    }

    pub async fn require_identity_of(
        &self,
        guard: impl AsRef<str>,
    ) -> Result<Arc<Identity>, AppErr> {
        Ok(self.checked_identity_of(guard).await?.0)
    }

    /// 身份与「刚按认证记录复查过」标记：授权入口据此让认证 plugin 沿用这次读到的记录。
    async fn checked_identity(&self) -> Result<(Arc<Identity>, bool), AppErr> {
        let identity = required(self.identity(), self.is_identity_unavailable())?;
        self.current(self.unexpired(identity)?).await
    }

    async fn checked_identity_of(
        &self,
        guard: impl AsRef<str>,
    ) -> Result<(Arc<Identity>, bool), AppErr> {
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
        let (identity, verified) = self.checked_identity().await?;
        self.identity_grants(identity, verified).await
    }

    pub async fn grants_of(&self, guard: impl AsRef<str>) -> Result<Grants, AppErr> {
        let (identity, verified) = self.checked_identity_of(guard).await?;
        self.identity_grants(identity, verified).await
    }

    /// 本地到期已查过；长连接上带认证记录的身份再经认证 plugin 复查并记录活动，配置了复查间隔的连接在有效期内直接放行。
    /// 返回值的标记为真表示这一次刚复查通过。
    async fn current(&self, identity: Arc<Identity>) -> Result<(Arc<Identity>, bool), AppErr> {
        let Some(connection) = &self.connection else {
            return Ok((identity, false));
        };
        let guard = identity.guard().as_str();
        let now = Instant::now();
        if connection.fresh(guard, now) {
            return Ok((identity, false));
        }
        let mut verified = false;
        if identity.auth_session().is_some() {
            let Some(revalidation) = self.state::<IdentityRevalidation>() else {
                return Err(AppErr::authentication_unavailable());
            };
            match revalidation
                .still_valid(identity.clone(), Initiator::Client)
                .await
            {
                Some(true) => verified = true,
                Some(false) => {
                    connection.fail(guard);
                    return Err(AppErr::unauthorized());
                }
                None => return Err(AppErr::authentication_unavailable()),
            }
        }
        connection.pass(guard, now);
        Ok((identity, verified))
    }

    pub async fn require_role(&self, role: &str) -> Result<(), AppErr> {
        self.grants().await?.require_role(role)
    }

    pub async fn require_permission(&self, permission: &str) -> Result<(), AppErr> {
        self.grants().await?.require_permission(permission)
    }

    /// 配置了复查间隔的连接在有效期内直接复用缓存的权限集合。
    async fn identity_grants(
        &self,
        identity: Arc<Identity>,
        verified: bool,
    ) -> Result<Grants, AppErr> {
        let checks = self.connection.as_deref();
        let guard = identity.guard().as_str();
        if let Some(known) = checks.and_then(|checks| checks.grants(guard, Instant::now())) {
            return Ok(known);
        }
        let grants = self.read_registry(&identity, verified).await?;
        if let Some(checks) = checks {
            checks.remember(guard, Instant::now(), &grants);
        }
        Ok(grants)
    }

    pub(crate) async fn read_grants(&self, identity: &Identity) -> Result<Grants, AppErr> {
        self.read_registry(identity, false).await
    }

    async fn read_registry(&self, identity: &Identity, verified: bool) -> Result<Grants, AppErr> {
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
        let diagnosed = match verified {
            true => registry.diagnose_verified_grants(identity).await,
            false => registry.diagnose_grants(identity).await,
        };
        diagnosed.map_err(|failure| {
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

#[cfg(test)]
mod tests {
    use crate::access::{
        AccessError, Grants, GuardAccess, GuardAccessRegistry, IdentityRevalidation,
        SharedGuardAccess,
    };
    use crate::plugin::AppState;
    use crate::{AppCtx, AppErr, GuardName, Identity, RequestContext};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;

    #[derive(Default)]
    struct Entries {
        plain: AtomicUsize,
        verified: AtomicUsize,
    }

    struct Source(Arc<Entries>);

    impl GuardAccess for Source {
        async fn grants(&self, _: &Identity) -> Result<Grants, AccessError> {
            self.0.plain.fetch_add(1, Ordering::SeqCst);
            Ok(Grants::roles_only(["member"])?)
        }

        async fn verified_grants(&self, _: &Identity) -> Result<Grants, AccessError> {
            self.0.verified.fetch_add(1, Ordering::SeqCst);
            Ok(Grants::roles_only(["member"])?)
        }
    }

    fn request(valid: &Arc<AtomicBool>, entries: &Arc<Entries>) -> RequestContext {
        let guard = GuardName::new("user").unwrap();
        let state = AppState::default();
        let answer = valid.clone();
        let revalidation = IdentityRevalidation::new(move |_, _| {
            let answer = answer.load(Ordering::SeqCst);
            async move { Some(answer) }
        });
        state.insert("test", revalidation).unwrap();
        let mut registry = GuardAccessRegistry::new();
        let source = SharedGuardAccess::new(Source(entries.clone()));
        assert!(registry.register(guard.clone(), source, crate::testing::UNTESTED_DEADLINE));
        state.insert("test", registry).unwrap();
        let request = RequestContext::new("request", state);
        let identity = Identity::new(guard, "7", "token")
            .unwrap()
            .with_auth_session("record-1")
            .unwrap();
        request.set_identity(Arc::new(identity)).unwrap();
        request
    }

    /// 长连接上复查刚通过时来源走 `verified_grants`；没有复查的 HTTP 请求仍走 `grants`。
    #[tokio::test]
    async fn a_fresh_revalidation_hands_the_source_the_verified_entry() {
        let (valid, entries) = (
            Arc::new(AtomicBool::new(true)),
            Arc::new(Entries::default()),
        );
        let socket = AppCtx::with_request(request(&valid, &entries)).on_connection();
        socket.require_role("member").await.unwrap();
        let counted = |entries: &Entries| {
            (
                entries.plain.load(Ordering::SeqCst),
                entries.verified.load(Ordering::SeqCst),
            )
        };
        assert_eq!(counted(&entries), (0, 1));

        let http = AppCtx::with_request(request(&valid, &entries));
        http.require_role("member").await.unwrap();
        assert_eq!(counted(&entries), (1, 1));

        valid.store(false, Ordering::SeqCst);
        let revoked = socket.require_role("member").await.unwrap_err();
        assert_eq!(revoked, AppErr::unauthorized());
        assert_eq!(counted(&entries), (1, 1), "a failed check reads no grants");
    }
}
