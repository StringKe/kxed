//! `App::health_check`：连续失败到阈值后 `/readyz` 503 并列出检查名，一次成功恢复；panic 与超时按失败计，不让进程退出。

use crate::transport_limits::{http_get, split_response, transport_config};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

const POLL: Duration = Duration::from_millis(20);

fn fast_checks() -> Vec<(&'static str, Value)> {
    vec![
        ("health_checks.interval", json!("100ms")),
        ("health_checks.timeout", json!("50ms")),
        ("health_checks.failure_threshold", json!(2)),
    ]
}

/// 轮询 `/readyz` 直到状态与正文满足 `settled`，返回最后一次的正文。
async fn readyz_until(addr: SocketAddr, settled: impl Fn(u16, &str) -> bool) -> String {
    let polled = tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let response = http_get(addr, "/readyz", "").await;
            let (status, body) = split_response(&response);
            if settled(status, body) {
                return body.to_owned();
            }
            tokio::time::sleep(POLL).await;
        }
    });
    polled
        .await
        .expect("/readyz never reached the expected state")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failing_check_turns_readyz_red_by_name_and_one_success_restores_it() {
    let healthy = Arc::new(AtomicBool::new(true));
    let probes = Arc::new(AtomicUsize::new(0));
    let (flag, count) = (healthy.clone(), probes.clone());
    let running = App::new()
        .config(transport_config(&fast_checks()))
        .health_check("payments", move |_ctx| {
            count.fetch_add(1, Ordering::SeqCst);
            let healthy = flag.load(Ordering::SeqCst);
            async move {
                if healthy {
                    Ok(())
                } else {
                    Err(AppErr::new(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "payments.internal:9443 refused",
                    ))
                }
            }
        })
        .health_check("search", |_ctx| async { Ok(()) })
        .start()
        .await
        .expect("start");
    readyz_until(running.http, |status, _| status == 200).await;

    healthy.store(false, Ordering::SeqCst);
    let reasons = readyz_until(running.http, |status, body| {
        status == 503 && body.contains("reason: health check payments")
    })
    .await;
    assert!(!reasons.contains("health check search"), "{reasons}");
    assert!(
        !reasons.contains("payments.internal"),
        "check errors can carry dependency addresses and stay out of the probe body: {reasons}"
    );
    assert!(
        running
            .plugin_statuses()
            .iter()
            .all(|status| status.failure_count == 0),
        "a failing check only degrades readiness and never fails the plugin terminally"
    );

    healthy.store(true, Ordering::SeqCst);
    let restored = readyz_until(running.http, |status, _| status == 200).await;
    assert_eq!(restored, "ready");
    running
        .shutdown()
        .await
        .expect("the check loops stop with the shutdown");
    let after = probes.load(Ordering::SeqCst);
    tokio::time::sleep(POLL * 10).await;
    assert_eq!(
        probes.load(Ordering::SeqCst),
        after,
        "no probe runs after shutdown"
    );
}

