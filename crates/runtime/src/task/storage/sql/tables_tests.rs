use super::TaskTables;
use crate::task::storage::TaskStoreError;

#[test]
fn default_matches_kxed_prefix() {
    let default = TaskTables::default();
    assert_eq!(default.records, "kxed_task_records");
    assert_eq!(default.cron_schedules, "kxed_cron_schedules");
    assert_eq!(default.cron_occurrences, "kxed_cron_occurrences");
    assert_eq!(default.graphs, "kxed_task_graphs");
    assert_eq!(default.graph_children, "kxed_task_graph_children");
    assert_eq!(default.control, "kxed_task_control");
    assert_eq!(TaskTables::with_prefix("kxed").unwrap(), default);
    assert_eq!(TaskTables::with_prefix("kxed_").unwrap(), default);
}

#[test]
fn validates_sql_identifiers_and_uniqueness() {
    assert!(TaskTables::with_prefix("my_app").is_ok());
    assert!(TaskTables::with_prefix("_internal").is_ok());
    assert!(matches!(
        TaskTables::with_prefix(""),
        Err(TaskStoreError::InvalidConfig(_))
    ));
    assert!(matches!(
        TaskTables::with_prefix("1bad"),
        Err(TaskStoreError::InvalidConfig(_))
    ));
    assert!(matches!(
        TaskTables::with_prefix("bad-name"),
        Err(TaskStoreError::InvalidConfig(_))
    ));
    assert!(matches!(
        TaskTables::with_prefix("a".repeat(50)),
        Err(TaskStoreError::InvalidConfig(_))
    ));
    assert!(matches!(
        TaskTables::new("a", "b", "c", "d", "e", "A"),
        Err(TaskStoreError::InvalidConfig(_))
    ));
    assert!(matches!(
        TaskTables::new("a;DROP TABLE x", "b", "c", "d", "e", "f"),
        Err(TaskStoreError::InvalidConfig(_))
    ));
    assert!(TaskTables::new("t1", "t2", "t3", "t4", "t5", "t6").is_ok());
}

#[test]
fn long_table_names_derive_bounded_distinct_index_names() {
    let long_records = "r".repeat(60);
    let tables = TaskTables::new(
        long_records,
        "c".repeat(60),
        "o".repeat(60),
        "g".repeat(60),
        "h".repeat(60),
        "k".repeat(60),
    )
    .unwrap();
    let names = [
        tables.records_idempotency_index(),
        tables.records_due_index(),
        tables.records_retention_index(),
        tables.records_lease_index(),
        tables.records_other_format_index(),
        tables.records_dead_index(),
        tables.cron_due_index(),
        tables.cron_expiry_index(),
        tables.cron_declared_index(),
    ];
    let set: std::collections::HashSet<_> = names.iter().collect();
    assert_eq!(set.len(), names.len());
    for name in &names {
        assert!(name.len() <= 63, "index name too long: {name}");
        assert!(super::is_valid_sql_ident(name), "invalid ident: {name}");
    }
}

#[cfg(feature = "task-sqlite")]
mod sqlite_regression_tests {
    use super::TaskTables;
    use crate::task::storage::{
        ControlKind, ControlRow, CronAdmission, CronAdvance, CronOccurrenceQuery, CronScan,
        CronStore, GraphAppendOutcome, GraphChildAdmission, GraphChildrenQuery, GraphDefinition,
        GraphStore, SqlTaskStore, SqlTaskStoreConfig, StoredTaskType, TaskAdmission, TaskClaim,
        TaskStore,
    };
    use crate::task::{
        ChildKey, CronScheduleId, TaskId, TaskMode, TaskPlugin, TaskPriority, TaskSettings,
        TaskStatus,
    };
    use bytes::Bytes;
    use kxed_core::audit::Actor;
    use sea_orm::{ConnectionTrait, DbBackend, Statement};
    use std::time::Duration;

    fn task_type(kind: u64, name: &str) -> StoredTaskType {
        StoredTaskType {
            kind,
            name: name.to_owned(),
            version: 1,
        }
    }

