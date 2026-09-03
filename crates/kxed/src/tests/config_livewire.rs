// livewire.* 配置合同的测试。feature 开启时走 typed section 合同；feature 关闭时
// 命名空间不被识别，键必须是惰性的，不得影响进程启动。
use crate::{ConfigLoader, ConfigRepository};

fn repository_with(overrides: &[(&str, serde_json::Value)]) -> ConfigRepository {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, value.clone()).expect("override");
    }
    loader.load().expect("config load")
}

#[cfg(feature = "livewire")]
mod typed_section_contract {
    use crate::runtime::{LivewireSection, SwitchMode};
    use crate::ConfigError;
    use serde_json::json;
    use std::time::Duration;

    fn section(overrides: &[(&str, serde_json::Value)]) -> Result<std::sync::Arc<LivewireSection>, ConfigError> {
        super::repository_with(overrides).section::<LivewireSection>()
    }

    #[test]
    fn livewire_section_defaults_match_the_product_contract() {
        let section = section(&[]).expect("section");
        let recovery = section.recovery();
        let forward = section.forward();
        assert_eq!(recovery.mode, SwitchMode::Auto);
        assert_eq!(recovery.max_store_bytes, 256 * 1024);
        assert_eq!(forward.enabled, SwitchMode::Auto);
        assert_eq!(forward.timeout, Duration::from_secs(5));
        assert_eq!(forward.gone_grace, Duration::from_secs(3));
        assert_eq!(forward.stream_window, 8);
        assert_eq!(forward.stream_budget_bytes, 64 * 1024 * 1024);
        assert_eq!(forward.max_inflight, 256);
        assert_eq!(forward.source_rps, 32);
        assert_eq!(forward.max_channels, 4096);
        assert_eq!(forward.max_attachments, 4096);
        assert_eq!(forward.connection_ttl, Duration::from_secs(30));
        assert_eq!(forward.max_pending_uploads, 256);
    }

    #[test]
    fn livewire_section_accepts_scalar_and_object_recovery_forms() {
        let scalar = section(&[("livewire.recovery", json!(true))]).expect("scalar section");
        assert_eq!(scalar.recovery().mode, SwitchMode::On);
        assert_eq!(scalar.recovery().max_store_bytes, 256 * 1024);

        let detailed = section(&[
            ("livewire.recovery.mode", json!(false)),
            ("livewire.recovery.max_store_bytes", json!(8192)),
        ])
        .expect("detailed section");
        assert_eq!(detailed.recovery().mode, SwitchMode::Off);
        assert_eq!(detailed.recovery().max_store_bytes, 8192);
    }

    #[test]
    fn livewire_section_overrides_apply_through_the_typed_layer() {
        let section = section(&[
            ("livewire.forward.enabled", json!(true)),
            ("livewire.forward.timeout", json!("1s")),
            ("livewire.forward.stream_window", json!(16)),
        ])
        .expect("section");
        assert_eq!(section.forward().enabled, SwitchMode::On);
        assert_eq!(section.forward().timeout, Duration::from_secs(1));
        assert_eq!(section.forward().stream_window, 16);
    }

    #[test]
    fn livewire_section_is_fail_closed_on_out_of_range_values() {
        for (path, value) in [
            ("livewire.recovery.max_store_bytes", json!(4095)),
            ("livewire.recovery.max_store_bytes", json!(4 * 1024 * 1024 + 1)),
            ("livewire.forward.timeout", json!("50ms")),
            ("livewire.forward.timeout", json!("31s")),
            ("livewire.forward.timeout", json!("9s")),
            ("livewire.forward.gone_grace", json!("100ms")),
            ("livewire.forward.gone_grace", json!("61s")),
            ("livewire.forward.stream_window", json!(0)),
            ("livewire.forward.stream_window", json!(33)),
            ("livewire.forward.stream_budget_bytes", json!(1024 * 1024 - 1)),
            ("livewire.forward.stream_budget_bytes", json!(512 * 1024 * 1024 + 1)),
            ("livewire.forward.max_inflight", json!(0)),
            ("livewire.forward.max_inflight", json!(1025)),
            ("livewire.forward.source_rps", json!(0)),
            ("livewire.forward.source_rps", json!(4097)),
            ("livewire.forward.max_channels", json!(0)),
            ("livewire.forward.max_channels", json!(65537)),
            ("livewire.forward.max_attachments", json!(0)),
            ("livewire.forward.connection_ttl", json!("1s")),
            ("livewire.forward.connection_ttl", json!("301s")),
            ("livewire.forward.max_pending_uploads", json!(0)),
            ("livewire.forward.max_pending_uploads", json!(4097)),
        ] {
            let error = section(&[(path, value)]).expect_err("out-of-range value must fail closed");
            assert!(
                matches!(&error, ConfigError::Section { namespace, .. } if *namespace == "livewire"),
                "{path}"
            );
        }
    }

    #[test]
    fn livewire_section_rejects_unknown_typed_fields_without_echoing_values() {
        let error = section(&[("livewire.forward.secret_field", json!("hunter2"))])
            .expect_err("unknown field must fail closed");
        let ConfigError::Section { namespace, message } = &error else {
            panic!("expected section error, got {error:?}");
        };
        assert_eq!(*namespace, "livewire");
        assert!(message.contains("unknown typed field"), "{message}");
        assert!(!message.contains("hunter2"), "error must not echo the configured value: {message}");
    }

    #[test]
    fn livewire_section_rejects_switch_values_outside_bool_and_auto() {
        assert!(section(&[("livewire.forward.enabled", json!("maybe"))]).is_err());
        assert!(section(&[("livewire.recovery.mode", json!("maybe"))]).is_err());
    }

    #[test]
    fn livewire_switch_modes_resolve_auto_from_cluster_state() {
        let resolved = section(&[
            ("livewire.recovery", json!("auto")),
            ("livewire.forward.enabled", json!("auto")),
        ])
        .expect("section");
        assert!(resolved.recovery().mode.resolve(true));
        assert!(resolved.forward().enabled.resolve(true));
        assert!(!resolved.recovery().mode.resolve(false));
        assert!(!resolved.forward().enabled.resolve(false));

        let forced = section(&[("livewire.forward.enabled", json!(false))]).expect("section");
        assert!(!forced.forward().enabled.resolve(true));
    }
}

#[cfg(not(feature = "livewire"))]
mod feature_off_contract {
    use super::repository_with;
    use crate::runtime::public_config::RuntimeConfig;
    use serde_json::json;

    #[test]
    fn livewire_keys_are_inert_when_the_feature_is_disabled() {
        for (path, value) in [
            ("livewire.recovery", json!("auto")),
            ("livewire.forward.enabled", json!(true)),
            ("livewire.forward.max_inflight", json!(0)),
        ] {
            let repository = repository_with(&[(path, value)]);
            assert!(
                RuntimeConfig::from_repository(repository).is_ok(),
                "{path} must not fail boot without the livewire feature"
            );
        }
    }
}