fn explode() -> Result<(), AppErr> {
    panic!("bug inside the check")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn panicking_and_hanging_checks_count_as_failures_without_ending_the_process() {
    let running = App::new()
        .config(transport_config(&fast_checks()))
        .health_check("panics", |_ctx| async { explode() })
        .health_check("hangs", |_ctx| std::future::pending::<Result<(), AppErr>>())
        .start()
        .await
        .expect("start");
    let reasons = readyz_until(running.http, |status, body| {
        status == 503
            && body.contains("reason: health check panics")
            && body.contains("reason: health check hangs")
    })
    .await;
    assert!(!reasons.contains("bug inside the check"), "{reasons}");
    assert!(
        running
            .plugin_statuses()
            .iter()
            .all(|status| status.failure_count == 0),
        "a panicking check must not end the process"
    );
    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn invalid_or_duplicate_names_fail_the_start() {
    for (first, second, expected) in [
        ("db", "db", "was called more than once"),
        ("db", "", "visible ASCII characters"),
        ("db", "two words", "visible ASCII characters"),
    ] {
        let error = App::new()
            .config(transport_config(&[]))
            .health_check(first, |_ctx| async { Ok(()) })
            .health_check(second, |_ctx| async { Ok(()) })
            .start()
            .await
            .err()
            .expect("the name must be rejected")
            .to_string();
        assert!(error.contains(expected), "{second:?}: {error}");
    }
}

fn counted(
    probes: &Arc<AtomicUsize>,
) -> impl Fn(AppCtx) -> std::future::Ready<Result<(), AppErr>> + use<> {
    let probes = probes.clone();
    move |_ctx| {
        probes.fetch_add(1, Ordering::SeqCst);
        std::future::ready(Ok(()))
    }
}

/// 全局间隔 1h 时，只有 `every` 为 100ms 的检查被反复探测，其余两项各探测一次。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_overrides_the_global_interval_for_one_check() {
    let (global, slow, fast) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicUsize::new(0)),
    );
    let mut settings = fast_checks();
    settings[0] = ("health_checks.interval", json!("1h"));
    let running = App::new()
        .config(transport_config(&settings))
        .health_check("global", counted(&global))
        .health_check_every("slow", Duration::from_secs(3600), counted(&slow))
        .health_check_every("fast", Duration::from_millis(100), counted(&fast))
        .start()
        .await
        .expect("start");
    let reached = tokio::time::timeout(EVENT_LIMIT, async {
        while fast.load(Ordering::SeqCst) < 3 {
            tokio::time::sleep(POLL).await;
        }
    });
    reached.await.expect("the fast check keeps probing");
    assert_eq!(global.load(Ordering::SeqCst), 1, "global interval is 1h");
    assert_eq!(slow.load(Ordering::SeqCst), 1, "every is 1h");
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failing_check_with_its_own_interval_still_reports_by_name() {
    let running = App::new()
        .config(transport_config(&fast_checks()))
        .health_check_every("payments", Duration::from_millis(100), |_ctx| async {
            Err(AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "refused"))
        })
        .start()
        .await
        .expect("start");
    readyz_until(running.http, |status, body| {
        status == 503 && body.contains("reason: health check payments")
    })
    .await;
    running.shutdown().await.expect("shutdown");
}

/// `every` 超出 100ms 到 1h 时预检与 `start` 给出同一结论。
#[tokio::test]
async fn an_out_of_range_every_fails_the_config_check_and_the_start_alike() {
    for every in [Duration::from_millis(50), Duration::from_secs(7200)] {
        let app = || {
            App::new()
                .config(transport_config(&[]))
                .health_check_every("db", every, |_ctx| async { Ok(()) })
        };
        let report = app().check_config();
        let started = app().start().await.err().expect("must not start");
        assert!(!report.is_ok(), "{every:?}: {report}");
        for text in [report.to_string(), started.to_string()] {
            assert!(
                text.contains("App::health_check_every(\"db\")") && text.contains("100ms and 1h"),
                "{every:?}: {text}"
            );
        }
    }
}

/// 同一份错误配置在 `config check` 预检与 `start` 中给出同一结论。
#[tokio::test]
async fn out_of_range_settings_fail_the_config_check_and_the_start_alike() {
    for (key, value, expected) in [
        (
            "health_checks.interval",
            json!("50ms"),
            "interval must be between",
        ),
        (
            "health_checks.timeout",
            json!("20s"),
            "timeout must be between",
        ),
        (
            "health_checks.failure_threshold",
            json!(0),
            "failure_threshold must be between",
        ),
        ("health_checks.intervall", json!("1s"), "intervall"),
    ] {
        let overrides = [(key, value)];
        let report = App::new()
            .config(transport_config(&overrides))
            .check_config();
        let started = App::new()
            .config(transport_config(&overrides))
            .health_check("db", |_ctx| async { Ok(()) })
            .start()
            .await
            .err()
            .expect("out-of-range settings must not start");
        assert!(!report.is_ok(), "{key}: {report}");
        for text in [report.to_string(), started.to_string()] {
            assert!(text.contains(expected), "{key}: {text}");
        }
    }
}
