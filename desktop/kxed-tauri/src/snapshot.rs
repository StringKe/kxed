//! 配置了 `rpc.remote` 时本机 procedure 的身份来源：远程 `session.current` 的快照。快照在最近一次成功复查后 `idle_timeout` 内有效，超过后需要身份的本机调用返回 401；网络错误不清快照，远程 401 才清。

use crate::page::{self, PageSessions};
use kxed_core::access::{
    AccessError, Grants, GuardAccess, GuardAccessRegistry, IdentityRevalidation, Initiator,
    SharedGuardAccess,
};
use kxed_core::plugin::{HttpStage, Plugin, PluginBuild, PluginError, PluginResult, PluginRun};
use kxed_core::{AppErr, GuardName, Identity, StatusCode};
use kxed_runtime::procedure::{Credential, IdentityResolution};
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const AUTHORIZATION_GUARD_NOT_REGISTERED: &str = "authorization_guard_not_registered";

/// 与 `StatefulAuthConfig` 的 `session_idle_timeout` 缺省一致。
const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// GuardAccess 的单次期限：快照在内存里，不会真的等。
const GRANTS_TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Clone)]
struct Snapshot {
    guard: GuardName,
    subject: Arc<str>,
    tenant: Option<Arc<str>>,
    grants: Grants,
    expires_at: Option<SystemTime>,
    checked: Instant,
}

/// 远程登录态在本进程里的唯一副本。`handle` 每次启动随机生成，作为凭据里的 `auth_session`，只在本进程内有效。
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

    pub(crate) fn idle(&self) -> Duration {
        self.idle
    }

    fn read(&self) -> Option<Snapshot> {
        self.current
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// 已登录时本机调用用的凭据；页面送来的任何 subject、tenant 都不参与。
    pub fn credential(&self) -> Option<Credential> {
        self.read().map(|snapshot| Credential {
            guard: snapshot.guard,
            auth_session: self.handle.clone(),
            subject: snapshot.subject,
            tenant: snapshot.tenant,
        })
    }

    /// 写入 `session.current` 的返回值，复查时刻记为现在。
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

    /// 身份带上本进程的 `auth_session`，Livecell 每次回调据此回到这里重新核对，登出后下一次回调即为匿名。
    pub(crate) fn resolve(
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
        let mut identity = Identity::new(snapshot.guard, snapshot.subject, "desktop")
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

    /// 流期间的复查：登出、换人、切换租户、闲置与到期都让本进程发出的身份失效。
    pub(crate) fn still_valid(&self, identity: &Identity) -> bool {
        self.read().is_some_and(|snapshot| {
            identity.auth_session() == Some(&*self.handle)
                && snapshot.guard == *identity.guard()
                && *snapshot.subject == *identity.subject()
                && snapshot.tenant.as_deref() == identity.tenant()
                && self.fresh(&snapshot)
        })
    }

    fn grants(&self, identity: &Identity) -> Grants {
        self.read()
            .filter(|snapshot| {
                snapshot.guard == *identity.guard()
                    && *snapshot.subject == *identity.subject()
                    && snapshot.tenant.as_deref() == identity.tenant()
            })
            .map(|snapshot| snapshot.grants)
            .unwrap_or_default()
    }
}

fn parse(current: &Value) -> Option<Snapshot> {
    let text = |key: &str| current.get(key).and_then(Value::as_str);
    let list = |key: &str| -> Vec<String> {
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
        grants: Grants::new(list("roles"), list("permissions")).ok()?,
        expires_at: current
            .get("expires_at_unix_secs")
            .and_then(Value::as_u64)
            .map(|secs| UNIX_EPOCH + Duration::from_secs(secs)),
        checked: Instant::now(),
    })
}

fn guard_not_registered(guard: &GuardName) -> AppErr {
    AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, format!("no GuardAccess is registered for guard `{guard}`; trust it with SnapshotPlugin::trust_guard so the remote grants apply"))
        .with_code(AUTHORIZATION_GUARD_NOT_REGISTERED)
}

struct SnapshotAccess(Arc<Session>);

impl GuardAccess for SnapshotAccess {
    async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        Ok(self.0.grants(identity))
    }
}

/// 有 `rpc.remote` 时发布快照版 `IdentityResolution`，与 `AuthPlugin` 二选一；同时装两者时启动因 state 重复失败。
/// 只有 `trust_guard` 登记过的 guard 采用远程 grants，其余身份的本机调用返回 500，不按空 grants 判定。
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

    /// 与远程 `StatefulAuthConfig::with_session_idle_timeout` 取同一个值。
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
        if !self.trusted.is_empty() {
            let mut registry = GuardAccessRegistry::new();
            let access = SharedGuardAccess::new(SnapshotAccess(session));
            for guard in &self.trusted {
                if !registry.register(guard.clone(), access.clone(), GRANTS_TIMEOUT) {
                    return Err(PluginError::config(format!(
                        "guard `{guard}` is trusted twice"
                    )));
                }
            }
            ctx.provide(registry)?;
        }
        Ok(())
    }

    /// 嵌入 kxed 不装 `AuthPlugin`，不签发 cookie 会话；页面句柄是 HTTP 与 WebSocket 请求唯一的身份入口。
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let pages = ctx.require_state::<PageSessions>()?;
        let session = ctx.require_state::<Session>()?;
        let trusted = Arc::new(self.trusted.clone());
        ctx.http_transform(HttpStage::Authentication, move |graphs| {
            graphs.layer_all(axum::middleware::from_fn(
                move |request: axum::extract::Request, next: axum::middleware::Next| {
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
