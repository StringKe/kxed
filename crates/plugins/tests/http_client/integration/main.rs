mod circuit_probe;
mod classification;
mod config;
mod deadline;
mod decode;
mod fake;
mod in_flight;
mod lifecycle;
mod pacer_and_custom;
mod propagation;
mod redirect;
mod response_limit;
mod retry;
mod targets;

use kxed_core::http::{Router, StatusCode};
use kxed_plugins::http_client::{HttpClient, HttpClientConfig};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// 本机上游：每次请求先计数，第 n 次（从 1 起）回 `reply(n)`。
pub struct Upstream {
    pub base: String,
    hits: Arc<AtomicUsize>,
}

impl Upstream {
    pub async fn start<F>(reply: F) -> Self
    where
        F: Fn(usize) -> (StatusCode, String) + Clone + Send + Sync + 'static,
    {
        let hits = Arc::new(AtomicUsize::new(0));
        let counter = hits.clone();
        let router = Router::new().fallback(move || {
            let hit = counter.fetch_add(1, Ordering::SeqCst) + 1;
            let reply = reply.clone();
            async move { reply(hit) }
        });
        Self {
            base: serve(router).await,
            hits,
        }
    }

    /// 每次都回同一个状态与正文。
    pub async fn answering(status: StatusCode, body: &str) -> Self {
        let body = body.to_owned();
        Self::start(move |_| (status, body.clone())).await
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    pub fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }
}

pub async fn serve(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { serve_router(listener, router).await });
    format!("http://{address}")
}

async fn serve_router(listener: tokio::net::TcpListener, router: Router) {
    use kxed_core::http::{Body, Method, Request, extract::ConnectInfo, header, to_bytes};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let service = router.into_service();
    while let Ok((mut stream, peer)) = listener.accept().await {
        let service = service.clone();
        tokio::spawn(async move {
            let (mut buf, mut tmp) = (Vec::with_capacity(4096), [0u8; 4096]);
            let end = loop {
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos;
                }
                match stream.read(&mut tmp).await {
                    Ok(0) | Err(_) => return,
                    Ok(n) => buf.extend_from_slice(&tmp[..n]),
                }
            };
            let Ok(head) = std::str::from_utf8(&buf[..end]) else {
                return;
            };
            let mut lines = head.split("\r\n");
            let mut parts = lines.next().unwrap_or("").split_whitespace();
            let (Some(m), Some(target)) = (parts.next(), parts.next()) else {
                return;
            };
            let Ok(method) = Method::from_bytes(m.as_bytes()) else {
                return;
            };
            let is_head = method == Method::HEAD;
            let mut builder = Request::builder().method(method).uri(target);
            let (mut content_len, mut chunked) = (0usize, false);
            for line in lines {
                if let Some((k, v)) = line.split_once(':') {
                    let (k, v) = (k.trim(), v.trim());
                    if k.eq_ignore_ascii_case("content-length") {
                        content_len = v.parse().unwrap_or(0);
                    } else if k.eq_ignore_ascii_case("transfer-encoding")
                        && v.to_ascii_lowercase().contains("chunked")
                    {
                        chunked = true;
                    }
                    builder = builder.header(k, v);
                }
            }
            let mut rest = buf[end + 4..].to_vec();
            let body = if chunked {
                let mut decoded = Vec::new();
                loop {
                    let le = loop {
                        if let Some(p) = rest.windows(2).position(|w| w == b"\r\n") {
                            break p;
                        }
                        match stream.read(&mut tmp).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => rest.extend_from_slice(&tmp[..n]),
                        }
                    };
                    let Ok(s) = std::str::from_utf8(&rest[..le]) else {
                        return;
                    };
                    let Ok(sz) =
                        usize::from_str_radix(s.split(';').next().unwrap_or("").trim(), 16)
                    else {
                        return;
                    };
                    rest.drain(..le + 2);
                    if sz == 0 {
                        break;
                    }
                    while rest.len() < sz + 2 {
                        match stream.read(&mut tmp).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => rest.extend_from_slice(&tmp[..n]),
                        }
                    }
                    decoded.extend_from_slice(&rest[..sz]);
                    rest.drain(..sz + 2);
                }
                decoded
            } else {
                while rest.len() < content_len {
                    match stream.read(&mut tmp).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => rest.extend_from_slice(&tmp[..n]),
                    }
                }
                rest.truncate(content_len);
                rest
            };
            let Ok(mut req) = builder.body(Body::from(body)) else {
                return;
            };
            req.extensions_mut().insert(ConnectInfo(peer));
            let res = service.call(req).await;
            let status = res.status();
            let headers = res.headers().clone();
            let body_bytes = to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap_or_default();
            let mut out = format!(
                "HTTP/1.1 {} {}\r\n",
                status.as_u16(),
                status.canonical_reason().unwrap_or("")
            )
            .into_bytes();
            let mut has_len = false;
            for (k, v) in &headers {
                if k == header::TRANSFER_ENCODING || k == header::CONNECTION {
                    continue;
                }
                if k == header::CONTENT_LENGTH {
                    has_len = true;
                }
                out.extend_from_slice(k.as_str().as_bytes());
                out.extend_from_slice(b": ");
                out.extend_from_slice(v.as_bytes());
                out.extend_from_slice(b"\r\n");
            }
            if !has_len && status != StatusCode::NO_CONTENT && status != StatusCode::NOT_MODIFIED {
                out.extend_from_slice(
                    format!("content-length: {}\r\n", body_bytes.len()).as_bytes(),
                );
            }
            out.extend_from_slice(b"connection: close\r\n\r\n");
            if !is_head {
                out.extend_from_slice(&body_bytes);
            }
            let _ = stream.write_all(&out).await;
            let _ = stream.shutdown().await;
        });
    }
}

/// 端口 0 上不可能有监听者，连接立即失败；释放后的临时端口会被并行用例重新监听。
pub async fn refused_url() -> String {
    "http://127.0.0.1:0/".to_owned()
}

pub fn client(timeout: Duration) -> HttpClient {
    HttpClient::new(
        &HttpClientConfig::default()
            .with_timeout(timeout)
            .with_connect_timeout(timeout),
    )
    .unwrap()
}
