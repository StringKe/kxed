use super::{TestIdentityHarness, default_test_config, shared_clock_guard};
use crate::identity::compat::AuditActorStamp;
use crate::identity::error::IdentityError;
use crate::identity::model::{CredentialStatus, CredentialType, User};
use crate::identity::store::{MemoryIdentityStore, SharedIdentityStore};
use crate::identity::types::{IssueApiKeyRequest, IssueSessionOptions, IssuedApiKey};
use kxed_core::ExposeSecret;
use std::sync::Arc;
use std::time::Duration;

async fn issue_key(h: &TestIdentityHarness, user: &User) -> IssuedApiKey {
    h.service
        .issue_api_key(IssueApiKeyRequest {
            user_id: user.id,
            label: "sync-job".to_owned(),
            abilities: vec!["sync:read".to_owned()],
            tenant_id: None,
            ttl: Duration::from_secs(3600),
            allowed_cidrs: Vec::new(),
            rate_limit_per_min: None,
            on_behalf_of_allowed: false,
            actor: AuditActorStamp::system(),
        })
        .await
        .expect("issue api key")
}

async fn assert_emergency_revoke_covers_api_keys_of_that_realm(store: SharedIdentityStore) {
    Box::pin(assert_emergency_revoke_covers_api_keys_of_that_realm_inner(
        store,
    ))
    .await
}

async fn assert_emergency_revoke_covers_api_keys_of_that_realm_inner(store: SharedIdentityStore) {
    let h = TestIdentityHarness::with_store_and_config(store, default_test_config());
    let (member, _) = h
        .register_email("member", "ops@example.com", "Pass#202612", true)
        .await
        .expect("register member");
    let (admin, _) = h
        .register_email("admin", "ops@example.com", "Pass#202612", true)
        .await
        .expect("register admin");
    let member_key = issue_key(&h, &member).await;
    let admin_key = issue_key(&h, &admin).await;
    h.service
        .verify_api_key(member_key.raw_token.expose_secret(), None)
        .await
        .expect("member key works before the emergency");

    let affected = h
        .service
        .emergency_revoke_realm("member", "incident_response", &AuditActorStamp::system())
        .await
        .expect("emergency revoke member realm");
    assert_eq!(affected, 1, "the return value counts users, not keys");

    let rejected = h
        .service
        .verify_api_key(member_key.raw_token.expose_secret(), None)
        .await;
    assert!(matches!(rejected, Err(IdentityError::Unauthenticated(_))));
    let row = h
        .store
        .find_credential_by_id(member_key.credential.id)
        .await
        .unwrap()
        .expect("revoked key stays on record");
    assert_eq!(row.status, CredentialStatus::Revoked);
    assert!(row.revoked_at.is_some());
    assert!(row.lookup_hash.is_none());

    let survivor = h
        .service
        .verify_api_key(admin_key.raw_token.expose_secret(), None)
        .await
        .expect("admin realm key must keep working");
    assert_eq!(survivor.user.id, admin.id);

    let passwords = h
        .store
        .list_credentials_by_user(
            member.id,
            Some(CredentialType::Password),
            Some(CredentialStatus::Active),
        )
        .await
        .unwrap();
    assert_eq!(passwords.len(), 1, "only api keys are revoked");
    h.login_email(
        "member",
        "ops@example.com",
        "Pass#202612",
        IssueSessionOptions::default(),
    )
    .await
    .expect("member can sign in again");
}

#[tokio::test]
async fn memory_emergency_revoke_covers_api_keys_of_that_realm() {
    let _guard = shared_clock_guard().await;
    assert_emergency_revoke_covers_api_keys_of_that_realm(Arc::new(MemoryIdentityStore::new()))
        .await;
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn sqlite_emergency_revoke_covers_api_keys_of_that_realm() {
    let _guard = shared_clock_guard().await;
    let store = super::sql_and_tidb::new_sqlite_store().await;
    assert_emergency_revoke_covers_api_keys_of_that_realm(store).await;
}
