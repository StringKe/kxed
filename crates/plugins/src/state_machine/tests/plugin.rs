use crate::state_machine::tests::core::{order_definition, OrderData, OrderEvent, OrderState};
use crate::state_machine::{
    FireOptions, MemoryStateMachineStore, StateMachineHandle, StateMachinePlugin,
};
use kxed_core::plugin::{LifecyclePhase, Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessLocalSurface, ProcessTopology};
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

#[tokio::test]
async fn clustered_memory_backend_requires_process_local_acknowledgement() {
    let config = ConfigLoader::testing().load().unwrap();
    let probe = ProcessLocalProbe::new(config, Vec::new());
    let uses = StateMachinePlugin::new()
        .process_local_surfaces(&probe)
        .unwrap();
    assert_eq!(uses.len(), 1);
    assert_eq!(uses[0].surface, ProcessLocalSurface::StateMachine);
    assert!(
        StateMachinePlugin::adapter(MemoryStateMachineStore::default())
            .process_local_surfaces(&probe)
            .unwrap()
            .is_empty()
    );

    let denied = PluginHarness::new()
        .topology(ProcessTopology::cluster())
        .plugin(StateMachinePlugin::new())
        .boot()
        .await
        .err()
        .expect("clustered memory state_machine must fail closed");
    assert!(denied.is_configuration(), "{denied}");
    let message = denied.to_string();
    assert!(message.contains("state_machine"), "{message}");
    assert!(
        message.contains("fabric.allow_process_local = [\"state_machine\"]"),
        "{message}"
    );

    let acknowledged = ProcessTopology::cluster();
    acknowledged.allow_process_local(ProcessLocalSurface::StateMachine);
    let mut running = PluginHarness::new()
        .topology(acknowledged)
        .plugin(StateMachinePlugin::new())
        .boot()
        .await
        .expect("acknowledged state_machine should boot in cluster");
    running.shutdown().await.unwrap();
}
