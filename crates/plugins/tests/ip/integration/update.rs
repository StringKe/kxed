//! `ip.update`：本机 HTTP 服务下发新库，校验通过后原子替换内存与磁盘库；非合法 MMDB 或非 2xx 响应保留现用库且不改动文件。

use crate::support::{fixture, COUNTRY, ENTERPRISE};
use axum::http::StatusCode;
use axum::routing::get;
use axum::Router;
use kxed_core::testing::{PluginHarness, RunningPluginHarness, EVENT_LIMIT};
use kxed_plugins::http_client::HttpClientPlugin;
use kxed_plugins::client_meta::{ClientMetaPlugin, IpDatabase};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

const POLL: Duration = Duration::from_millis(5);

/// 起一个本机服务，`/db.mmdb` 每次回 `reply`，并记下被请求的次数。
async fn mirror(reply: (StatusCode, Vec<u8>)) -> (String, Arc<AtomicUsize>) {
    let hits = Arc::new(AtomicUsize::new(0));
    let counting = hits.clone();
    let routes = Router::new().route(
        "/db.mmdb",
        get(move || {
            counting.fetch_add(1, Ordering::SeqCst);
            let reply = reply.clone();
            async move { reply }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    (format!("http://{address}/db.mmdb"), hits)
}

fn installed_copy(dir: &Path) -> PathBuf {
    let path = dir.join("current.mmdb");
    std::fs::copy(fixture(COUNTRY), &path).unwrap();
    path
}

async fn boot(path: &Path, url: &str) -> RunningPluginHarness {
    PluginHarness::new()
        .config_override("client_meta.ip.database", path)
        .config_override("client_meta.ip.update.url", url)
        .config_override("client_meta.ip.update.interval", "10ms")
        .plugin(HttpClientPlugin::new())
        .plugin(ClientMetaPlugin::new())
        .boot()
        .await
        .unwrap()
}

#[tokio::test]
async fn a_valid_download_replaces_the_database_in_memory_and_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let path = installed_copy(dir.path());
    let newer = std::fs::read(fixture(ENTERPRISE)).unwrap();
    let (url, _) = mirror((StatusCode::OK, newer.clone())).await;
    let mut running = boot(&path, &url).await;
    let database = running.require_state::<IpDatabase>().unwrap();
    assert_eq!(database.database_type(), "GeoIP2-Country");
    tokio::time::timeout(EVENT_LIMIT, async {
        while database.database_type() != "GeoIP2-Enterprise" {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("the update installs the downloaded database");
    let region = database
        .lookup("74.209.24.1".parse().unwrap())
        .unwrap()
        .and_then(|info| info.region);
    assert_eq!(region.as_deref(), Some("NY"));
    assert_eq!(std::fs::read(&path).unwrap(), newer);
    drop(database);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_broken_or_failed_download_keeps_the_current_database() {
    let original = std::fs::read(fixture(COUNTRY)).unwrap();
    for reply in [
        (StatusCode::OK, b"not a MaxMind DB".to_vec()),
        (StatusCode::NOT_FOUND, Vec::new()),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = installed_copy(dir.path());
        let (url, hits) = mirror(reply.clone()).await;
        let mut running = boot(&path, &url).await;
        tokio::time::timeout(EVENT_LIMIT, async {
            while hits.load(Ordering::SeqCst) < 3 {
                tokio::time::sleep(POLL).await;
            }
        })
        .await
        .expect("the update keeps polling the mirror");
        let database = running.require_state::<IpDatabase>().unwrap();
        assert_eq!(database.database_type(), "GeoIP2-Country", "{:?}", reply.0);
        drop(database);
        running.shutdown().await.unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), original);
        // 停机时可能还有一次校验在 blocking 线程里收尾，它丢弃临时文件后目录里只剩当前库。
        tokio::time::timeout(EVENT_LIMIT, async {
            while std::fs::read_dir(dir.path()).unwrap().count() > 1 {
                tokio::time::sleep(POLL).await;
            }
        })
        .await
        .expect("a rejected download leaves no staged file");
    }
}
