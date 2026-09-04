use crate::config::{FabricConfig, FabricDetector};
use std::time::Duration;

#[test]
fn detector_defaults_match_the_previous_constants() {
    let config = FabricConfig::from_vars(|_| None).unwrap();
    assert_eq!(config.detector, FabricDetector::default());
    assert_eq!(config.detector.phi_threshold, 8.0);
    assert_eq!(config.detector.gossip_interval, Duration::from_millis(500));
    assert_eq!(config.detector.dead_node_grace, Duration::from_secs(3600));
}

#[test]
fn detector_reads_the_configured_values() {
    let config = FabricConfig::from_vars(|key| match key {
        "DETECTOR_PHI_THRESHOLD" => Some("12.5".to_string()),
        "DETECTOR_GOSSIP_INTERVAL_MS" => Some("200".to_string()),
        "DETECTOR_DEAD_NODE_GRACE_SECS" => Some("600".to_string()),
        _ => None,
    })
    .unwrap();
    assert_eq!(config.detector.phi_threshold, 12.5);
    assert_eq!(config.detector.gossip_interval, Duration::from_millis(200));
    assert_eq!(config.detector.dead_node_grace, Duration::from_secs(600));
}

#[test]
fn detector_out_of_range_fails_closed_without_echoing_the_input() {
    for (key, field, value) in [
        ("DETECTOR_PHI_THRESHOLD", "phi_threshold", "0"),
        ("DETECTOR_PHI_THRESHOLD", "phi_threshold", "64.5"),
        ("DETECTOR_PHI_THRESHOLD", "phi_threshold", "loose"),
        ("DETECTOR_GOSSIP_INTERVAL_MS", "gossip_interval_ms", "49"),
        ("DETECTOR_GOSSIP_INTERVAL_MS", "gossip_interval_ms", "5001"),
        (
            "DETECTOR_DEAD_NODE_GRACE_SECS",
            "dead_node_grace_secs",
            "59",
        ),
        (
            "DETECTOR_DEAD_NODE_GRACE_SECS",
            "dead_node_grace_secs",
            "86401",
        ),
    ] {
        let result = FabricConfig::from_vars(|name| (name == key).then(|| value.to_string()));
        let error = result
            .err()
            .unwrap_or_else(|| panic!("{key}={value} 必须 fail-closed"));
        let text = error.to_string();
        assert!(text.contains(&format!("fabric.detector.{field}")), "{text}");
        assert!(!text.contains(value), "错误文案不得回显输入：{text}");
    }
}

#[test]
fn repository_detector_override_wins_over_the_file_layer() {
    let repository = kxed_core::ConfigLoader::testing()
        .with_default("fabric.detector.gossip_interval_ms", 500)
        .unwrap()
        .with_override("fabric.detector.gossip_interval_ms", 1000)
        .unwrap()
        .load()
        .unwrap();
    let config = FabricConfig::from_repository(&repository).unwrap();
    assert_eq!(config.detector.gossip_interval, Duration::from_millis(1000));
}

#[test]
fn repository_detector_fails_closed_on_an_out_of_range_override() {
    let repository = kxed_core::ConfigLoader::testing()
        .with_override("fabric.detector.dead_node_grace_secs", 10)
        .unwrap()
        .load()
        .unwrap();
    let error = FabricConfig::from_repository(&repository).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("fabric.detector.dead_node_grace_secs"),
        "{error}"
    );
}
