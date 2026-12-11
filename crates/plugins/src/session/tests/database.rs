use super::backend::boot;
use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
use crate::seaorm::SeaOrmPlugin;
use crate::session::{SessionPlugin, SessionReader, SessionStoreLocality};
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessTopology};

fn harness() -> PluginHarness {
    PluginHarness::new()
        .config_override("session.backend", "database")
        .config_override("database.url", "sqlite::memory:")
        .plugin(SeaOrmPlugin::new())
        .plugin(SessionPlugin::new())
}

/// 「记住我」的持久期限经数据库 store 往返后仍在，后续保存不缩回缺省期限。
#[tokio::test]
async fn the_database_backend_keeps_a_persistent_lifetime() {
    super::keys::keeps_persistent_lifetime(harness).await;
}

/// 只改配置就换成数据库 session：start 时建表，内存 SQLite 按进程内 store 判定。
#[tokio::test]
async fn the_database_backend_creates_its_table_on_the_seaorm_connection() {
    let mut running = harness().boot().await.unwrap();
    assert!(running.state::<SessionReader>().is_some());
    let scope = running
        .require_state::<crate::session::SessionStoreScope>()
        .unwrap();
    assert_eq!(scope.locality(), SessionStoreLocality::ProcessLocal);
    let database = running.require_state::<DatabaseConnection>().unwrap();
    database
        .execute_unprepared("SELECT COUNT(*) FROM kxed_session_records")
        .await
        .unwrap();
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_database_backend_without_seaorm_names_the_missing_plugin() {
    let harness = PluginHarness::new()
        .config_override("session.backend", "database")
        .plugin(SessionPlugin::new());
    let error = boot(harness).await.expect_err("must fail closed");
    assert!(
        error.contains("session.backend = \"database\" requires SeaOrmPlugin"),
        "{error}"
    );
}

/// 组合 plugin 内嵌的数据库 store 缺 `SeaOrmPlugin` 时报出缺的 plugin，`config check` 预检与启动报同一条。
#[tokio::test]
async fn the_embedded_database_without_seaorm_fails_the_same_in_check_and_start() {
    let probe = ProcessLocalProbe::new(ConfigLoader::testing().load().unwrap(), Vec::new());
    let checked = SessionPlugin::embedded_database()
        .check_config(&probe)
        .expect_err("the check must fail")
        .to_string();
    let harness = || PluginHarness::new().plugin(SessionPlugin::embedded_database());
    let category = harness().boot().await.err().expect("must fail closed");
    assert!(category.is_configuration(), "{category}");
    let error = boot(harness()).await.expect_err("must fail closed");
    assert!(
        checked.contains("embedded database session store requires SeaOrmPlugin"),
        "{checked}"
    );
    assert!(error.contains(&checked), "{error}\n{checked}");
}

/// 文件库可被连同一个库的每个进程读到：集群里判为共享 store、不降级，session 经 HTTP 写入后下一次请求读回。
#[tokio::test]
async fn a_file_database_backend_is_shared_in_a_cluster_and_keeps_sessions() {
    use crate::session::tests::support::{body, counter, request};
    use axum::http::header::SET_COOKIE;
    use tower::ServiceExt;

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sessions.sqlite");
    let mut running = PluginHarness::new()
        .topology(ProcessTopology::cluster())
        .config_override("session.backend", "database")
        .config_override(
            "database.url",
            format!("sqlite://{}?mode=rwc", file.display()),
        )
        .plugin(SeaOrmPlugin::new())
        .plugin(SessionPlugin::new())
        .boot_http(
            axum::Router::new().route("/", axum::routing::get(counter)),
            None,
        )
        .await
        .unwrap();
    let scope = running
        .require_state::<crate::session::SessionStoreScope>()
        .unwrap();
    assert_eq!(scope.locality(), SessionStoreLocality::Shared);
    assert!(!scope.is_degraded());

    let router = running.http().unwrap();
    let first = router.clone().oneshot(request(None)).await.unwrap();
    let cookie = first.headers().get(SET_COOKIE).unwrap().to_str().unwrap();
    let cookie = cookie.split(';').next().unwrap().to_owned();
    assert_eq!(body(first.into_body()).await, "0");
    let second = router.oneshot(request(Some(&cookie))).await.unwrap();
    assert_eq!(body(second.into_body()).await, "1");
    running.shutdown().await.unwrap();
}

/// 内存 SQLite 在集群里同样是每进程一份，与 memory 后端一样拒绝启动。
#[tokio::test]
async fn an_in_memory_database_backend_fails_closed_in_a_cluster() {
    let error = boot(harness().topology(ProcessTopology::cluster()))
        .await
        .expect_err("must fail closed");
    assert!(error.contains("fabric.allow_process_local"), "{error}");
}

/// 内嵌的数据库 store 没写或写 `database` 都存进库里，写成别的后端（含 `memory`）按配置与代码不一致拒绝。
#[tokio::test]
async fn the_embedded_database_accepts_the_default_or_the_database_value() {
    let embedded = |backend: Option<&str>| {
        let harness = PluginHarness::new().config_override("database.url", "sqlite::memory:");
        let harness = match backend {
            Some(backend) => harness.config_override("session.backend", backend),
            None => harness,
        };
        harness
            .plugin(SeaOrmPlugin::new())
            .plugin(SessionPlugin::embedded_database())
    };
    for backend in [None, Some("database")] {
        assert_eq!(
            boot(embedded(backend)).await,
            Ok(SessionStoreLocality::ProcessLocal),
            "{backend:?}"
        );
    }
    for backend in ["memory", "redis"] {
        let error = boot(embedded(Some(backend)))
            .await
            .expect_err("must fail closed");
        assert!(
            error.contains("must be left unset or set to \"database\""),
            "{backend}: {error}"
        );
    }
}

/// 租约表随 record 表在 start 时建好，SQLite 上的租约满足与其他内置后端相同的合同。
#[tokio::test]
async fn the_database_store_session_block_lease_contract() {
    let mut running = harness().boot().await.unwrap();
    let database = running.require_state::<DatabaseConnection>().unwrap();
    let store = crate::session::SqlSessionStore::new((*database).clone())
        .await
        .unwrap();
    super::lease::lease_contract(&store).await;
    running.shutdown().await.unwrap();
}

/// 自定义表前缀时，SessionPlugin 仅创建前缀表并完整跑通 HTTP 会话往返与租约契约，不创建默认 `kxed_session_*` 表。
#[tokio::test]
async fn custom_table_prefix_creates_prefixed_tables_and_round_trips_sessions() {
    use crate::session::tests::support::{body, counter, request};
    use axum::http::header::SET_COOKIE;
    use tower::ServiceExt;

    let mut running = PluginHarness::new()
        .config_override("session.backend", "database")
        .config_override("database.url", "sqlite::memory:")
        .plugin(SeaOrmPlugin::new())
        .plugin(SessionPlugin::new().with_table_prefix("acme"))
        .boot_http(
            axum::Router::new().route("/", axum::routing::get(counter)),
            None,
        )
        .await
        .unwrap();

    let router = running.http().unwrap();
    let first = router.clone().oneshot(request(None)).await.unwrap();
    let cookie = first.headers().get(SET_COOKIE).unwrap().to_str().unwrap();
    let cookie = cookie.split(';').next().unwrap().to_owned();
    assert_eq!(body(first.into_body()).await, "0");
    let second = router.oneshot(request(Some(&cookie))).await.unwrap();
    assert_eq!(body(second.into_body()).await, "1");

    let database = running.require_state::<DatabaseConnection>().unwrap();
    database
        .execute_unprepared("SELECT COUNT(*) FROM acme_session_records")
        .await
        .unwrap();
    database
        .execute_unprepared("SELECT COUNT(*) FROM acme_session_leases")
        .await
        .unwrap();
    assert!(
        database
            .execute_unprepared("SELECT COUNT(*) FROM kxed_session_records")
            .await
            .is_err(),
        "default table must not be created when prefix is overridden"
    );

    let store = crate::session::SqlSessionStore::new((*database).clone())
        .await
        .unwrap()
        .with_table_prefix("acme")
        .unwrap();
    super::lease::lease_contract(&store).await;
    running.shutdown().await.unwrap();
}

/// 逐表覆写与非法表名/重复表名均在配置校验期被正确处理。
#[tokio::test]
async fn custom_tables_and_invalid_table_names_are_validated() {
    let tables =
        crate::session::SessionTables::new("custom_sess_rec", "custom_sess_lease").unwrap();
    let mut running = PluginHarness::new()
        .config_override("session.backend", "database")
        .config_override("database.url", "sqlite::memory:")
        .plugin(SeaOrmPlugin::new())
        .plugin(SessionPlugin::new().with_tables(tables))
        .boot()
        .await
        .unwrap();
    let database = running.require_state::<DatabaseConnection>().unwrap();
    database
        .execute_unprepared("SELECT COUNT(*) FROM custom_sess_rec")
        .await
        .unwrap();
    database
        .execute_unprepared("SELECT COUNT(*) FROM custom_sess_lease")
        .await
        .unwrap();
    running.shutdown().await.unwrap();

    assert!(crate::session::SessionTables::new("same_table", "same_table").is_err());
    assert!(crate::session::SessionTables::with_prefix("bad-prefix").is_err());

    let bad_harness = PluginHarness::new()
        .config_override("session.backend", "database")
        .config_override("database.url", "sqlite::memory:")
        .plugin(SeaOrmPlugin::new())
        .plugin(SessionPlugin::new().with_table_prefix("bad;drop"));
    let error = boot(bad_harness)
        .await
        .expect_err("must reject invalid prefix");
    assert!(error.contains("invalid character"), "{error}");
}

/// `SqlSessionStore::create` 按每 32 次写入节流触发一次过期清理，避免每次建会话都同步扫表删除。
#[tokio::test]
async fn sql_session_store_create_throttles_expired_sweep_every_32_writes() {
    use crate::session::{SessionBackend, SessionClass, SessionKey, StoredRecord};
    use sea_orm::{DbBackend, Statement};
    use time::{Duration, OffsetDateTime};
    use tower_sessions::session::Id;

    let mut running = harness().boot().await.unwrap();
    let database = running.require_state::<DatabaseConnection>().unwrap();
    let store = crate::session::SqlSessionStore::new((*database).clone())
        .await
        .unwrap();

    database
        .execute_raw(Statement::from_string(
            DbBackend::Sqlite,
            "INSERT INTO kxed_session_records (id, bytes, expires_at) VALUES ('expired-seed', X'01', 1)".to_owned(),
        ))
        .await
        .unwrap();

    let live = StoredRecord {
        bytes: vec![1, 2, 3],
        expiry: OffsetDateTime::now_utc() + Duration::hours(1),
        class: SessionClass::Anonymous,
    };
    for i in 1..=31_i128 {
        assert!(store.create(SessionKey::of(&Id(i)), &live).await.unwrap());
    }
    let row = database
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT COUNT(*) AS cnt FROM kxed_session_records WHERE id = 'expired-seed'".to_owned(),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.try_get::<i64>("", "cnt").unwrap(),
        1,
        "expired row must not be swept before the 32nd create"
    );

    assert!(store.create(SessionKey::of(&Id(32)), &live).await.unwrap());
    let row = database
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT COUNT(*) AS cnt FROM kxed_session_records WHERE id = 'expired-seed'".to_owned(),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.try_get::<i64>("", "cnt").unwrap(),
        0,
        "expired row must be swept on the 32nd create"
    );
    running.shutdown().await.unwrap();
}
