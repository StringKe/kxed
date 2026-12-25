use crate::{AppErr, CallFailure};
use bytes::Bytes;
use kxed_core::FailureClass;
use kxed_core::http::StatusCode;
use kxed_runtime::event::durable::testing_support::{
    DurableDeliveryError, DurableEventDelivery, FIELD_BYTES, Prepared, deliver, idempotency_key,
    input_limit, keyed_event_id, next_event_id, submit_each, submit_together,
};
use kxed_runtime::event::{AppCtxEvent, EmitError};
use kxed_runtime::fabric::Reject;
use kxed_runtime::task::{IdempotencyKey, TaskSubmitError};

mod after_commit;
mod concurrent;
mod golden;
pub(super) mod keyed;
mod outcome;
mod rename;
mod resend;
mod startup_scan;
mod unawaited;
mod within;

fn record(handler: &str) -> DurableEventDelivery {
    DurableEventDelivery {
        event: "Missing".to_owned(),
        handler: handler.to_owned(),
        payload: Bytes::new(),
    }
}

/// 找不到订阅者与普通失败可能等另一个版本的进程接手，走幂等档重试；结局已定的直接进死信。
#[tokio::test]
async fn a_record_whose_handler_is_gone_retries_for_another_version_to_take_it() {
    let app = kxed_core::AppCtx::new(kxed_core::plugin::AppState::default());
    let error = deliver(record("renamed"), app, None)
        .await
        .expect_err("no durable handler carries this name");
    assert_eq!(
        error,
        DurableDeliveryError::HandlerMissing {
            handler: "renamed".to_owned(),
            event: "Missing".to_owned(),
        }
    );
    let policy = <DurableEventDelivery as kxed_runtime::task::TaskSpec>::RETRY;
    let retried = |error: &DurableDeliveryError| error.class().can_retry(policy.is_idempotent());
    assert!(retried(&error));
    assert!(retried(&DurableDeliveryError::Failed {
        handler: named("mail"),
        event: named("Paid"),
        message: named("transient"),
    }));
    assert!(!retried(&DurableDeliveryError::Settled {
        handler: named("mail"),
        event: named("Paid"),
        message: named("final"),
    }));
    assert!(!retried(&DurableDeliveryError::Rejected {
        handler: named("decode"),
        event: named("Paid"),
    }));
}

fn named(name: &str) -> String {
    name.to_owned()
}

/// 截满的字段仍装得进结果上限：编码超限会让这次失败绕过重试直接进死信。
#[test]
fn the_largest_delivery_error_fits_the_result_limit() {
    use kxed_runtime::task::TaskSpec;

    let full = || "é".repeat(FIELD_BYTES / 2);
    let limit = DurableEventDelivery::MAX_ENCODED_RESULT_BYTES;
    for error in [
        DurableDeliveryError::EventMismatch {
            handler: full(),
            delivered: full(),
            expected: full(),
        },
        DurableDeliveryError::Failed {
            handler: full(),
            event: full(),
            message: full(),
        },
        DurableDeliveryError::Settled {
            handler: full(),
            event: full(),
            message: full(),
        },
    ] {
        assert!(crate::serialization::payload_fits(&error, limit), "{error}");
    }
}

#[test]
fn emit_errors_classify_and_map_with_their_code() {
    let storage = EmitError::DurableStorageRequired;
    assert_eq!(storage.class(), FailureClass::Settled);
    assert!(!storage.may_have_executed());
    let error = AppErr::from(storage);
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.code(), Some("event_durable_storage_required"));

    let busy = EmitError::Emit(Reject::Busy);
    assert_eq!(busy.reject(), Some(Reject::Busy));
    assert_eq!(busy.class(), FailureClass::NotExecuted);
    assert_eq!(busy.code(), "busy");
    assert_eq!(AppErr::from(busy).status(), StatusCode::SERVICE_UNAVAILABLE);

    let closed = EmitError::Submit(TaskSubmitError::Closed);
    assert_eq!(closed.reject(), None);
    assert_eq!(closed.code(), CallFailure::code(&TaskSubmitError::Closed));
    assert_eq!(closed.class(), CallFailure::class(&TaskSubmitError::Closed));

    let forbidden = EmitError::Submit(TaskSubmitError::ForbiddenOrigin);
    let message = forbidden.to_string();
    for fix in [
        "inside an #[on(E, every_process)] subscriber, whatever subscribers the event has",
        "#[on(E)] or #[on(E, durable)]",
        "ctx.broadcast(..)",
    ] {
        assert!(message.contains(fix), "{message}");
    }
    assert_eq!(forbidden.class(), FailureClass::Settled);
    let error = AppErr::from(forbidden);
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.code(), Some("task_origin_forbidden"));
}

#[crate::event]
struct NoDurableSubscriber {
    n: u64,
}

