use super::support::admission;
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::ExposeSecret;
use kxed_task::storage::{SqlTaskStore, SqlTaskStoreConfig, TaskStore, TaskStoreError};
use sea_orm::{ConnectionTrait, DbBackend, IsolationLevel, TransactionTrait};
use std::time::Duration;

#[tokio::test]
async fn sqlite_writer_can_admit_while_another_connection_keeps_a_read_snapshot() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("tasks.sqlite").display()
    );
    let store = SqlTaskStore::connect(&SqlTaskStoreConfig {
        url: url.clone().into(),
        ..Default::default()
    })
    .await
    .unwrap();
    let reader = sea_orm::Database::connect(url).await.unwrap();
    let transaction = reader.begin().await.unwrap();
    transaction
        .query_one_raw(sea_orm::Statement::from_string(
            sea_orm::DbBackend::Sqlite,
            "SELECT COUNT(*) FROM kxed_task_records",
        ))
        .await
        .unwrap();
    let task = admission();
    let admitted = tokio::time::timeout(EVENT_LIMIT, store.admit(task.clone())).await;
    transaction.rollback().await.unwrap();
    assert_eq!(
        admitted
            .expect("reader blocked persistent admission")
            .unwrap(),
        task.id
    );
    store.close().await.unwrap();
    reader.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_startup_initializes_one_schema_and_reconnects_to_accepted_work() {
    let directory = tempfile::tempdir().unwrap();
    let url = std::env::var("KXED_TEST_TASK_DATABASE_URL").unwrap_or_else(|_| {
        format!(
            "sqlite://{}?mode=rwc",
            directory.path().join("tasks.sqlite").display()
        )
    });
    let config = SqlTaskStoreConfig {
        url: url.into(),
        namespace: uuid::Uuid::new_v4().to_string(),
        max_connections: 1,
        ..Default::default()
    };
    let mut attempts = tokio::task::JoinSet::new();
    for _ in 0..6 {
        let config = config.clone();
        attempts.spawn(async move { SqlTaskStore::connect(&config).await.unwrap() });
    }
    let mut stores = Vec::new();
    while let Some(store) = attempts.join_next().await {
        stores.push(store.unwrap());
    }
    let task = admission();
    let id = stores[0].admit(task.clone()).await.unwrap();
    for store in &stores {
        store.health().await.unwrap();
        assert_eq!(
            store.get(id).await.unwrap().unwrap().admission.input,
            task.input
        );
    }
    for store in &stores {
        store.close().await.unwrap();
        assert_eq!(store.health().await, Err(TaskStoreError::Unavailable));
    }
    let reopened = SqlTaskStore::connect(&config).await.unwrap();
    assert_eq!(
        reopened.get(id).await.unwrap().unwrap().admission.input,
        task.input
    );
    reopened.close().await.unwrap();
}

