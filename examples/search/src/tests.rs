use crate::migration::Migrator;
use kxed::app::Running;
use kxed::plugins::seaorm::async_trait;
use kxed::plugins::seaorm::sea_orm::Database;
use kxed::plugins::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait, SchemaManager};
use kxed::plugins::search::sync::search_sync_migrations;
use kxed::serde_json::{Value, json};
use kxed::tokio::io::{AsyncReadExt, AsyncWriteExt};
use kxed::tokio::net::TcpStream;
use std::net::SocketAddr;
use std::path::Path;
use std::time::{Duration, Instant};

async fn request(
    address: SocketAddr,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (u16, Value) {
    let body = body.map(|value| value.to_string()).unwrap_or_default();
    let mut stream = TcpStream::connect(address).await.unwrap();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nhost: localhost\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    let status = response
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    let body = response.split_once("\r\n\r\n").map_or("", |(_, body)| body);
    (
        status,
        kxed::serde_json::from_str(body).unwrap_or(Value::Null),
    )
}

fn titles(results: &Value) -> Vec<&str> {
    results["items"].as_array().map_or_else(Vec::new, |items| {
        items
            .iter()
            .filter_map(|item| item["title"].as_str())
            .collect()
    })
}

/// relay 异步投递，写入后要等它把变更送进索引。
async fn search_until(address: SocketAddr, path: &str, expected: &[&str]) -> Value {
    let deadline = Instant::now() + kxed::testing::EVENT_LIMIT;
    loop {
        let (status, results) = request(address, "GET", path, None).await;
        assert_eq!(status, 200, "{results}");
        let mut found = titles(&results);
        found.sort_unstable();
        if found == expected {
            return results;
        }
        assert!(
            Instant::now() < deadline,
            "{path} returned {results}, expected {expected:?}"
        );
        kxed::tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn database_url(directory: &Path) -> String {
    format!(
        "sqlite://{}?mode=rwc",
        directory.join("articles.sqlite").display()
    )
}

async fn start(directory: &Path, engine: &str) -> Running {
    let url = database_url(directory);
    let mut loader = kxed::testing::config();
    for (path, value) in [
        ("database.url", url.as_str()),
        ("search.engine", engine),
        ("search.sync.enabled", "true"),
        ("search.sync.poll_interval", "50ms"),
    ] {
        loader = loader.with_override(path, value).unwrap();
    }
    super::app().config(loader).start().await.unwrap()
}

async fn post(address: SocketAddr, title: &str, category: &str) -> i64 {
    let article = json!({"title": title, "body": format!("{title} body"), "category": category});
    let (status, created) = request(address, "POST", "/articles", Some(article)).await;
    assert_eq!(status, 201, "{created}");
    created["id"].as_i64().unwrap()
}

async fn index_sync_and_query(engine: &str) {
    let directory = tempfile::tempdir().unwrap();
    let running = start(directory.path(), engine).await;
    let address = running.http_addr();
    let async_id = post(address, "Rust async runtime", "news").await;
    post(address, "Rust error handling", "guide").await;
    post(address, "Cooking pasta", "news").await;

    search_until(
        address,
        "/articles/search?q=rust",
        &["Rust async runtime", "Rust error handling"],
    )
    .await;
    let news = search_until(
        address,
        "/articles/search?q=rust&category=news",
        &["Rust async runtime"],
    )
    .await;
    assert_eq!(news["total"], 1);
    let (status, invalid) =
        request(address, "GET", "/articles/search?q=rust&limit=5000", None).await;
    assert_eq!(
        (status, &invalid["error"]),
        (400, &json!("search_invalid_request"))
    );

    let (status, _) = request(address, "DELETE", &format!("/articles/{async_id}"), None).await;
    assert_eq!(status, 204);
    search_until(address, "/articles/search?q=rust", &["Rust error handling"]).await;
    running.shutdown().await.unwrap();

    let restarted = start(directory.path(), engine).await;
    let (_, results) = request(
        restarted.http_addr(),
        "GET",
        "/articles/search?q=rust",
        None,
    )
    .await;
    assert_eq!(
        titles(&results),
        ["Rust error handling"],
        "the index must hold the table after a restart"
    );
    restarted.shutdown().await.unwrap();
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn the_memory_engine_syncs_changes_and_rebuilds_from_the_table_on_start() {
    index_sync_and_query("memory").await;
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn switching_to_the_database_engine_needs_only_configuration() {
    index_sync_and_query("database").await;
}

/// `down` 之前写入的文章是见证：`up` 之后它不在了，新文章照常写入并能检索，说明表被删掉后重建成同一结构。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn the_migration_rolls_back_and_applies_again() {
    struct FullMigrator;

    #[async_trait]
    impl MigratorTrait for FullMigrator {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            let mut list = search_sync_migrations();
            list.extend(Migrator::migrations());
            list
        }
    }

    let directory = tempfile::tempdir().unwrap();
    let running = start(directory.path(), "database").await;
    post(running.http_addr(), "Rust before rollback", "news").await;
    running.shutdown().await.unwrap();

    let db = Database::connect(database_url(directory.path()))
        .await
        .unwrap();
    let manager = SchemaManager::new(&db);
    let total = FullMigrator::migrations().len();
    FullMigrator::down(&db, None).await.unwrap();
    assert!(!manager.has_table("articles").await.unwrap());
    assert_eq!(
        FullMigrator::get_pending_migrations(&db)
            .await
            .unwrap()
            .len(),
        total
    );
    FullMigrator::up(&db, None).await.unwrap();
    assert!(manager.has_table("articles").await.unwrap());
    assert!(
        FullMigrator::get_pending_migrations(&db)
            .await
            .unwrap()
            .is_empty()
    );
    db.close().await.unwrap();

    let restarted = start(directory.path(), "database").await;
    let address = restarted.http_addr();
    post(address, "Rust after rollback", "news").await;
    search_until(address, "/articles/search?q=rust", &["Rust after rollback"]).await;
    restarted.shutdown().await.unwrap();
}
