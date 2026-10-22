use crate::{
    AuthError, AuthKind, AuthPrincipal, AuthSessionInfo, AuthStore, LoginOptions, LoginPolicy,
    MemoryAuthStore, RevokeScope, StatefulAuthConfig, StoredAuthSession,
};
use std::sync::Arc;

pub(super) async fn contract(first: impl AuthStore + Clone, second: impl AuthStore) {
    first.health().await.unwrap();
    second.health().await.unwrap();
    let auth = super::sessions(first.clone(), StatefulAuthConfig::default());
    let token = auth
        .issue_token(
            AuthPrincipal::new("idle-user"),
            LoginOptions {
                lifetime_secs: Some(10),
                idle_secs: Some(4),
                ..LoginOptions::default()
            },
        )
        .await
        .unwrap();
    let id = &token.session.id;
    let now = token.session.created_at;
    assert!(second.load(id, now + 3, true).await.unwrap().is_some());
    assert!(first.load(id, now + 6, false).await.unwrap().is_some());
    assert!(first.load(id, now + 7, true).await.unwrap().is_none());
    assert_eq!(second.prune(now + 7, 1).await.unwrap(), 1);
    assert!(first.load(id, now + 7, true).await.unwrap().is_none());

    let token = auth
        .issue_token(
            AuthPrincipal::new("expires-user"),
            LoginOptions {
                lifetime_secs: Some(2),
                ..LoginOptions::default()
            },
        )
        .await
        .unwrap();
    let expired = first
        .load(&token.session.id, token.session.created_at, false)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        first
            .issue(
                expired,
                LoginPolicy::Concurrent,
                64,
                &super::audit(token.session.created_at + 2)
            )
            .await,
        Err(AuthError::Invalid)
    );
    assert!(second
        .load(&token.session.id, token.session.created_at + 2, true)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        second
            .prune(token.session.created_at + 2, 10)
            .await
            .unwrap(),
        1
    );

    let token = auth
        .issue_token(AuthPrincipal::new("revoked-user"), LoginOptions::default())
        .await
        .unwrap();
    assert_eq!(
        second
            .revoke(
                "revoked-user",
                RevokeScope::All,
                &super::audit(token.session.created_at)
            )
            .await
            .unwrap(),
        1
    );
    assert!(first
        .load(&token.session.id, token.session.created_at, true)
        .await
        .unwrap()
        .is_none());

    let token = auth
        .issue_token(AuthPrincipal::new("swap-user"), LoginOptions::default())
        .await
        .unwrap();
    let now = token.session.created_at;
    let mut replacement = first
        .load(&token.session.id, now, false)
        .await
        .unwrap()
        .unwrap();
    replacement.info.id = "a".repeat(32);
    replacement.principal.tenant = Some("tenant-b".into());
    replacement.info.tenant = replacement.principal.tenant.clone();
    assert!(second
        .replace(&token.session.id, replacement.clone(), &super::audit(now))
        .await
        .unwrap());
    assert!(first
        .load(&token.session.id, now, false)
        .await
        .unwrap()
        .is_none());
    let stored = first
        .load(&replacement.info.id, now, false)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.info.tenant.as_deref(), Some("tenant-b"));
    let mut late = replacement.clone();
    late.info.id = "b".repeat(32);
    assert!(!first
        .replace(&token.session.id, late.clone(), &super::audit(now))
        .await
        .unwrap());
    assert!(second
        .load(&late.info.id, now, false)
        .await
        .unwrap()
        .is_none());
    late.principal.subject = "other-user".into();
    late.info.subject = "other-user".into();
    assert!(!first
        .replace(&replacement.info.id, late, &super::audit(now))
        .await
        .unwrap());
    assert_eq!(
        second
            .revoke("swap-user", RevokeScope::All, &super::audit(now))
            .await
            .unwrap(),
        1
    );

    let mut devices = Vec::new();
    for device in ["phone", "phone "] {
        devices.push(
            auth.issue_token(
                AuthPrincipal::new("device-user"),
                LoginOptions {
                    device: device.into(),
                    ..LoginOptions::default()
                },
            )
            .await
            .unwrap(),
        );
    }
    let replacement = auth
        .issue_token(
            AuthPrincipal::new("device-user"),
            LoginOptions {
                device: "phone".into(),
                policy: LoginPolicy::ReplaceDevice,
                ..LoginOptions::default()
            },
        )
        .await
        .unwrap();
    let now = replacement.session.created_at;
    assert!(second
        .load(&devices[0].session.id, now, false)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        second
            .revoke(
                "device-user",
                RevokeScope::Device("phone".into()),
                &super::audit(now)
            )
            .await
            .unwrap(),
        1
    );
    assert!(first
        .load(&replacement.session.id, now, true)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        second
            .load(&devices[1].session.id, now, false)
            .await
            .unwrap()
            .unwrap()
            .info
            .device,
        "phone "
    );
    auth.revoke("device-user", RevokeScope::All).await.unwrap();

    let config = StatefulAuthConfig {
        max_sessions_per_subject: 1,
        ..StatefulAuthConfig::default()
    };
    let one = super::sessions(first, config);
    let two = super::sessions(second, config);
    let mut tasks = tokio::task::JoinSet::new();
    for index in 0..16 {
        let auth = if index % 2 == 0 {
            one.clone()
        } else {
            two.clone()
        };
        tasks.spawn(async move {
            auth.issue_token(
                AuthPrincipal::new("concurrent-user"),
                LoginOptions::default(),
            )
            .await
        });
    }
    let mut issued = 0;
    while let Some(result) = tasks.join_next().await {
        match result.unwrap() {
            Ok(_) => issued += 1,
            Err(error) => assert_eq!(error, AuthError::Capacity),
        }
    }
    assert_eq!(issued, 1);
    let replacement = two
        .issue_token(
            AuthPrincipal::new("concurrent-user"),
            LoginOptions {
                policy: LoginPolicy::ReplaceAll,
                ..LoginOptions::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        one.sessions("concurrent-user").await.unwrap(),
        vec![replacement.session]
    );
    one.revoke("concurrent-user", RevokeScope::All)
        .await
        .unwrap();
}

