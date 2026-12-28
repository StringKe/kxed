//! 验证半开探测名额回收与上游健康上报解耦：中性失败（TooLarge）、拒绝、取消、早退均归还名额。

use crate::{client, serve};
use kxed_core::http::{Router, StatusCode, get};
use kxed_plugins::http_client::{
    CircuitBreakerConfig, CircuitState, FakeResponse, HttpClient, HttpClientError, HttpFake,
    Method, TargetCircuitBreaker,
};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Notify;

#[test]
fn controllable_clock_releases_probe_slot_on_neutral_drop_and_failure() {
    let breaker = TargetCircuitBreaker::new(
        CircuitBreakerConfig::default()
            .with_failure_threshold(2)
            .with_open_duration(Duration::from_millis(200))
            .with_half_open_max_probes(1)
            .with_success_threshold(2),
    );
    let t0 = Instant::now();

    // 连续 2 次失败进入 Open。
    let p1 = breaker.check_at("svc", t0).unwrap();
    p1.record_failure_at(t0);
    let p2 = breaker.check_at("svc", t0).unwrap();
    p2.record_failure_at(t0);
    assert_eq!(
        breaker.state_at("svc", t0),
        CircuitState::Open {
            retry_after: Duration::from_millis(200)
        }
    );
    assert_eq!(
        breaker
            .check_at("svc", t0 + Duration::from_millis(199))
            .err(),
        Some(Duration::from_millis(1))
    );

    // 到达 open_duration 进入 HalfOpen，占位期间第二个请求被拒。
    let t1 = t0 + Duration::from_millis(200);
    let probe_neutral = breaker.check_at("svc", t1).unwrap();
    assert_eq!(breaker.state_at("svc", t1), CircuitState::HalfOpen);
    assert_eq!(
        breaker.check_at("svc", t1).err(),
        Some(Duration::from_millis(200))
    );

    // 中性释放（如 TooLarge）：不计入上游失败，且立即归还探测名额。
    probe_neutral.release();
    assert_eq!(breaker.state_at("svc", t1), CircuitState::HalfOpen);

    // 取消/早退（直接 Drop）：同样不计入上游失败，且立即归还探测名额。
    {
        let _probe_dropped = breaker.check_at("svc", t1).unwrap();
        assert_eq!(
            breaker.check_at("svc", t1).err(),
            Some(Duration::from_millis(200))
        );
    }
    assert_eq!(breaker.state_at("svc", t1), CircuitState::HalfOpen);

    // 半开探测真正失败：按可控时钟重新进入 Open 200ms。
    let t2 = t1 + Duration::from_millis(10);
    let probe_fail = breaker.check_at("svc", t2).unwrap();
    probe_fail.record_failure_at(t2);
    assert_eq!(
        breaker
            .check_at("svc", t2 + Duration::from_millis(199))
            .err(),
        Some(Duration::from_millis(1))
    );

    // 再次进入 HalfOpen，连续 2 次成功关闭熔断器。
    let t3 = t2 + Duration::from_millis(200);
    let ok1 = breaker.check_at("svc", t3).unwrap();
    ok1.record_success();
    assert_eq!(breaker.state_at("svc", t3), CircuitState::HalfOpen);
    let ok2 = breaker.check_at("svc", t3).unwrap();
    ok2.record_success();
    assert_eq!(breaker.state_at("svc", t3), CircuitState::Closed);
}

