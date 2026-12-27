use super::{MockTransport, OrderCreated};
use crate::domain_events::{DomainEvents, DomainEventsPlugin, MemoryDomainEventStore};
use kxed_core::plugin::{Plugin, PluginId, ProcessLocalProbe};
use kxed_core::testing::{EVENT_LIMIT, PluginHarness};
use kxed_core::{ConfigLoader, ProcessLocalSurface};
use std::sync::Arc;
use std::time::Duration;

const POLL_STEP: Duration = Duration::from_millis(10);

#[test]
fn domain_events_check_memory_store_detection() {
    let repo = ConfigLoader::testing().load().unwrap();
    let bare_probe = ProcessLocalProbe::new(repo.clone(), Vec::new());

    let default_plugin = DomainEventsPlugin::new("billing");
    assert!(
        default_plugin
            .check_memory_store(&bare_probe)
            .unwrap()
            .unwrap()
    );
    let surfaces = default_plugin.process_local_surfaces(&bare_probe).unwrap();
    assert_eq!(surfaces.len(), 1);
    assert_eq!(surfaces[0].surface, ProcessLocalSurface::DomainEvents);

    let custom_plugin =
        DomainEventsPlugin::new("billing").with_store(Arc::new(MemoryDomainEventStore::new()));
    assert!(
        custom_plugin
            .check_memory_store(&bare_probe)
            .unwrap()
            .unwrap()
    );
    let injected_surfaces = custom_plugin.process_local_surfaces(&bare_probe).unwrap();
    assert_eq!(injected_surfaces.len(), 1);
    assert_eq!(
        injected_surfaces[0].surface,
        ProcessLocalSurface::DomainEvents
    );

    #[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
    {
        let file_repo = ConfigLoader::testing()
            .with_override("database.url", "sqlite:domain_events_probe.db?mode=rwc")
            .unwrap()
            .load()
            .unwrap();
        let sql_probe = ProcessLocalProbe::new(
            file_repo,
            vec![PluginId::of::<crate::seaorm::SeaOrmPlugin>()],
        );
        assert!(
            !default_plugin
                .check_memory_store(&sql_probe)
                .unwrap()
                .unwrap()
        );
        assert!(
            default_plugin
                .process_local_surfaces(&sql_probe)
                .unwrap()
                .is_empty()
        );

        let mem_repo = ConfigLoader::testing()
            .with_override("database.url", "sqlite::memory:")
            .unwrap()
            .load()
            .unwrap();
        let mem_sql_probe = ProcessLocalProbe::new(
            mem_repo,
            vec![PluginId::of::<crate::seaorm::SeaOrmPlugin>()],
        );
        assert!(
            default_plugin
                .check_memory_store(&mem_sql_probe)
                .unwrap()
                .unwrap()
        );
        assert_eq!(
            default_plugin
                .process_local_surfaces(&mem_sql_probe)
                .unwrap()
                .len(),
            1
        );
    }
    #[cfg(not(all(feature = "domain-events-sql", feature = "seaorm-sqlite")))]
    let _ = (repo, PluginId::of::<DomainEventsPlugin>());
}

