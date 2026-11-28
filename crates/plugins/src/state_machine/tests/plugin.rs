use crate::state_machine::tests::core::{order_definition, OrderData, OrderEvent, OrderState};
use crate::state_machine::{
    FireOptions, MemoryStateMachineStore, StateMachineHandle, StateMachinePlugin,
};
use kxed_core::plugin::LifecyclePhase;
use kxed_core::testing::PluginHarness;
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;

#[tokio::test]
async fn plugin_default_memory_lifecycle_and_shutdown() {
    let mut running = PluginHarness::new()
        .plugin(StateMachinePlugin::new())
        .boot()
        .await
        .unwrap();
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Ready);
    assert!(running.status::<StateMachinePlugin>().unwrap().ready);

    let handle = running.require_state::<StateMachineHandle>().unwrap();
    let sm = handle.bind(order_definition(Arc::new(AtomicUsize::new(0))));
    sm.create("p-1", OrderData { amount_cents: 99 })
        .await
        .unwrap();
    let outcome = sm
        .fire("p-1", OrderEvent::Submit, FireOptions::new())
        .await
        .unwrap();
    assert_eq!(outcome.to, OrderState::PendingPayment);

    running.shutdown().await.unwrap();
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
    assert!(running.state::<StateMachineHandle>().is_none());
}

#[tokio::test]
async fn plugin_custom_adapter_works_and_rejects_backend_config_conflict() {
    let custom = MemoryStateMachineStore::new(16);
    let mut running = PluginHarness::new()
        .plugin(StateMachinePlugin::adapter(custom))
        .boot()
        .await
        .unwrap();
    let handle = running.require_state::<StateMachineHandle>().unwrap();
    let sm = handle.bind(order_definition(Arc::new(AtomicUsize::new(0))));
    let rec = sm
        .create("custom-1", OrderData { amount_cents: 10 })
        .await
        .unwrap();
    assert_eq!(rec.state, OrderState::Draft);
    running.shutdown().await.unwrap();

    // 显式注入自定义适配器时，配置文件不得再设置 state_machine.backend。
    let err = PluginHarness::new()
        .config_override("state_machine.backend", "memory")
        .plugin(StateMachinePlugin::adapter(
            MemoryStateMachineStore::default(),
        ))
        .boot()
        .await
        .err()
        .expect("conflicting backend config must fail closed");
    assert!(err.to_string().contains("state_machine.backend"));
}

#[tokio::test]
async fn invalid_config_fails_closed() {
    let err = PluginHarness::new()
        .config_override("state_machine.max_history_per_entity", 0_i64)
        .plugin(StateMachinePlugin::new())
        .boot()
        .await
        .err()
        .expect("zero max_history_per_entity must fail closed");
    assert!(err.to_string().contains("max_history_per_entity"));
}
