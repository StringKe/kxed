#![cfg(all(feature = "session", feature = "seaorm-sqlite"))]

use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::routing::get;
use http_body_util::BodyExt;
use kxed_core::ProcessTopology;
use kxed_core::testing::PluginHarness;
use kxed_plugins::session::tower_sessions::session::Id;
use kxed_plugins::session::{
    LoadedRecord, Session, SessionBackend, SessionClass, SessionKey, SessionMetrics, SessionPlugin,
    SessionStoreLocality, SessionStoreScope, SqlSessionStore, StoredRecord,
};
use sea_orm::{ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement};
use time::{Duration, OffsetDateTime};
use tower::ServiceExt;

async fn file_database(directory: &tempfile::TempDir) -> DatabaseConnection {
    let path = directory.path().join("sessions.sqlite");
    Database::connect(format!("sqlite://{}?mode=rwc", path.display()))
        .await
        .unwrap()
}

async fn migrated(directory: &tempfile::TempDir) -> (DatabaseConnection, SqlSessionStore) {
    let database = file_database(directory).await;
    SqlSessionStore::migrate(&database).await.unwrap();
    SqlSessionStore::migrate(&database).await.unwrap();
    let store = SqlSessionStore::new(database.clone()).await.unwrap();
    (database, store)
}

fn record(bytes: &[u8], expiry: OffsetDateTime) -> StoredRecord {
    StoredRecord {
        bytes: bytes.to_vec(),
        expiry,
        class: SessionClass::Anonymous,
    }
}

fn live(bytes: &[u8]) -> StoredRecord {
    record(bytes, OffsetDateTime::now_utc() + Duration::hours(1))
}

fn fresh() -> SessionKey {
    SessionKey::of(&Id::default())
}

async fn rows(database: &DatabaseConnection, id: impl ToString) -> i64 {
    let statement = Statement::from_sql_and_values(
        DbBackend::Sqlite,
        "SELECT COUNT(*) AS n FROM kxed_session_records WHERE id = ?",
        [id.to_string().into()],
    );
    let row = database.query_one_raw(statement).await.unwrap().unwrap();
    row.try_get("", "n").unwrap()
}

#[tokio::test]
async fn a_second_create_of_the_same_id_reports_a_conflict() {
    let directory = tempfile::tempdir().unwrap();
    let (_, store) = migrated(&directory).await;
    assert!(!store.is_process_local());
    let id = fresh();
    assert!(store.create(id, &live(b"first")).await.unwrap());
    assert!(!store.create(id, &live(b"second")).await.unwrap());
    assert_eq!(
        store.load(id, 1024).await.unwrap(),
        LoadedRecord::Encoded(b"first".to_vec())
    );
}

/// logout 删除后，并发请求晚到的保存不能让 session 复活。
#[tokio::test]
async fn a_save_after_delete_does_not_restore_the_record() {
    let directory = tempfile::tempdir().unwrap();
    let (database, store) = migrated(&directory).await;
    let id = fresh();
    assert!(store.create(id, &live(b"before")).await.unwrap());
    store.save(id, &live(b"updated")).await.unwrap();
    assert_eq!(
        store.load(id, 1024).await.unwrap(),
        LoadedRecord::Encoded(b"updated".to_vec())
    );
    store.delete(id).await.unwrap();
    store.save(id, &live(b"late")).await.unwrap();
    assert_eq!(store.load(id, 1024).await.unwrap(), LoadedRecord::Missing);
    assert_eq!(rows(&database, id).await, 0);
}

#[tokio::test]
async fn a_record_longer_than_the_limit_is_reported_without_its_bytes() {
    let directory = tempfile::tempdir().unwrap();
    let (_, store) = migrated(&directory).await;
    let id = fresh();
    assert!(store.create(id, &live(&[7; 300])).await.unwrap());
    assert_eq!(store.load(id, 299).await.unwrap(), LoadedRecord::Oversized);
    assert_eq!(
        store.load(id, 300).await.unwrap(),
        LoadedRecord::Encoded(vec![7; 300])
    );
}

