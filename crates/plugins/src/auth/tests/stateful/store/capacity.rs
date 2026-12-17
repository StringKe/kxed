use super::super::{audit, user};
use crate::auth::{
    AuthError, AuthKind, AuthPrincipal, AuthSessionInfo, AuthStore, LoginPolicy, MemoryAuthStore,
    RevokeScope, StoredAuthSession,
};

pub(in crate::auth::tests::stateful) fn record(
    id: char,
    subject: &str,
    now: i64,
    lifetime: i64,
) -> StoredAuthSession {
    StoredAuthSession {
        info: AuthSessionInfo {
            id: id.to_string().repeat(32),
            guard: user(),
            subject: subject.into(),
            tenant: None,
            kind: AuthKind::Token,
            device: String::new(),
            abilities: Vec::new(),
            created_at: now,
            created_at_ms: 0,
            expires_at: now + lifetime,
            last_seen_at: now,
            idle_secs: 0,
            remember: false,
            impersonator: None,
            ip: None,
            user_agent: None,
            amr: Vec::new(),
        },
        principal: AuthPrincipal::new(subject),
        token_hash: None,
        cookie_id: None,
    }
}

/// 容量仅统计有效记录：其他主体的过期记录不占用名额，撤销、替换与清理后名额立即释放。
#[tokio::test]
async fn memory_store_capacity_counts_only_active_records() {
    use LoginPolicy::{Concurrent, ReplaceAll};
    let store = MemoryAuthStore::new(2).unwrap();
    let (now, later) = (1_000, 1_010);
    let issue = |record, policy, at| {
        let store = &store;
        async move { store.issue(record, policy, 64, &audit(at)).await }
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
    let audit = audit(later);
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
