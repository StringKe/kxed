//! 重发只看结局与幂等性：503、429、408 总是重发，其余 5xx 只在幂等时重发，其余 4xx 不重发，缺省只发一次。

use crate::{Upstream, client};
use kxed_core::http::StatusCode;
use kxed_plugins::http_client::{
    FakeResponse, HttpClient, HttpClientError, HttpFake, HttpRequest, Method,
};
use std::time::Duration;

const QUICK: Duration = Duration::from_millis(500);
const PAUSE: Duration = Duration::from_millis(1);

async fn hits_after(
    status: StatusCode,
    request: impl FnOnce(&str) -> HttpRequest,
) -> (usize, StatusCode) {
    let upstream = Upstream::answering(status, "").await;
    let response = request(&upstream.url("/orders")).send().await.unwrap();
    (upstream.hits(), response.status())
}

#[tokio::test]
async fn one_attempt_is_the_default() {
    let http = client(QUICK);
    let (hits, status) = hits_after(StatusCode::SERVICE_UNAVAILABLE, |url| http.get(url)).await;
    assert_eq!((hits, status), (1, StatusCode::SERVICE_UNAVAILABLE));
}

#[tokio::test]
async fn an_upstream_503_is_resent_for_every_method_until_attempts_run_out() {
    let http = client(QUICK);
    let get = hits_after(StatusCode::SERVICE_UNAVAILABLE, |url| {
        http.get(url).retry(3, PAUSE)
    })
    .await;
    let post = hits_after(StatusCode::SERVICE_UNAVAILABLE, |url| {
        http.post(url).retry(3, PAUSE)
    })
    .await;
    assert_eq!(get, (3, StatusCode::SERVICE_UNAVAILABLE));
    assert_eq!(post, (3, StatusCode::SERVICE_UNAVAILABLE));
}

#[tokio::test]
async fn other_5xx_are_resent_only_for_idempotent_requests() {
    let http = client(QUICK);
    let error = StatusCode::INTERNAL_SERVER_ERROR;
    assert_eq!(
        hits_after(error, |url| http.get(url).retry(3, PAUSE))
            .await
            .0,
        3
    );
    assert_eq!(
        hits_after(error, |url| http.put(url).retry(3, PAUSE))
            .await
            .0,
        3
    );
    assert_eq!(
        hits_after(error, |url| http.post(url).retry(3, PAUSE))
            .await
            .0,
        1
    );
    assert_eq!(
        hits_after(error, |url| http.patch(url).retry(3, PAUSE))
            .await
            .0,
        1
    );
    let keyed = |url: &str| {
        http.post(url)
            .header("idempotency-key", "order-7")
            .idempotent()
            .retry(3, PAUSE)
    };
    assert_eq!(hits_after(error, keyed).await.0, 3);
}

#[tokio::test]
async fn settled_4xx_are_never_resent() {
    let http = client(QUICK);
    let (hits, status) = hits_after(StatusCode::CONFLICT, |url| {
        http.put(url).idempotent().retry(3, PAUSE)
    })
    .await;
    assert_eq!((hits, status), (1, StatusCode::CONFLICT));
}

#[tokio::test]
async fn a_429_or_408_is_resent_for_every_method() {
    let http = client(QUICK);
    for status in [StatusCode::TOO_MANY_REQUESTS, StatusCode::REQUEST_TIMEOUT] {
        let post = hits_after(status, |url| http.post(url).retry(3, PAUSE)).await;
        assert_eq!(post, (3, status));
    }
}

/// `Retry-After` 比一次尝试的期限还长时不在本次调用里等：返回 429，由 Task 级重试或调用方决定。
#[tokio::test]
async fn a_retry_after_longer_than_an_attempt_stops_the_retries() {
    let fake = HttpFake::new().route(Method::GET, "https://api.example.com/*", |_| {
        FakeResponse::status(429).header("retry-after", "3600")
    });
    let response = HttpClient::fake(&fake)
        .get("https://api.example.com/rate")
        .timeout(QUICK)
        .retry(3, PAUSE)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    fake.assert_sent_count(1);
}

#[tokio::test]
async fn a_short_retry_after_is_waited_out_and_resent() {
    let fake = HttpFake::new().route(Method::GET, "https://api.example.com/*", |_| {
        FakeResponse::status(429).header("retry-after", "0")
    });
    HttpClient::fake(&fake)
        .get("https://api.example.com/rate")
        .retry(2, PAUSE)
        .send()
        .await
        .unwrap();
    fake.assert_sent_count(2);
}

#[tokio::test]
async fn a_recovered_upstream_ends_the_retries_with_its_answer() {
    let upstream = Upstream::start(|hit| match hit {
        1 | 2 => (StatusCode::SERVICE_UNAVAILABLE, String::new()),
        _ => (StatusCode::OK, r#"{"usd":7.1}"#.to_owned()),
    })
    .await;
    let rate: serde_json::Value = client(QUICK)
        .get(&upstream.url("/rate"))
        .retry(5, PAUSE)
        .receive_json()
        .await
        .unwrap();
    assert_eq!(rate["usd"], 7.1);
    assert_eq!(upstream.hits(), 3);
}

#[tokio::test]
async fn a_refused_connection_is_resent_because_nothing_was_sent() {
    let fake = HttpFake::new().route(Method::POST, "https://pay.example.com/*", |_| {
        FakeResponse::connect_failure()
    });
    let error = HttpClient::fake(&fake)
        .post("https://pay.example.com/charges")
        .retry(3, PAUSE)
        .send()
        .await
        .unwrap_err();
    assert!(matches!(error, HttpClientError::Connect { .. }), "{error}");
    fake.assert_sent_count(3);
}

#[tokio::test]
async fn a_timeout_is_resent_only_for_idempotent_requests() {
    let fake = HttpFake::new()
        .route(Method::GET, "https://pay.example.com/*", |_| {
            FakeResponse::timeout()
        })
        .route(Method::POST, "https://pay.example.com/*", |_| {
            FakeResponse::timeout()
        });
    let http = HttpClient::fake(&fake);
    http.get("https://pay.example.com/charges/7")
        .retry(3, PAUSE)
        .send()
        .await
        .unwrap_err();
    http.post("https://pay.example.com/charges")
        .retry(3, PAUSE)
        .send()
        .await
        .unwrap_err();
    let count = |method: Method| {
        fake.sent()
            .iter()
            .filter(|sent| *sent.method() == method)
            .count()
    };
    assert_eq!((count(Method::GET), count(Method::POST)), (3, 1));
}