/// 到期按记录自带的期限判定，不等本机时钟；过期行在下一次 create 时被清理。
#[tokio::test]
async fn an_expired_record_reads_as_missing_and_the_next_create_removes_it() {
    let directory = tempfile::tempdir().unwrap();
    let (database, store) = migrated(&directory).await;
    let expired = fresh();
    let past = OffsetDateTime::now_utc() - Duration::minutes(1);
    assert!(store.create(expired, &record(b"old", past)).await.unwrap());
    assert_eq!(
        store.load(expired, 1024).await.unwrap(),
        LoadedRecord::Missing
    );
    store.save(expired, &live(b"revived")).await.unwrap();
    assert_eq!(
        store.load(expired, 1024).await.unwrap(),
        LoadedRecord::Missing
    );
    assert_eq!(rows(&database, expired).await, 1);

    // 节流策略每 32 次写触发一次清理；写满一轮后过期记录被清除。
    for _ in 0..32 {
        assert!(store.create(fresh(), &live(b"new")).await.unwrap());
    }
    assert_eq!(rows(&database, expired).await, 0);
}

/// 清理过期行的语句失败时，新建照常写入，失败计入 `/metrics` 的 `kxed_session_sweep_failure_total`。
#[tokio::test]
async fn a_failed_expired_sweep_does_not_block_the_create() {
    let directory = tempfile::tempdir().unwrap();
    let (database, store) = migrated(&directory).await;
    let expired = fresh();
    let past = OffsetDateTime::now_utc() - Duration::minutes(1);
    assert!(store.create(expired, &record(b"old", past)).await.unwrap());
    let before = SessionMetrics::sweep_failure_total();
    database
        .execute_unprepared(
            "CREATE TRIGGER block_sweep BEFORE DELETE ON kxed_session_records BEGIN SELECT RAISE(ABORT, 'sweep blocked'); END",
        )
        .await
        .unwrap();
    let id = fresh();
    assert!(store.create(id, &live(b"new")).await.unwrap());
    for _ in 0..31 {
        assert!(store.create(fresh(), &live(b"new")).await.unwrap());
    }
    let after = SessionMetrics::sweep_failure_total();
    assert!(after > before);
    assert!(
        SessionMetrics::idle_metrics()
            .contains(&format!("kxed_session_sweep_failure_total {after}\n"))
    );
    assert_eq!(rows(&database, id).await, 1);
    assert_eq!(rows(&database, expired).await, 1);
}

/// `session stat` 的计数按记录期限排除已过期但尚未清理的行。
#[tokio::test]
async fn the_count_excludes_expired_rows_that_are_not_swept_yet() {
    let directory = tempfile::tempdir().unwrap();
    let (database, store) = migrated(&directory).await;
    assert!(store.create(fresh(), &live(b"one")).await.unwrap());
    assert!(store.create(fresh(), &live(b"two")).await.unwrap());
    let expired = fresh();
    let past = OffsetDateTime::now_utc() - Duration::minutes(1);
    assert!(store.create(expired, &record(b"old", past)).await.unwrap());
    assert_eq!(rows(&database, expired).await, 1);
    assert_eq!(store.count().await.unwrap(), Some(2));
}

#[tokio::test]
async fn two_connections_to_one_database_see_the_same_record() {
    let directory = tempfile::tempdir().unwrap();
    let (_, first) = migrated(&directory).await;
    let second = SqlSessionStore::new(file_database(&directory).await)
        .await
        .unwrap();
    let id = fresh();
    assert!(first.create(id, &live(b"shared")).await.unwrap());
    assert_eq!(
        second.load(id, 1024).await.unwrap(),
        LoadedRecord::Encoded(b"shared".to_vec())
    );
    second.delete(id).await.unwrap();
    assert_eq!(first.load(id, 1024).await.unwrap(), LoadedRecord::Missing);
}

#[tokio::test]
async fn a_disconnected_database_is_rejected() {
    let error = SqlSessionStore::new(DatabaseConnection::default())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("connected database"), "{error}");
}