#[tokio::test]
async fn domain_events_without_redis_degrades_to_local_notify() {
    let store = Arc::new(MemoryDomainEventStore::new());
    let transport = Arc::new(MockTransport::new(0));

    let mut running = PluginHarness::new()
        .config_override("domain_events.poll_interval", "25s")
        .plugin(
            DomainEventsPlugin::new("orders")
                .with_store(store)
                .with_transport(transport.clone()),
        )
        .boot()
        .await
        .expect("boot domain events without redis");

    let svc = running.require_state::<DomainEvents>().unwrap();
    svc.emit(&OrderCreated {
        order_id: "ord-local-1".to_owned(),
        amount_cents: 1200,
        revoked: false,
    })
    .await
    .unwrap();

    tokio::time::timeout(EVENT_LIMIT, async {
        while transport.delivered().is_empty() {
            tokio::time::sleep(POLL_STEP).await;
        }
    })
    .await
    .expect("local Notify must wake relay immediately without waiting 25s poll_interval");

    assert_eq!(transport.delivered().len(), 1);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn outbound_routes_without_delivery_transport_fail_closed() {
    let repo = ConfigLoader::testing().load().unwrap();
    let probe = ProcessLocalProbe::new(repo, Vec::new());

    let routed =
        DomainEventsPlugin::new("orders").with_route("orders.created", "billing", "gw-billing");
    let err = routed
        .check_config(&probe)
        .expect_err("enabled routes without transport must fail check_config");
    assert!(
        err.to_string().contains("no delivery transport"),
        "unexpected error: {err}"
    );

    let boot_err = PluginHarness::new()
        .plugin(
            DomainEventsPlugin::new("orders")
                .with_store(Arc::new(MemoryDomainEventStore::new()))
                .with_route("orders.created", "billing", "gw-billing"),
        )
        .boot()
        .await
        .err()
        .expect("enabled routes without transport must fail boot");
    assert!(
        boot_err.to_string().contains("no delivery transport"),
        "unexpected boot error: {boot_err}"
    );

    // 无出站路由（纯消费者）或显式关闭或提供 transport 时仍允许正常通过。
    assert!(
        DomainEventsPlugin::new("orders")
            .check_config(&probe)
            .is_ok()
    );
    assert!(
        DomainEventsPlugin::new("orders")
            .with_route("orders.created", "billing", "gw-billing")
            .with_transport(Arc::new(MockTransport::new(0)))
            .check_config(&probe)
            .is_ok()
    );

    #[cfg(feature = "domain-events-mesh")]
    {
        let disabled_mesh = crate::mesh::MeshConfig {
            enabled: false,
            ..Default::default()
        };
        let mesh_disabled_err = PluginHarness::new()
            .plugin(crate::mesh::MeshPlugin::new().with_config(disabled_mesh))
            .plugin(
                DomainEventsPlugin::new("orders")
                    .with_store(Arc::new(MemoryDomainEventStore::new()))
                    .with_route("orders.created", "billing", "gw-billing"),
            )
            .boot()
            .await
            .err()
            .expect("registered but disabled MeshPlugin must fail closed at start");
        assert!(
            mesh_disabled_err
                .to_string()
                .contains("no delivery transport"),
            "unexpected mesh-disabled boot error: {mesh_disabled_err}"
        );
    }
}

#[cfg(feature = "redis")]
#[tokio::test]
async fn domain_events_redis_wakeup_across_web_and_worker_handles() {
    use crate::outbox::wakeup::mock_server::MockRedisPubsubServer;
    use crate::outbox::wakeup_channel_name;
    use crate::redis::RedisPlugin;
    use kxed_core::ProcessRole;

    let server = MockRedisPubsubServer::start().await;
    let channel = wakeup_channel_name(Some("billing"), "domain_events");
    let shared_store = Arc::new(MemoryDomainEventStore::new());
    let web_transport = Arc::new(MockTransport::new(0));
    let worker_transport = Arc::new(MockTransport::new(0));

    let mut worker = PluginHarness::new()
        .state(ProcessRole::Worker)
        .config_override("app.slug", "billing")
        .config_override("redis.url", server.url())
        .config_override("redis.pool_size", 1)
        .config_override("domain_events.poll_interval", "25s")
        .plugin(RedisPlugin::new())
        .plugin(
            DomainEventsPlugin::new("billing")
                .with_store(shared_store.clone())
                .with_transport(worker_transport.clone()),
        )
        .boot()
        .await
        .expect("boot worker domain_events with redis");

    tokio::time::timeout(EVENT_LIMIT, server.wait_for_subscriber(&channel))
        .await
        .expect("worker relay must subscribe to derived redis wakeup channel");

    let mut web = PluginHarness::new()
        .state(ProcessRole::Web)
        .config_override("app.slug", "billing")
        .config_override("redis.url", server.url())
        .config_override("redis.pool_size", 1)
        .config_override("domain_events.poll_interval", "25s")
        .plugin(RedisPlugin::new())
        .plugin(
            DomainEventsPlugin::new("billing")
                .with_store(shared_store)
                .with_transport(web_transport.clone()),
        )
        .boot()
        .await
        .expect("boot web domain_events with redis");

    let web_svc = web.require_state::<DomainEvents>().unwrap();
    assert_eq!(
        web_svc.inner_ref().unwrap().wakeup.redis_channel(),
        Some(channel.as_str())
    );
    web_svc
        .emit(&OrderCreated {
            order_id: "ord-cross-1".to_owned(),
            amount_cents: 9900,
            revoked: false,
        })
        .await
        .unwrap();

    tokio::time::timeout(EVENT_LIMIT, async {
        while worker_transport.delivered().is_empty() {
            tokio::time::sleep(POLL_STEP).await;
        }
    })
    .await
    .expect("web emit must wake worker relay across Redis connections within EVENT_LIMIT");

    assert_eq!(worker_transport.delivered().len(), 1);
    assert!(
        web_transport.delivered().is_empty(),
        "web role must not run background domain events relay"
    );

    web.shutdown().await.unwrap();
    worker.shutdown().await.unwrap();
}
