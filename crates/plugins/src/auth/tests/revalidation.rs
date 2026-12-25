use crate::auth::layer::cookie_fallback::{
    StatelessCookieFallback, StatelessCookieOutcome, StatelessCookieVerifier,
};
use crate::auth::{AuthConfig, AuthGuards};
use kxed_core::auth::Initiator;
use kxed_core::http::HeaderMap;
use kxed_core::{ConfigSection, GuardName, Identity};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, SystemTime};

const VERDICT_VALID: u8 = 0;
const VERDICT_REVOKED: u8 = 1;
const VERDICT_UNAVAILABLE: u8 = 2;

struct StubStatelessVerifier(Arc<AtomicU8>);

impl StatelessCookieVerifier for StubStatelessVerifier {
    fn verify<'a>(
        &'a self,
        _headers: &'a HeaderMap,
    ) -> Pin<Box<dyn Future<Output = StatelessCookieOutcome> + Send + 'a>> {
        Box::pin(async { StatelessCookieOutcome::Absent })
    }

    fn revalidate<'a>(
        &'a self,
        identity: &'a Identity,
    ) -> Pin<Box<dyn Future<Output = Option<bool>> + Send + 'a>> {
        let verdict = self.0.load(Ordering::SeqCst);
        let expired = identity.is_expired_at(kxed_core::clock::now());
        Box::pin(async move {
            if expired {
                return Some(false);
            }
            match verdict {
                VERDICT_VALID => Some(true),
                VERDICT_REVOKED => Some(false),
                _ => None,
            }
        })
    }
}

fn guards_without_stateful_store() -> Arc<AuthGuards> {
    let default = GuardName::new("user").unwrap();
    let mut declared = BTreeSet::new();
    declared.insert(default.clone());
    let config: AuthConfig = serde_json::from_value(AuthConfig::defaults()).unwrap();
    let registered = crate::auth::AnonymousPaths::default()
        .seal(&config, BTreeMap::new())
        .unwrap();
    Arc::new(AuthGuards::new(
        default,
        declared,
        BTreeMap::new(),
        &config,
        &registered,
        Vec::new(),
    ))
}

#[tokio::test]
async fn stateless_identity_without_local_sessions_revalidates_by_expiry_and_revocation_hook() {
    let guards = guards_without_stateful_store();
    let fallback = Arc::new(StatelessCookieFallback::default());
    let revalidation = AuthGuards::revalidation(&guards, &fallback);
    let user = GuardName::new("user").unwrap();
    let now = SystemTime::now();

    let live = Arc::new(
        Identity::new(user.clone(), "aping", "sso")
            .unwrap()
            .with_expires_at(now + Duration::from_secs(300)),
    );
    assert_eq!(
        revalidation
            .still_valid(live.clone(), Initiator::Server)
            .await,
        Some(true)
    );
    assert_eq!(
        revalidation
            .still_valid(live.clone(), Initiator::Client)
            .await,
        Some(true)
    );

    let no_exp = Arc::new(Identity::new(user.clone(), "aping", "sso").unwrap());
    assert_eq!(
        revalidation.still_valid(no_exp, Initiator::Server).await,
        Some(true)
    );

    let expired = Arc::new(
        Identity::new(user, "aping", "sso")
            .unwrap()
            .with_expires_at(now - Duration::from_secs(5)),
    );
    assert_eq!(
        revalidation.still_valid(expired, Initiator::Server).await,
        Some(false)
    );

    let verdict = Arc::new(AtomicU8::new(VERDICT_VALID));
    fallback.install(Arc::new(StubStatelessVerifier(verdict.clone())));
    assert_eq!(
        revalidation
            .still_valid(live.clone(), Initiator::Server)
            .await,
        Some(true)
    );

    verdict.store(VERDICT_REVOKED, Ordering::SeqCst);
    assert_eq!(
        revalidation
            .still_valid(live.clone(), Initiator::Server)
            .await,
        Some(false)
    );

    verdict.store(VERDICT_UNAVAILABLE, Ordering::SeqCst);
    assert_eq!(
        revalidation.still_valid(live, Initiator::Server).await,
        None
    );
}

#[tokio::test]
async fn stateful_identity_without_local_sessions_still_fails_closed_as_unavailable() {
    let guards = guards_without_stateful_store();
    let fallback = Arc::new(StatelessCookieFallback::default());
    let revalidation = AuthGuards::revalidation(&guards, &fallback);
    let user = GuardName::new("user").unwrap();
    let stateful = Arc::new(
        Identity::new(user, "alice", "session")
            .unwrap()
            .with_auth_session("sess-missing-store")
            .unwrap(),
    );

    assert_eq!(
        revalidation
            .still_valid(stateful.clone(), Initiator::Server)
            .await,
        None
    );
    assert_eq!(
        revalidation.still_valid(stateful, Initiator::Client).await,
        None
    );
}
