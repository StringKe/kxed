use crate::auth::{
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

/// `grants()` 调用前 `require_identity` 已完成身份校验：按令牌 `abilities` 收窄权限仅读取一次记录，跳过 `validator` 调用。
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
    let access =
        crate::auth::scope::ScopedAccess::new(SharedGuardAccess::new(Reports), Arc::new(auth));
    let grants = access.grants(&identity).await.unwrap();
    assert_eq!(grants.permissions().collect::<Vec<_>>(), ["report.view"]);
    assert_eq!(grants.roles().count(), 0);
    assert_eq!(store.loads.load(Ordering::SeqCst), 1);
    assert_eq!(checks.0.load(Ordering::SeqCst), 0);
}

/// 长连接逐消息调用 `require_role` 时：`record_activity` 读取记录、调用 `validator` 并复读记录，后续授权直接复用身份上的 `abilities` 而无需第三次读取。
#[tokio::test]
async fn a_verified_connection_check_reads_the_record_twice_and_the_validator_once() {
    let store = counting(false);
    let checks = Arc::new(Checks::default());
    let auth = Arc::new(super::validated(
        store.clone(),
        StatefulAuthConfig::default(),
        checks.clone(),
    ));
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
    assert!(auth.record_activity(&identity).await.unwrap());
    let access =
        crate::auth::scope::ScopedAccess::new(SharedGuardAccess::new(Reports), auth.clone());
    let grants = access.verified_grants(&identity).await.unwrap();
    assert_eq!(grants.permissions().collect::<Vec<_>>(), ["report.view"]);
    assert_eq!(grants.roles().count(), 0);
    assert_eq!(store.loads.load(Ordering::SeqCst), 2);
    assert_eq!(checks.0.load(Ordering::SeqCst), 1);

    auth.revoke_current(&identity).await.unwrap();
    assert!(!auth.record_activity(&identity).await.unwrap());
}
