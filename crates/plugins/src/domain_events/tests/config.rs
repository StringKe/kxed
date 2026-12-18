use crate::domain_events::{DomainEventsConfig, DomainEventsPlugin};
use crate::proptest_support::run_cases;
use kxed_core::plugin::PluginId;
use kxed_core::{check_registered_sections, unregistered_owner_sections, ConfigLoader};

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
        assert!(unregistered_owner_sections(&repo, &owner)
            .unwrap()
            .is_empty());
        assert!(check_registered_sections(&repo, &owner).is_empty());
        let cfg = repo.config::<DomainEventsConfig>().unwrap();
        assert_eq!((cfg.batch_size, cfg.max_attempts), (size, attempts));

        for (key, value) in [
            ("domain_events.batch_size", 0),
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
