//! PostgreSQL、MySQL 与 TiDB 上的签发、撤销、过期、容量与 Cookie 轮换：两条独立连接代表两个进程，一方写入结果须立即对另一方可见（与 `sql.rs` 共用 `KXED_TEST_AUTH_DATABASE_URL` 轮次）。

use super::sql_shared::{cleanup, connect, namespace};
use crate::auth::{
    AuthError, AuthPrincipal, AuthSessions, LoginOptions, LoginPolicy, SqlAuthStore,
    StatefulAuthConfig,
};
use kxed_core::ExposeSecret;
use kxed_core::testing::STORAGE_SETTLE;
use sea_orm::DatabaseConnection;
use std::sync::Arc;
use std::time::Duration;

async fn sessions(
    database: &DatabaseConnection,
    namespace: &str,
    config: StatefulAuthConfig,
) -> AuthSessions {
    let store = SqlAuthStore::new(database.clone(), namespace)
        .await
        .unwrap();
    super::sessions(Arc::new(store), config)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires KXED_TEST_AUTH_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn shared_database_tokens_are_issued_revoked_and_expired_across_connections() {
    let (one, two) = (connect().await, connect().await);
    let namespace = namespace("tokens");
    let config = StatefulAuthConfig {
        revoked_retention: Duration::ZERO,
        ..StatefulAuthConfig::default()
    };
    let first = sessions(&one, &namespace, config).await;
    let second = sessions(&two, &namespace, config).await;

    let options = LoginOptions {
        device: "laptop".to_owned(),
        abilities: vec!["report.view".to_owned()],
        ..LoginOptions::default()
    };
    let principal = AuthPrincipal::new("alice").with_tenant("acme");
    let issued = first.issue_token(principal, options).await.unwrap();
    let token = issued.token.expose_secret();
    let identity = second.authenticate_token(token).await.unwrap();
    assert_eq!(
        (identity.subject(), identity.tenant()),
        ("alice", Some("acme"))
    );
    let listed = second.sessions("alice").await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (listed[0].device.as_str(), listed[0].abilities.as_slice()),
        ("laptop", ["report.view".to_owned()].as_slice())
    );
    assert_eq!(listed[0].expires_at - listed[0].created_at, 604_800);

    assert!(second.revoke_current(&identity).await.unwrap());
    assert_eq!(
        first.authenticate_token(token).await.err(),
        Some(AuthError::Unauthorized)
    );
    assert!(first.sessions("alice").await.unwrap().is_empty());

    // 有效期按整秒计，2 秒让签发后的首次认证至少还有 1 秒余量；到期由轮询观察，不按本机 sleep 估计。
    let short = LoginOptions {
        lifetime_secs: Some(2),
        ..LoginOptions::default()
    };
    let expiring = first
        .issue_token(AuthPrincipal::new("bob"), short)
        .await
        .unwrap();
    let expiring = expiring.token.expose_secret();
    assert!(second.authenticate_token(expiring).await.is_ok());
    tokio::time::timeout(STORAGE_SETTLE, async {
        while second.authenticate_token(expiring).await.err() != Some(AuthError::Unauthorized) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the short token did not expire");
    assert!(second.sessions("bob").await.unwrap().is_empty());
    // 撤销的记录在保留期 0 下已直接删除，过期的记录留到清理；清理只作用于本 namespace。
    assert_eq!(first.prune(10_000).await.unwrap(), 1);
    assert_eq!(second.prune(10_000).await.unwrap(), 0);

    cleanup(&one, &namespace).await;
    one.close().await.unwrap();
    two.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires KXED_TEST_AUTH_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn shared_database_subject_capacity_and_replacement_hold_across_connections() {
    let (one, two) = (connect().await, connect().await);
    let namespace = namespace("capacity");
    let config = StatefulAuthConfig {
        max_sessions_per_subject: 4,
        ..StatefulAuthConfig::default()
    };
    let first = sessions(&one, &namespace, config).await;
    let second = sessions(&two, &namespace, config).await;

    let mut tasks = tokio::task::JoinSet::new();
    for index in 0..16 {
        let auth = if index % 2 == 0 {
            first.clone()
        } else {
            second.clone()
        };
        let device = format!("device-{}", index % 2);
        tasks.spawn(async move {
            let options = LoginOptions {
                device,
                ..LoginOptions::default()
            };
            auth.issue_token(AuthPrincipal::new("alice"), options).await
        });
    }
    let mut granted = 0;
    while let Some(result) = tasks.join_next().await {
        match result.unwrap() {
            Ok(_) => granted += 1,
            Err(error) => assert_eq!(error, AuthError::Capacity),
        }
    }
    assert_eq!(granted, 4);
    assert_eq!(first.sessions("alice").await.unwrap().len(), 4);

    let before = second.sessions("alice").await.unwrap();
    let device = before[0].device.clone();
    let same_device = before
        .iter()
        .filter(|session| session.device == device)
        .count();
    let replace_device = LoginOptions {
        device: device.clone(),
        policy: LoginPolicy::ReplaceDevice,
        ..LoginOptions::default()
    };
    let replaced = first
        .issue_token(AuthPrincipal::new("alice"), replace_device)
        .await
        .unwrap();
    let remaining = second.sessions("alice").await.unwrap();
    assert_eq!(remaining.len(), 4 - same_device + 1, "{remaining:?}");
    assert_eq!(
        remaining
            .iter()
            .filter(|session| session.device == device)
            .count(),
        1
    );
    assert!(
        remaining
            .iter()
            .any(|session| session.id == replaced.session.id)
    );

    let replace_all = LoginOptions {
        policy: LoginPolicy::ReplaceAll,
        ..LoginOptions::default()
    };
    let only = second
        .issue_token(AuthPrincipal::new("alice"), replace_all)
        .await
        .unwrap();
    let remaining = first.sessions("alice").await.unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, only.session.id);

    cleanup(&one, &namespace).await;
    one.close().await.unwrap();
    two.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires KXED_TEST_AUTH_DATABASE_URL for PostgreSQL, MySQL or TiDB"]
async fn independent_accounts_keep_their_sessions_across_parallel_login_policies() {
    let (one, two) = (connect().await, connect().await);
    let namespace = namespace("parallel");
    let config = StatefulAuthConfig::default();
    let first = sessions(&one, &namespace, config).await;
    let second = sessions(&two, &namespace, config).await;
    let mut expected = vec![Vec::<String>::new(); 16];
    for (step, (policy, device)) in [
        (LoginPolicy::Concurrent, "a"),
        (LoginPolicy::Concurrent, "b"),
        (LoginPolicy::ReplaceDevice, "a"),
        (LoginPolicy::evict_oldest_at(1), "c"),
        (LoginPolicy::ReplaceAll, "b"),
    ]
    .into_iter()
    .enumerate()
    {
        let ready = Arc::new(tokio::sync::Barrier::new(expected.len()));
        let mut writers = tokio::task::JoinSet::new();
        for index in 0..expected.len() {
            let ready = ready.clone();
            let sessions = if (step + index) % 2 == 0 {
                first.clone()
            } else {
                second.clone()
            };
            writers.spawn(async move {
                let options = LoginOptions {
                    policy,
                    device: device.to_owned(),
                    ..LoginOptions::default()
                };
                ready.wait().await;
                let issued = sessions
                    .issue_token(AuthPrincipal::new(format!("actor-{index}")), options)
                    .await
                    .unwrap();
                (index, issued.session.id)
            });
        }
        while let Some(result) = writers.join_next().await {
            let (index, id) = result.unwrap();
            let ids = &mut expected[index];
            match policy {
                LoginPolicy::Concurrent => ids.push(id),
                LoginPolicy::ReplaceDevice => ids[0] = id,
                LoginPolicy::ReplaceAll | LoginPolicy::EvictOldest { .. } => *ids = vec![id],
            }
        }
        for (index, ids) in expected.iter().enumerate() {
            let reader = if (step + index) % 2 == 0 {
                &second
            } else {
                &first
            };
            let live = reader.sessions(&format!("actor-{index}")).await.unwrap();
            assert_eq!(live.len(), ids.len());
            assert!(ids.iter().all(|id| live.iter().any(|s| s.id == *id)));
        }
    }
    cleanup(&one, &namespace).await;
    one.close().await.unwrap();
    two.close().await.unwrap();
}