/// `every_process` 订阅里的发布一律拒绝，事件没有 durable 订阅者、也没有 Task 与 Event 服务时同样如此；订阅之外照常走发布路径。
#[tokio::test]
async fn an_emit_inside_every_process_is_refused_without_durable_subscribers() {
    // `AppCtxEvent` 已在模块顶层导入。
    use kxed_core::{ExecutionOrigin, within_execution_origin};

    let app = kxed_core::AppCtx::new(kxed_core::plugin::AppState::default());
    let refused = within_execution_origin(ExecutionOrigin::EventHandler, async {
        app.emit(NoDurableSubscriber { n: 1 }).await
    })
    .await
    .expect_err("every_process subscribers cannot emit");
    assert!(
        matches!(refused, EmitError::Submit(TaskSubmitError::ForbiddenOrigin)),
        "{refused:?}"
    );
    assert_eq!(AppErr::from(refused).code(), Some("task_origin_forbidden"));

    let outside = app
        .emit(NoDurableSubscriber { n: 2 })
        .await
        .expect_err("no EventService is installed");
    assert!(
        matches!(outside, EmitError::Emit(Reject::Closed)),
        "{outside:?}"
    );
}

fn two_subscribers() -> Prepared {
    ["audit", "mail"]
        .into_iter()
        .map(|handler| (record(handler), format!("key-{handler}")))
        .collect()
}