#[test]
fn stale_half_open_permit_does_not_corrupt_newer_epoch() {
    let breaker = TargetCircuitBreaker::new(
        CircuitBreakerConfig::default()
            .with_failure_threshold(1)
            .with_open_duration(Duration::from_millis(100))
            .with_half_open_max_probes(1)
            .with_success_threshold(1),
    );
    let t0 = Instant::now();
    breaker.record_failure_at("svc", t0);

    // 纪元 1 获取探测令牌，随后外部直接触发失败重开。
    let t1 = t0 + Duration::from_millis(100);
    let stale_permit = breaker.check_at("svc", t1).unwrap();
    breaker.record_failure_at("svc", t1);

    // 纪元 2 获取新的探测令牌。
    let t2 = t1 + Duration::from_millis(100);
    let active_permit = breaker.check_at("svc", t2).unwrap();

    // 释放纪元 1 的旧令牌不得错误扣减纪元 2 的在途计数。
    stale_permit.release();
    assert_eq!(
        breaker.check_at("svc", t2).err(),
        Some(Duration::from_millis(200))
    );

    active_permit.record_success();
    assert_eq!(breaker.state_at("svc", t2), CircuitState::Closed);
}

#[tokio::test]
async fn half_open_too_large_returns_probe_slot_and_allows_immediate_recovery() {
    let breaker = Arc::new(TargetCircuitBreaker::new(
        CircuitBreakerConfig::default()
            .with_failure_threshold(2)
            .with_open_duration(Duration::from_millis(100))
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

    tokio::time::sleep(Duration::from_millis(120)).await;

    // 半开探测触发本地响应上限 TooLarge，不计上游失败但必须归还探测名额。
    let err = http
        .get("https://flaky.example/ok")
        .max_response_bytes(1)
        .with_circuit_breaker(Arc::clone(&breaker), "flaky")
        .send()
        .await
        .unwrap_err();
    assert!(matches!(err, HttpClientError::TooLarge { .. }));
    assert_eq!(breaker.state("flaky"), CircuitState::HalfOpen);

    // 紧接着的正常请求应立即获得探测名额并关闭熔断器，不能因名额未归还而收到 200ms 等待建议。
    let text = http
        .get("https://flaky.example/ok")
        .with_circuit_breaker(Arc::clone(&breaker), "flaky")
        .receive_text()
        .await
        .unwrap();
    assert_eq!(text, "ok");
    assert_eq!(breaker.state("flaky"), CircuitState::Closed);
}

#[tokio::test]
async fn half_open_cancelled_request_returns_probe_slot() {
    let arrived = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let slow_arrived = Arc::clone(&arrived);
    let slow_release = Arc::clone(&release);

    let router = Router::new()
        .route(
            "/slow",
            get(move || {
                let arrived = Arc::clone(&slow_arrived);
                let release = Arc::clone(&slow_release);
                async move {
                    arrived.notify_one();
                    release.notified().await;
                    (StatusCode::OK, "slow-ok")
                }
            }),
        )
        .route("/ok", get(|| async { (StatusCode::OK, "fast-ok") }));
    let base = serve(router).await;
    let http = client(Duration::from_secs(2));

    let breaker = Arc::new(TargetCircuitBreaker::new(
        CircuitBreakerConfig::default()
            .with_failure_threshold(1)
            .with_open_duration(Duration::from_millis(100))
            .with_half_open_max_probes(1)
            .with_success_threshold(1),
    ));
    breaker.record_failure("slow-svc");
    tokio::time::sleep(Duration::from_millis(120)).await;

    let http_slow = http.clone();
    let breaker_slow = Arc::clone(&breaker);
    let slow_url = format!("{base}/slow");
    let task = tokio::spawn(async move {
        http_slow
            .get(&slow_url)
            .with_circuit_breaker(breaker_slow, "slow-svc")
            .send()
            .await
    });

    // 等待慢探测真正进入上游后再取消，验证取消路径归还探测名额。
    arrived.notified().await;
    task.abort();
    let _ = task.await;
    release.notify_waiters();

    assert_eq!(breaker.state("slow-svc"), CircuitState::HalfOpen);
    let ok_url = format!("{base}/ok");
    let recovered = http
        .get(&ok_url)
        .with_circuit_breaker(Arc::clone(&breaker), "slow-svc")
        .receive_text()
        .await
        .unwrap();
    assert_eq!(recovered, "fast-ok");
    assert_eq!(breaker.state("slow-svc"), CircuitState::Closed);
}
