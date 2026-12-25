use super::catalog;
use crate::task::storage::TaskStoreError;
use crate::task::storage::sql::TaskTables;
use crate::task::storage::sql::driver;
use kxed_core::audit::ActorIdKind;
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DbBackend, Statement};

const KIND: ActorIdKind = ActorIdKind::BigInt;

#[test]
fn the_format_index_predicate_excludes_exactly_the_current_format() {
    assert_eq!(
        super::OTHER_FORMAT,
        format!("format_version <> {}", crate::task::storage::sql::FORMAT)
    );
}

#[tokio::test]
async fn custom_prefix_initializes_tables_and_derived_indexes_without_default_tables() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("tasks.sqlite").display()
    );
    let mut options = ConnectOptions::new(url);
    options.max_connections(1).sqlx_logging(false);
    let database = Database::connect(options).await.unwrap();
    let driver = driver::of(DbBackend::Sqlite, 1).unwrap();
    let tables = TaskTables::with_prefix("acme").unwrap();

    super::initialize(&database, driver.as_ref(), KIND, &tables)
        .await
        .unwrap();
    assert!(
        catalog::is_complete(&database, driver.as_ref(), KIND, &tables)
            .await
            .unwrap()
    );

    let default_tables = TaskTables::default();
    assert!(
        !catalog::is_complete(&database, driver.as_ref(), KIND, &default_tables)
            .await
            .unwrap()
    );

    // 同一库内同时初始化不同前缀不会产生表名或索引名冲突。
    let other = TaskTables::with_prefix("beta").unwrap();
    super::initialize(&database, driver.as_ref(), KIND, &other)
        .await
        .unwrap();
    assert!(
        catalog::is_complete(&database, driver.as_ref(), KIND, &other)
            .await
            .unwrap()
    );

    // 已有表的审计列类型不符时直接返回 SchemaMismatch。
    let mismatch = super::initialize(&database, driver.as_ref(), ActorIdKind::Uuid, &tables).await;
    assert_eq!(mismatch, Err(TaskStoreError::SchemaMismatch));

    let rows = database
        .query_all_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT name FROM sqlite_schema WHERE type = 'table' AND name LIKE 'kxed_%'",
        ))
        .await
        .unwrap();
    assert!(rows.is_empty(), "default kxed_* tables must not be created");
}

#[tokio::test]
async fn idempotency_index_must_enforce_the_complete_key_without_narrowing() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    let driver = driver::of(DbBackend::Sqlite, 1).unwrap();
    let tables = TaskTables::default();
    super::initialize(&database, driver.as_ref(), KIND, &tables)
        .await
        .unwrap();
    let name = tables.records_idempotency_index();
    for definition in [
        "CREATE INDEX {name} ON kxed_task_records (namespace, idempotency)",
        "CREATE UNIQUE INDEX {name} ON kxed_task_records (idempotency)",
        "CREATE UNIQUE INDEX {name} ON kxed_task_records (namespace, idempotency) WHERE idempotency IS NOT NULL AND state = 0",
    ] {
        database
            .execute_unprepared(&format!("DROP INDEX {name}"))
            .await
            .unwrap();
        database
            .execute_unprepared(&definition.replace("{name}", &name))
            .await
            .unwrap();
        let result = super::initialize(&database, driver.as_ref(), KIND, &tables).await;
        assert_eq!(result, Err(TaskStoreError::SchemaMismatch), "{definition}");
        let found = database
            .query_one_raw(Statement::from_string(
                DbBackend::Sqlite,
                format!(
                    "SELECT sql FROM main.sqlite_schema WHERE type = 'index' AND name = '{name}'"
                ),
            ))
            .await
            .unwrap();
        assert!(found.is_some(), "{definition}");
    }
    database
        .execute_unprepared(&format!("DROP INDEX {name}"))
        .await
        .unwrap();
    super::initialize(&database, driver.as_ref(), KIND, &tables)
        .await
        .unwrap();
}

