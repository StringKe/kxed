use super::{schema, store};
use kxed::config::ConfigLoader;
use kxed::plugins::seaorm::sea_orm::{Database, DatabaseConnection};
use kxed::tokio::io::{AsyncReadExt, AsyncWriteExt};
use kxed::tokio::net::TcpStream;

fn sqlite_url(directory: &tempfile::TempDir, file: &str) -> String {
    format!(
        "sqlite://{}?mode=rwc",
        directory.path().join(file).display()
    )
}

async fn database(directory: &tempfile::TempDir) -> DatabaseConnection {
    let db = Database::connect(sqlite_url(directory, "counters.sqlite"))
        .await
        .unwrap();
    schema::migrate(&db).await.unwrap();
    db
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn processes_starting_together_migrate_the_shared_database_once() {
    let directory = tempfile::tempdir().unwrap();
    let url = sqlite_url(&directory, "shared.sqlite");
    // 先建好文件并切到 WAL：几个连接池同时首次切 WAL 会直接 BUSY，与迁移无关。
    let db = Database::connect(url.as_str()).await.unwrap();
    let starts: Vec<_> = (0..4)
        .map(|_| {
            let url = url.clone();
            kxed::tokio::spawn(async move {
                let db = Database::connect(url).await.unwrap();
                schema::migrate(&db).await
            })
        })
        .collect();
    for start in starts {
        start.await.unwrap().unwrap();
    }
    schema::migrate(&db).await.unwrap();
    assert_eq!(store::read(&db, "fresh").await.unwrap(), None);
}

const F1: u64 = (1_000 << 32) | 1;
const F2: u64 = (1_001 << 32) | 1;

#[kxed::tokio::test]
async fn a_newer_fence_takes_over_and_the_predecessor_write_is_rejected() {
    let directory = tempfile::tempdir().unwrap();
    let db = database(&directory).await;
    assert_eq!(store::claim(&db, "c", F1).await.unwrap(), Some(0));
    assert!(store::commit(&db, "c", F1, 1).await.unwrap());
    assert_eq!(store::claim(&db, "c", F2).await.unwrap(), Some(1));
    assert!(
        !store::commit(&db, "c", F1, 5).await.unwrap(),
        "the predecessor wrote after the takeover"
    );
    assert_eq!(store::read(&db, "c").await.unwrap(), Some((1, F2)));
    assert_eq!(
        store::claim(&db, "c", F1).await.unwrap(),
        None,
        "an older activation reclaimed the row"
    );
    assert_eq!(
        store::claim(&db, "c", F2).await.unwrap(),
        Some(1),
        "the same activation must be able to reclaim"
    );
    assert!(store::commit(&db, "c", F2, 2).await.unwrap());
    assert_eq!(store::read(&db, "c").await.unwrap(), Some((2, F2)));
}

async fn request(address: std::net::SocketAddr, method: &str, path: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(address).await.unwrap();
    let head = format!("{method} {path} HTTP/1.1\r\nhost: localhost\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
    stream.write_all(head.as_bytes()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    let status = response
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    let body = response
        .split_once("\r\n\r\n")
        .map_or("", |(_, body)| body)
        .trim()
        .to_string();
    (status, body)
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn increments_through_http_persist_with_the_activation_fence() {
    let directory = tempfile::tempdir().unwrap();
    let url = sqlite_url(&directory, "app.sqlite");
    let mut loader = ConfigLoader::testing();
    for (path, value) in [
        ("database.url", url.as_str()),
        ("server.http.bind", "127.0.0.1:0"),
        ("server.tcp.bind", "127.0.0.1:0"),
        ("server.udp.bind", "127.0.0.1:0"),
        ("fabric.cluster.bind", "127.0.0.1:0"),
        ("fabric.gossip.bind", "127.0.0.1:0"),
    ] {
        loader = loader.with_override(path, value).unwrap();
    }
    let running = super::app(loader).unwrap().start().await.unwrap();
    let address = running.http_addr();
    let observer = Database::connect(url.as_str()).await.unwrap();
    assert_eq!(
        store::read(&observer, "visits").await.unwrap(),
        None,
        "start must create the table before any activation"
    );
    drop(observer);
    for expected in 1..=3 {
        assert_eq!(
            request(address, "POST", "/counters/visits").await,
            (200, expected.to_string())
        );
    }
    assert_eq!(
        request(address, "GET", "/counters/visits").await,
        (200, "3".to_string())
    );
    let too_long = "c".repeat(kxed::limits::MAX_RESIDENT_ID_BYTES + 1);
    let (status, body) = request(address, "POST", &format!("/counters/{too_long}")).await;
    assert_eq!(status, 400, "{body}");
    assert!(body.contains("resident_invalid_id"), "{body}");
    running.shutdown().await.unwrap();

    let db = Database::connect(url).await.unwrap();
    let (value, fence) = store::read(&db, "visits")
        .await
        .unwrap()
        .expect("the counter row exists");
    assert_eq!(value, 3);
    assert!(fence > 0, "the activation claimed the row with its fence");
}
