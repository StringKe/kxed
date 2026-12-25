use super::*;
use crate::task::TaskId;
use crate::task::storage::{TaskLease, TaskStore};
use sea_orm::{ConnectionTrait, DbBackend, Statement};

#[test]
fn control_reads_always_leave_a_connection_for_lease_writes() {
    assert_eq!(control_reads(4), 2);
    assert_eq!(control_reads(2), 1);
    assert_eq!(control_reads(1), 1);
    assert!((2..64).all(|max| control_reads(max) < max as usize));
}

#[test]
fn the_default_file_is_recognised_by_its_path_not_its_spelling() {
    let config = |url: &str| SqlTaskStoreConfig {
        url: url.to_owned().into(),
        ..SqlTaskStoreConfig::default()
    };
    let absolute = std::env::current_dir().unwrap().join(DEFAULT_FILE);
    let absolute = format!("sqlite://{}?mode=rwc", absolute.display());
    for url in [
        "sqlite://kxed-tasks.sqlite?mode=rwc",
        "sqlite://kxed-tasks.sqlite",
        "sqlite://./kxed-tasks.sqlite?mode=rwc",
        "sqlite:kxed-tasks.sqlite",
        absolute.as_str(),
        "sqlite::memory:",
        "sqlite://tasks?mode=memory",
    ] {
        assert!(config(url).is_default_or_memory(), "{url}");
    }
    for url in [
        "sqlite://data/kxed-tasks.sqlite?mode=rwc",
        "sqlite://app.sqlite?mode=rwc",
        "postgres://localhost/kxed-tasks.sqlite",
    ] {
        assert!(!config(url).is_default_or_memory(), "{url}");
    }
}

/// 控制面读取占满闸门时排队等待，续租仍然直接执行。
#[tokio::test]
async fn saturated_control_reads_do_not_block_lease_writes() {
    let directory = tempfile::tempdir().unwrap();
    let config = SqlTaskStoreConfig {
        url: format!(
            "sqlite://{}?mode=rwc",
            directory.path().join("tasks.sqlite").display()
        )
        .into(),
        ..SqlTaskStoreConfig::default()
    };
    let store = SqlTaskStore::connect(&config).await.unwrap();
    let gate = store.control_gate.clone().unwrap();
    let mut held = Vec::new();
    for _ in 0..control_reads(config.max_connections) {
        held.push(gate.foreground().await);
    }
    let id = TaskId::from_bytes([7; 16]);
    assert!(
        tokio::time::timeout(Duration::from_millis(100), store.inspect(id))
            .await
            .is_err()
    );
    let lease = TaskLease {
        id,
        incarnation: [1; 16],
        owner: [2; 16],
        generation: 1,
    };
    assert_eq!(store.renew(lease, Duration::from_secs(1)).await, Ok(false));
    drop(held);
    assert!(matches!(
        store.inspect(id).await,
        Ok(crate::task::storage::Inspection::Absent)
    ));
    store.close().await.unwrap();
}

/// 后台读占满连接池的全部请求时，只有闸门后台份额数的读拿到连接，续租在 `control_timeout` 内返回。
#[tokio::test]
async fn saturated_background_reads_do_not_block_lease_writes() {
    let directory = tempfile::tempdir().unwrap();
    let config = SqlTaskStoreConfig {
        url: format!(
            "sqlite://{}?mode=rwc",
            directory.path().join("tasks.sqlite").display()
        )
        .into(),
        ..SqlTaskStoreConfig::default()
    };
    let store = SqlTaskStore::connect(&config).await.unwrap();
    let (ready, mut opened) = tokio::sync::mpsc::unbounded_channel();
    let release = std::sync::Arc::new(tokio::sync::Semaphore::new(0));
    let readers: Vec<_> = (0..config.max_connections)
        .map(|_| {
            let (store, ready, release) = (store.clone(), ready.clone(), release.clone());
            tokio::spawn(async move {
                let transaction = store.begin_read().await.unwrap();
                ready.send(()).unwrap();
                assert!(release.acquire().await.is_err());
                transaction.rollback().await.unwrap();
            })
        })
        .collect();
    for _ in 1..control_reads(config.max_connections) {
        opened.recv().await.unwrap();
    }
    let id = TaskId::from_bytes([8; 16]);
    assert!(
        tokio::time::timeout(Duration::from_millis(100), store.observe_lease(lease(id)))
            .await
            .is_err()
    );
    let control_timeout = Duration::from_secs(1);
    let renewed = tokio::time::timeout(control_timeout, store.renew(lease(id), control_timeout));
    assert_eq!(renewed.await, Ok(Ok(false)));
    release.close();
    for reader in readers {
        reader.await.unwrap();
    }
    store.close().await.unwrap();
}

fn lease(id: TaskId) -> TaskLease {
    TaskLease {
        id,
        incarnation: [1; 16],
        owner: [2; 16],
        generation: 1,
    }
}

