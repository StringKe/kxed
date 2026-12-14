use super::OrderCreated;
use crate::domain_events::plugin::DomainEventsPlugin;
use crate::domain_events::types::{DomainEventEnvelope, ReplayRequest};
use crate::domain_events::{MESH_RPC_REPLAY, MESH_TOPIC_EVENT};
use crate::mesh::plugin::test_mesh_loopback_pair;
use kxed_core::command::CommandProcess;
use kxed_core::testing::PluginHarness;
use kxed_core::ProcessRole;
use parking_lot::Mutex;
use std::sync::Arc;

#[tokio::test]
async fn command_process_skips_mesh_handlers_while_web_role_registers_them() {
    let ((caller_mesh, _), (_target_mesh, target_registrar)) =
        test_mesh_loopback_pair("gw-caller", "gw-cmd");
    let mut cmd_harness = PluginHarness::new()
        .state(CommandProcess)
        .state(target_registrar)
        .plugin(DomainEventsPlugin::new("gw-cmd"))
        .boot()
        .await
        .expect("boot command harness");

    let env = DomainEventEnvelope {
        event_id: "evt-cmd-skip".to_owned(),
        source_service: "gw-caller".to_owned(),
        event_name: "orders.created".to_owned(),
        schema_version: 1,
        idempotency_key: "evt-cmd-skip".to_owned(),
        partition_key: "p1".to_owned(),
        entity_key: None,
        payload_json: serde_json::to_string(&OrderCreated {
            order_id: "ord-cmd".to_owned(),
            amount_cents: 1,
            revoked: false,
        })
        .unwrap(),
        occurred_at_ms: 1,
        source_updated_at_ms: 1,
        target_consumer_group: Some("cmd-group".to_owned()),
        replay: false,
        force_override: false,
        request_id: None,
        traceparent: None,
    };
    let err = caller_mesh
        .peer("gw-cmd")
        .notify_ack(MESH_TOPIC_EVENT, &env)
        .await
        .expect_err("CommandProcess must not register MESH_TOPIC_EVENT handler");
    assert!(!err.to_string().is_empty());
    cmd_harness.shutdown().await.expect("shutdown cmd harness");

    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen_ref = Arc::clone(&seen);
    let ((caller_mesh, _), (_web_mesh, web_registrar)) =
        test_mesh_loopback_pair("gw-caller", "gw-web");
    let mut web_harness = PluginHarness::new()
        .state(ProcessRole::Web)
        .state(web_registrar)
        .plugin(
            DomainEventsPlugin::new("gw-web").with_subscribe::<OrderCreated, _, _>(
                "web-group",
                move |evt, _| {
                    let seen = Arc::clone(&seen_ref);
                    async move {
                        seen.lock().push(evt.order_id);
                        Ok(())
                    }
                },
            ),
        )
        .boot()
        .await
        .expect("boot web harness");

    let mut web_env = env;
    web_env.event_id = "evt-web-ok".to_owned();
    web_env.idempotency_key = "evt-web-ok".to_owned();
    web_env.target_consumer_group = Some("web-group".to_owned());
    caller_mesh
        .peer("gw-web")
        .notify_ack(MESH_TOPIC_EVENT, &web_env)
        .await
        .expect("ProcessRole::Web must register MESH_TOPIC_EVENT");
    assert_eq!(*seen.lock(), vec!["ord-cmd".to_owned()]);

    let replay: crate::domain_events::ReplayReport = caller_mesh
        .peer("gw-web")
        .call(
            MESH_RPC_REPLAY,
            &ReplayRequest {
                event_name: "orders.created".to_owned(),
                consumer_group: "web-group".to_owned(),
                from_occurred_at_ms: None,
                to_occurred_at_ms: None,
                limit: Some(10),
            },
        )
        .await
        .expect("ProcessRole::Web must register MESH_RPC_REPLAY");
    assert_eq!(replay.matched, 0);
    web_harness.shutdown().await.expect("shutdown web harness");
}
