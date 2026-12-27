use super::HttpClient;
use super::retry::{MAX_RETRY_BACKOFF, jittered_backoff, retry_backoff_ceiling};
use crate::http_client::{HttpClientConfig, HttpClientError};
use bytes::Bytes;
use http_body_util::BodyExt;
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use std::collections::HashSet;
use std::convert::Infallible;
use std::time::Duration;

fn streaming_body(chunks: &'static [&'static [u8]]) -> reqwest::Body {
    let stream = futures_util::stream::iter(
        chunks
            .iter()
            .map(|chunk| Ok::<Bytes, std::io::Error>(Bytes::from_static(chunk))),
    );
    reqwest::Body::wrap_stream(stream)
}

async fn spawn_echo_server() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let io = TokioIo::new(stream);
            tokio::spawn(async move {
                let svc = service_fn(|req: Request<Incoming>| async move {
                    let bytes = req.into_body().collect().await.unwrap().to_bytes();
                    Ok::<_, Infallible>(Response::new(http_body_util::Full::new(bytes)))
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(io, svc)
                    .await;
            });
        }
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn single_attempt_sends_streaming_body_without_cloning() {
    let probe = reqwest::Client::new()
        .post("http://127.0.0.1:1/probe")
        .body(streaming_body(&[b"part-a", b"-part-b"]))
        .build()
        .unwrap();
    assert!(
        probe.try_clone().is_none(),
        "streaming body must be non-cloneable to prove zero-clone direct send"
    );

    let base_url = spawn_echo_server().await;
    let client =
        HttpClient::new(&HttpClientConfig::default().with_timeout(Duration::from_secs(2))).unwrap();

    let reply = client
        .post(&format!("{base_url}/upload"))
        .streaming_body(streaming_body(&[b"hello-", b"stream-", b"world"]))
        .receive_text()
        .await
        .unwrap();
    assert_eq!(reply, "hello-stream-world");
}

#[tokio::test]
async fn retried_streaming_body_is_rejected_fail_closed() {
    let client =
        HttpClient::new(&HttpClientConfig::default().with_timeout(Duration::from_secs(2))).unwrap();
    let error = client
        .post("http://127.0.0.1:1/upload")
        .streaming_body(streaming_body(&[b"chunk"]))
        .retry(2, Duration::from_millis(1))
        .send()
        .await
        .unwrap_err();
    assert!(
        matches!(
            error,
            HttpClientError::InvalidRequest { ref reason, .. }
                if reason.contains("streaming body cannot be replayed")
        ),
        "unexpected error: {error}"
    );
}

#[test]
fn exponential_backoff_grows_and_caps_at_max_retry_backoff() {
    let base = Duration::from_millis(100);
    assert_eq!(retry_backoff_ceiling(Duration::ZERO, 1), Duration::ZERO);
    assert_eq!(retry_backoff_ceiling(Duration::ZERO, 5), Duration::ZERO);
    assert_eq!(retry_backoff_ceiling(base, 1), Duration::from_millis(100));
    assert_eq!(retry_backoff_ceiling(base, 2), Duration::from_millis(200));
    assert_eq!(retry_backoff_ceiling(base, 3), Duration::from_millis(400));
    assert_eq!(retry_backoff_ceiling(base, 4), Duration::from_millis(800));
    assert_eq!(retry_backoff_ceiling(base, 10), MAX_RETRY_BACKOFF);
    assert_eq!(retry_backoff_ceiling(base, u32::MAX), MAX_RETRY_BACKOFF);
    assert_eq!(
        retry_backoff_ceiling(Duration::from_secs(60), 1),
        MAX_RETRY_BACKOFF
    );
}

#[test]
fn jittered_backoff_stays_within_equal_jitter_bounds_and_varies() {
    let base = Duration::from_millis(100);
    assert_eq!(jittered_backoff(Duration::ZERO, 1, 42), Duration::ZERO);

    for attempt in 1..=12 {
        let ceiling = retry_backoff_ceiling(base, attempt);
        let lower = ceiling / 2;
        assert_eq!(jittered_backoff(base, attempt, 0), lower);
        let mut distinct = HashSet::new();
        for seed in [0_u64, 1, 7, 13, 99, 1_234_567, u64::MAX] {
            let delay = jittered_backoff(base, attempt, seed);
            assert!(
                delay >= lower && delay <= ceiling,
                "attempt={attempt} seed={seed}: delay {delay:?} out of [{lower:?}, {ceiling:?}]"
            );
            distinct.insert(delay);
        }
        assert!(
            distinct.len() > 1,
            "attempt={attempt}: jitter should spread across multiple values"
        );
    }
}

#[cfg(feature = "testing")]
#[tokio::test]
async fn non_idempotent_methods_still_do_not_retry_on_500_or_timeout() {
    use crate::http_client::{FakeResponse, HttpFake, Method};

    let fake = HttpFake::new()
        .route(Method::POST, "https://orders.example/fail", |_| {
            FakeResponse::status(StatusCode::INTERNAL_SERVER_ERROR.as_u16())
        })
        .route(Method::PATCH, "https://orders.example/fail", |_| {
            FakeResponse::timeout()
        })
        .route(Method::GET, "https://orders.example/fail", |_| {
            FakeResponse::status(StatusCode::INTERNAL_SERVER_ERROR.as_u16())
        });
    let http = HttpClient::fake(&fake);

    let post_resp = http
        .post("https://orders.example/fail")
        .retry(3, Duration::from_millis(1))
        .send()
        .await
        .unwrap();
    assert_eq!(post_resp.status(), StatusCode::INTERNAL_SERVER_ERROR);

    let patch_err = http
        .patch("https://orders.example/fail")
        .retry(3, Duration::from_millis(1))
        .send()
        .await
        .unwrap_err();
    assert!(matches!(patch_err, HttpClientError::Timeout { .. }));

    let get_resp = http
        .get("https://orders.example/fail")
        .retry(3, Duration::from_millis(1))
        .send()
        .await
        .unwrap();
    assert_eq!(get_resp.status(), StatusCode::INTERNAL_SERVER_ERROR);

    let count = |method: Method| {
        fake.sent()
            .iter()
            .filter(|req| *req.method() == method)
            .count()
    };
    assert_eq!(count(Method::POST), 1);
    assert_eq!(count(Method::PATCH), 1);
    assert_eq!(count(Method::GET), 3);

    // 显式声明幂等后，POST 在 500 时允许按次数重发。
    let _ = http
        .post("https://orders.example/fail")
        .idempotent()
        .retry(3, Duration::from_millis(1))
        .send()
        .await
        .unwrap();
    assert_eq!(count(Method::POST), 4);
}
