//! 启动扫描只报告本 binary 找不回订阅者的死信与在途记录，并按（订阅者, Event）分组计数。

use super::keyed::runtime;
use crate::{event, on, App, AppErr};
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::event::durable::testing_support::{
    in_flight, is_candidate, scan, unresolvable, DurableDeliveryError, DurableEventDelivery,
    AFTER_COMMIT, DURABLE_EVENT_NAME,
};
use kxed_runtime::event::Event;
use kxed_runtime::task::{
    AppCtxTasks as _, DeadLetter, DeadLetterFailure, RetryPolicy, TaskId, TaskService,
};
use std::time::{Duration, SystemTime};

#[event]
struct Scanned {
    n: u64,
}

#[on(Scanned, durable, name = "scan.on_scanned")]
async fn on_scanned(event: Scanned) -> Result<(), AppErr> {
    let _ = event.n;
    Ok(())
}

fn record(handler: &str) -> DurableEventDelivery {
    DurableEventDelivery {
        event: Scanned::NAME.to_owned(),
        handler: handler.to_owned(),
        payload: kxed_runtime::event::payload_bytes(&Scanned { n: 1 }).expect("encode"),
    }
}

fn group(handler: &str, event: &str) -> Option<(String, String)> {
    Some((handler.to_owned(), event.to_owned()))
}

#[test]
fn only_subscribers_this_binary_cannot_reach_are_unresolvable() {
    let missing = |handler: &str, event: &str| DurableDeliveryError::HandlerMissing {
        handler: handler.to_owned(),
        event: event.to_owned(),
    };
    assert_eq!(
        unresolvable(&missing("scan.on_scanned", Scanned::NAME)),
        None
    );
    assert_eq!(
        unresolvable(&missing("app::gone", Scanned::NAME)),
        group("app::gone", Scanned::NAME)
    );
    assert_eq!(
        unresolvable(&missing("scan.on_scanned", "OtherEvent")),
        group("scan.on_scanned", "OtherEvent")
    );
    let mismatch = |delivered: &str| DurableDeliveryError::EventMismatch {
        handler: "scan.on_scanned".to_owned(),
        delivered: delivered.to_owned(),
        expected: "OtherEvent".to_owned(),
    };
    assert_eq!(unresolvable(&mismatch(Scanned::NAME)), None);
    assert_eq!(
        unresolvable(&mismatch("OtherEvent")),
        group("scan.on_scanned", "OtherEvent")
    );
    let failed = DurableDeliveryError::Failed {
        handler: "app::gone".to_owned(),
        event: Scanned::NAME.to_owned(),
        message: "boom".to_owned(),
    };
    assert_eq!(unresolvable(&failed), None);
}

/// 业务失败的死信不回读；找不到订阅者、Event 失配与列表里读不出失败的才逐条回读。
#[test]
fn only_letters_that_may_be_stranded_are_read_back() {
    let letter = |code: Option<&'static str>| DeadLetter {
        id: TaskId::from_bytes([7; 16]),
        name: DURABLE_EVENT_NAME.to_owned(),
        failed_at: SystemTime::UNIX_EPOCH,
        failure: code.map(|code| DeadLetterFailure {
            code,
            message: String::new(),
        }),
    };
    assert!(is_candidate(&letter(Some(
        "event_durable_handler_not_registered"
    ))));
    assert!(is_candidate(&letter(Some("event_durable_event_mismatch"))));
    assert!(is_candidate(&letter(None)));
    assert!(!is_candidate(&letter(Some("event_durable_failed"))));
    assert!(!is_candidate(&letter(Some("task_lost"))));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dead_letters_of_undeclared_subscribers_are_grouped() {
    let directory = tempfile::tempdir().expect("tempdir");
    let running = App::new()
        .config(runtime(&directory.path().join("tasks.sqlite")))
        .start()
        .await
        .expect("start");
    let app = running.app();
    let retry = RetryPolicy::exponential(3, Duration::from_millis(1)).idempotent();
    for (key, handler) in [
        ("scan-gone-1", "app::gone::on_scanned"),
        ("scan-gone-2", "app::gone::on_scanned"),
        ("scan-other", "app::other::on_scanned"),
        ("scan-declared", "scan.on_scanned"),
    ] {
        let handle = app
            .submit(record(handler))
            .key(key)
            .retry(retry)
            .await
            .expect("admit");
        tokio::time::timeout(EVENT_LIMIT, handle.outcome())
            .await
            .expect("the record settles")
            .expect("result");
    }
    let service = app.state::<TaskService>().expect("task service");
    let unresolved = scan(&service).await.expect("scan");
    assert!(!unresolved.truncated);
    assert_eq!(
        unresolved.groups.into_iter().collect::<Vec<_>>(),
        [
            (
                ("app::gone::on_scanned".to_owned(), Scanned::NAME.to_owned()),
                2
            ),
            (
                (
                    "app::other::on_scanned".to_owned(),
                    Scanned::NAME.to_owned()
                ),
                1
            ),
        ]
    );
    running.shutdown().await.expect("shutdown");
}

/// 提交后派发的保留值与本 binary 认得的订阅者都不算；改名后找不回的与改听了别的 Event 的才算。
#[test]
fn in_flight_deliveries_count_only_when_no_subscriber_takes_them() {
    let delivery = |handler: &str, event: &str| DurableEventDelivery {
        event: event.to_owned(),
        handler: handler.to_owned(),
        payload: kxed_runtime::event::payload_bytes(&Scanned { n: 1 }).expect("encode"),
    };
    assert_eq!(in_flight(&delivery(AFTER_COMMIT, Scanned::NAME)), None);
    assert_eq!(in_flight(&delivery("scan.on_scanned", Scanned::NAME)), None);
    assert_eq!(
        in_flight(&delivery("app::gone", Scanned::NAME)),
        group("app::gone", Scanned::NAME)
    );
    assert_eq!(
        in_flight(&delivery("scan.on_scanned", "OtherEvent")),
        group("scan.on_scanned", "OtherEvent")
    );
}

/// 还没到期的在途记录也按（订阅者, Event）分组，与死信合计。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn in_flight_records_of_undeclared_subscribers_are_grouped() {
    let directory = tempfile::tempdir().expect("tempdir");
    let running = App::new()
        .config(runtime(&directory.path().join("tasks.sqlite")))
        .start()
        .await
        .expect("start");
    let app = running.app();
    for handler in [
        "app::renamed::on_scanned",
        "app::renamed::on_scanned",
        "scan.on_scanned",
        AFTER_COMMIT,
    ] {
        app.submit(record(handler))
            .after(Duration::from_secs(3_600))
            .await
            .expect("admit");
    }
    let service = app.state::<TaskService>().expect("task service");
    let unresolved = scan(&service).await.expect("scan");
    assert!(!unresolved.truncated);
    assert_eq!(
        unresolved.groups.into_iter().collect::<Vec<_>>(),
        [(
            (
                "app::renamed::on_scanned".to_owned(),
                Scanned::NAME.to_owned()
            ),
            2
        )]
    );
    running.shutdown().await.expect("shutdown");
}
