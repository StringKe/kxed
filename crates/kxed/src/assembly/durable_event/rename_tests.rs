//! durable 订阅者改名后，旧名记录经 `aliases`、声明处路径或补 `identity` 之前的缺省身份接回；找不到订阅者的记录按退避重试后才进死信。

use super::keyed_tests::runtime;
use super::task::{deliver, DurableDeliveryError, DurableEventDelivery};
use crate::{event, on, App, AppCtx, AppErr, IdempotencyKey, InstanceTrigger, TaskService};
use kxed_core::testing::EVENT_LIMIT;
use kxed_event::Event;
use kxed_task::{
    DeadLetterQuery, NormalTask, RetryPolicy, RetryableFailure, TaskFailure, TaskOptions,
    TaskOutcome,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static HANDLED: AtomicU64 = AtomicU64::new(0);

#[event]
struct Renamed {
    n: u64,
}

#[on(Renamed, durable, identity = "billing.on_renamed", aliases = ["app::orders::on_renamed"])]
async fn on_renamed(event: Renamed) -> Result<(), AppErr> {
    HANDLED.fetch_add(event.n, Ordering::SeqCst);
    Ok(())
}

#[on(Renamed, durable)]
async fn on_defaulted(event: Renamed) -> Result<(), AppErr> {
    HANDLED.fetch_add(event.n, Ordering::SeqCst);
    Ok(())
}

/// 缺省持久身份与 `#[task]`、`#[event]` 一样是 `<crate 名>::fn`；旧版本按 `module_path::fn` 写下的记录经声明处路径接回。
#[tokio::test]
async fn a_default_name_is_the_crate_and_function_and_the_old_module_path_still_resolves() {
    let current = concat!(env!("CARGO_CRATE_NAME"), "::on_defaulted");
    let legacy = concat!(module_path!(), "::on_defaulted");
    assert_ne!(current, legacy);
    let named = kxed_event::durable_name(current).expect("durable name");
    assert!(!named.explicit);
    assert_eq!(named.source, legacy);
    let app = AppCtx::new(kxed_core::plugin::AppState::default());
    for name in [current, legacy] {
        deliver(record(name, 0), app.clone(), None)
            .await
            .unwrap_or_else(|error| panic!("{name} reaches the subscriber: {error:?}"));
    }
}

/// 版本不符与找不到订阅者同样退避重试，留给另一个版本的进程领取。
#[tokio::test]
async fn a_version_mismatch_is_retried() {
    let app = AppCtx::new(kxed_core::plugin::AppState::default());
    let stale = DurableEventDelivery {
        version: Renamed::VERSION + 1,
        ..record("billing.on_renamed", 0)
    };
    let error = deliver(stale, app, None)
        .await
        .expect_err("a newer event version is not accepted");
    assert_eq!(
        error,
        DurableDeliveryError::VersionMismatch {
            handler: "billing.on_renamed".to_owned(),
            delivered: Renamed::VERSION + 1,
            expected: Renamed::VERSION,
        }
    );
    assert!(DurableEventDelivery::should_retry(&error));
}

fn record(handler: &str, n: u64) -> DurableEventDelivery {
    DurableEventDelivery {
        identity: Renamed::IDENTITY.to_owned(),
        version: Renamed::VERSION,
        handler: handler.to_owned(),
        payload: postcard::to_allocvec(&Renamed { n }).expect("encode"),
    }
}

/// 订阅者不在 crate 根：补 `identity` 之前按缺省身份 `<crate 名>::fn` 写下的记录与声明处路径是两个不同的名字，都要接回。
#[tokio::test]
async fn the_identity_aliases_declaring_path_and_former_default_reach_the_subscriber() {
    let app = AppCtx::new(kxed_core::plugin::AppState::default());
    let former_default = concat!(env!("CARGO_CRATE_NAME"), "::on_renamed");
    let declaring_path = concat!(module_path!(), "::on_renamed");
    assert_ne!(former_default, declaring_path);
    for name in [
        "billing.on_renamed",
        "app::orders::on_renamed",
        declaring_path,
        former_default,
    ] {
        deliver(record(name, 0), app.clone(), None)
            .await
            .unwrap_or_else(|error| panic!("{name} reaches the subscriber: {error:?}"));
    }
    let named = kxed_event::durable_name("billing.on_renamed").expect("durable name");
    assert!(named.explicit);
    assert_eq!(named.aliases, ["app::orders::on_renamed"]);

    let missing = deliver(record("app::gone::on_renamed", 0), app, None)
        .await
        .expect_err("no subscriber carries this name");
    assert_eq!(
        missing,
        DurableDeliveryError::HandlerMissing {
            handler: "app::gone::on_renamed".to_owned()
        }
    );
    assert!(DurableEventDelivery::should_retry(&missing));
}

fn options(key: &str, attempts: u32) -> TaskOptions {
    let retry = RetryPolicy::exponential(attempts, Duration::from_millis(1))
        .with_retryable_failures(RetryableFailure::AT_LEAST_ONCE);
    TaskOptions::default()
        .with_retry(retry)
        .with_idempotency_key(IdempotencyKey::new(key).expect("key"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stored_records_under_an_old_name_run_and_unknown_names_retry_before_dead_letters() {
    let directory = tempfile::tempdir().expect("tempdir");
    let running = App::new()
        .runtime_config(runtime(&directory.path().join("tasks.sqlite")))
        .start()
        .await
        .expect("start");
    let service = running.app().state::<TaskService>().expect("task service");

    let old = service
        .submit(
            record("app::orders::on_renamed", 7),
            InstanceTrigger::Now,
            options("renamed-old", 3),
        )
        .await
        .expect("admit the record under its old name");
    let outcome = tokio::time::timeout(EVENT_LIMIT, old.result())
        .await
        .expect("the old-name record settles")
        .expect("result");
    assert!(
        matches!(*outcome, TaskOutcome::Succeeded(())),
        "{outcome:?}"
    );
    assert_eq!(HANDLED.load(Ordering::SeqCst), 7);

    let gone = service
        .submit(
            record("app::gone::on_renamed", 1),
            InstanceTrigger::Now,
            options("renamed-gone", 3),
        )
        .await
        .expect("admit a record nobody declares");
    let outcome = tokio::time::timeout(EVENT_LIMIT, gone.result())
        .await
        .expect("the unknown-name record settles")
        .expect("result");
    let TaskOutcome::Failed(TaskFailure::RetryExhausted { attempts, last }) = &*outcome else {
        panic!("a missing subscriber is retried before it gives up: {outcome:?}");
    };
    assert_eq!(*attempts, 3);
    assert!(matches!(last, DurableDeliveryError::HandlerMissing { .. }));
    let dead = service
        .dead_letters(DeadLetterQuery {
            identity: Some(super::DURABLE_EVENT_IDENTITY.to_owned()),
            ..DeadLetterQuery::default()
        })
        .await
        .expect("dead letters");
    assert!(
        dead.letters.iter().any(|letter| letter.id == gone.id()),
        "the exhausted record is kept for requeue_dead"
    );
    running.shutdown().await.expect("shutdown");
}