/// 自建连接池只在建立连接时设置锁等待上限，事务不再逐次设置；上限失效时这里会等满 MySQL 默认的 50 秒。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (MySQL)"]
async fn mysql_connections_from_connect_keep_the_lock_wait_limit_without_per_transaction_setup() {
    let url = std::env::var("KXED_TEST_TASK_DATABASE_URL")
        .expect("KXED_TEST_TASK_DATABASE_URL must name the MySQL test database");
    assert!(
        url.starts_with("mysql:"),
        "only MySQL protocol connections carry the lock wait limit checked here; services rounds leaves this case out of the pg round"
    );
    let _slot = super::support::DATABASE_SLOTS.acquire().await.unwrap();
    let namespace = uuid::Uuid::new_v4().to_string();
    let store = SqlTaskStore::connect(&SqlTaskStoreConfig {
        url: url.clone().into(),
        namespace: namespace.clone(),
        max_connections: 1,
        ..Default::default()
    })
    .await
    .unwrap();
    let task = admission();
    let id = store.admit(task).await.unwrap();
    let holder = sea_orm::Database::connect(url).await.unwrap();
    let transaction = holder
        .begin_with_config(Some(IsolationLevel::ReadCommitted), None)
        .await
        .unwrap();
    // 共享测试库上缺 namespace 的主键前缀会整表加锁扫描，阻塞并拖慢其他用例的行锁。
    transaction
        .execute_unprepared(&format!(
            "SELECT id FROM kxed_task_records WHERE namespace = '{namespace}' AND id = '{id}' FOR UPDATE"
        ))
        .await
        .unwrap();
    for _ in 0..2 {
        // 会话锁等待上限 5s 与 MySQL 默认 innodb_lock_wait_timeout 50s 之间取几何中点。
        let cancelled = tokio::time::timeout(
            kxed_core::testing::geometric_midpoint(Duration::from_secs(5), Duration::from_secs(50)),
            store.cancel(
                id,
                "cancelled".into(),
                Duration::from_secs(60),
                kxed_core::audit::Actor::system(),
            ),
        )
        .await
        .expect("lock wait outlived the session limit");
        assert_eq!(cancelled, Err(TaskStoreError::Unavailable));
    }
    transaction.rollback().await.unwrap();
    store.health().await.unwrap();
    store.close().await.unwrap();
    holder.close().await.unwrap();
}

#[tokio::test]
async fn invalid_connection_configuration_and_connection_errors_are_redacted() {
    for config in [
        SqlTaskStoreConfig {
            url: "unsupported://sentinel-password@localhost/tasks"
                .to_owned()
                .into(),
            ..Default::default()
        },
        SqlTaskStoreConfig {
            namespace: "sentinel-password/invalid".to_owned(),
            ..Default::default()
        },
        SqlTaskStoreConfig {
            max_connections: 0,
            ..Default::default()
        },
        SqlTaskStoreConfig {
            startup_timeout: Duration::ZERO,
            ..Default::default()
        },
        SqlTaskStoreConfig {
            connect_timeout: Duration::from_secs(301),
            ..Default::default()
        },
    ] {
        let error = SqlTaskStore::connect(&config)
            .await
            .err()
            .expect("invalid configuration accepted");
        assert!(!error.to_string().contains("sentinel-password"));
    }
    let directory = tempfile::tempdir().unwrap();
    let config = SqlTaskStoreConfig {
        url: format!(
            "sqlite://{}/missing/sentinel-password.sqlite?mode=rw",
            directory.path().display()
        )
        .into(),
        ..Default::default()
    };
    let error = SqlTaskStore::connect(&config)
        .await
        .err()
        .expect("unavailable database accepted");
    assert_eq!(error, TaskStoreError::Unavailable);
    assert!(!error.to_string().contains(config.url.expose_secret()));
}

#[tokio::test]
async fn starting_another_instance_does_not_lock_the_running_task_schema() {
    let fixture = super::support::DatabaseFixture::new().await;
    // 共享测试库上，MySQL REPEATABLE READ 的范围扫描会锁住相邻 namespace 的行与间隙，
    // 阻塞其他测试的接纳与 SKIP LOCKED 领取；READ COMMITTED 下仍持有表级锁。
    let isolation = (fixture.database.get_database_backend() == DbBackend::MySql)
        .then_some(IsolationLevel::ReadCommitted);
    let transaction = fixture
        .database
        .begin_with_config(isolation, None)
        .await
        .unwrap();
    for table in ["kxed_cron_schedules", "kxed_task_records"] {
        transaction
            .execute_unprepared(&format!(
                "UPDATE {table} SET state = state WHERE namespace = '{}' AND state = -1",
                fixture.namespace
            ))
            .await
            .unwrap();
    }
    let result = tokio::time::timeout(
        EVENT_LIMIT,
        SqlTaskStore::migrate(&fixture.database, kxed_core::audit::ActorIdKind::BigInt),
    )
    .await;
    transaction.rollback().await.unwrap();
    result
        .expect("startup waited for locks held by running tasks")
        .unwrap();
    fixture.store.health().await.unwrap();
}