#[test]
fn mysql_and_tidb_ddls_include_chinese_comments_for_all_six_tables_columns_and_indexes() {
    let tables = TaskTables::default();
    let mysql = driver::of(DbBackend::MySql, 1).unwrap();
    let tidb: std::sync::Arc<dyn driver::Driver> = std::sync::Arc::new(driver::tidb::TiDb::new(1));

    for (label, drv) in [("mysql", mysql.as_ref()), ("tidb", tidb.as_ref())] {
        let (records_ddl, extra) = super::records_table_ddl(drv, KIND, &tables);
        assert!(extra.is_empty(), "{label}: mysql/tidb indexes are inline");
        assert!(
            records_ddl.contains("COMMENT='后台任务执行与调度记录表'"),
            "{label}: {records_ddl}"
        );
        for snippet in [
            "namespace VARCHAR(128) NOT NULL COMMENT '任务存储隔离命名空间'",
            "exclusive_mode BIGINT NOT NULL DEFAULT 0 COMMENT '互斥模式编码（0 表示无互斥）'",
            "created_at DATETIME(6)",
            "COMMENT '创建时间'",
            "COMMENT '按命名空间与幂等键去重唯一索引'",
            "COMMENT '按状态优先级与到期时间领取待执行任务索引'",
            "COMMENT '按终态过期时间扫描回收任务记录索引'",
            "COMMENT '按状态与租约到期时间接管过期租约索引'",
            "COMMENT '按死信时间分页查询死信任务索引'",
        ] {
            assert!(records_ddl.contains(snippet), "{label} missing `{snippet}`");
        }

        let (schedules_ddl, occurrences_ddl, cron_extra) =
            crate::task::storage::sql::cron::schema::create_table_ddls(drv, KIND, &tables);
        assert!(cron_extra.is_empty(), "{label}");
        assert!(schedules_ddl.contains("COMMENT='定时任务（Cron）调度计划表'"));
        for snippet in [
            "first_due BIGINT NOT NULL COMMENT '首次计划触发时间（Unix 毫秒）'",
            "COMMENT '按状态与下次触发时间扫描到期定时计划索引'",
            "COMMENT '按状态与过期时间清理终态定时计划索引'",
            "COMMENT '按任务声明定位同步定时计划索引'",
        ] {
            assert!(
                schedules_ddl.contains(snippet),
                "{label} missing `{snippet}`"
            );
        }
        assert!(occurrences_ddl.contains("COMMENT='定时任务（Cron）触发实例记录表'"));
        assert!(occurrences_ddl.contains(
            "UNIQUE (namespace, task_id) COMMENT '按命名空间与派生任务标识去重唯一索引'"
        ));

        let (graphs_ddl, children_ddl) =
            crate::task::storage::sql::graph::schema::create_table_ddls(drv, KIND, &tables);
        assert!(graphs_ddl.contains("COMMENT='分布式任务图（Map/Reduce）根状态表'"));
        assert!(graphs_ddl.contains("mapper_state LONGBLOB COMMENT '编码后的映射器检查点状态'"));
        assert!(children_ddl.contains("COMMENT='分布式任务图子任务映射表'"));
        assert!(children_ddl.contains("UNIQUE (namespace, root_id, root_incarnation, child_key) COMMENT '按根任务与子任务业务键去重唯一索引'"));
        assert!(children_ddl.contains("UNIQUE (namespace, task_id, task_incarnation) COMMENT '按命名空间与子任务实例去重唯一索引'"));

        let control_ddl =
            crate::task::storage::sql::control::schema::create_table_ddl(drv, &tables.control);
        assert!(control_ddl.contains("COMMENT='任务队列共享控制与互斥状态表'"));
        assert!(
            control_ddl
                .contains("payload VARCHAR(2048) NOT NULL COMMENT '控制项附加配置或序列化载荷'")
        );
    }

    // PostgreSQL 与 SQLite 不输出内联 COMMENT，保持跨方言 DDL 语法兼容。
    for backend in [DbBackend::Sqlite, DbBackend::Postgres] {
        let drv = driver::of(backend, 1).unwrap();
        let (records_ddl, _) = super::records_table_ddl(drv.as_ref(), KIND, &tables);
        let (schedules_ddl, occurrences_ddl, _) =
            crate::task::storage::sql::cron::schema::create_table_ddls(drv.as_ref(), KIND, &tables);
        let (graphs_ddl, children_ddl) =
            crate::task::storage::sql::graph::schema::create_table_ddls(
                drv.as_ref(),
                KIND,
                &tables,
            );
        let control_ddl = crate::task::storage::sql::control::schema::create_table_ddl(
            drv.as_ref(),
            &tables.control,
        );
        for ddl in [
            records_ddl,
            schedules_ddl,
            occurrences_ddl,
            graphs_ddl,
            children_ddl,
            control_ddl,
        ] {
            assert!(!ddl.contains("COMMENT"), "{backend:?}: {ddl}");
        }
    }
}
