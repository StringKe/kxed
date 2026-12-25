use super::EventConfig;
use crate::event::EventPlugin;
use kxed_core::plugin::{Plugin, PluginManager, ProcessLocalProbe};
use kxed_core::{ConfigLoader, ConfigRepository};
use serde_json::{Value, json};
use std::time::Duration;

fn repository(value: Value) -> ConfigRepository {
    ConfigLoader::testing()
        .with_override("event", value)
        .unwrap()
        .load()
        .unwrap()
}

#[test]
fn default_timeout_and_source_precedence() {
    let config = ConfigLoader::testing().load().unwrap();
    assert_eq!(
        config.config::<EventConfig>().unwrap().handler_timeout(),
        Duration::from_secs(30)
    );
    let config = ConfigLoader::testing()
        .with_default("event.handler_timeout", "700ms")
        .unwrap()
        .with_override("event.handler_timeout", "25ms")
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(
        config.config::<EventConfig>().unwrap().handler_timeout,
        Duration::from_millis(25)
    );
    assert_eq!(
        config.config::<EventConfig>().unwrap().max_hops(),
        crate::event::DEFAULT_MAX_EVENT_HOPS
    );
    let custom_hops = ConfigLoader::testing()
        .with_override("event.max_hops", 12)
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(custom_hops.config::<EventConfig>().unwrap().max_hops(), 12);
}

#[test]
fn invalid_timeout_fails_preflight_and_build_with_redacted_errors() {
    for value in [
        json!({"handler_timeout": "0s"}),
        json!({"handler_timeout": "1s", "max_hops": 0}),
        json!({"handler_timeout": "1s", "max_hops": 33}),
        json!({"handler_timeout": "-1s"}),
        json!({"handler_timeout": "18446744073709551615s"}),
        json!({"handler_timeout": 30}),
        json!({"handler_timeout": "private-value"}),
        json!({"handler_timeout": "1s", "unknown": "private-value"}),
    ] {
        let config = repository(value);
        let probe = ProcessLocalProbe::new(config.clone(), Vec::new());
        let preflight = EventPlugin::check_type_config(&probe)
            .unwrap_err()
            .to_string();
        assert!(!preflight.contains("private-value"), "{preflight}");
        let mut manager = PluginManager::new();
        manager.provide(config).unwrap();
        manager.register(EventPlugin::new()).unwrap();
        let build = manager.build().unwrap_err().to_string();
        assert!(build.contains(&preflight), "{preflight}; {build}");
    }
}
