//! HttpFake 按注册顺序拦截、记录每一次发出，漏网请求缺省失败而不是发到网络，`allow_stray` 之后才放行。

use crate::Upstream;
use kxed_core::http::StatusCode;
use kxed_core::{AppErr, CallFailure, FailureClass};
use kxed_plugins::http_client::{FakeResponse, HttpClient, HttpClientError, HttpFake, Method};
use serde_json::{Value, json};

#[tokio::test]
async fn a_route_answers_and_the_request_is_recorded_with_query_and_body() {
    let fake = HttpFake::new().route(Method::POST, "https://pay.example.com/charges*", |sent| {
        let order: Value = sent.json().unwrap();
        FakeResponse::json(&json!({ "charged": order["amount"].clone() })).with_status(201)
    });
    let http = HttpClient::fake(&fake);
    fake.assert_nothing_sent();
    let reply: Value = http
        .post("https://pay.example.com/charges")
        .query(&[("currency", "usd")])
        .json(&json!({ "amount": 42 }))
        .receive_json()
        .await
        .unwrap();
    assert_eq!(reply, json!({ "charged": 42 }));
    fake.assert_sent_count(1);
    fake.assert_sent(|sent| sent.is(Method::POST, "https://pay.example.com/charges?currency=usd"));
    fake.assert_not_sent(|sent| sent.is(Method::GET, "*"));
    let sent = fake.sent();
    assert_eq!(sent[0].header("content-type"), Some("application/json"));
    assert_eq!(sent[0].json::<Value>().unwrap(), json!({ "amount": 42 }));
}

#[tokio::test]
async fn form_bodies_are_recorded_as_sent() {
    let fake = HttpFake::new().route(Method::POST, "https://sms.example.com/*", |_| {
        FakeResponse::text("queued")
    });
    let body = HttpClient::fake(&fake)
        .post("https://sms.example.com/send")
        .form(&[("to", "+15550100"), ("text", "hi there")])
        .receive_text()
        .await
        .unwrap();
    assert_eq!(body, "queued");
    assert_eq!(fake.sent()[0].text(), "to=%2B15550100&text=hi+there");
}

#[tokio::test]
async fn the_first_matching_route_wins_and_the_method_must_match() {
    let fake = HttpFake::new()
        .route(Method::GET, "https://api.example.com/rate", |_| {
            FakeResponse::text("exact")
        })
        .route(Method::GET, "https://api.example.com/*", |_| {
            FakeResponse::text("any")
        });
    let http = HttpClient::fake(&fake);
    assert_eq!(
        http.get("https://api.example.com/rate")
            .receive_text()
            .await
            .unwrap(),
        "exact"
    );
    assert_eq!(
        http.get("https://api.example.com/other")
            .receive_text()
            .await
            .unwrap(),
        "any"
    );
    let error = http
        .post("https://api.example.com/rate")
        .send()
        .await
        .unwrap_err();
    assert!(matches!(error, HttpClientError::Stray { .. }), "{error}");
}

#[tokio::test]
async fn a_stray_request_fails_settled_with_500_and_is_still_recorded() {
    let fake = HttpFake::new();
    let error = HttpClient::fake(&fake)
        .get("https://unlisted.example.com/v1")
        .send()
        .await
        .unwrap_err();
    assert_eq!(
        (error.class(), error.may_have_executed()),
        (FailureClass::Settled, false)
    );
    let app = AppErr::from(error);
    assert_eq!(
        (app.status().as_u16(), app.code()),
        (500, Some("http_client_fake_route_not_found"))
    );
    fake.assert_sent(|sent| sent.is(Method::GET, "https://unlisted.example.com/v1"));
}

#[tokio::test]
async fn with_allow_stray_an_unmatched_request_reaches_the_network() {
    let upstream = Upstream::answering(StatusCode::OK, "real").await;
    let fake = HttpFake::new()
        .route(Method::GET, "https://api.example.com/*", |_| {
            FakeResponse::text("faked")
        })
        .allow_stray();
    let body = HttpClient::fake(&fake)
        .get(&upstream.url("/ping"))
        .receive_text()
        .await
        .unwrap();
    assert_eq!((body.as_str(), upstream.hits()), ("real", 1));
    fake.assert_sent_count(1);
}

#[tokio::test]
async fn a_faked_status_is_classified_like_a_real_one() {
    let fake = HttpFake::new()
        .route(Method::POST, "https://api.example.com/orders", |_| {
            FakeResponse::json(&json!({ "error": "invalid" })).with_status(422)
        })
        .route(Method::GET, "https://api.example.com/orders/*", |_| {
            FakeResponse::status(503).header("retry-after", "1")
        });
    let http = HttpClient::fake(&fake);
    let rejected = http
        .post("https://api.example.com/orders")
        .receive_json::<Value>()
        .await
        .unwrap_err();
    assert_eq!(
        rejected.response().unwrap().json::<Value>().unwrap(),
        json!({ "error": "invalid" })
    );
    let rejected = AppErr::from(rejected);
    assert_eq!(
        (rejected.status(), rejected.code()),
        (StatusCode::BAD_GATEWAY, Some("http_client_rejected"))
    );
    let busy = http
        .get("https://api.example.com/orders/7")
        .send()
        .await
        .unwrap();
    assert_eq!(
        (busy.status(), busy.header("retry-after")),
        (StatusCode::SERVICE_UNAVAILABLE, Some("1"))
    );
}
