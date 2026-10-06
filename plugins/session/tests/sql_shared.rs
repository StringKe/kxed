#![cfg(any(feature = "storage-postgres", feature = "storage-mysql"))]

use kxed_plugin_session::tower_sessions::session::Id;
use kxed_plugin_session::{
    LoadedRecord, SessionBackend, SessionClass, SqlSessionStore, StoredRecord,
};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, Database, DatabaseConnection};
use time::{Duration, OffsetDateTime};

fn record(bytes: &[u8], expiry: OffsetDateTime) -> StoredRecord {
    StoredRecord {
        bytes: bytes.to_vec(),
        expiry,
        class: SessionClass::Authenticated,
    }
}

async fn exists(database: &DatabaseConnection, id: &Id) -> bool {
    let query = Query::select()
        .column("id")
        .from("kxed_session_records")
        .and_where(Expr::col("id").eq(id.to_string()))
        .to_owned();
    database.query_one(&query).await.unwrap().is_some()
}

/// 两个连接池指向同一个 PostgreSQL、MySQL 或 TiDB 测试库，验证与 SQLite 相同的 store 合同；只写本用例新建的 id。
#[tokio::test]
#[ignore = "requires KXED_SESSION_TEST_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn shared_database_session_contract() {
    let url = std::env::var("KXED_SESSION_TEST_DATABASE_URL")
        .expect("set KXED_SESSION_TEST_DATABASE_URL to an isolated test database");
    let first = Database::connect(&url).await.unwrap();
    let second = Database::connect(&url).await.unwrap();
    let (migrate_first, migrate_second) = tokio::join!(
        SqlSessionStore::migrate(&first),
        SqlSessionStore::migrate(&second)
    );
    migrate_first.unwrap();
    migrate_second.unwrap();
    let one = SqlSessionStore::new(first.clone()).await.unwrap();
    let two = SqlSessionStore::new(second.clone()).await.unwrap();
    assert!(!one.is_process_local());
    let later = OffsetDateTime::now_utc() + Duration::hours(1);

    let id = Id::default();
    assert!(one.create(&id, &record(b"shared", later)).await.unwrap());
    assert!(!two.create(&id, &record(b"other", later)).await.unwrap());
    assert_eq!(
        two.load(&id, 1024).await.unwrap(),
        LoadedRecord::Encoded(b"shared".to_vec())
    );
    two.save(&id, &record(&[9; 600], later)).await.unwrap();
    assert_eq!(one.load(&id, 599).await.unwrap(), LoadedRecord::Oversized);
    assert_eq!(
        one.load(&id, 600).await.unwrap(),
        LoadedRecord::Encoded(vec![9; 600])
    );
    one.delete(&id).await.unwrap();
    two.save(&id, &record(b"late", later)).await.unwrap();
    assert_eq!(one.load(&id, 1024).await.unwrap(), LoadedRecord::Missing);
    assert!(!exists(&first, &id).await);

    let expired = Id::default();
    let past = OffsetDateTime::now_utc() - Duration::minutes(1);
    assert!(one.create(&expired, &record(b"old", past)).await.unwrap());
    assert_eq!(
        two.load(&expired, 1024).await.unwrap(),
        LoadedRecord::Missing
    );
    let fresh = Id::default();
    assert!(two.create(&fresh, &record(b"new", later)).await.unwrap());
    assert!(!exists(&first, &expired).await);
    one.delete(&fresh).await.unwrap();
    first.close().await.unwrap();
    second.close().await.unwrap();
}
