//! WebSocket 等长连接的上下文：升级之后登出或撤销，下一次角色检查经 `AuthPlugin` 发布的复查返回 401。

use crate::auth::{
    AuthAudit, AuthError, AuthPlugin, AuthPrincipal, AuthSessions, AuthStore, LoginOptions,
    LoginPolicy, MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use kxed_core::access::{AccessError, Grants, GuardAccess};
use kxed_core::{AppCtx, AppErr, ExposeSecret, Identity, RequestContext};
use std::sync::{Arc, Mutex};

struct Admins;

impl GuardAccess for Admins {
    async fn grants(&self, _: &Identity) -> Result<Grants, AccessError> {
        Ok(Grants::roles_only(["admin"])?)
    }
}

/// 记下每次 `load` 是否要求记录活动。
struct TouchLog {
    inner: MemoryAuthStore,
    touches: Mutex<Vec<bool>>,
}

impl AuthStore for TouchLog {
    async fn health(&self) -> Result<(), AuthError> {
        self.inner.health().await
    }
    async fn issue(
        &self,
        record: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &AuthAudit,
    ) -> Result<(), AuthError> {
        self.inner.issue(record, policy, limit, audit).await
    }
    async fn replace(
        &self,
        current: &str,
        record: StoredAuthSession,
        audit: &AuthAudit,
    ) -> Result<bool, AuthError> {
        self.inner.replace(current, record, audit).await
    }
    async fn rebind(&self, id: &str, from: &str, to: &str, now: i64) -> Result<bool, AuthError> {
        self.inner.rebind(id, from, to, now).await
    }
    async fn load(
        &self,
        id: &str,
        now: i64,
        touch: bool,
    ) -> Result<Option<StoredAuthSession>, AuthError> {
        self.touches.lock().unwrap().push(touch);
        self.inner.load(id, now, touch).await
    }
    async fn list(&self, subject: &str, now: i64) -> Result<Vec<StoredAuthSession>, AuthError> {
        self.inner.list(subject, now).await
    }
    async fn revoke(
        &self,
        subject: &str,
        scope: RevokeScope,
        audit: &AuthAudit,
    ) -> Result<u64, AuthError> {
        self.inner.revoke(subject, scope, audit).await
    }
    async fn prune(&self, now: i64, limit: usize) -> Result<u64, AuthError> {
        self.inner.prune(now, limit).await
    }
}

#[tokio::test]
async fn a_connection_sees_a_revoked_session_at_the_next_role_check() {
    let store = Arc::new(TouchLog {
        inner: MemoryAuthStore::new(16).unwrap(),
        touches: Mutex::default(),
    });
    let mut running = super::harness()
        .plugin(
            AuthPlugin::new()
                .with_store(store.clone(), super::accepting())
                .with_access(Admins),
        )
        .boot()
        .await
        .unwrap();
    let auth = running.state::<AuthSessions>().unwrap();
    // 空 abilities 的 token 没有任何角色与权限，`*` 才取到来源给出的全部 grants。
    let options = LoginOptions {
        abilities: vec!["*".to_owned()],
        ..LoginOptions::default()
    };
    let issued = auth
        .issue_token(AuthPrincipal::new("alice"), options)
        .await
        .unwrap();
    let identity = Arc::new(
        auth.authenticate_token(issued.token.expose_secret())
            .await
            .unwrap(),
    );
    let request = RequestContext::new("upgrade", running.app_state());
    request.set_identity(identity.clone()).unwrap();
    let socket = AppCtx::with_request(request).on_connection();
    store.touches.lock().unwrap().clear();
    socket.require_role("admin").await.unwrap();
    // token scope 只读不记活动，记录活动的只有复查；只用长连接的客户端靠它避开闲置期限。
    let touches = std::mem::take(&mut *store.touches.lock().unwrap());
    assert!(touches.contains(&true), "{touches:?}");

    assert!(auth.revoke_current(&identity).await.unwrap());
    let error = socket.require_role("admin").await.unwrap_err();
    assert_eq!(error, AppErr::unauthorized());
    let error = socket.require_permission("report.view").await.unwrap_err();
    assert_eq!(error, AppErr::unauthorized());
    running.shutdown().await.unwrap();
}