#[tokio::test]
async fn a_failure_after_an_admission_is_indeterminate_and_names_the_admitted() {
    let mut calls = 0;
    let error = submit_each(two_subscribers(), |_, _| {
        calls += 1;
        std::future::ready(match calls {
            1 => Ok(()),
            _ => Err(TaskSubmitError::Closed),
        })
    })
    .await
    .expect_err("the second subscriber is not admitted");
    assert_eq!(error.class(), FailureClass::Indeterminate);
    assert!(error.may_have_executed());
    let EmitError::PartiallyAdmitted {
        admitted,
        error: inner,
    } = &error
    else {
        panic!("expected PartiallyAdmitted, got {error:?}");
    };
    assert_eq!(admitted, &["audit".to_owned()]);
    assert_eq!(inner, &TaskSubmitError::Closed);
    let response = AppErr::from(error);
    assert_eq!(response.status(), StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(response.code(), Some("event_partially_admitted"));
    assert_eq!(response.detail("admitted"), Some("audit"));
}

#[tokio::test]
async fn a_failure_before_any_admission_keeps_the_submit_class() {
    let mut calls = 0;
    let error = submit_each(two_subscribers(), |_, _| {
        calls += 1;
        std::future::ready(Err(TaskSubmitError::Closed))
    })
    .await
    .expect_err("no subscriber is admitted");
    assert_eq!(calls, 2, "every record is attempted once");
    assert!(matches!(error, EmitError::Submit(TaskSubmitError::Closed)));
    assert_eq!(error.class(), FailureClass::NotExecuted);

    let mut keys = Vec::new();
    submit_each(two_subscribers(), |_, key| {
        keys.push(key);
        std::future::ready(Ok(()))
    })
    .await
    .expect("every subscriber is admitted");
    assert_eq!(keys, ["key-audit", "key-mail"]);
}

/// 事务内的接纳随回滚撤销，后面失败时不报 `PartiallyAdmitted`，保留可重发的分类。
#[tokio::test]
async fn a_failure_inside_the_transaction_keeps_the_submit_class() {
    let mut calls = 0;
    let error = submit_together(two_subscribers(), |_, _| {
        calls += 1;
        std::future::ready(match calls {
            1 => Ok(()),
            _ => Err(TaskSubmitError::Closed),
        })
    })
    .await
    .expect_err("the second subscriber is not admitted");
    assert_eq!(calls, 2);
    assert!(matches!(error, EmitError::Submit(TaskSubmitError::Closed)));
    assert_eq!(error.class(), FailureClass::NotExecuted);

    let unsupported = submit_together(two_subscribers(), |_, _| {
        std::future::ready(Err::<(), _>(TaskSubmitError::TransactionUnsupported))
    })
    .await
    .expect_err("the store cannot join the transaction");
    assert!(matches!(unsupported, EmitError::TransactionUnsupported));
}

/// 记录按编码长度判定：上限取 Task 输入上限与 `tasks.ready.bytes` 中较小的一个。
#[test]
fn a_delivery_record_fits_by_its_encoded_length() {
    use kxed_runtime::task::{MAX_TASK_INPUT_BYTES, TaskSpec};

    assert_eq!(
        DurableEventDelivery::MAX_ENCODED_INPUT_BYTES,
        MAX_TASK_INPUT_BYTES
    );
    assert_eq!(input_limit(usize::MAX), MAX_TASK_INPUT_BYTES);
    let mut full = record("mail");
    let mut encoded = Vec::new();
    ciborium::ser::into_writer(&full, &mut encoded).unwrap();
    assert!(full.fits(encoded.len()) && !full.fits(encoded.len() - 1));
    full.payload = Bytes::from(vec![0; MAX_TASK_INPUT_BYTES]);
    assert!(!full.fits(input_limit(usize::MAX)));
    assert!(!record("mail").fits(input_limit(4)));
}

#[test]
fn the_idempotency_key_is_fixed_per_event_and_handler() {
    let (first, second) = (next_event_id(), next_event_id());
    assert_ne!(first, second);
    let key = idempotency_key(&first, "audit");
    assert_eq!(key, idempotency_key(&first, "audit"));
    assert_eq!(key.len(), 64);
    assert_ne!(key, idempotency_key(&first, "mail"));
    assert_ne!(key, idempotency_key(&second, "audit"));
}

#[test]
fn a_caller_key_fixes_the_event_id_within_one_event_type() {
    let order = IdempotencyKey::new("order-42").expect("key");
    let again = keyed_event_id("OrderPaid", &order);
    assert_eq!(again, keyed_event_id("OrderPaid", &order));
    assert_ne!(again, keyed_event_id("OrderShipped", &order));
    let other = IdempotencyKey::new("order-43").expect("key");
    assert_ne!(again, keyed_event_id("OrderPaid", &other));
}

mod preflight_tests {
    use crate::assembly::DefaultAssembly;
    use crate::server::TaskStorageBackend;

    #[test]
    fn memory_storage_is_rejected_when_durable_subscribers_exist() {
        let subscribers = vec!["billing::charge (OrderPaid)".to_owned()];
        let err = DefaultAssembly::check_durable_event_configured_for(
            &TaskStorageBackend::Memory,
            false,
            &subscribers,
        )
        .expect_err("must reject memory task storage for durable subscribers");
        let message = err.to_string();
        assert!(message.contains("billing::charge (OrderPaid)"), "{message}");
        assert!(message.contains("tasks.storage.url"), "{message}");
    }

    #[test]
    fn memory_storage_is_allowed_without_durable_subscribers_or_with_custom_store() {
        DefaultAssembly::check_durable_event_configured_for(
            &TaskStorageBackend::Memory,
            false,
            &[],
        )
        .expect("plain in-memory tasks without durable subscribers must pass");
        let subscribers = vec!["billing::charge (OrderPaid)".to_owned()];
        DefaultAssembly::check_durable_event_configured_for(
            &TaskStorageBackend::Memory,
            true,
            &subscribers,
        )
        .expect("custom App::task_store satisfies durable subscriber storage");
    }

    #[cfg(feature = "task-sql")]
    #[test]
    fn in_memory_sqlite_is_rejected_when_durable_subscribers_exist() {
        let subscribers = vec!["billing::charge (OrderPaid)".to_owned()];
        for url in [
            "sqlite::memory:",
            "sqlite://:memory:",
            "sqlite:file::memory:",
            "sqlite:file:durable_test?mode=memory&cache=shared",
        ] {
            let config = kxed_runtime::task::storage::SqlTaskStoreConfig::default().with_url(url);
            let sql_backend = TaskStorageBackend::Sql(config.clone());
            let err = DefaultAssembly::check_durable_event_configured_for(
                &sql_backend,
                false,
                &subscribers,
            )
            .expect_err(&format!("must reject in-memory SQLite `{url}`"));
            let message = err.to_string();
            assert!(message.contains("billing::charge (OrderPaid)"), "{message}");
            assert!(message.contains("sqlite::memory:"), "{message}");

            let business_backend = TaskStorageBackend::Business(config);
            DefaultAssembly::check_durable_event_configured_for(
                &business_backend,
                false,
                &subscribers,
            )
            .expect_err(&format!(
                "must reject in-memory SQLite business storage `{url}`"
            ));

            DefaultAssembly::check_durable_event_configured_for(&sql_backend, false, &[])
                .expect("in-memory SQLite without durable subscribers must pass");
            DefaultAssembly::check_durable_event_configured_for(&sql_backend, true, &subscribers)
                .expect("custom App::task_store overrides in-memory SQLite");
        }
    }

    #[cfg(feature = "task-sql")]
    #[test]
    fn sql_storage_satisfies_durable_subscriber_preflight() {
        let subscribers = vec!["billing::charge (OrderPaid)".to_owned()];
        let backend =
            TaskStorageBackend::Sql(kxed_runtime::task::storage::SqlTaskStoreConfig::default());
        DefaultAssembly::check_durable_event_configured_for(&backend, false, &subscribers)
            .expect("SQL task storage satisfies durable subscriber preflight");
    }
}