    fn make_admission(kind: u64, name: &str, payload: &'static [u8]) -> TaskAdmission {
        TaskAdmission {
            id: TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()),
            task_type: task_type(kind, name),
            input: Bytes::from_static(payload),
            due_unix_ms: 0,
            scheduled: false,
            idempotency: None,
            fingerprint: *blake3::hash(payload).as_bytes(),
            actor: Actor::system(),
            priority: TaskPriority::Normal,
            trace: None,
            exclusive: None,
            unique: None,
        }
    }

    async fn count_rows(store: &SqlTaskStore, table: &str) -> i64 {
        store
            .database
            .query_one_raw(Statement::from_string(
                DbBackend::Sqlite,
                format!("SELECT COUNT(*) AS cnt FROM {table}"),
            ))
            .await
            .unwrap()
            .unwrap()
            .try_get("", "cnt")
            .unwrap()
    }

    #[tokio::test]
    async fn custom_table_prefix_end_to_end_records_cron_graph_and_control() {
        let directory = tempfile::tempdir().unwrap();
        let url = format!(
            "sqlite://{}?mode=rwc",
            directory.path().join("custom.sqlite").display()
        );
        let config = SqlTaskStoreConfig::default()
            .with_url(url)
            .with_namespace("ns_custom")
            .with_table_prefix("acme")
            .unwrap();
        let store = SqlTaskStore::connect(&config).await.unwrap();
        let tables = store.tables().clone();
        assert_eq!(tables, TaskTables::with_prefix("acme").unwrap());

        let default_objects = store
            .database
            .query_all_raw(Statement::from_string(
                DbBackend::Sqlite,
                "SELECT name FROM sqlite_schema WHERE name LIKE 'kxed_%'",
            ))
            .await
            .unwrap();
        assert!(
            default_objects.is_empty(),
            "no default kxed_* tables or indexes may exist"
        );

        let normal = make_admission(100, "custom_normal", b"hello");
        let normal_id = store.admit(normal.clone()).await.unwrap();
        assert_eq!(normal_id, normal.id);
        let claimed = store
            .claim(TaskClaim {
                owner: [1; 16],
                declarations: vec![normal.task_type.clone()],
                limit: 4,
                lease_for: Duration::from_secs(30),
                limits: Vec::new(),
            })
            .await
            .unwrap();
        assert_eq!(claimed.len(), 1);
        let lease = claimed[0].lease.unwrap();
        assert!(store.renew(lease, Duration::from_secs(30)).await.unwrap());
        assert!(
            store
                .finish(
                    lease,
                    TaskStatus::Succeeded,
                    Bytes::from_static(b"ok"),
                    Duration::from_secs(60),
                )
                .await
                .unwrap()
        );
        let snap = store.inspect(normal_id).await.unwrap().found().unwrap();
        assert_eq!(snap.status, TaskStatus::Succeeded);
        assert!(count_rows(&store, &tables.records).await >= 1);

        let cron_type = task_type(200, "custom_cron");
        let schedule_id = CronScheduleId::from_bytes(*uuid::Uuid::new_v4().as_bytes());
        let stored_cron = store
            .register_cron(CronAdmission {
                id: schedule_id,
                task_type: cron_type.clone(),
                input: Bytes::from_static(b"cron-in"),
                fingerprint: *blake3::hash(b"cron-in").as_bytes(),
                first_due_unix_ms: 1_000,
                actor: Actor::system(),
            })
            .await
            .unwrap();
        let due = store
            .scan_cron(CronScan {
                declarations: vec![cron_type.clone()],
                limit: 10,
                excluded: Vec::new(),
            })
            .await
            .unwrap();
        assert_eq!(due.schedules.len(), 1);
        let cron_task = make_admission(200, "custom_cron", b"cron-in");
        assert!(
            store
                .advance_cron(CronAdvance {
                    id: schedule_id,
                    incarnation: stored_cron.incarnation,
                    scheduled_unix_ms: 1_000,
                    next_due_unix_ms: Some(2_000),
                    task: cron_task,
                    retention: Duration::from_secs(60),
                    admit: true,
                })
                .await
                .unwrap()
        );
        let occurrences = store
            .cron_occurrences(CronOccurrenceQuery {
                id: schedule_id,
                incarnation: stored_cron.incarnation,
                after: None,
                limit: 10,
            })
            .await
            .unwrap();
        assert_eq!(occurrences.len(), 1);
        assert!(
            store
                .cancel_cron(
                    schedule_id,
                    stored_cron.incarnation,
                    Duration::from_secs(60),
                    Actor::system(),
                )
                .await
                .unwrap()
        );
        assert_eq!(count_rows(&store, &tables.cron_schedules).await, 1);
        assert_eq!(count_rows(&store, &tables.cron_occurrences).await, 1);

        let root_task = make_admission(300, "custom_map_root", b"root");
        let child_type = task_type(301, "custom_map_child");
        store.admit(root_task.clone()).await.unwrap();
        let root_claimed = store
            .claim(TaskClaim {
                owner: [2; 16],
                declarations: vec![root_task.task_type.clone()],
                limit: 1,
                lease_for: Duration::from_secs(30),
                limits: Vec::new(),
            })
            .await
            .unwrap();
        let root_lease = root_claimed[0].lease.unwrap();
        let graph = store
            .open_graph(
                root_lease,
                GraphDefinition {
                    mode: TaskMode::Map,
                    child_type: child_type.clone(),
                    child_result_bytes: 1024,
                    max_children: 8,
                    max_bytes: 65_536,
                    max_in_flight: 4,
                    reorder_window: 4,
                    cancelled_child_result: Bytes::from_static(b"cancelled"),
                },
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(graph.emitted, 0);
        let child_task = make_admission(301, "custom_map_child", b"item-0");
        let appended = store
            .append_graph_child(GraphChildAdmission {
                root: root_lease,
                ordinal: 0,
                key: ChildKey::new("k0").unwrap(),
                task: child_task,
            })
            .await
            .unwrap();
        assert_eq!(appended, GraphAppendOutcome::Inserted);
        assert!(store.seal_graph(root_lease, 1).await.unwrap());
        let progress = store.graph_progress(root_lease).await.unwrap().unwrap();
        assert_eq!(progress.graph.emitted, 1);
        assert!(progress.graph.sealed);
        let batch = store.batch_progress(root_task.id).await.unwrap().unwrap();
        assert_eq!(batch.total, 1);
        let children = store
            .graph_children(GraphChildrenQuery {
                root: root_lease,
                after: None,
                limit: 10,
            })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(children.len(), 1);
        assert_eq!(count_rows(&store, &tables.graphs).await, 1);
        assert_eq!(count_rows(&store, &tables.graph_children).await, 1);

        store
            .put_control(
                ControlRow::new(ControlKind::QueuePause, "default").with_payload("maintenance"),
                Some(Duration::from_secs(60)),
            )
            .await
            .unwrap();
        assert_eq!(count_rows(&store, &tables.control).await, 1);
        let rows = store.control_rows().await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].payload, "maintenance");
        store
            .delete_control(ControlKind::QueuePause, "default".to_owned())
            .await
            .unwrap();
        assert_eq!(count_rows(&store, &tables.control).await, 0);

        store.close().await.unwrap();
    }

    #[test]
    fn task_plugin_rejects_invalid_table_prefix_and_accepts_valid_overrides() {
        let valid = TaskPlugin::new(TaskSettings::default())
            .with_sql_storage(SqlTaskStoreConfig::default())
            .with_table_prefix("custom_svc");
        assert!(valid.check_settings().is_ok());

        let invalid_prefix = TaskPlugin::new(TaskSettings::default())
            .with_sql_storage(SqlTaskStoreConfig::default())
            .with_table_prefix("bad-prefix!");
        assert!(invalid_prefix.check_settings().is_err());

        let duplicate_tables = TaskTables {
            records: "same_name".to_owned(),
            cron_schedules: "same_name".to_owned(),
            ..TaskTables::default()
        };
        let invalid_tables = TaskPlugin::new(TaskSettings::default())
            .with_sql_storage(SqlTaskStoreConfig::default())
            .with_tables(duplicate_tables);
        assert!(invalid_tables.check_settings().is_err());
    }
}
