//! 并发窗口：同时提交的 PIN 不能一起绕过限次，紧急吊销期间签发的 API key 不能留下。

use super::faulty_store::FaultyStore;
use crate::identity::compat::AuditActorStamp;
use crate::identity::config::IdentityConfig;
use crate::identity::error::IdentityError;
use crate::identity::hooks::RiskCtx;
use crate::identity::model::{CredentialStatus, CredentialType, IdentityType, UserKind};
use crate::identity::service::{IdentityHandle, IdentityService};
use crate::identity::tests::{SerialClock, shared_clock_guard, test_keyring};
use crate::identity::types::{IssueApiKeyRequest, RegisterRequest};
use kxed_core::SecretString;
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinSet;

async fn setup(store: FaultyStore) -> (IdentityHandle, i64) {
    let mut config = IdentityConfig::default();
    config.policy.credentials.withdrawal_pin.enabled = true;
    config.policy.credentials.withdrawal_pin.max_failures = 3;
    let keyring = test_keyring(&[7u8; 32]);
    let service = IdentityService::new(Arc::new(store), config, keyring).unwrap();
    let (user, _) = service
        .register(RegisterRequest {
            realm_id: "default".to_owned(),
            kind: UserKind::Member,
            identity_type: IdentityType::Username,
            identifier: "race_owner".to_owned(),
            scope_override: None,
            password: None,
            display_name: None,
            preferred_locale: None,
            timezone: None,
            verified: true,
            verified_source: None,
            is_must_rotate_password: false,
            risk: RiskCtx::default(),
            actor: AuditActorStamp::system(),
        })
        .await
        .unwrap();
    (IdentityHandle::new(service), user.id)
}

fn pin(text: &str) -> SecretString {
    SecretString::from(text.to_owned())
}

#[tokio::test]
async fn simultaneous_pin_guesses_cannot_pass_the_limit_together() {
    let clock = SerialClock::lock().await;
    let (handle, user_id) = setup(FaultyStore::new(Arc::default())).await;
    handle
        .set_withdrawal_pin(user_id, &pin("654321"), &AuditActorStamp::system())
        .await
        .unwrap();
    let mut guesses = JoinSet::new();
    for _ in 0..12 {
        let handle = handle.clone();
        guesses.spawn(async move { handle.verify_withdrawal_pin(user_id, &pin("000000")).await });
    }
    let results = guesses.join_all().await;
    let checked = results.iter().filter(|r| matches!(r, Ok(false))).count();
    let limited = results
        .iter()
        .filter(|r| matches!(r, Err(IdentityError::RateLimited { .. })))
        .count();
    assert_eq!((checked, limited), (3, 9), "{results:?}");

    clock.advance(Duration::from_secs(3));
    let owner = handle.verify_withdrawal_pin(user_id, &pin("654321")).await;
    assert!(owner.unwrap());
}

#[tokio::test]
async fn a_key_issued_during_an_emergency_revoke_is_refused() {
    let _clock = shared_clock_guard().await;
    let store = FaultyStore::new(Arc::default()).revoking_realm_before_next_key();
    let (handle, user_id) = setup(store).await;
    let issue = async || {
        handle
            .issue_api_key(IssueApiKeyRequest {
                user_id,
                label: "ci".to_owned(),
                abilities: vec!["orders.read".to_owned()],
                tenant_id: None,
                ttl: Duration::from_secs(3600),
                allowed_cidrs: Vec::new(),
                rate_limit_per_min: None,
                on_behalf_of_allowed: false,
                actor: AuditActorStamp::system(),
            })
            .await
    };
    assert!(matches!(issue().await, Err(IdentityError::Conflict(_))));
    let active = handle
        .store()
        .list_credentials_by_user(
            user_id,
            Some(CredentialType::ApiKey),
            Some(CredentialStatus::Active),
        )
        .await
        .unwrap();
    assert!(active.is_empty(), "{active:?}");
    assert!(issue().await.is_ok(), "issuing works again afterwards");
}
