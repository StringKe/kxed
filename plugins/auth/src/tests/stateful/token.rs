use crate::{
    AuthError, AuthPrincipal, AuthStore, LoginOptions, LoginPolicy, MemoryAuthStore, RevokeScope,
    StatefulAuthConfig,
};
use kxed_core::ExposeSecret;
use std::sync::{atomic::Ordering, Arc};

#[tokio::test]
async fn opaque_tokens_store_only_a_digest_and_support_scoped_revocation() {
    let store = Arc::new(MemoryAuthStore::new(16).unwrap());
    let auth = super::sessions(store.clone(), StatefulAuthConfig::default());
    let token = auth
        .issue_token(
            AuthPrincipal::new("alice").with_tenant("a"),
            LoginOptions {
                device: "phone".into(),
                abilities: vec!["notes:read".into()],
                ..LoginOptions::default()
            },
        )
        .await
        .unwrap();
    let raw = token.token.expose_secret();
    let saved = store
        .load(&token.session.id, token.session.created_at, false)
        .await
        .unwrap()
        .unwrap();
    let json = serde_json::to_string(&saved).unwrap();
    assert!(!json.contains(raw));
    assert_eq!(saved.token_hash.unwrap().len(), 64);
    let identity = auth.authenticate_token(raw).await.unwrap();
    assert_eq!(identity.subject(), "alice");
    assert_eq!(identity.tenant(), Some("a"));
    assert_eq!(identity.scheme(), "token");
    assert!(auth.allows(&identity, "notes:read").await.unwrap());
    assert!(!auth.allows(&identity, "notes:write").await.unwrap());
    assert_eq!(
        auth.revoke("bob", RevokeScope::Session(token.session.id.clone()))
            .await
            .unwrap(),
        0
    );
    assert!(auth.validate_identity(&identity).await.unwrap());
    let tampered = format!(
        "{}{}",
        &raw[..raw.len() - 1],
        if raw.ends_with('A') { 'B' } else { 'A' }
    );
    assert_eq!(
        auth.authenticate_token(&tampered).await.err(),
        Some(AuthError::Unauthorized)
    );
    assert!(auth.revoke_current(&identity).await.unwrap());
    assert!(!auth.validate_identity(&identity).await.unwrap());
    assert_eq!(
        auth.authenticate_token(raw).await.err(),
        Some(AuthError::Unauthorized)
    );
    assert!(!auth.revoke_current(&identity).await.unwrap());
}

#[tokio::test]
async fn a_self_contained_identity_is_valid_only_until_it_expires() {
    let auth = super::sessions(
        Arc::new(MemoryAuthStore::new(16).unwrap()),
        StatefulAuthConfig::default(),
    );
    let bearer = kxed_core::Identity::new(super::user(), "alice", "bearer").unwrap();
    assert!(!auth.validate_identity(&bearer).await.unwrap());
    let now = std::time::SystemTime::now();
    let live = bearer
        .clone()
        .with_expires_at(now + std::time::Duration::from_secs(60));
    assert!(auth.validate_identity(&live).await.unwrap());
    assert!(auth.record_activity(&live).await.unwrap());
    let expired = bearer.with_expires_at(now - std::time::Duration::from_secs(1));
    assert!(!auth.validate_identity(&expired).await.unwrap());
}

#[tokio::test]
async fn device_replacement_and_other_session_logout_preserve_the_selected_session() {
    let auth = super::sessions(
        Arc::new(MemoryAuthStore::new(16).unwrap()),
        StatefulAuthConfig::default(),
    );
    let options = |device: &str, policy| LoginOptions {
        device: device.into(),
        policy,
        ..LoginOptions::default()
    };
    let phone = auth
        .issue_token(
            AuthPrincipal::new("alice"),
            options("phone", LoginPolicy::Concurrent),
        )
        .await
        .unwrap();
    let desktop = auth
        .issue_token(
            AuthPrincipal::new("alice"),
            options("desktop", LoginPolicy::Concurrent),
        )
        .await
        .unwrap();
    let next = auth
        .issue_token(
            AuthPrincipal::new("alice"),
            options("phone", LoginPolicy::ReplaceDevice),
        )
        .await
        .unwrap();
    assert!(auth
        .authenticate_token(phone.token.expose_secret())
        .await
        .is_err());
    assert!(auth
        .authenticate_token(desktop.token.expose_secret())
        .await
        .is_ok());
    assert_eq!(
        auth.revoke("alice", RevokeScope::Except(next.session.id.clone()))
            .await
            .unwrap(),
        1
    );
    assert!(auth
        .authenticate_token(next.token.expose_secret())
        .await
        .is_ok());
    assert_eq!(
        auth.revoke("alice", RevokeScope::Device("phone".into()))
            .await
            .unwrap(),
        1
    );
    assert!(auth.sessions("alice").await.unwrap().is_empty());
}