#[tokio::test]
async fn memory_store_expiry_revocation_and_admission_contract() {
    let store = Arc::new(MemoryAuthStore::new(64).unwrap());
    contract(store.clone(), store).await;
}

pub(super) fn record(id: char, subject: &str, now: i64, lifetime: i64) -> StoredAuthSession {
    StoredAuthSession {
        info: AuthSessionInfo {
            id: id.to_string().repeat(32),
            guard: super::user(),
            subject: subject.into(),
            tenant: None,
            kind: AuthKind::Token,
            device: String::new(),
            abilities: Vec::new(),
            created_at: now,
            expires_at: now + lifetime,
            last_seen_at: now,
            idle_secs: 0,
            remember: false,
            impersonator: None,
            ip: None,
            user_agent: None,
        },
        principal: AuthPrincipal::new(subject),
        token_hash: None,
        cookie_id: None,
    }
}

/// 容量只计有效记录：其他 subject 的过期记录不占位，撤销、替换与清理后名额随即释放。
#[tokio::test]
async fn memory_store_capacity_counts_only_active_records() {
    use LoginPolicy::{Concurrent, ReplaceAll};
    let store = MemoryAuthStore::new(2).unwrap();
    let (now, later) = (1_000, 1_010);
    let issue = |record, policy, at| {
        let store = &store;
        async move { store.issue(record, policy, 64, &super::audit(at)).await }
    };
    issue(record('a', "a", now, 5), Concurrent, now)
        .await
        .unwrap();
    issue(record('b', "b", now, 100), Concurrent, now)
        .await
        .unwrap();
    let full = issue(record('c', "c", now, 100), Concurrent, now).await;
    assert_eq!(full, Err(AuthError::Capacity));

    issue(record('c', "c", later, 100), Concurrent, later)
        .await
        .unwrap();
    let full = issue(record('d', "d", later, 100), Concurrent, later).await;
    assert_eq!(full, Err(AuthError::Capacity));
    let audit = super::audit(later);
    assert_eq!(
        store.revoke("b", RevokeScope::All, &audit).await.unwrap(),
        1
    );
    issue(record('d', "d", later, 100), Concurrent, later)
        .await
        .unwrap();

    issue(record('e', "c", later, 100), ReplaceAll, later)
        .await
        .unwrap();
    let ids = |subject: &'static str| {
        let store = &store;
        async move {
            let listed = store.list(subject, later).await.unwrap();
            listed.into_iter().map(|r| r.info.id).collect::<Vec<_>>()
        }
    };
    assert_eq!(ids("c").await, ["e".repeat(32)]);
    let current = "e".repeat(32);
    let swapped = store.replace(&current, record('f', "c", later, 100), &audit);
    assert!(swapped.await.unwrap());
    assert_eq!(ids("c").await, ["f".repeat(32)]);
    assert!(ids("b").await.is_empty());

    assert_eq!(store.prune(later + 100, 10).await.unwrap(), 2);
    assert!(store.list("c", later + 100).await.unwrap().is_empty());
    issue(record('g', "g", later + 100, 100), Concurrent, later + 100)
        .await
        .unwrap();
    issue(record('h', "h", later + 100, 100), Concurrent, later + 100)
        .await
        .unwrap();
}
