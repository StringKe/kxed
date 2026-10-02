use crate::config::{FabricConfig, FabricDetector};
use std::time::Duration;

#[test]
fn detector_defaults_match_the_previous_constants() {
    let config = FabricConfig::from_vars(|_| None).unwrap();
    assert_eq!(config.detector, FabricDetector::default());
    assert_eq!(config.detector.phi_threshold, 8.0);
    assert_eq!(config.detector.gossip_interval, Duration::from_millis(500));
    assert_eq!(config.detector.dead_node_grace, Duration::from_secs(3600));
    assert_eq!(config.retire_deadline, Duration::from_secs(3));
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
    const PHI: &str = "fabric.detector.phi_threshold";
    const GOSSIP: &str = "fabric.detector.gossip_interval_ms";
    const GRACE: &str = "fabric.detector.dead_node_grace_secs";
    const RETIRE: &str = "fabric.session.retire_deadline_ms";
    for (key, path, value) in [
        ("DETECTOR_PHI_THRESHOLD", PHI, "0"),
        ("DETECTOR_PHI_THRESHOLD", PHI, "64.5"),
        ("DETECTOR_PHI_THRESHOLD", PHI, "loose"),
        ("DETECTOR_GOSSIP_INTERVAL_MS", GOSSIP, "49"),
        ("DETECTOR_GOSSIP_INTERVAL_MS", GOSSIP, "5001"),
        ("DETECTOR_DEAD_NODE_GRACE_SECS", GRACE, "59"),
        ("DETECTOR_DEAD_NODE_GRACE_SECS", GRACE, "86401"),
        ("SESSION_RETIRE_DEADLINE_MS", RETIRE, "0"),
        ("SESSION_RETIRE_DEADLINE_MS", RETIRE, "99"),
        ("SESSION_RETIRE_DEADLINE_MS", RETIRE, "60001"),
        ("SESSION_RETIRE_DEADLINE_MS", RETIRE, "-1"),
        ("SESSION_RETIRE_DEADLINE_MS", RETIRE, "soon"),
    ] {
        let result = FabricConfig::from_vars(|name| (name == key).then(|| value.to_string()));
        let error = result
            .err()
            .unwrap_or_else(|| panic!("{key}={value} 必须 fail-closed"));
        let text = error.to_string();
        assert!(text.contains(path), "{text}");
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
        .with_default("fabric.session.retire_deadline_ms", 3000)
        .unwrap()
        .with_override("fabric.session.retire_deadline_ms", 800)
        .unwrap()
        .load()
        .unwrap();
    let config = FabricConfig::from_repository(&repository).unwrap();
    assert_eq!(config.detector.gossip_interval, Duration::from_millis(1000));
    assert_eq!(config.retire_deadline, Duration::from_millis(800));
}

#[test]
fn repository_detector_fails_closed_on_an_out_of_range_override() {
    for (path, value) in [
        ("fabric.detector.dead_node_grace_secs", 10),
        ("fabric.session.retire_deadline_ms", 61_000),
    ] {
        let repository = kxed_core::ConfigLoader::testing()
            .with_override(path, value)
            .unwrap()
            .load()
            .unwrap();
        let error = FabricConfig::from_repository(&repository).unwrap_err();
        assert!(error.to_string().contains(path), "{error}");
    }
}
