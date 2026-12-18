use crate::auth::{
    AuthError, AuthPrincipal, AuthSessionValidator, LoginOptions, MemoryAuthStore, RevokeScope,
    StatefulAuthConfig, StoredAuthSession,
};
use kxed_core::auth::Initiator;
use kxed_core::StatusCode;
use kxed_runtime::procedure::Credential;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

/// 0 有效，1 账户已移出租户，2 账户存储不可用。
#[derive(Default)]
struct Membership(AtomicU8);

impl AuthSessionValidator for Arc<Membership> {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        match self.0.load(Ordering::SeqCst) {
            0 => Ok(true),
            1 => Ok(false),
            _ => Err(AuthError::Unavailable),
        }
    }
}

fn credential(id: &str, subject: &str, tenant: Option<&str>) -> Credential {
    Credential {
        guard: super::user(),
        auth_session: id.into(),
        subject: subject.into(),
        tenant: tenant.map(Into::into),
    }
}

#[tokio::test]
async fn a_credential_resolves_to_the_record_identity_until_it_is_revoked() {
    let membership = Arc::new(Membership::default());
    let store = Arc::new(MemoryAuthStore::new(16).unwrap());
    let auth = super::validated(store, StatefulAuthConfig::default(), membership.clone());
    let issued = auth
        .issue_token(
            AuthPrincipal::new("alice").with_tenant("a"),
            LoginOptions::default(),
        )
        .await
        .unwrap();
    let id = issued.session.id.clone();

    let identity = auth
        .resolve(&credential(&id, "alice", Some("a")), Initiator::Client)
        .await
        .unwrap();
    assert_eq!(
        (identity.subject(), identity.tenant()),
        ("alice", Some("a"))
    );
    assert_eq!(
        identity.scheme(),
        "token",
        "the scheme comes from the record"
    );
    assert_eq!(identity.auth_session(), Some(id.as_str()));

    for wrong in [
        credential(&id, "bob", Some("a")),
        credential(&id, "alice", Some("b")),
        credential(&id, "alice", None),
        credential("missing", "alice", Some("a")),
    ] {
        let error = auth.resolve(&wrong, Initiator::Client).await.unwrap_err();
        assert_eq!(error.status(), StatusCode::UNAUTHORIZED, "{wrong:?}");
    }

    membership.0.store(1, Ordering::SeqCst);
    let removed = auth
        .resolve(&credential(&id, "alice", Some("a")), Initiator::Server)
        .await;
    assert_eq!(
        removed.unwrap_err().status(),
        StatusCode::UNAUTHORIZED,
        "leaving the tenant is 401"
    );
    membership.0.store(2, Ordering::SeqCst);
    let down = auth
        .resolve(&credential(&id, "alice", Some("a")), Initiator::Server)
        .await;
    assert_eq!(down.unwrap_err().code(), Some("authentication_unavailable"));
    membership.0.store(0, Ordering::SeqCst);

    auth.revoke("alice", RevokeScope::Session(id.clone()))
        .await
        .unwrap();
    let revoked = auth
        .resolve(&credential(&id, "alice", Some("a")), Initiator::Client)
        .await;
    assert_eq!(revoked.unwrap_err().status(), StatusCode::UNAUTHORIZED);
}

#[test]
fn stored_identity_keeps_absolute_expiry_across_activity_updates() {
    use crate::auth::AuthKind;
    use crate::proptest_support::run_cases;
    use std::time::{Duration, UNIX_EPOCH};

    run_cases(128, 0x6d88_a976, |rng, seed| {
        let issued = rng.next_u64() % 4_000_000_000;
        let lifetime = rng.range(2, 2_592_000) as u64;
        let mut record =
            super::store::record('a', &rng.ident(1, 16), issued as i64, lifetime as i64);
        if rng.bool() {
            let tenant = rng.ident(1, 12);
            record.principal = record.principal.with_tenant(&tenant);
            record.info.tenant = Some(tenant);
        }
        let until = UNIX_EPOCH + Duration::from_secs(issued + lifetime);
        for kind in [AuthKind::Session, AuthKind::Token] {
            record.info.kind = kind;
            for now in [issued, issued + 1, issued + lifetime - 1] {
                record.info.last_seen_at = now as i64;
                let id = record.identity().unwrap();
                assert_eq!(id.expires_at(), Some(until), "seed={seed} kind={kind:?}");
                assert_eq!(id.tenant(), record.info.tenant.as_deref());
                assert_eq!(id.auth_session(), Some(record.info.id.as_str()));
                assert!(record.is_active(now as i64));
            }
            assert!(!record.is_active((issued + lifetime) as i64));
        }
    });
}
