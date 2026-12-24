use crate::auth::{AuthPrincipal, AuthStore, LoginOptions, SqlAuthStore, StatefulAuthConfig};
use kxed_core::testing::{EVENT_LIMIT, STORAGE_SETTLE};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement};
use std::{sync::Arc, time::Duration};

pub(super) async fn concurrent_writers(one: Arc<SqlAuthStore>, two: Arc<SqlAuthStore>) {
    // 写入在同一个库上排队，慢盘上会超过默认的 5 秒；这里核对锁冲突，不核对超时。
    let config = StatefulAuthConfig {
        operation_timeout: EVENT_LIMIT,
        ..StatefulAuthConfig::default()
    };
    let first = super::sessions(one, config);
    let second = super::sessions(two, config);
    let short = LoginOptions {
        lifetime_secs: Some(1),
        ..LoginOptions::default()
    };
    for index in 0..8 {
        for _ in 0..2 {
            first
                .issue_token(AuthPrincipal::new(format!("pruned-{index}")), short.clone())
                .await
                .unwrap();
        }
    }
    let settled = tokio::time::Instant::now() + STORAGE_SETTLE;
    loop {
        let mut live = 0;
        for index in 0..8 {
            live += first
                .sessions(&format!("pruned-{index}"))
                .await
                .unwrap()
                .len();
        }
        if live == 0 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < settled,
            "short sessions did not expire"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // 新账户登录、替换过期记录的登录与后台清理同时写同一张表，任何一方都不能因锁冲突失败。
    let mut tasks = tokio::task::JoinSet::new();
    for index in 0..32 {
        let auth = if index % 2 == 0 {
            first.clone()
        } else {
            second.clone()
        };
        let subject = if index < 16 {
            format!("parallel-{index}")
        } else {
            format!("pruned-{}", index % 8)
        };
        tasks.spawn(async move {
            auth.issue_token(AuthPrincipal::new(subject), LoginOptions::default())
                .await
                .map(drop)
        });
    }
    let pruner = second.clone();
    tasks.spawn(async move { pruner.prune(10_000).await.map(drop) });
    while let Some(result) = tasks.join_next().await {
        result.unwrap().unwrap();
    }
    for index in 0..8 {
        assert_eq!(
            first
                .sessions(&format!("pruned-{index}"))
                .await
                .unwrap()
                .len(),
            2
        );
    }
}

pub(super) async fn same_second_activity(
    database: &DatabaseConnection,
    store: Arc<SqlAuthStore>,
    namespace: &str,
) {
    let auth = super::sessions(store.clone(), StatefulAuthConfig::default());
    let token = auth
        .issue_token(AuthPrincipal::new("touch-user"), LoginOptions::default())
        .await
        .unwrap();
    let (id, now) = (&token.session.id, token.session.created_at);
    // PostgreSQL 每次 UPDATE 都写新元组并改变 xmin，值不变的改写也可见。
    let version = move || async move {
        if database.get_database_backend() != DbBackend::Postgres {
            return None;
        }
        let statement = Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT xmin::text AS version FROM kxed_auth_records WHERE namespace = $1 AND id = $2",
            [namespace.into(), id.as_str().into()],
        );
        let row = database.query_one_raw(statement).await.unwrap().unwrap();
        Some(row.try_get::<String>("", "version").unwrap())
    };
    let touched = store.load(id, now + 1, true).await.unwrap().unwrap();
    assert_eq!(touched.info.last_seen_at, now + 1);
    let before = version().await;
    let repeated = store.load(id, now + 1, true).await.unwrap().unwrap();
    assert_eq!(repeated.info.last_seen_at, now + 1);
    assert_eq!(version().await, before);
    store.load(id, now + 2, true).await.unwrap().unwrap();
    assert_eq!(
        store
            .load(id, now + 2, false)
            .await
            .unwrap()
            .unwrap()
            .info
            .last_seen_at,
        now + 2
    );
    if before.is_some() {
        assert_ne!(version().await, before);
    }
}
