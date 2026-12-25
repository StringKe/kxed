//! 离线身份快照插件：在 `idle_timeout`（默认 30 分钟）内提供本机 procedure 的远程身份快照。
//! 超过 `idle_timeout` 后需要身份的本机调用返回 401 `authentication_expired`；网络错误保留快照，远端 401 才清。

use crate::page::{self, PageSessions};
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterPlan,
    FilterRequest, IdentityRevalidation, Initiator,
};
use kxed_core::plugin::{HttpStage, Plugin, PluginBuild, PluginResult, PluginRun};
use kxed_core::{AppErr, GuardName, Identity, StatusCode};
use kxed_runtime::procedure::{Credential, IdentityResolution};
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const AUTHORIZATION_GUARD_NOT_REGISTERED: &str = "authorization_guard_not_registered";

const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(30 * 60);

#[derive(Clone)]
struct Snapshot {
    guard: GuardName,
    subject: Arc<str>,
    tenant: Option<Arc<str>>,
    roles: BTreeSet<String>,
    permissions: BTreeSet<String>,
    expires_at: Option<SystemTime>,
    checked: Instant,
}

/// 远程登录态在本进程里的唯一副本。`handle` 每次启动随机生成，作为凭据里的 `auth_session`。
pub struct Session {
    current: RwLock<Option<Snapshot>>,
    handle: Arc<str>,
    idle: Duration,
}

impl Session {
    fn new(idle: Duration) -> Self {
        Self {
            current: RwLock::new(None),
            handle: Arc::from(uuid::Uuid::new_v4().simple().to_string()),
            idle,
        }
    }

    pub fn idle(&self) -> Duration {
        self.idle
    }

    fn read(&self) -> Option<Snapshot> {
        self.current
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn credential(&self) -> Option<Credential> {
        self.read().map(|snapshot| Credential {
            guard: snapshot.guard,
            auth_session: self.handle.clone(),
            subject: snapshot.subject,
            tenant: snapshot.tenant,
        })
    }

    pub fn accept(&self, current: &Value) -> Result<(), AppErr> {
        let snapshot = parse(current).ok_or_else(|| {
            AppErr::new(
                StatusCode::BAD_GATEWAY,
                "the remote session.current returned an unexpected shape",
            )
            .with_code("rpc_remote_mismatch")
        })?;
        *self
            .current
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(snapshot);
        Ok(())
    }

    pub fn clear(&self) {
        *self
            .current
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    pub fn signed_in(&self) -> bool {
        self.read().is_some()
    }

    pub fn resolve(
        &self,
        trusted: &BTreeSet<GuardName>,
        credential: &Credential,
    ) -> Result<Identity, AppErr> {
        let snapshot = self.read().ok_or_else(AppErr::unauthorized)?;
        let matches = credential.auth_session == self.handle
            && credential.guard == snapshot.guard
            && credential.subject == snapshot.subject
            && credential.tenant == snapshot.tenant;
        if !matches {
            return Err(AppErr::unauthorized());
        }
        if !self.fresh(&snapshot) {
            return Err(AppErr::unauthorized().with_code("authentication_expired"));
        }
        if !trusted.contains(&snapshot.guard) {
            return Err(guard_not_registered(&snapshot.guard));
        }
        let mut identity = Identity::new(snapshot.guard, snapshot.subject, "client")
            .map(Identity::as_cookie_session)
            .and_then(|identity| identity.with_auth_session(self.handle.clone()))
            .map_err(AppErr::internal)?;
        if let Some(tenant) = snapshot.tenant {
            identity = identity.with_tenant(tenant).map_err(AppErr::internal)?;
        }
        if let Some(at) = snapshot.expires_at {
            identity = identity.with_expires_at(at);
        }
        Ok(identity)
    }

    fn fresh(&self, snapshot: &Snapshot) -> bool {
        snapshot.checked.elapsed() <= self.idle
            && !snapshot
                .expires_at
                .is_some_and(|at| at <= SystemTime::now())
    }

    pub fn still_valid(&self, identity: &Identity) -> bool {
        self.read().is_some_and(|snapshot| {
            identity.auth_session() == Some(&*self.handle)
                && snapshot.guard == *identity.guard()
                && *snapshot.subject == *identity.subject()
                && snapshot.tenant.as_deref() == identity.tenant()
                && self.fresh(&snapshot)
        })
    }
}

fn parse(current: &Value) -> Option<Snapshot> {
    let text = |key: &str| current.get(key).and_then(Value::as_str);
    let set = |key: &str| -> BTreeSet<String> {
        current
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    };
    Some(Snapshot {
        guard: GuardName::new(text("guard")?).ok()?,
        subject: Arc::from(text("subject")?),
        tenant: text("tenant").map(Arc::from),
        roles: set("roles"),
        permissions: set("permissions"),
        expires_at: current
            .get("expires_at_unix_secs")
            .and_then(Value::as_u64)
            .map(|secs| UNIX_EPOCH + Duration::from_secs(secs)),
        checked: Instant::now(),
    })
}

fn guard_not_registered(guard: &GuardName) -> AppErr {
    AppErr::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        format!(
            "no Authorizer is registered for guard `{guard}`; trust it with SnapshotPlugin::trust_guard so the remote grants apply"
        ),
    )
    .with_code(AUTHORIZATION_GUARD_NOT_REGISTERED)
}

struct SnapshotAuthorizer {
    session: Arc<Session>,
    trusted: BTreeSet<GuardName>,
}

impl Authorizer for SnapshotAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            let Some(snapshot) = self.session.read() else {
                return Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::Unauthenticated,
                    0,
                ));
            };
            if !self.trusted.contains(&snapshot.guard)
                || snapshot.guard.as_str() != request.principal.entity_type()
                || *snapshot.subject != *request.principal.id()
            {
                return Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    0,
                ));
            }
            let allowed = if let Some(role) = request.action.strip_prefix("role:") {
                snapshot.roles.contains(role)
            } else {
                snapshot.permissions.contains(&request.action)
            };
            if allowed {
                Ok(AuthzDecision::allow(vec!["snapshot".to_owned()], 0))
            } else {
                Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    0,
                ))
            }
        })
    }

    fn plan_filter<'a>(
        &'a self,
        request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async move {
            let Some(snapshot) = self.session.read() else {
                return Ok(FilterPlan::DenyAll);
            };
            if self.trusted.contains(&snapshot.guard)
                && snapshot.guard.as_str() == request.principal.entity_type()
                && *snapshot.subject == *request.principal.id()
            {
                Ok(FilterPlan::AllowAll)
            } else {
                Ok(FilterPlan::DenyAll)
            }
        })
    }
}

