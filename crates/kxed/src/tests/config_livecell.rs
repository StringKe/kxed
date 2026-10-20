// livecell.* 配置合同的测试。feature 开启时走 typed section 合同；feature 关闭时
// 命名空间不被识别，键必须是惰性的，不得影响进程启动。
use kxed_core::{ConfigLoader, ConfigRepository};

fn repository_with(overrides: &[(&str, serde_json::Value)]) -> ConfigRepository {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, value.clone()).expect("override");
    }
    loader.load().expect("config load")
}

#[cfg(feature = "livecell")]
mod typed_section_contract {
    use crate::plugins::livecell::{LivecellConfig, LivecellSwitchMode};
    use kxed_core::ConfigError;
    use serde_json::json;
    use std::time::Duration;

    fn section(
        overrides: &[(&str, serde_json::Value)],
    ) -> Result<std::sync::Arc<LivecellConfig>, ConfigError> {
        super::repository_with(overrides).config::<LivecellConfig>()
    }

    #[test]
    fn livecell_section_defaults_match_the_product_contract() {
        let section = section(&[]).expect("section");
        let recovery = section.recovery();
        let forward = section.forward();
        assert_eq!(recovery.enabled, LivecellSwitchMode::Auto);
        assert_eq!(recovery.max_store_bytes, 256 * 1024);
        assert_eq!(forward.enabled, LivecellSwitchMode::Auto);
        assert_eq!(forward.timeout, Duration::from_secs(5));
        assert_eq!(forward.gone_grace, Duration::from_secs(3));
        assert_eq!(forward.stream_window, 8);
        assert_eq!(forward.stream_budget_bytes, 64 * 1024 * 1024);
        assert_eq!(forward.max_in_flight, 256);
        assert_eq!(forward.source_requests_per_second, 32);
        assert_eq!(forward.max_channels, 4096);
        assert_eq!(forward.max_attachments, 4096);
        assert_eq!(forward.connection_idle_timeout, Duration::from_secs(30));
        assert_eq!(forward.max_pending_uploads, 256);
    }

    #[test]
    fn livecell_section_accepts_scalar_and_object_recovery_forms() {
        let scalar = section(&[("livecell.recovery", json!(true))]).expect("scalar section");
        assert_eq!(scalar.recovery().enabled, LivecellSwitchMode::On);
        assert_eq!(scalar.recovery().max_store_bytes, 256 * 1024);

        let detailed = section(&[
            ("livecell.recovery.enabled", json!(false)),
            ("livecell.recovery.max_store_bytes", json!(8192)),
        ])
        .expect("detailed section");
        assert_eq!(detailed.recovery().enabled, LivecellSwitchMode::Off);
        assert_eq!(detailed.recovery().max_store_bytes, 8192);
    }

    #[test]
    fn livecell_section_overrides_apply_through_the_typed_layer() {
        let section = section(&[
            ("livecell.forward.enabled", json!(true)),
            ("livecell.forward.timeout", json!("1s")),
            ("livecell.forward.stream_window", json!(16)),
        ])
        .expect("section");
        assert_eq!(section.forward().enabled, LivecellSwitchMode::On);
        assert_eq!(section.forward().timeout, Duration::from_secs(1));
        assert_eq!(section.forward().stream_window, 16);
    }

    #[test]
    fn livecell_section_is_fail_closed_on_out_of_range_values() {
        for (path, value) in [
            ("livecell.recovery.max_store_bytes", json!(4095)),
            (
                "livecell.recovery.max_store_bytes",
                json!(4 * 1024 * 1024 + 1),
            ),
            ("livecell.forward.timeout", json!("50ms")),
            ("livecell.forward.timeout", json!("31s")),
            ("livecell.forward.timeout", json!("9s")),
            ("livecell.forward.gone_grace", json!("100ms")),
            ("livecell.forward.gone_grace", json!("61s")),
            ("livecell.forward.stream_window", json!(0)),
            ("livecell.forward.stream_window", json!(33)),
            (
                "livecell.forward.stream_budget_bytes",
                json!(1024 * 1024 - 1),
            ),
            (
                "livecell.forward.stream_budget_bytes",
                json!(512 * 1024 * 1024 + 1),
            ),
            ("livecell.forward.max_in_flight", json!(0)),
            ("livecell.forward.max_in_flight", json!(1025)),
            ("livecell.forward.source_requests_per_second", json!(0)),
            ("livecell.forward.source_requests_per_second", json!(4097)),
            ("livecell.forward.max_channels", json!(0)),
            ("livecell.forward.max_channels", json!(65537)),
            ("livecell.forward.max_attachments", json!(0)),
            ("livecell.forward.connection_idle_timeout", json!("1s")),
            ("livecell.forward.connection_idle_timeout", json!("301s")),
            ("livecell.forward.max_pending_uploads", json!(0)),
            ("livecell.forward.max_pending_uploads", json!(4097)),
        ] {
            let error = section(&[(path, value)]).expect_err("out-of-range value must fail closed");
            assert!(
                matches!(&error, ConfigError::Section { namespace, .. } if *namespace == "livecell"),
                "{path}"
            );
        }
    }

    #[test]
    fn livecell_section_rejects_unknown_typed_fields_without_echoing_values() {
        let error = section(&[("livecell.forward.secret_field", json!("hunter2"))])
            .expect_err("unknown field must fail closed");
        let ConfigError::Section { namespace, message } = &error else {
            panic!("expected section error, got {error:?}");
        };
        assert_eq!(*namespace, "livecell");
        assert!(message.contains("unknown typed field"), "{message}");
        assert!(
            !message.contains("hunter2"),
            "error must not echo the configured value: {message}"
        );
    }

    #[test]
    fn livecell_section_rejects_switch_values_outside_bool_and_auto() {
        assert!(section(&[("livecell.forward.enabled", json!("maybe"))]).is_err());
        assert!(section(&[("livecell.recovery.enabled", json!("maybe"))]).is_err());
    }

    #[test]
    fn livecell_switch_modes_resolve_auto_from_cluster_state() {
        let resolved = section(&[
            ("livecell.recovery", json!("auto")),
            ("livecell.forward.enabled", json!("auto")),
        ])
        .expect("section");
        assert!(resolved.recovery().enabled.resolve(true));
        assert!(resolved.forward().enabled.resolve(true));
        assert!(!resolved.recovery().enabled.resolve(false));
        assert!(!resolved.forward().enabled.resolve(false));

        let forced = section(&[("livecell.forward.enabled", json!(false))]).expect("section");
        assert!(!forced.forward().enabled.resolve(true));
    }
}

#[cfg(not(feature = "livecell"))]
mod feature_off_contract {
    use super::repository_with;
    use crate::runtime::RuntimeConfig;
    use serde_json::json;

    #[test]
    fn livecell_keys_are_inert_when_the_feature_is_disabled() {
        for (path, value) in [
            ("livecell.recovery", json!("auto")),
            ("livecell.forward.enabled", json!(true)),
            ("livecell.forward.max_in_flight", json!(0)),
        ] {
            let repository = repository_with(&[(path, value)]);
            assert!(
                RuntimeConfig::from_repository(repository).is_ok(),
                "{path} must not fail boot without the livecell feature"
            );
        }
    }
}
