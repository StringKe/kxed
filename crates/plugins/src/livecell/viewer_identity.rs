//! 页面 viewer 换回 kxed 身份的唯一入口，Policy、导航授权、topic 授权与 procedure 调用共用。
//! 装了认证 plugin 时到认证存储核对凭据，得到真实 scheme 与当前成员资格；渲染后被撤销的会话在下一次回调里就是匿名。
//! 一次组件回调（`as_viewer` 的作用域）内只核对一次：50 行列表逐行判权限也只读一次认证存储。

use kxed_core::auth::Initiator;
use kxed_core::plugin::AppState;
use kxed_core::{AppErr, GuardName, Identity, StatusCode};
use kxed_livecell::Viewer;
use kxed_runtime::procedure::{Credential, IdentityResolution};
use std::sync::Arc;
#[cfg(not(feature = "auth"))]
use std::sync::Mutex;

type Resolved = Option<(Credential, Option<Arc<Identity>>)>;

#[derive(Default)]
pub(crate) struct ViewerIdentityCache {
    resolved: Resolved,
}

impl ViewerIdentityCache {
    #[cfg(feature = "identity")]
    pub(crate) fn clear(&mut self) {
        self.resolved = None;
    }
}

#[cfg(not(feature = "auth"))]
tokio::task_local! {
    static TURN: Arc<Mutex<ViewerIdentityCache>>;
}

#[cfg(all(test, feature = "auth"))]
pub(crate) fn within_turn<F: std::future::Future>(
    future: F,
) -> impl std::future::Future<Output = F::Output> {
    crate::auth::turn_caches::scope_with(
        |caches| {
            caches.viewer = Arc::new(parking_lot::Mutex::new(ViewerIdentityCache::default()));
        },
        future,
    )
}

#[cfg(not(feature = "auth"))]
pub(crate) fn within_turn<F: std::future::Future>(
    future: F,
) -> impl std::future::Future<Output = F::Output> {
    TURN.scope(Arc::new(Mutex::new(ViewerIdentityCache::default())), future)
}

#[cfg(feature = "auth")]
pub(crate) fn ensure_turn<F: std::future::Future>(
    future: F,
) -> impl std::future::Future<Output = F::Output> {
    if crate::auth::turn_caches::is_scoped() {
        futures_util::future::Either::Left(future)
    } else {
        futures_util::future::Either::Right(crate::auth::turn_caches::scope(future))
    }
}

#[cfg(not(feature = "auth"))]
pub(crate) fn ensure_turn<F: std::future::Future>(
    future: F,
) -> impl std::future::Future<Output = F::Output> {
    if TURN.try_with(|_| ()).is_ok() {
        futures_util::future::Either::Left(future)
    } else {
        futures_util::future::Either::Right(within_turn(future))
    }
}

#[cfg(not(feature = "auth"))]
pub(crate) fn carry<F: std::future::Future>(
    future: F,
) -> impl std::future::Future<Output = F::Output> {
    match TURN.try_with(Arc::clone) {
        Ok(turn) => futures_util::future::Either::Left(TURN.scope(turn, future)),
        Err(_) => futures_util::future::Either::Right(future),
    }
}

#[cfg(feature = "auth")]
pub(crate) fn invalidate() {
    if let Some(cache) = crate::auth::turn_caches::current_viewer() {
        cache.lock().clear();
    }
}

/// 校验无 `auth_session` 的 `Viewer` 是否来自经 HMAC 验签且未吊销的 Fly 无状态 SSO Cookie。
#[cfg(feature = "livecell-fly")]
pub(crate) async fn is_verified_stateless_sso(state: &AppState, viewer: &Viewer) -> bool {
    let Some(accounts) = state.get::<crate::livecell::fly::FlyAccounts>() else {
        return false;
    };
    accounts.stateless_claims(viewer).is_some()
        && accounts.is_session_valid(viewer).await.unwrap_or(false)
}

#[cfg(not(feature = "livecell-fly"))]
pub(crate) async fn is_verified_stateless_sso(_state: &AppState, _viewer: &Viewer) -> bool {
    false
}

/// `guard` 为 None 时用 viewer 的 guard；导航授权在 viewer 没有 guard 时传 authz 的默认 guard。
/// 匿名、guard 不合规则与凭据已失效都是 `Ok(None)`；认证存储不可用是错误，调用方不能当成拒绝。
pub(crate) async fn resolve(
    state: &AppState,
    viewer: &Viewer,
    guard: Option<GuardName>,
) -> Result<Option<Arc<Identity>>, AppErr> {
    let Some(subject) = viewer.subject() else {
        return Ok(None);
    };
    let Some(guard) = guard.or_else(|| viewer.guard().and_then(|guard| GuardName::new(guard).ok()))
    else {
        return Ok(None);
    };
    let (Some(resolution), Some(session)) =
        (state.get::<IdentityResolution>(), viewer.auth_session())
    else {
        return Ok(local(guard, subject, viewer).map(Arc::new));
    };
    let credential = Credential {
        guard,
        auth_session: session.into(),
        subject: subject.into(),
        tenant: viewer.tenant().map(Into::into),
    };
    if let Some(cached) = cached(&credential) {
        return Ok(cached);
    }
    let resolved = match resolution
        .resolve(credential.clone(), Initiator::Client)
        .await
    {
        Ok(identity) => Some(identity),
        Err(error)
            if matches!(
                error.status(),
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
            ) =>
        {
            None
        }
        Err(error) => return Err(error),
    };
    store_cached(credential, resolved.clone());
    Ok(resolved)
}

#[cfg(feature = "auth")]
fn store_cached(credential: Credential, resolved: Option<Arc<Identity>>) {
    if let Some(cache) = crate::auth::turn_caches::current_viewer() {
        cache.lock().resolved = Some((credential, resolved));
    }
}

#[cfg(not(feature = "auth"))]
fn store_cached(credential: Credential, resolved: Option<Arc<Identity>>) {
    let _ = TURN.try_with(|turn| {
        turn.lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .resolved = Some((credential, resolved));
    });
}

#[cfg(feature = "auth")]
fn cached(credential: &Credential) -> Option<Option<Arc<Identity>>> {
    let cache = crate::auth::turn_caches::current_viewer()?;
    let guard = cache.lock();
    guard
        .resolved
        .as_ref()
        .filter(|(seen, _)| seen == credential)
        .map(|(_, identity)| identity.clone())
}

#[cfg(not(feature = "auth"))]
fn cached(credential: &Credential) -> Option<Option<Arc<Identity>>> {
    TURN.try_with(|turn| {
        let turn = turn.lock().unwrap_or_else(|poison| poison.into_inner());
        turn.resolved
            .as_ref()
            .filter(|(seen, _)| seen == credential)
            .map(|(_, identity)| identity.clone())
    })
    .ok()
    .flatten()
}

/// 没有认证存储可核对（未装认证 plugin，或测试里的 viewer 没有会话）时按 viewer 字段构造；scheme 不参与裁决。
fn local(guard: GuardName, subject: &str, viewer: &Viewer) -> Option<Identity> {
    let mut identity = Identity::new(guard, subject, "livecell").ok()?;
    if let Some(tenant) = viewer.tenant() {
        identity = identity.with_tenant(tenant).ok()?;
    }
    if let Some(session) = viewer.auth_session() {
        identity = identity.with_auth_session(session).ok()?;
    }
    Some(identity)
}