#[tokio::test]
async fn credential_versions_fail_closed_and_are_not_logged() {
    let store = Arc::new(MemoryAuthStore::new(16).unwrap());
    let principal = AuthPrincipal::new("alice").with_security_stamp("0");
    let auth = super::sessions(store.clone(), StatefulAuthConfig::default());
    assert_eq!(
        auth.issue_token(principal.clone(), LoginOptions::default())
            .await
            .err(),
        Some(AuthError::Unavailable)
    );
    let version = Arc::new(super::AccountVersion::default());
    let auth = auth.with_validator(version.clone());
    let token = auth
        .issue_token(principal, LoginOptions::default())
        .await
        .unwrap();
    assert!(auth
        .authenticate_token(token.token.expose_secret())
        .await
        .is_ok());
    version.0.store(1, Ordering::SeqCst);
    assert_eq!(
        auth.authenticate_token(token.token.expose_secret())
            .await
            .err(),
        Some(AuthError::Unauthorized)
    );
    assert!(!format!(
        "{:?}",
        AuthPrincipal::new("alice").with_security_stamp("confidential-stamp")
    )
    .contains("confidential-stamp"));
}

#[tokio::test]
async fn token_options_are_bounded_and_concurrent_admission_obeys_capacity() {
    let auth = super::sessions(
        Arc::new(MemoryAuthStore::new(32).unwrap()),
        StatefulAuthConfig {
            max_sessions_per_subject: 1,
            ..StatefulAuthConfig::default()
        },
    );
    for options in [
        LoginOptions {
            lifetime_seconds: Some(0),
            ..LoginOptions::default()
        },
        LoginOptions {
            idle_seconds: Some(u64::MAX),
            ..LoginOptions::default()
        },
        LoginOptions {
            abilities: vec!["read".into(), "read".into()],
            ..LoginOptions::default()
        },
        LoginOptions {
            device: "x".repeat(129),
            ..LoginOptions::default()
        },
    ] {
        assert_eq!(
            auth.issue_token(AuthPrincipal::new("alice"), options)
                .await
                .err(),
            Some(AuthError::Invalid)
        );
    }
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..16 {
        let auth = auth.clone();
        tasks.spawn(async move {
            auth.issue_token(AuthPrincipal::new("alice"), LoginOptions::default())
                .await
        });
    }
    let mut granted = 0;
    while let Some(result) = tasks.join_next().await {
        match result.unwrap() {
            Ok(_) => granted += 1,
            Err(error) => assert_eq!(error, AuthError::Capacity),
        }
    }
    assert_eq!(granted, 1);
}

struct RevokeDuringCheck {
    store: Arc<dyn AuthStore>,
    revoke: std::sync::atomic::AtomicBool,
}

impl crate::AuthSessionValidator for RevokeDuringCheck {
    fn valid<'a>(&'a self, record: &'a crate::StoredAuthSession) -> crate::AuthFuture<'a, bool> {
        Box::pin(async move {
            if self.revoke.load(Ordering::SeqCst) {
                self.store
                    .revoke(
                        &record.principal.subject,
                        RevokeScope::All,
                        &super::audit(record.info.created_at),
                    )
                    .await?;
            }
            Ok(true)
        })
    }
}

#[tokio::test]
async fn revocation_during_account_validation_cannot_be_renewed() {
    let store = Arc::new(MemoryAuthStore::new(16).unwrap());
    let validator = Arc::new(RevokeDuringCheck {
        store: store.clone(),
        revoke: std::sync::atomic::AtomicBool::new(false),
    });
    let auth =
        super::sessions(store, StatefulAuthConfig::default()).with_validator(validator.clone());
    let token = auth
        .issue_token(AuthPrincipal::new("alice"), LoginOptions::default())
        .await
        .unwrap();
    validator.revoke.store(true, Ordering::SeqCst);
    assert_eq!(
        auth.authenticate_token(token.token.expose_secret())
            .await
            .err(),
        Some(AuthError::Unauthorized)
    );
}
