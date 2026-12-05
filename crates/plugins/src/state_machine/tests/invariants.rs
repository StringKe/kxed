use crate::state_machine::{
    EventKey, FireOptions, MachineDefinition, MemoryStateMachineStore, StateKey, StateMachineError,
    StateMachineHandle,
};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum OrderState {
    Draft,
    Submitted,
    Cancelled,
}

impl StateKey for OrderState {
    fn as_str(&self) -> &str {
        match self {
            Self::Draft => "draft",
            Self::Submitted => "submitted",
            Self::Cancelled => "cancelled",
        }
    }

    fn from_str(raw: &str) -> Option<Self> {
        match raw {
            "draft" => Some(Self::Draft),
            "submitted" => Some(Self::Submitted),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum OrderEvent {
    Submit,
    Cancel,
}

impl EventKey for OrderEvent {
    fn as_str(&self) -> &str {
        match self {
            Self::Submit => "submit",
            Self::Cancel => "cancel",
        }
    }

    fn from_str(raw: &str) -> Option<Self> {
        match raw {
            "submit" => Some(Self::Submit),
            "cancel" => Some(Self::Cancel),
            _ => None,
        }
    }
}

/// INV-17 回归护栏：显式 `expected_version` 与 `load` 快照版本不一致时，`prepare_commit` 立即报 `VersionConflict`，
/// 防止基于旧状态 `Draft(v0)` 校验通过的转移在并发落盘时越权覆盖终态 `Cancelled(v1)`。
#[tokio::test]
async fn inv17_expected_version_mismatch_is_rejected_before_cas() {
    let store = Arc::new(MemoryStateMachineStore::default());
    let handle = StateMachineHandle::new(store, Duration::from_secs(5));
    let cancel_def = MachineDefinition::<OrderState, OrderEvent, serde_json::Value>::builder(
        "order",
        OrderState::Draft,
    )
    .transition(OrderState::Draft, OrderEvent::Cancel, OrderState::Cancelled)
    .build()
    .unwrap();
    let cancel_machine = handle.bind(cancel_def);

    let racer = cancel_machine.clone();
    let def = MachineDefinition::<OrderState, OrderEvent, serde_json::Value>::builder(
        "order",
        OrderState::Draft,
    )
    .async_guarded_transition(
        OrderState::Draft,
        OrderEvent::Submit,
        OrderState::Submitted,
        move |_ctx| {
            let racer = racer.clone();
            Box::pin(async move {
                let _ = racer
                    .fire("o-1", OrderEvent::Cancel, FireOptions::new())
                    .await;
                Ok(())
            })
        },
    )
    .transition(OrderState::Draft, OrderEvent::Cancel, OrderState::Cancelled)
    .build()
    .unwrap();

    let machine = handle.bind(def);
    machine
        .create("o-1", serde_json::json!({"note": "v0"}))
        .await
        .unwrap();

    let err = machine
        .fire(
            "o-1",
            OrderEvent::Submit,
            FireOptions::new().with_expected_version(1),
        )
        .await
        .expect_err("expected_version 与快照版本不一致时必须在守卫与 CAS 之前拒绝");

    assert!(matches!(
        err,
        StateMachineError::VersionConflict {
            expected: 1,
            actual: 0,
            ..
        }
    ));

    let current = machine.load("o-1").await.unwrap().unwrap();
    assert_eq!(current.state, OrderState::Draft);
    assert_eq!(current.version, 0);
}

/// INV-18 回归护栏：复用已有 `idempotency_key` 触发不同事件时拒绝静默重放并返回 `IdempotencyConflict`，
/// 同事件重试仍正常返回 `idempotent_replay = true`。
#[tokio::test]
async fn inv18_idempotency_key_rejects_mismatched_event_and_replays_same_event() {
    let store = Arc::new(MemoryStateMachineStore::default());
    let handle = StateMachineHandle::new(store, Duration::from_secs(5));
    let def = MachineDefinition::<OrderState, OrderEvent, serde_json::Value>::builder(
        "order",
        OrderState::Draft,
    )
    .transition(OrderState::Draft, OrderEvent::Submit, OrderState::Submitted)
    .transition(OrderState::Draft, OrderEvent::Cancel, OrderState::Cancelled)
    .build()
    .unwrap();
    let machine = handle.bind(def);
    machine.create("o-2", serde_json::json!({})).await.unwrap();

    let first = machine
        .fire(
            "o-2",
            OrderEvent::Submit,
            FireOptions::new().with_key("k-shared"),
        )
        .await
        .unwrap();
    assert_eq!(first.event, OrderEvent::Submit);
    assert!(!first.idempotent_replay);

    let conflict = machine
        .fire(
            "o-2",
            OrderEvent::Cancel,
            FireOptions::new().with_key("k-shared"),
        )
        .await
        .expect_err("不同事件复用同一幂等键必须返回 IdempotencyConflict");
    assert!(matches!(
        conflict,
        StateMachineError::IdempotencyConflict {
            recorded_event,
            requested_event,
            ..
        } if recorded_event == "submit" && requested_event == "cancel"
    ));

    let replayed = machine
        .fire(
            "o-2",
            OrderEvent::Submit,
            FireOptions::new().with_key("k-shared"),
        )
        .await
        .unwrap();
    assert!(replayed.idempotent_replay);
    assert_eq!(replayed.event, OrderEvent::Submit);
    assert_eq!(replayed.to, OrderState::Submitted);
}

/// INV-19 有界验证：`MachineBuilder::build` 拒绝重复 `(from, event)` 与空键名，确保转移表为确定性偏函数。
#[test]
fn inv19_bmc_machine_builder_rejects_duplicate_rules_and_empty_keys() {
    let dup = MachineDefinition::<OrderState, OrderEvent, serde_json::Value>::builder(
        "order",
        OrderState::Draft,
    )
    .transition(OrderState::Draft, OrderEvent::Submit, OrderState::Submitted)
    .transition(OrderState::Draft, OrderEvent::Submit, OrderState::Cancelled)
    .build();
    assert!(matches!(dup, Err(StateMachineError::InvalidDefinition(_))));

    let empty = MachineDefinition::<String, String, serde_json::Value>::builder(
        "order",
        "draft".to_owned(),
    )
    .transition("draft".to_owned(), String::new(), "done".to_owned())
    .build();
    assert!(matches!(
        empty,
        Err(StateMachineError::InvalidDefinition(_))
    ));
}
