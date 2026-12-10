//! durable 订阅者调整标识后，存量记录经 `aliases` 或缺省函数名路由到当前订阅者；无匹配订阅者的记录按退避重试后转入死信。

use super::keyed::runtime;
use crate::{event, on, App, AppCtx, AppErr, CallFailure};
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::event::durable::testing_support::{
    deliver, DurableDeliveryError, DurableEventDelivery, DURABLE_EVENT_NAME,
};
use kxed_runtime::event::Event;
use kxed_runtime::task::{
    AppCtxTasks as _, DeadLetterQuery, RetryPolicy, TaskFailure, TaskOutcome, TaskService, TaskSpec,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static HANDLED: AtomicU64 = AtomicU64::new(0);

#[event]
struct Renamed {
    n: u64,
}

#[on(Renamed, durable, name = "billing.on_renamed", aliases = ["app::orders::on_renamed"])]
async fn on_renamed(event: Renamed) -> Result<(), AppErr> {
    HANDLED.fetch_add(event.n, Ordering::SeqCst);
    Ok(())
}

#[on(Renamed, durable)]
async fn on_defaulted(event: Renamed) -> Result<(), AppErr> {
    HANDLED.fetch_add(event.n, Ordering::SeqCst);
    Ok(())
}

fn record(handler: &str, n: u64) -> DurableEventDelivery {
    DurableEventDelivery {
        event: Renamed::NAME.to_owned(),
        handler: handler.to_owned(),
        payload: kxed_runtime::event::payload_bytes(&Renamed { n }).expect("encode"),
    }
}

fn retried(error: &DurableDeliveryError) -> bool {
    error
        .class()
        .can_retry(DurableEventDelivery::RETRY.is_idempotent())
}

/// 缺省持久名字是函数名，不带 crate 前缀与模块路径。
#[tokio::test]
async fn a_default_name_is_the_function_name() {
    let named = kxed_runtime::event::durable_name("on_defaulted").expect("durable name");
    assert!(!named.explicit);
    let app = AppCtx::new(kxed_core::plugin::AppState::default());
    deliver(record("on_defaulted", 0), app, None)
        .await
        .expect("the default name reaches the subscriber");
}

/// 订阅者改听另一个 Event 与找不到订阅者同样退避重试，留给另一个版本的进程领取。
#[tokio::test]
async fn an_event_mismatch_is_retried() {
    let app = AppCtx::new(kxed_core::plugin::AppState::default());
    let stale = DurableEventDelivery {
        event: "OtherEvent".to_owned(),
        ..record("billing.on_renamed", 0)
    };
    let error = deliver(stale, app, None)
        .await
        .expect_err("a record of another event is not accepted");
    assert_eq!(
        error,
        DurableDeliveryError::EventMismatch {
            handler: "billing.on_renamed".to_owned(),
            delivered: "OtherEvent".to_owned(),
            expected: Renamed::NAME.to_owned(),
        }
    );
    assert!(retried(&error));
}

/// 写了 `name` 之后，`aliases` 与缺省函数名下的存量记录都要接回。
#[tokio::test]
async fn the_name_aliases_and_former_default_reach_the_subscriber() {
    let app = AppCtx::new(kxed_core::plugin::AppState::default());
    for name in [
        "billing.on_renamed",
        "app::orders::on_renamed",
        "on_renamed",
    ] {
        deliver(record(name, 0), app.clone(), None)
            .await
            .unwrap_or_else(|error| panic!("{name} reaches the subscriber: {error:?}"));
    }
    let named = kxed_runtime::event::durable_name("billing.on_renamed").expect("durable name");
    assert!(named.explicit);
    assert_eq!(named.aliases, ["app::orders::on_renamed"]);

    let missing = deliver(record("app::gone::on_renamed", 0), app, None)
        .await
        .expect_err("no subscriber carries this name");
    assert_eq!(
        missing,
        DurableDeliveryError::HandlerMissing {
            handler: "app::gone::on_renamed".to_owned(),
            event: Renamed::NAME.to_owned(),
        }
    );
    assert!(retried(&missing));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stored_records_under_an_old_name_run_and_unknown_names_retry_before_dead_letters() {
    let directory = tempfile::tempdir().expect("tempdir");
    let running = App::new()
        .config(runtime(&directory.path().join("tasks.sqlite")))
        .start()
        .await
        .expect("start");
    let app = running.app();
    let retry = RetryPolicy::exponential(3, Duration::from_millis(1)).idempotent();

    let old = app
        .submit(record("app::orders::on_renamed", 7))
        .key("renamed-old")
        .retry(retry)
        .await
        .expect("admit the record under its old name");
    let outcome = tokio::time::timeout(EVENT_LIMIT, old.outcome())
        .await
        .expect("the old-name record settles")
        .expect("result");
    assert!(
        matches!(*outcome, TaskOutcome::Succeeded(())),
        "{outcome:?}"
    );
    assert_eq!(HANDLED.load(Ordering::SeqCst), 7);

    let gone = app
        .submit(record("app::gone::on_renamed", 1))
        .key("renamed-gone")
        .retry(retry)
        .await
        .expect("admit a record nobody declares");
    let outcome = tokio::time::timeout(EVENT_LIMIT, gone.outcome())
        .await
        .expect("the unknown-name record settles")
        .expect("result");
    let TaskOutcome::Failed(TaskFailure::RetryExhausted { attempts, last }) = &*outcome else {
        panic!("a missing subscriber is retried before it gives up: {outcome:?}");
    };
    assert_eq!(*attempts, 3);
    assert!(matches!(last, DurableDeliveryError::HandlerMissing { .. }));
    let service = app.state::<TaskService>().expect("task service");
    let dead = service
        .dead_letters(DeadLetterQuery {
            name: Some(DURABLE_EVENT_NAME.to_owned()),
            ..DeadLetterQuery::default()
        })
        .await
        .expect("dead letters");
    assert!(
        dead.letters.iter().any(|letter| letter.id == gone.id()),
        "the exhausted record is kept for requeue_dead"
    );

    // 三个字符串加 CBOR 字段名的错误也要装得进结果上限，按策略重试而不是第一次失败就进死信。
    let mismatched = app
        .submit(DurableEventDelivery {
            event: "billing::events::RenamedAfterTheRollingUpgrade".to_owned(),
            ..record("billing.on_renamed", 1)
        })
        .key("renamed-mismatch")
        .retry(retry)
        .await
        .expect("admit a record of another event");
    let outcome = tokio::time::timeout(EVENT_LIMIT, mismatched.outcome())
        .await
        .expect("the mismatched record settles")
        .expect("result");
    let TaskOutcome::Failed(TaskFailure::RetryExhausted { attempts, last }) = &*outcome else {
        panic!("an event mismatch is retried before it gives up: {outcome:?}");
    };
    assert_eq!(*attempts, 3);
    assert!(matches!(last, DurableDeliveryError::EventMismatch { .. }));
    running.shutdown().await.expect("shutdown");
}