/// 离线身份快照插件（默认 30 分钟 idle_timeout）。
pub struct SnapshotPlugin {
    trusted: BTreeSet<GuardName>,
    idle: Duration,
}

impl Default for SnapshotPlugin {
    fn default() -> Self {
        Self {
            trusted: BTreeSet::new(),
            idle: DEFAULT_IDLE_TIMEOUT,
        }
    }
}

impl SnapshotPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn trust_guard(mut self, guard: GuardName) -> Self {
        self.trusted.insert(guard);
        self
    }

    #[must_use]
    pub fn idle_timeout(mut self, idle: Duration) -> Self {
        self.idle = idle;
        self
    }
}

impl Plugin for SnapshotPlugin {
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let session = ctx.provide(Session::new(self.idle))?;
        ctx.provide(PageSessions::default())?;
        let trusted = Arc::new(self.trusted.clone());
        let checker = session.clone();
        ctx.provide(IdentityRevalidation::new(move |identity, _| {
            let valid = checker.still_valid(&identity);
            async move { Some(valid) }
        }))?;
        let resolver = session.clone();
        ctx.provide(IdentityResolution::new(
            move |credential: Credential, _: Initiator| {
                let resolved = resolver.resolve(&trusted, &credential);
                async move { resolved }
            },
        ))?;
        let authz: Arc<dyn Authorizer> = Arc::new(SnapshotAuthorizer {
            session,
            trusted: self.trusted.clone(),
        });
        ctx.provide(authz)?;
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let pages = ctx.require_state::<PageSessions>()?;
        let session = ctx.require_state::<Session>()?;
        let trusted = Arc::new(self.trusted.clone());
        ctx.http_transform(HttpStage::Authentication, move |graphs| {
            graphs.layer_all(kxed_core::http::middleware::from_fn(
                move |request: kxed_core::http::Request,
                      next: kxed_core::http::middleware::Next| {
                    page::authenticate(
                        pages.clone(),
                        session.clone(),
                        trusted.clone(),
                        request,
                        next,
                    )
                },
            ))
        })
    }
}
