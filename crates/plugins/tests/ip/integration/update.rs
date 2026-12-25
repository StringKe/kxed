//! `ip.update`：本机 HTTP 服务下发新库，校验通过后原子替换内存与磁盘库；非合法 MMDB 或非 2xx 响应保留现用库且不改动文件。

use crate::support::{COUNTRY, ENTERPRISE, fixture};
use kxed_core::http::body::{Body, to_bytes};
use kxed_core::http::extract::ConnectInfo;
use kxed_core::http::middleware::BoxHttpService;
use kxed_core::http::{HeaderName, HeaderValue, Method, Request, Router, StatusCode, Uri, get};
use kxed_core::testing::{EVENT_LIMIT, PluginHarness, RunningPluginHarness};
use kxed_plugins::client_meta::{ClientMetaPlugin, IpDatabase};
use kxed_plugins::http_client::HttpClientPlugin;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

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
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(serve_router(listener, routes));
    (format!("http://{address}/db.mmdb"), hits)
}

async fn serve_router(listener: TcpListener, router: Router) {
    let service = router.into_service();
    while let Ok((stream, peer)) = listener.accept().await {
        let service = service.clone();
        tokio::spawn(async move {
            let _ = handle_connection(stream, peer, service).await;
        });
    }
}

async fn handle_connection(
    stream: TcpStream,
    peer: SocketAddr,
    service: BoxHttpService,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).await? == 0 {
        return Ok(());
    }
    let mut parts = request_line
        .trim_end_matches(['\r', '\n'])
        .split_whitespace();
    let (Some(method_str), Some(target_str)) = (parts.next(), parts.next()) else {
        return Ok(());
    };
    let (Ok(method), Ok(uri)) = (method_str.parse::<Method>(), target_str.parse::<Uri>()) else {
        return Ok(());
    };

    let mut builder = Request::builder().method(method).uri(uri);
    let mut content_length = 0usize;
    let mut is_chunked = false;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).await? == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            let name = name.trim();
            let value = value.trim();
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.parse().unwrap_or(0);
            } else if name.eq_ignore_ascii_case("transfer-encoding")
                && value.to_ascii_lowercase().contains("chunked")
            {
                is_chunked = true;
            }
            if let (Ok(hname), Ok(hval)) =
                (HeaderName::try_from(name), HeaderValue::from_str(value))
            {
                builder = builder.header(hname, hval);
            }
        }
    }

    let body_bytes = if is_chunked {
        read_chunked_body(&mut reader).await?
    } else if content_length > 0 {
        let mut buf = vec![0u8; content_length];
        reader.read_exact(&mut buf).await?;
        buf
    } else {
        Vec::new()
    };

    let Ok(mut req) = builder.body(Body::from(body_bytes)) else {
        return Ok(());
    };
    req.extensions_mut().insert(ConnectInfo(peer));

    let response = service.call(req).await;
    let (res_parts, res_body) = response.into_parts();
    let payload = to_bytes(res_body, usize::MAX).await.unwrap_or_default();
    let status = res_parts.status;
    let reason = status.canonical_reason().unwrap_or("");

    let mut head = format!("HTTP/1.1 {} {}\r\n", status.as_u16(), reason);
    for (name, value) in &res_parts.headers {
        let key = name.as_str();
        if key.eq_ignore_ascii_case("content-length")
            || key.eq_ignore_ascii_case("connection")
            || key.eq_ignore_ascii_case("transfer-encoding")
        {
            continue;
        }
        if let Ok(val) = value.to_str() {
            head.push_str(key);
            head.push_str(": ");
            head.push_str(val);
            head.push_str("\r\n");
        }
    }
    head.push_str(&format!(
        "content-length: {}\r\nconnection: close\r\n\r\n",
        payload.len()
    ));

    let mut stream = reader.into_inner();
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(&payload).await?;
    stream.flush().await
}

async fn read_chunked_body<R: AsyncBufReadExt + Unpin>(reader: &mut R) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let mut size_line = String::new();
        if reader.read_line(&mut size_line).await? == 0 {
            break;
        }
        let hex = size_line
            .trim_end_matches(['\r', '\n'])
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let size = usize::from_str_radix(hex, 16).unwrap_or(0);
        if size == 0 {
            loop {
                let mut trailer = String::new();
                if reader.read_line(&mut trailer).await? == 0
                    || trailer.trim_end_matches(['\r', '\n']).is_empty()
                {
                    break;
                }
            }
            break;
        }
        let start = out.len();
        out.resize(start + size, 0);
        reader.read_exact(&mut out[start..]).await?;
        let mut crlf = [0u8; 2];
        reader.read_exact(&mut crlf).await?;
    }
    Ok(out)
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
