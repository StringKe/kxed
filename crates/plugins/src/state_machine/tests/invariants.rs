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

/// INV-17 反例：显式 `expected_version` 与 `load` 快照版本不一致时，`prepare_commit` 未校验二者相等，
/// 导致在旧状态 `Draft(v0)` 通过规则与守卫校验的转移可以 CAS 覆盖并发进入的终态 `Cancelled(v1)`。
#[tokio::test]
async fn inv17_poc_expected_version_toctou_exits_terminal_state() {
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
                // 在 load(Draft, v0) 与 compare_and_swap 之间推进实体至终态 Cancelled(v1)。
                let cancelled = racer
                    .fire("o-1", OrderEvent::Cancel, FireOptions::new())
                    .await
                    .unwrap();
                assert_eq!(cancelled.to, OrderState::Cancelled);
                assert_eq!(cancelled.version, 1);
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

    let outcome = machine
        .fire(
            "o-1",
            OrderEvent::Submit,
            FireOptions::new().with_expected_version(1),
        )
        .await
        .expect("反例复现：未校验 expected_version == current.version 导致终态被覆盖");

    assert_eq!(outcome.from, OrderState::Draft);
    assert_eq!(outcome.to, OrderState::Submitted);
    assert_eq!(outcome.version, 2);

    let current = machine.load("o-1").await.unwrap().unwrap();
    assert_eq!(current.state, OrderState::Submitted);
    let history = machine.history("o-1", 10, None).await.unwrap();
    assert_eq!(history.len(), 2);
    // 审计链断裂：v1 落在 Cancelled，v2 却声称从 Draft 转移到 Submitted。
    assert_eq!(history[1].to_state, "cancelled");
    assert_eq!(history[0].from_state, "draft");
    assert_ne!(history[1].to_state, history[0].from_state);
}

/// INV-18 反例：复用已有 `idempotency_key` 触发不同事件时，`fire` 直接重放原事件结果而不校验事件一致性。
#[tokio::test]
async fn inv18_poc_idempotency_key_replays_mismatched_event() {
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

    let replayed = machine
        .fire(
            "o-2",
            OrderEvent::Cancel,
            FireOptions::new().with_key("k-shared"),
        )
        .await
        .expect("反例复现：不同事件复用同一幂等键被静默重放而非拒绝");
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