/// 内存 SQLite 只在本进程内：集群里未承认时 build 失败，单进程正常启动。
#[tokio::test]
async fn an_in_memory_database_in_a_cluster_fails_build() {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    SqlSessionStore::migrate(&database).await.unwrap();
    let store = SqlSessionStore::new(database).await.unwrap();
    assert!(store.is_process_local());
    let error = PluginHarness::new()
        .topology(ProcessTopology::cluster())
        .plugin(SessionPlugin::sql(store.clone()))
        .boot()
        .await
        .err()
        .expect("an in-memory store must not serve a cluster")
        .to_string();
    assert!(
        error.contains("in-memory SQLite")
            && error.contains("fabric.allow_process_local = [\"session\"]"),
        "{error}"
    );

    let mut single = PluginHarness::new()
        .plugin(SessionPlugin::sql(store))
        .boot()
        .await
        .unwrap();
    let scope = single.require_state::<SessionStoreScope>().unwrap();
    assert_eq!(scope.locality(), SessionStoreLocality::ProcessLocal);
    single.shutdown().await.unwrap();
}

async fn counter(session: Session) -> String {
    let value = session.get::<u64>("counter").await.unwrap().unwrap_or(0);
    session.insert("counter", value + 1).await.unwrap();
    value.to_string()
}

fn request(cookie: Option<&str>) -> Request {
    let mut builder = Request::builder().uri("/");
    if let Some(cookie) = cookie {
        builder = builder.header(COOKIE, cookie);
    }
    builder.body(Body::empty()).unwrap()
}

async fn text(response: axum::response::Response) -> String {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8(bytes.to_vec()).unwrap()
}

/// 表里只有 cookie id 的摘要：读库拼不出 cookie，按 cookie 原值经公开 API 照常读写。
async fn assert_digest_at_rest(database: &DatabaseConnection, cookie: &str) {
    let id: Id = cookie.split_once('=').unwrap().1.parse().unwrap();
    assert_eq!(rows(database, id).await, 0);
    assert_eq!(rows(database, SessionKey::of(&id)).await, 1);
    let statement =
        Statement::from_string(DbBackend::Sqlite, "SELECT bytes FROM kxed_session_records");
    for row in database.query_all_raw(statement).await.unwrap() {
        let bytes: Vec<u8> = row.try_get("", "bytes").unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains(&id.to_string()));
    }
}

/// 文件库是共享 store：集群中启动、就绪、经 HTTP 往返，关闭后另一个进程照样读到同一条 session。
#[tokio::test]
async fn a_file_database_serves_a_cluster_through_the_plugin_lifecycle() {
    let directory = tempfile::tempdir().unwrap();
    let (database, store) = migrated(&directory).await;
    let router = Router::new().route("/", get(counter));
    let mut running = PluginHarness::new()
        .topology(ProcessTopology::cluster())
        .plugin(SessionPlugin::sql(store))
        .boot_http(router.clone(), None)
        .await
        .unwrap();
    assert!(running.readiness().failures().is_empty());
    let scope = running.require_state::<SessionStoreScope>().unwrap();
    assert_eq!(scope.locality(), SessionStoreLocality::Shared);
    assert!(!scope.is_degraded());
    let http = running.http().unwrap();
    let first = http.clone().oneshot(request(None)).await.unwrap();
    let cookie = first.headers()[SET_COOKIE].to_str().unwrap().to_owned();
    let cookie = cookie.split(';').next().unwrap().to_owned();
    assert_eq!(text(first).await, "0");
    assert_digest_at_rest(&database, &cookie).await;
    running.shutdown().await.unwrap();
    assert!(running.is_shutdown());

    let other = SqlSessionStore::new(file_database(&directory).await)
        .await
        .unwrap();
    let mut restarted = PluginHarness::new()
        .plugin(SessionPlugin::sql(other))
        .boot_http(router, None)
        .await
        .unwrap();
    let again = restarted
        .http()
        .unwrap()
        .oneshot(request(Some(&cookie)))
        .await
        .unwrap();
    assert_eq!(text(again).await, "1");
    restarted.shutdown().await.unwrap();
}
