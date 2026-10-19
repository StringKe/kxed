use crate::{
    AuthAudit, AuthError, AuthPrincipal, AuthSessionValidator, AuthStore, LoginOptions,
    LoginPolicy, MemoryAuthStore, RevokeScope, StatefulAuthConfig, StoredAuthSession,
};
use kxed_core::access::{AccessError, Grants, GuardAccess, SharedGuardAccess};
use kxed_core::{ExposeSecret, Identity};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// 统计 load 次数；`fresh` 时把返回记录的 last_seen_at 推到未来，模拟本秒已续期。
struct CountingStore {
    inner: MemoryAuthStore,
    loads: AtomicUsize,
    fresh: bool,
}

impl AuthStore for CountingStore {
    async fn health(&self) -> Result<(), AuthError> {
        self.inner.health().await
    }
    async fn issue(
        &self,
        session: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &AuthAudit,
    ) -> Result<(), AuthError> {
        self.inner.issue(session, policy, limit, audit).await
    }
    async fn replace(
        &self,
        current: &str,
        session: StoredAuthSession,
        audit: &AuthAudit,
    ) -> Result<bool, AuthError> {
        self.inner.replace(current, session, audit).await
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
        self.loads.fetch_add(1, Ordering::SeqCst);
        let mut record = self.inner.load(id, now, touch).await?;
        if let Some(record) = record.as_mut().filter(|_| self.fresh) {
            record.info.last_seen_at = now + 60;
        }
        Ok(record)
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

fn counting(fresh: bool) -> Arc<CountingStore> {
    Arc::new(CountingStore {
        inner: MemoryAuthStore::new(16).unwrap(),
        loads: AtomicUsize::new(0),
        fresh,
    })
}

/// 本秒已续期的记录也要在 validator 之后重读，validator 期间的撤销不能被这次认证放行。
#[tokio::test]
async fn validator_keeps_the_post_validation_reread() {
    let store = counting(true);
    let version = Arc::new(super::AccountVersion::default());
    let auth = super::validated(store.clone(), StatefulAuthConfig::default(), version);
    let token = auth
        .issue_token(
            AuthPrincipal::new("alice").with_security_stamp("0"),
            LoginOptions::default(),
        )
        .await
        .unwrap();
    store.loads.store(0, Ordering::SeqCst);
    assert!(auth
        .authenticate_token(token.token.expose_secret())
        .await
        .is_ok());
    assert_eq!(store.loads.load(Ordering::SeqCst), 2);
}

#[derive(Default)]
struct Checks(AtomicUsize);

impl AuthSessionValidator for Checks {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(true)
    }
}

struct Reports;

impl GuardAccess for Reports {
    async fn grants(&self, _: &Identity) -> Result<Grants, AccessError> {
        Ok(Grants::new(["staff"], ["report.view", "report.edit"])?)
    }
}

/// `grants()` 之前 `require_identity` 已校验过身份：按 token abilities 收窄只读一次记录，不再调用 validator。
#[tokio::test]
async fn scoped_grants_read_the_record_once_without_the_validator() {
    let store = counting(false);
    let checks = Arc::new(Checks::default());
    let auth = super::validated(store.clone(), StatefulAuthConfig::default(), checks.clone());
    let options = LoginOptions {
        abilities: vec!["report.view".to_owned()],
        ..LoginOptions::default()
    };
    let token = auth
        .issue_token(AuthPrincipal::new("alice"), options)
        .await
        .unwrap();
    let identity = auth
        .authenticate_token(token.token.expose_secret())
        .await
        .unwrap();
    store.loads.store(0, Ordering::SeqCst);
    checks.0.store(0, Ordering::SeqCst);
    let access = crate::scope::ScopedAccess::new(SharedGuardAccess::new(Reports), Arc::new(auth));
    let grants = access.grants(&identity).await.unwrap();
    assert_eq!(grants.permissions().collect::<Vec<_>>(), ["report.view"]);
    assert_eq!(grants.roles().count(), 0);
    assert_eq!(store.loads.load(Ordering::SeqCst), 1);
    assert_eq!(checks.0.load(Ordering::SeqCst), 0);
}

async fn issued(auth: &crate::AuthSessions) -> Identity {
    let token = auth
        .issue_token(AuthPrincipal::new("alice"), LoginOptions::default())
        .await
        .unwrap();
    auth.authenticate_token(token.token.expose_secret())
        .await
        .unwrap()
}

/// 同一认证会话的 N 条长连接在同一个 tick 复查只读一次存储；另一个会话不并进来。
#[tokio::test(start_paused = true)]
async fn server_checks_of_one_session_share_one_store_read() {
    let store = counting(false);
    let auth = super::sessions(store.clone(), StatefulAuthConfig::default());
    let identity = issued(&auth).await;
    let other = issued(&auth).await;
    store.loads.store(0, Ordering::SeqCst);
    assert_eq!(auth.revalidate_for_server(&identity).await, Some(true));
    let one_check = store.loads.load(Ordering::SeqCst);
    assert!(one_check > 0);
    tokio::time::advance(crate::stateful::SERVER_CHECK_JOIN_WINDOW).await;
    store.loads.store(0, Ordering::SeqCst);
    let concurrent = tokio::join!(
        auth.revalidate_for_server(&identity),
        auth.revalidate_for_server(&identity),
        auth.revalidate_for_server(&identity),
    );
    assert_eq!(concurrent, (Some(true), Some(true), Some(true)));
    for _ in 0..5 {
        assert_eq!(auth.revalidate_for_server(&identity).await, Some(true));
    }
    assert_eq!(store.loads.load(Ordering::SeqCst), one_check);
    assert_eq!(auth.revalidate_for_server(&other).await, Some(true));
    assert_eq!(store.loads.load(Ordering::SeqCst), one_check * 2);
}

/// 撤销之后，合并窗口之后开始的复查一定重新读存储并看到撤销；滞后上限是复查间隔加这个窗口。
#[tokio::test(start_paused = true)]
async fn server_checks_see_a_revocation_after_the_join_window() {
    let store = counting(false);
    let auth = super::sessions(store.clone(), StatefulAuthConfig::default());
    let identity = issued(&auth).await;
    assert_eq!(auth.revalidate_for_server(&identity).await, Some(true));
    assert!(auth.revoke_current(&identity).await.unwrap());
    tokio::time::advance(crate::stateful::SERVER_CHECK_JOIN_WINDOW).await;
    assert_eq!(auth.revalidate_for_server(&identity).await, Some(false));
    assert!(!auth.is_identity_valid(&identity).await.unwrap());
}
