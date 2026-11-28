use crate::state_machine::{
    EventKey, FireOptions, MachineDefinition, MemoryStateMachineStore, StateKey, StateMachineError,
    StateMachineHandle,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum OrderState {
    Draft,
    PendingPayment,
    Paid,
    Cancelled,
}

impl StateKey for OrderState {
    fn as_str(&self) -> &str {
        match self {
            Self::Draft => "draft",
            Self::PendingPayment => "pending_payment",
            Self::Paid => "paid",
            Self::Cancelled => "cancelled",
        }
    }

    fn from_str(raw: &str) -> Option<Self> {
        match raw {
            "draft" => Some(Self::Draft),
            "pending_payment" => Some(Self::PendingPayment),
            "paid" => Some(Self::Paid),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum OrderEvent {
    Submit,
    Pay,
    Cancel,
}

impl EventKey for OrderEvent {
    fn as_str(&self) -> &str {
        match self {
            Self::Submit => "submit",
            Self::Pay => "pay",
            Self::Cancel => "cancel",
        }
    }

    fn from_str(raw: &str) -> Option<Self> {
        match raw {
            "submit" => Some(Self::Submit),
            "pay" => Some(Self::Pay),
            "cancel" => Some(Self::Cancel),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct OrderData {
    pub amount_cents: i64,
}

pub(super) fn order_definition(
    hook_hits: Arc<AtomicUsize>,
) -> MachineDefinition<OrderState, OrderEvent, OrderData> {
    MachineDefinition::<OrderState, OrderEvent, OrderData>::builder("order", OrderState::Draft)
        .transition(
            OrderState::Draft,
            OrderEvent::Submit,
            OrderState::PendingPayment,
        )
        .guarded_transition(
            OrderState::PendingPayment,
            OrderEvent::Pay,
            OrderState::Paid,
            |ctx| {
                if ctx.data.amount_cents > 0 {
                    Ok(())
                } else {
                    Err("amount must be positive".to_owned())
                }
            },
        )
        .transition(
            OrderState::PendingPayment,
            OrderEvent::Cancel,
            OrderState::Cancelled,
        )
        .on_after_transition(move |_| {
            let hits = Arc::clone(&hook_hits);
            Box::pin(async move {
                hits.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
        })
        .build()
        .expect("valid order machine")
}

#[test]
fn duplicate_transition_rule_is_rejected() {
    let err = MachineDefinition::<OrderState, OrderEvent, ()>::builder("order", OrderState::Draft)
        .transition(
            OrderState::Draft,
            OrderEvent::Submit,
            OrderState::PendingPayment,
        )
        .transition(OrderState::Draft, OrderEvent::Submit, OrderState::Cancelled)
        .build()
        .err()
        .expect("duplicate transition must fail");
    assert!(matches!(err, StateMachineError::InvalidDefinition(_)));
}

#[test]
fn mermaid_diagram_and_allowed_events_reflect_definition() {
    let def = order_definition(Arc::new(AtomicUsize::new(0)));
    assert!(def.can_transition(&OrderState::Draft, &OrderEvent::Submit));
    assert!(!def.can_transition(&OrderState::Draft, &OrderEvent::Pay));
    assert_eq!(
        def.allowed_events(&OrderState::PendingPayment),
        vec![OrderEvent::Cancel, OrderEvent::Pay]
    );
    let diagram = def.to_mermaid();
    assert!(diagram.contains("stateDiagram-v2"));
    assert!(diagram.contains("[*] --> draft"));
    assert!(diagram.contains("pending_payment --> paid: pay"));
}

#[tokio::test]
async fn guard_rejects_and_hook_fires_only_on_real_commit() {
    let hits = Arc::new(AtomicUsize::new(0));
    let handle = StateMachineHandle::new(
        Arc::new(MemoryStateMachineStore::default()),
        Duration::from_secs(5),
    );
    let sm = handle.bind(order_definition(Arc::clone(&hits)));

    sm.create("ord-1", OrderData { amount_cents: 0 })
        .await
        .unwrap();
    sm.fire("ord-1", OrderEvent::Submit, FireOptions::new())
        .await
        .unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    let err = sm
        .fire("ord-1", OrderEvent::Pay, FireOptions::new())
        .await
        .unwrap_err();
    assert!(matches!(err, StateMachineError::GuardRejected { .. }));
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    // 通过允许的转移写入有效金额后再次测试正常流转与幂等重放。
    sm.create("ord-2", OrderData { amount_cents: 500 })
        .await
        .unwrap();
    sm.fire("ord-2", OrderEvent::Submit, FireOptions::new())
        .await
        .unwrap();
    let first = sm
        .fire(
            "ord-2",
            OrderEvent::Pay,
            FireOptions::new()
                .with_key("pay-ord-2")
                .with_actor("user-1"),
        )
        .await
        .unwrap();
    assert!(!first.idempotent_replay);
    assert_eq!(first.to, OrderState::Paid);
    assert_eq!(hits.load(Ordering::SeqCst), 3);

    let replay = sm
        .fire(
            "ord-2",
            OrderEvent::Pay,
            FireOptions::new().with_key("pay-ord-2"),
        )
        .await
        .unwrap();
    assert!(replay.idempotent_replay);
    assert_eq!(replay.version, first.version);
    assert_eq!(hits.load(Ordering::SeqCst), 3);
}