/// 取消在闸门排队时到期就没有执行：返回确定未写入的 `Overloaded`，记录保持未终态。
#[tokio::test]
async fn a_cancel_that_expires_in_the_control_queue_is_not_applied() {
    let config = SqlTaskStoreConfig {
        url: "sqlite::memory:".to_owned().into(),
        ..SqlTaskStoreConfig::default()
    };
    let store = SqlTaskStore::connect(&config).await.unwrap();
    let input = bytes::Bytes::from_static(b"queued-cancel");
    let admission = crate::task::storage::TaskAdmission {
        id: TaskId::from_bytes([9; 16]),
        task_type: crate::task::storage::StoredTaskType {
            kind: 100,
            name: "control_gate_test".into(),
            version: 1,
        },
        fingerprint: *blake3::hash(&input).as_bytes(),
        input,
        due_unix_ms: 0,
        scheduled: false,
        idempotency: None,
        actor: kxed_core::audit::Actor::system(),
        priority: crate::task::TaskPriority::Normal,
        trace: None,
        exclusive: None,
        unique: None,
    };
    let id = store.admit(admission).await.unwrap();
    let gate = store.control_gate.clone().unwrap();
    let mut held = Vec::new();
    for _ in 0..control_reads(config.max_connections) {
        held.push(gate.foreground().await);
    }
    let deadline = tokio::time::Instant::now() + Duration::from_millis(50);
    let actor = kxed_core::audit::Actor::system();
    let cancel = store.cancel_by(
        id,
        bytes::Bytes::new(),
        Duration::from_secs(1),
        actor,
        deadline,
    );
    assert_eq!(cancel.await, Err(TaskStoreError::Overloaded));
    drop(held);
    assert!(
        !store
            .inspect(id)
            .await
            .unwrap()
            .found()
            .unwrap()
            .status
            .is_terminal()
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn every_memory_url_exposes_the_migrated_schema_on_a_second_connection() {
    for url in [
        "sqlite::memory:",
        "sqlite:file::memory:?cache=shared",
        "sqlite:file:events?mode=memory",
        "sqlite:file:events?mode=memory&cache=shared",
        "sqlite:events?mode=memory",
        "sqlite://events?mode=memory&cache=shared",
        "sqlite://?mode=memory",
        "sqlite:?mode=memory",
        "sqlite://named%20task?cache=shared&mode=memory",
        "sqlite:events?m%6Fde=memo%72y",
    ] {
        let config = SqlTaskStoreConfig::default()
            .with_url(url.to_owned())
            .with_max_connections(2);
        let store = SqlTaskStore::connect(&config)
            .await
            .unwrap_or_else(|error| panic!("{url}: {error}"));
        let pool = store.database.get_sqlite_connection_pool();
        let first = pool.acquire().await.unwrap();
        let count =
            Statement::from_string(DbBackend::Sqlite, "SELECT COUNT(*) FROM kxed_task_records");
        store
            .database
            .query_one_raw(count)
            .await
            .unwrap_or_else(|error| panic!("{url}: {error}"));
        drop(first);
        store.close().await.unwrap();
    }
}

#[tokio::test]
async fn named_and_anonymous_memory_pools_do_not_cross_read() {
    let open = |name: &str| {
        let config = SqlTaskStoreConfig::default().with_url(format!("sqlite:{name}?mode=memory"));
        async move { SqlTaskStore::connect(&config).await.unwrap() }
    };
    let first = open("one").await;
    let shared = open("//o%6Ee").await;
    let other = open("two").await;
    let fragment = open("one%23x").await;
    let question = open("one%3Fx").await;
    let anonymous = open("").await;
    let second = open("").await;
    for store in [&first, &anonymous] {
        store
            .database
            .execute_unprepared("CREATE TABLE probe (n INTEGER)")
            .await
            .unwrap();
    }
    for (store, expected) in [
        (&shared, 1),
        (&other, 0),
        (&second, 0),
        (&fragment, 0),
        (&question, 0),
    ] {
        let query = Statement::from_string(
            DbBackend::Sqlite,
            "SELECT COUNT(*) AS n FROM sqlite_schema WHERE name = 'probe'",
        );
        let row = store.database.query_one_raw(query).await.unwrap().unwrap();
        assert_eq!(row.try_get::<i64>("", "n").unwrap(), expected);
    }
    for store in [first, shared, other, anonymous, second, fragment, question] {
        store.close().await.unwrap();
    }
}

#[tokio::test]
async fn memory_database_outlives_every_pooled_connection() {
    let config = SqlTaskStoreConfig {
        url: "sqlite::memory:".to_owned().into(),
        ..SqlTaskStoreConfig::default()
    };
    let store = SqlTaskStore::connect_tuned(&config, |options| {
        options
            .idle_timeout(Duration::from_secs(1))
            .max_lifetime(Duration::from_secs(1));
    })
    .await
    .expect("connect");
    tokio::time::sleep(Duration::from_secs(3)).await;
    let count = Statement::from_string(DbBackend::Sqlite, "SELECT COUNT(*) FROM kxed_task_records");
    store
        .database
        .query_one_raw(count)
        .await
        .expect("task table survives pool recycling");
    store.close().await.expect("close store");
}
