use crate::domain_events::{DomainEventsConfig, DomainEventsPlugin};
use crate::proptest_support::run_cases;
use kxed_core::plugin::PluginId;
use kxed_core::{ConfigLoader, check_registered_sections, unregistered_owner_sections};

#[test]
fn strict_config_claims_domain_events_only_for_registered_readers() {
    let owner = [PluginId::of::<DomainEventsPlugin>()];
    run_cases(32, 0xd6ee_8fdb, |rng, seed| {
        let size = rng.range(1, 4096) as u32;
        let attempts = rng.range(1, 16) as u32;
        let make = |key: &str, value: u32| {
            ConfigLoader::testing()
                .with_override(key, value)
                .unwrap()
                .with_override("domain_events.max_attempts", attempts)
                .unwrap()
                .load()
                .unwrap()
        };
        let repo = make("domain_events.batch_size", size);
        assert!(repo.unclaimed_namespaces().is_empty(), "seed={seed}");
        let missing = unregistered_owner_sections(&repo, &[]).unwrap();
        assert!(
            missing
                .iter()
                .any(|s| s == "domain_events (DomainEventsPlugin)"),
            "seed={seed} {missing:?}"
        );
        assert!(
            unregistered_owner_sections(&repo, &owner)
                .unwrap()
                .is_empty()
        );
        assert!(check_registered_sections(&repo, &owner).is_empty());
        let cfg = repo.config::<DomainEventsConfig>().unwrap();
        assert_eq!((cfg.batch_size, cfg.max_attempts), (size, attempts));

        for (key, value) in [
            ("domain_events.batch_size", 0),
            ("domain_events.relay_concurrency", 0),
            ("domain_events.batch_szie", size),
        ] {
            let errors = check_registered_sections(&make(key, value), &owner);
            assert!(
                errors
                    .iter()
                    .any(|e| e.to_string().contains("domain_events")),
                "seed={seed} {key} {errors:?}"
            );
        }
    });
}

#[test]
fn relay_concurrency_defaults_to_8_and_rejects_zero() {
    use kxed_core::ConfigSection as _;

    let default_cfg = DomainEventsConfig::default();
    assert_eq!(default_cfg.relay_concurrency, 8);
    assert!(default_cfg.validate().is_ok());

    let zero_cfg = DomainEventsConfig {
        relay_concurrency: 0,
        ..Default::default()
    };
    let err = zero_cfg
        .validate()
        .expect_err("relay_concurrency = 0 must fail validation");
    assert!(
        err.to_string().contains("relay_concurrency"),
        "unexpected error: {err}"
    );
}

#[test]
fn cleanup_config_parses_optional_retentions_and_rejects_zero() {
    use kxed_core::ConfigSection as _;
    use std::time::Duration;

    let default_cfg = DomainEventsConfig::default();
    assert!(!default_cfg.cleanup.enabled);
    assert!(default_cfg.cleanup.outbox_retention.is_none());
    assert!(default_cfg.cleanup.inbox_retention.is_none());
    assert!(default_cfg.cleanup.watermark_retention.is_none());

    let repo = ConfigLoader::testing()
        .with_override("domain_events.cleanup.enabled", true)
        .unwrap()
        .with_override("domain_events.cleanup.batch_size", 500)
        .unwrap()
        .with_override("domain_events.cleanup.outbox_retention", "7d")
        .unwrap()
        .with_override("domain_events.cleanup.inbox_retention", "14d")
        .unwrap()
        .load()
        .unwrap();
    let cfg = repo.config::<DomainEventsConfig>().unwrap();
    assert!(cfg.cleanup.enabled);
    assert_eq!(cfg.cleanup.batch_size, 500);
    assert_eq!(
        cfg.cleanup.outbox_retention,
        Some(Duration::from_secs(7 * 86_400))
    );
    assert_eq!(
        cfg.cleanup.inbox_retention,
        Some(Duration::from_secs(14 * 86_400))
    );
    assert!(cfg.cleanup.watermark_retention.is_none());
    assert!(cfg.validate().is_ok());

    let mut invalid = (*cfg).clone();
    invalid.cleanup.watermark_retention = Some(Duration::ZERO);
    let err = invalid
        .validate()
        .expect_err("zero watermark_retention must fail validation");
    assert!(
        err.to_string().contains("watermark_retention"),
        "unexpected error: {err}"
    );
}

#[derive(serde::Serialize)]
struct LocalOrderPaid {
    order_id: String,
}

impl kxed_runtime::event::Event for LocalOrderPaid {
    const NAME: &'static str = "local.order.paid";
}

#[derive(serde::Serialize)]
struct UnbridgedEvent {
    id: u64,
}

impl kxed_runtime::event::Event for UnbridgedEvent {
    const NAME: &'static str = "local.unbridged";
}

#[tokio::test]
async fn bridge_event_forwards_registered_event_and_reports_process_local_surface() {
    use crate::domain_events::{DomainEvents, MemoryDomainEventStore};
    use kxed_core::plugin::{Plugin, PluginManager, ProcessLocalProbe};
    use kxed_core::{ProcessLocalSurface, ProcessTopology};
    use std::sync::Arc;

    // 预检与进程内面：无 SeaOrmPlugin 且无共享 store 时报告 DomainEvents；显式注入 MemoryDomainEventStore 同样报告。
    let probe_mem = ProcessLocalProbe::new(ConfigLoader::testing().load().unwrap(), Vec::new());
    let uses = DomainEventsPlugin::new("billing")
        .process_local_surfaces(&probe_mem)
        .unwrap();
    assert_eq!(uses.len(), 1);
    assert_eq!(uses[0].surface, ProcessLocalSurface::DomainEvents);
    let injected_uses = DomainEventsPlugin::new("billing")
        .with_store(Arc::new(MemoryDomainEventStore::new()))
        .process_local_surfaces(&probe_mem)
        .unwrap();
    assert_eq!(injected_uses.len(), 1);
    assert_eq!(injected_uses[0].surface, ProcessLocalSurface::DomainEvents);
    <DomainEventsPlugin as Plugin>::check_type_config(&probe_mem).unwrap();

    // 声明式桥接：已登记事件写入 Outbox 并映射为目标事件名，未登记事件忽略。
    let repo = ConfigLoader::testing()
        .with_override("domain_events.enabled", false)
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repo).unwrap();
    manager
        .provide_framework_state(ProcessTopology::single_process())
        .unwrap();
    manager
        .register(
            DomainEventsPlugin::new("billing")
                .with_store(Arc::new(MemoryDomainEventStore::new()))
                .bridge_event::<LocalOrderPaid>("billing.order.paid.v1"),
        )
        .unwrap();
    manager.boot().await.unwrap();

    let svc = manager.app_state().get::<DomainEvents>().unwrap();
    assert_eq!(
        svc.bridged_event_name::<LocalOrderPaid>(),
        Some("billing.order.paid.v1")
    );
    assert_eq!(svc.bridged_event_name::<UnbridgedEvent>(), None);

    let bridged = svc
        .forward_bridged(&LocalOrderPaid {
            order_id: "ord-9".to_owned(),
        })
        .await
        .unwrap()
        .expect("bridged event must write outbox record");
    assert_eq!(bridged.event_name, "billing.order.paid.v1");
    assert!(bridged.payload_json.contains("ord-9"));

    assert!(
        svc.forward_bridged(&UnbridgedEvent { id: 1 })
            .await
            .unwrap()
            .is_none()
    );
    manager.shutdown().await.unwrap();
}
