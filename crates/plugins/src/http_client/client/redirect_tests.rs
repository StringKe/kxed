//! 仅限公网目标时 `RedirectPolicy` 的逐跳判定。本机只有回环地址，首跳用按名覆盖解析的 `public.test` 代替公网上游，连接池走正式构造步骤。

use super::pool::{ClientPoolKey, variant_builder};
use super::{HttpClient, ProtocolRetryPolicy, RedirectPolicy, TargetFilter};
use crate::http_client::{HttpClientConfig, HttpClientError, HttpResponse};
use kxed_core::http::{Router, StatusCode, get, header};
use kxed_core::{CallFailure, FailureClass};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const QUICK: Duration = Duration::from_millis(500);

/// `/start` 跳到 `/hop`，`/hop` 跳到 `target`，`/admin` 是不该被跳到的内部页面。
struct Chain {
    port: u16,
    starts: Arc<AtomicUsize>,
    landed: Arc<AtomicUsize>,
}

impl Chain {
    async fn to(target: &str) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let target = target.replace("{port}", &port.to_string());
        let starts = Arc::new(AtomicUsize::new(0));
        let landed = Arc::new(AtomicUsize::new(0));
        let (start_hits, admin_hits) = (starts.clone(), landed.clone());
        let router = Router::new()
            .route(
                "/start",
                get(move || {
                    start_hits.fetch_add(1, Ordering::SeqCst);
                    async { (StatusCode::FOUND, [(header::LOCATION, "/hop")]) }
                }),
            )
            .route(
                "/hop",
                get(move || {
                    let target = target.clone();
                    async move { (StatusCode::FOUND, [(header::LOCATION, target)]) }
                }),
            )
            .route(
                "/admin",
                get(move || {
                    admin_hits.fetch_add(1, Ordering::SeqCst);
                    async { "internal" }
                }),
            );
        tokio::spawn(async move { serve_router(listener, router).await });
        Self {
            port,
            starts,
            landed,
        }
    }

    async fn get(
        &self,
        path: &str,
        redirect: RedirectPolicy,
        filter: TargetFilter,
    ) -> Result<HttpResponse, HttpClientError> {
        let settings = HttpClientConfig::default()
            .with_timeout(QUICK)
            .with_connect_timeout(QUICK);
        let mut client = HttpClient::new(&settings).unwrap();
        client.filter = filter;
        let key = ClientPoolKey {
            proxy_url: None,
            no_proxy: false,
            connect_timeout: QUICK,
            redirect,
            protocol_retry: ProtocolRetryPolicy::Default,
            public_only: true,
        };
        let built = variant_builder("kxed-test/1", &key, "GET test")
            .unwrap()
            .resolve("public.test", ([127, 0, 0, 1], self.port).into())
            .build()
            .unwrap();
        client.shared.variants.seed(key, built);
        client
            .get(&format!("http://public.test:{}{path}", self.port))
            .redirect(redirect)
            .retry(3, Duration::from_millis(10))
            .send()
            .await
    }

    fn hits(&self) -> (usize, usize) {
        (
            self.starts.load(Ordering::SeqCst),
            self.landed.load(Ordering::SeqCst),
        )
    }
}

fn assert_settled(error: &HttpClientError) {
    assert_eq!(error.class(), FailureClass::Settled);
    assert!(!error.may_have_executed());
}

async fn serve_router(listener: tokio::net::TcpListener, router: Router) {
    use kxed_core::http::{Body, Method, Request, extract::ConnectInfo, to_bytes};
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

#[tokio::test]
async fn a_later_hop_to_an_internal_target_is_rejected_and_not_retried() {
    for target in [
        "http://127.0.0.1:{port}/admin",
        "//127.1:{port}/admin",
        "http://2130706433:{port}/admin",
        "http://0x7f.0.0.1:{port}/admin",
        "http://017700000001:{port}/admin",
        "http://[::1]:{port}/admin",
        "http://[::ffff:127.0.0.1]:{port}/admin",
        "http://169.254.169.254/latest/meta-data",
        "http://[fd00:ec2::254]/latest/meta-data",
        "http://10.0.0.1/admin",
        "http://localhost:{port}/admin",
    ] {
        let chain = Chain::to(target).await;
        let error = chain
            .get(
                "/start",
                RedirectPolicy::Limited(5),
                TargetFilter::Requested,
            )
            .await
            .expect_err(target);
        assert!(
            matches!(error, HttpClientError::PrivateTarget { .. }),
            "{target}: {error}"
        );
        assert_settled(&error);
        assert_eq!(chain.hits(), (1, 0), "{target}");
    }
}

#[tokio::test]
async fn a_hop_rejected_by_the_setting_alone_reports_the_upstream() {
    let chain = Chain::to("http://127.0.0.1:{port}/admin").await;
    let error = chain
        .get(
            "/start",
            RedirectPolicy::Limited(5),
            TargetFilter::Configured,
        )
        .await
        .unwrap_err();
    assert!(
        matches!(error, HttpClientError::PrivateUpstream { .. }),
        "{error}"
    );
    assert_settled(&error);
    assert_eq!(chain.hits(), (1, 0));
}

#[tokio::test]
async fn named_hops_are_followed_up_to_the_limit() {
    let chain = Chain::to("http://public.test:{port}/admin").await;
    let response = chain
        .get(
            "/start",
            RedirectPolicy::Limited(2),
            TargetFilter::Requested,
        )
        .await
        .unwrap();
    assert_eq!((response.status(), chain.hits()), (StatusCode::OK, (1, 1)));

    let chain = Chain::to("http://public.test:{port}/admin").await;
    let error = chain
        .get(
            "/start",
            RedirectPolicy::Limited(1),
            TargetFilter::Requested,
        )
        .await
        .unwrap_err();
    assert!(matches!(error, HttpClientError::Transfer { .. }), "{error}");
    assert_eq!(chain.landed.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn an_unfollowed_internal_location_is_returned_to_the_caller() {
    let chain = Chain::to("http://127.0.0.1:{port}/admin").await;
    let response = chain
        .get("/hop", RedirectPolicy::None, TargetFilter::Requested)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(chain.hits(), (0, 0));
}
