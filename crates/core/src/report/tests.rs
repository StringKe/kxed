use super::pipeline::{drops, submit_to};
use super::*;
use crate::testing::EVENT_LIMIT;
use std::sync::Mutex;
use std::sync::mpsc;

fn http(code: Option<&str>) -> ErrorEvent {
    ErrorEvent::new(ErrorOrigin::Http {
        method: "GET".to_owned(),
        route: "/orders/{id}".to_owned(),
        status: 500,
    })
    .code(code)
    .request_id(Some("r-1"))
}

fn collecting() -> (ErrorReporting, mpsc::Receiver<ErrorEvent>) {
    let (sender, received) = mpsc::channel();
    let mut reporting = ErrorReporting::default();
    reporting.reporter(move |event: &ErrorEvent| {
        let _ = sender.send(event.clone());
    });
    (reporting, received)
}

#[test]
fn a_sample_outside_zero_to_one_is_rejected() {
    let mut reporting = ErrorReporting::default();
    for rate in [1.5, -0.1, f64::NAN, f64::INFINITY] {
        let error = reporting.sample(rate).expect_err("out of range");
        assert!(error.to_string().contains("App::report_sample"), "{error}");
    }
    reporting.sample(0.0).expect("lower bound");
    reporting.sample(1.0).expect("upper bound");
}

#[test]
fn dont_report_codes_and_a_zero_sample_are_filtered_before_the_queue() {
    let (mut reporting, received) = collecting();
    reporting.dont_report(["conflict"]);
    let pipeline = reporting.start_with_capacity(8);
    submit_to(&pipeline, http(Some("conflict")));
    submit_to(&pipeline, http(Some("database_unavailable")));
    let event = received.recv_timeout(EVENT_LIMIT).expect("reported event");
    assert_eq!(event.code.as_deref(), Some("database_unavailable"));
    assert_eq!(event.request_id.as_deref(), Some("r-1"));
    assert!(received.try_recv().is_err(), "conflict is not reported");

    let (mut silent, quiet) = collecting();
    silent.sample(0.0).expect("zero sample");
    let pipeline = silent.start_with_capacity(8);
    submit_to(&pipeline, http(None));
    drop((pipeline, silent));
    assert!(quiet.recv_timeout(EVENT_LIMIT).is_err(), "nothing sampled");
}

/// reporter 停在第一条事件上，容量 1 的队列再收一条后满载，第三条只能丢弃并计数。
#[test]
fn a_full_queue_drops_new_events_and_counts_them() {
    let (entered, entering) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    let mut reporting = ErrorReporting::default();
    reporting.reporter(move |_: &ErrorEvent| {
        let _ = entered.send(());
        let _ = released.lock().expect("release lock").recv();
    });
    let pipeline = reporting.start_with_capacity(1);
    submit_to(&pipeline, http(None));
    entering
        .recv_timeout(EVENT_LIMIT)
        .expect("reporter holds the first event");
    submit_to(&pipeline, http(None));
    submit_to(&pipeline, http(None));
    assert_eq!(drops(&pipeline), 1);
    drop(release);
}

#[test]
fn a_panicking_reporter_does_not_stop_the_others() {
    crate::install_handler_panic_hook();
    let mut reporting = ErrorReporting::default();
    reporting.reporter(|_: &ErrorEvent| panic!("reporter bug"));
    let (sender, kept) = mpsc::channel();
    reporting.reporter(move |event: &ErrorEvent| {
        let _ = sender.send(event.clone());
    });
    let pipeline = reporting.start_with_capacity(8);
    submit_to(&pipeline, http(Some("first")));
    submit_to(&pipeline, http(Some("second")));
    let first = kept.recv_timeout(EVENT_LIMIT).expect("first event");
    let second = kept.recv_timeout(EVENT_LIMIT).expect("second event");
    assert_eq!(first.code.as_deref(), Some("first"));
    assert_eq!(second.code.as_deref(), Some("second"));
}

/// 全局设置只在这一个用例里改动：同进程并行的其他用例兜住的 panic 也会进来，所以按 surface 与位置筛选。
#[test]
fn the_installed_reporter_receives_caught_panics_until_replaced() {
    crate::install_handler_panic_hook();
    let (reporting, received) = collecting();
    reporting.install().expect("install");
    let caught =
        crate::catch_handler_panic_sync(|| -> u8 { panic!("business data") }).expect_err("caught");
    let location = caught.location.expect("location");
    let event = std::iter::from_fn(|| received.recv_timeout(EVENT_LIMIT).ok())
        .find(|event| {
            event.source
                == ErrorOrigin::Panic {
                    surface: "callback",
                }
                && event.location.as_deref() == Some(location.as_str())
        })
        .expect("caught panic is reported");
    assert_eq!(event.code, None);

    let request = crate::RequestContext::new("r-9", crate::plugin::AppState::default());
    let ctx = crate::AppCtx::with_request(request);
    let degraded = crate::AppErr::new(crate::StatusCode::BAD_GATEWAY, "upstream failed")
        .with_code("upstream_unavailable");
    let line = line!() + 1;
    ctx.report(&degraded);
    let at = format!("{}:{line}:", file!());
    let event = std::iter::from_fn(|| received.recv_timeout(EVENT_LIMIT).ok())
        .find(|event| event.source == ErrorOrigin::Reported)
        .expect("business report is delivered");
    assert_eq!(event.code.as_deref(), Some("upstream_unavailable"));
    assert_eq!(event.request_id.as_deref(), Some("r-9"));
    let location = event.location.expect("call site");
    assert!(location.starts_with(&at), "{location}");

    // 动态 String 与反序列化后的 AppErr 在 ctx.report 链路中同样保留真实业务错误码。
    let owned = crate::AppErr::internal("upstream").with_code(String::from("orders_down"));
    let decoded: crate::AppErr =
        serde_json::from_slice(&serde_json::to_vec(&owned).unwrap()).unwrap();
    for error in [&owned, &decoded] {
        ctx.report(error);
        let event = std::iter::from_fn(|| received.recv_timeout(EVENT_LIMIT).ok())
            .find(|event| {
                event.source == ErrorOrigin::Reported
                    && event.code.as_deref() == Some("orders_down")
            })
            .expect("owned or decoded business code must not degrade to app_error");
        assert_eq!(event.request_id.as_deref(), Some("r-9"));
    }

    // dont_report 按业务错误码一致过滤字面量、动态 String 与反序列化值。
    let (mut filtered_reporting, filtered_rx) = collecting();
    filtered_reporting.dont_report(["orders_down"]);
    filtered_reporting.install().expect("install filtered");
    let literal = crate::AppErr::internal("upstream").with_code("orders_down");
    let kept = crate::AppErr::internal("upstream").with_code(String::from("billing_down"));
    ctx.report(&literal);
    ctx.report(&owned);
    ctx.report(&decoded);
    ctx.report(&kept);
    let kept_event = std::iter::from_fn(|| filtered_rx.recv_timeout(EVENT_LIMIT).ok())
        .find(|event| event.source == ErrorOrigin::Reported)
        .expect("non-ignored dynamic code is delivered");
    assert_eq!(kept_event.code.as_deref(), Some("billing_down"));

    ErrorReporting::default().install().expect("clear");
    let mut built = false;
    report_error(|| {
        built = true;
        http(None)
    });
    assert!(!built, "no reporter, no event is built");
}
