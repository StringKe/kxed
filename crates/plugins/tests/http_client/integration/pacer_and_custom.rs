//! 覆盖 H1：按请求覆写重定向策略、动态代理池 fail-closed、multipart 上传、`parse_retry_after`、多维 `OutboundPacer` 与 `TargetCircuitBreaker`。

use super::{client, serve, Upstream};
use axum::body::Bytes;
use axum::http::header::{CONTENT_TYPE, LOCATION};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::Router;
use kxed_plugins::http_client::{
    parse_retry_after, AimdConfig, CircuitBreakerConfig, CircuitState, FakeResponse, HttpClient,
    HttpClientError, HttpFake, Method, MultipartForm, OutboundPacer, PacerConstraint,
    PacerDecision, PacerPriority, RedirectPolicy, TargetCircuitBreaker,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[tokio::test]
async fn request_can_override_redirect_policy_to_none_or_limited() {
    let other = Upstream::answering(StatusCode::OK, "cross-origin-ok").await;
    let other_url = other.url("/landing");
    let first = serve(
        Router::new()
            .route(
                "/same",
                get(|| async { (StatusCode::FOUND, [(LOCATION, "/final")], "") }),
            )
            .route("/final", get(|| async { (StatusCode::OK, "same-final") }))
            .route(
                "/cross",
                get(move || {
                    let target = other_url.clone();
                    async move { (StatusCode::FOUND, [(LOCATION, target)], "") }
                }),
            ),
    )
    .await;

    let http = client(Duration::from_secs(2));
    let no_follow = http
        .get(&format!("{first}/same"))
        .redirect(RedirectPolicy::None)
        .send()
        .await
        .unwrap();
    assert_eq!(no_follow.status(), StatusCode::FOUND);

    let limited = http
        .get(&format!("{first}/cross"))
        .redirect(RedirectPolicy::Limited(3))
        .send()
        .await
        .unwrap();
    assert_eq!(limited.status(), StatusCode::OK);
    assert_eq!(limited.text(), "cross-origin-ok");
}

#[tokio::test]
async fn invalid_proxy_and_proxy_with_only_public_targets_fail_closed() {
    let http = client(Duration::from_secs(2));
    let err = http
        .get("http://127.0.0.1:9/test")
        .proxy("not-a-valid-proxy")
        .send()
        .await
        .unwrap_err();
    assert!(
        matches!(err, HttpClientError::InvalidRequest { .. }),
        "{err}"
    );

    let conflict = http
        .only_public_targets()
        .get("https://93.184.216.34/test")
        .proxy("http://127.0.0.1:8888")
        .send()
        .await
        .unwrap_err();
    assert!(
        matches!(conflict, HttpClientError::InvalidRequest { .. }),
        "{conflict}"
    );
}

#[tokio::test]
async fn multipart_upload_sends_valid_form_and_works_with_fake() {
    let server = serve(Router::new().route(
        "/upload",
        post(|headers: HeaderMap, body: Bytes| async move {
            let ct = headers
                .get(CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_owned();
            let text = String::from_utf8_lossy(&body).into_owned();
            (StatusCode::OK, format!("{ct}\n{text}"))
        }),
    ))
    .await;

    let form = MultipartForm::new().text("chat_id", "12345").file(
        "doc",
        "report.txt",
        Some("text/plain"),
        b"hello-world".as_slice(),
    );

    let reply = client(Duration::from_secs(2))
        .post(&format!("{server}/upload"))
        .multipart(form.clone())
        .receive_text()
        .await
        .unwrap();
    assert!(reply.starts_with("multipart/form-data; boundary=kxedform"));
    assert!(reply.contains("name=\"chat_id\"\r\n\r\n12345\r\n"));
    assert!(reply.contains("name=\"doc\"; filename=\"report.txt\""));
    assert!(reply.contains("hello-world"));

    let fake = HttpFake::new().route(Method::POST, "https://upload.example/*", |_| {
        FakeResponse::text("uploaded")
    });
    let fake_http = HttpClient::fake(&fake);
    let text = fake_http
        .post("https://upload.example/files")
        .multipart(form)
        .receive_text()
        .await
        .unwrap();
    assert_eq!(text, "uploaded");
    fake.assert_sent(|req| {
        req.header("content-type")
            .is_some_and(|v| v.starts_with("multipart/form-data; boundary="))
            && req.text().contains("hello-world")
    });
}

#[test]
fn parse_retry_after_handles_seconds_and_http_date() {
    assert_eq!(parse_retry_after("12"), Some(Duration::from_secs(12)));
    assert_eq!(parse_retry_after(" 0 "), Some(Duration::ZERO));
    assert_eq!(
        parse_retry_after("Wed, 21 Oct 2015 07:28:00 GMT"),
        Some(Duration::ZERO)
    );
    assert_eq!(parse_retry_after("not-a-date"), None);
}

#[test]
fn pacer_enforces_all_or_nothing_priority_aimd_and_quota_tightening() {
    let pacer = OutboundPacer::with_aimd(
        AimdConfig::default()
            .with_min_scale(0.25)
            .with_decrease_factor(0.5)
            .with_increase_step(0.1)
            .with_recover_interval(Duration::from_secs(5)),
    );
    let t0 = Instant::now();

    let bot_rule = PacerConstraint::min_interval("bot", "b1", Duration::from_millis(50));
    let chat_rule = PacerConstraint::min_interval("chat", "c1", Duration::from_secs(1));
    assert_eq!(
        pacer.try_acquire_at(
            &[bot_rule.clone(), chat_rule.clone()],
            PacerPriority::Foreground,
            t0
        ),
        PacerDecision::Allowed
    );

    let blocked = pacer.try_acquire_at(
        &[
            PacerConstraint::min_interval("bot", "b2", Duration::from_millis(50)),
            chat_rule.clone(),
        ],
        PacerPriority::Foreground,
        t0 + Duration::from_millis(100),
    );
    assert!(matches!(blocked, PacerDecision::Wait { .. }));
    // 前一次因 chat 被拒，b2 不得被误扣。
    assert_eq!(
        pacer.try_acquire_at(
            &[PacerConstraint::min_interval(
                "bot",
                "b2",
                Duration::from_millis(50)
            )],
            PacerPriority::Foreground,
            t0 + Duration::from_millis(100),
        ),
        PacerDecision::Allowed
    );

    // 令牌桶前台预留份额：burst=4，默认预留 ceil(4*0.35)=2 给前台。
    let bucket = PacerConstraint::token_bucket("merchant", "m1", 1.0, 4.0);
    assert_eq!(
        pacer.try_acquire_at(std::slice::from_ref(&bucket), PacerPriority::Background, t0),
        PacerDecision::Allowed
    );
    assert_eq!(
        pacer.try_acquire_at(std::slice::from_ref(&bucket), PacerPriority::Background, t0),
        PacerDecision::Allowed
    );
    assert!(matches!(
        pacer.try_acquire_at(std::slice::from_ref(&bucket), PacerPriority::Background, t0),
        PacerDecision::Wait { .. }
    ));
    assert_eq!(
        pacer.try_acquire_at(std::slice::from_ref(&bucket), PacerPriority::Foreground, t0),
        PacerDecision::Allowed
    );

    // 429 单调冷却与 AIMD 降速/恢复。
    pacer.record_cooldown_at("merchant", "m1", Duration::from_secs(10), t0);
    pacer.record_cooldown_at("merchant", "m1", Duration::from_secs(2), t0);
    assert!(pacer.current_scale("merchant", "m1") <= 0.5);
    assert!(matches!(
        pacer.try_acquire_at(
            std::slice::from_ref(&bucket),
            PacerPriority::Foreground,
            t0 + Duration::from_secs(5)
        ),
        PacerDecision::Wait { .. }
    ));
    pacer.record_success_at("merchant", "m1", t0 + Duration::from_secs(12));
    assert!(pacer.current_scale("merchant", "m1") > 0.25);

    // 上游配额校准：同窗只收紧不抬高。
    pacer.calibrate_quota_at("vendor", "v1", 2.0, Duration::from_secs(30), t0);
    pacer.calibrate_quota_at("vendor", "v1", 10.0, Duration::from_secs(30), t0);
    let sw = PacerConstraint::sliding_window("vendor", "v1", Duration::from_secs(10), 100);
    assert_eq!(
        pacer.try_acquire_at(std::slice::from_ref(&sw), PacerPriority::Foreground, t0),
        PacerDecision::Allowed
    );
    assert_eq!(
        pacer.try_acquire_at(std::slice::from_ref(&sw), PacerPriority::Foreground, t0),
        PacerDecision::Allowed
    );
    assert!(matches!(
        pacer.try_acquire_at(&[sw], PacerPriority::Foreground, t0),
        PacerDecision::Wait { .. }
    ));
}

#[tokio::test]
async fn target_circuit_breaker_opens_and_recovers_with_http_request() {
    let breaker = Arc::new(TargetCircuitBreaker::new(
        CircuitBreakerConfig::default()
            .with_failure_threshold(2)
            .with_open_duration(Duration::from_millis(120))
            .with_half_open_max_probes(1)
            .with_success_threshold(1),
    ));

    let fake = HttpFake::new()
        .route(Method::GET, "https://flaky.example/fail", |_| {
            FakeResponse::status(503)
        })
        .route(Method::GET, "https://flaky.example/ok", |_| {
            FakeResponse::text("ok")
        });
    let http = HttpClient::fake(&fake);

    for _ in 0..2 {
        let resp = http
            .get("https://flaky.example/fail")
            .with_circuit_breaker(Arc::clone(&breaker), "flaky")
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    }
    assert!(matches!(breaker.state("flaky"), CircuitState::Open { .. }));

    let blocked = http
        .get("https://flaky.example/ok")
        .with_circuit_breaker(Arc::clone(&breaker), "flaky")
        .send()
        .await
        .unwrap_err();
    assert!(matches!(blocked, HttpClientError::CircuitOpen { .. }));
    assert!(blocked.retry_after().is_some());

    tokio::time::sleep(Duration::from_millis(140)).await;
    let recovered = http
        .get("https://flaky.example/ok")
        .with_circuit_breaker(Arc::clone(&breaker), "flaky")
        .receive_text()
        .await
        .unwrap();
    assert_eq!(recovered, "ok");
    assert_eq!(breaker.state("flaky"), CircuitState::Closed);
}
