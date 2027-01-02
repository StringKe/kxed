#![cfg(all(feature = "testing", feature = "domain-events-mesh"))]

use kxed::App;
use kxed::plugins::domain_events::{
    AppCtxDomainEvents, DomainEventsPlugin, OutboxHistoryQuery, OutboxStatus,
};
use kxed::plugins::mesh::MeshPlugin;
use kxed::testing::{TestApp, TestConfigExt, config};

async fn assert_rejected(app: App, reason: &str) {
    let report = app.check_config();
    assert!(
        report.errors.iter().any(|error| error.contains(reason)),
        "{report}"
    );
    let error = Box::pin(app.start())
        .await
        .err()
        .expect("startup must fail");
    assert!(error.to_string().contains(reason), "{error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn explicit_overrides_still_require_a_registered_reader() {
    for key in ["domain_events.enabled", "mesh.enabled"] {
        let loader = config().with_override(key, false).unwrap();
        assert_rejected(
            App::new().without_logging().config(loader),
            "read by plugins this App does not register",
        )
        .await;
    }
}

#[derive(serde::Serialize)]
struct OrderCreated;

impl kxed::event::Event for OrderCreated {
    const NAME: &'static str = "orders.created";
}

fn routed() -> DomainEventsPlugin {
    DomainEventsPlugin::new("orders").with_route("orders.created", "billing", "invoices")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn preset_preserves_the_outbox_and_only_disables_registered_plugins() {
    for (mesh, events) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut loader = config().without_mesh_and_domain_events();
        let mut app = App::new().without_logging();
        if mesh {
            loader = loader.with_override("mesh.enabled", true).unwrap();
            app = app.plugin(MeshPlugin::new());
        }
        if events {
            loader = loader
                .with_override("domain_events.enabled", true)
                .unwrap()
                .with_override("domain_events.max_attempts", 7)
                .unwrap();
            app = app.plugin(routed());
        }
        let app = app.config(loader);
        let report = app.check_config();
        assert!(report.is_ok(), "{report}");
        let running = TestApp::start(app).await.unwrap();
        assert!(running.mesh_addr().is_none());
        let service = running.app().domain_events();
        if events {
            assert!(!service.config().unwrap().enabled);
            let record = service.emit(&OrderCreated).await.unwrap();
            assert_eq!(record.max_attempts, 7);
        }
        running.shutdown().await.unwrap();
        if events {
            let pending = service
                .query_history(OutboxHistoryQuery {
                    event_name: "orders.created".into(),
                    statuses: vec![OutboxStatus::Pending],
                    ..Default::default()
                })
                .await
                .unwrap();
            assert_eq!(pending.items.len(), 1);
            assert_eq!(pending.items[0].attempts, 0);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn domain_events_only_preserves_a_live_mesh_and_covers_deferred_plugins() {
    let loader = config()
        .with_override("mesh.enabled", true)
        .unwrap()
        .with_override("mesh.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("mesh.psk", "k".repeat(32))
        .unwrap()
        .without_domain_events();
    let app = App::new()
        .without_logging()
        .config(loader)
        .plugin(MeshPlugin::new())
        .plugins_with(|_| async { Ok((routed(),)) });
    let report = app.check_config();
    assert!(report.is_ok(), "{report}");
    let running = app.start().await.unwrap();
    assert!(running.mesh_addr().unwrap().ip().is_loopback());
    assert!(!running.app().domain_events().config().unwrap().enabled);
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn preset_does_not_hide_invalid_configuration() {
    for (key, reason) in [
        (
            "domain_events.enabled",
            "read by plugins this App does not register",
        ),
        ("misspelled.enabled", "misspelled"),
    ] {
        let loader = config()
            .with_override(key, false)
            .unwrap()
            .without_mesh_and_domain_events();
        assert_rejected(App::new().without_logging().config(loader), reason).await;
    }
    let loader = config()
        .with_override("domain_events.max_attempts", 0)
        .unwrap()
        .without_domain_events();
    assert_rejected(
        App::new().without_logging().config(loader).plugin(routed()),
        "max_attempts must be greater than 0",
    )
    .await;
}
