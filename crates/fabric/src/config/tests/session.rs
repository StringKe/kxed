use crate::config::FabricConfig;
use std::time::Duration;

#[test]
fn retire_deadline_defaults_to_the_previous_constant() {
    let config = FabricConfig::from_vars(|_| None).unwrap();
    assert_eq!(config.retire_deadline, Duration::from_secs(3));
}

#[test]
fn retire_deadline_reads_the_configured_value() {
    let config = FabricConfig::from_vars(|key| {
        (key == "SESSION_RETIRE_DEADLINE_MS").then(|| "250".to_string())
    })
    .unwrap();
    assert_eq!(config.retire_deadline, Duration::from_millis(250));
}

#[test]
fn retire_deadline_out_of_range_fails_closed_without_echoing_the_input() {
    for value in ["0", "99", "60001", "-1", "soon"] {
        let result = FabricConfig::from_vars(|key| {
            (key == "SESSION_RETIRE_DEADLINE_MS").then(|| value.to_string())
        });
        let error = result
            .err()
            .unwrap_or_else(|| panic!("retire_deadline_ms={value} 必须 fail-closed"));
        let text = error.to_string();
        assert!(text.contains("fabric.session.retire_deadline_ms"), "{text}");
        assert!(!text.contains(value), "错误文案不得回显输入：{text}");
    }
}

#[test]
fn retire_deadline_accepts_both_ends_of_the_supported_range() {
    for (value, expected) in [("100", 100u64), ("60000", 60_000)] {
        let config = FabricConfig::from_vars(|key| {
            (key == "SESSION_RETIRE_DEADLINE_MS").then(|| value.to_string())
        })
        .unwrap();
        assert_eq!(config.retire_deadline, Duration::from_millis(expected));
    }
}

#[test]
fn repository_retire_deadline_override_wins_over_the_file_layer() {
    let repository = kxed_core::ConfigLoader::testing()
        .with_default("fabric.session.retire_deadline_ms", 3000)
        .unwrap()
        .with_override("fabric.session.retire_deadline_ms", 800)
        .unwrap()
        .load()
        .unwrap();
    let config = FabricConfig::from_repository(&repository).unwrap();
    assert_eq!(config.retire_deadline, Duration::from_millis(800));
}

#[test]
fn repository_retire_deadline_fails_closed_on_an_out_of_range_override() {
    let repository = kxed_core::ConfigLoader::testing()
        .with_override("fabric.session.retire_deadline_ms", 61_000)
        .unwrap()
        .load()
        .unwrap();
    let error = FabricConfig::from_repository(&repository).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("fabric.session.retire_deadline_ms"),
        "{error}"
    );
}
