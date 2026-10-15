use crate::config::{FabricDetector, FabricSettings};
use std::time::Duration;

#[test]
fn detector_defaults_match_the_previous_constants() {
    let config = FabricSettings::from_vars(|_| None).unwrap();
    assert_eq!(config.detector, FabricDetector::default());
    assert_eq!(config.detector.phi_threshold, 8.0);
    assert_eq!(config.detector.gossip_interval, Duration::from_millis(500));
    assert_eq!(config.detector.dead_node_grace, Duration::from_secs(3600));
    assert_eq!(config.retire_timeout, Duration::from_secs(3));
}

#[test]
fn detector_reads_the_configured_values() {
    let config = FabricSettings::from_vars(|key| match key {
        "DETECTOR_PHI_THRESHOLD" => Some("12.5".to_string()),
        "DETECTOR_GOSSIP_INTERVAL" => Some("200ms".to_string()),
        "DETECTOR_DEAD_NODE_GRACE" => Some("10m".to_string()),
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
    const GOSSIP: &str = "fabric.detector.gossip_interval";
    const GRACE: &str = "fabric.detector.dead_node_grace";
    const RETIRE: &str = "fabric.session.retire_timeout";
    for (key, path, value) in [
        ("DETECTOR_PHI_THRESHOLD", PHI, "0"),
        ("DETECTOR_PHI_THRESHOLD", PHI, "64.5"),
        ("DETECTOR_PHI_THRESHOLD", PHI, "loose"),
        ("DETECTOR_GOSSIP_INTERVAL", GOSSIP, "49ms"),
        ("DETECTOR_GOSSIP_INTERVAL", GOSSIP, "5001ms"),
        ("DETECTOR_GOSSIP_INTERVAL", GOSSIP, "500"),
        ("DETECTOR_DEAD_NODE_GRACE", GRACE, "59s"),
        ("DETECTOR_DEAD_NODE_GRACE", GRACE, "86401s"),
        ("SESSION_RETIRE_TIMEOUT", RETIRE, "0s"),
        ("SESSION_RETIRE_TIMEOUT", RETIRE, "99ms"),
        ("SESSION_RETIRE_TIMEOUT", RETIRE, "60001ms"),
        ("SESSION_RETIRE_TIMEOUT", RETIRE, "-1s"),
        ("SESSION_RETIRE_TIMEOUT", RETIRE, "soon"),
    ] {
        let result = FabricSettings::from_vars(|name| (name == key).then(|| value.to_string()));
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
        .with_default("fabric.detector.gossip_interval", "500ms")
        .unwrap()
        .with_override("fabric.detector.gossip_interval", "1s")
        .unwrap()
        .with_default("fabric.session.retire_timeout", "3s")
        .unwrap()
        .with_override("fabric.session.retire_timeout", "800ms")
        .unwrap()
        .load()
        .unwrap();
    let config = FabricSettings::from_repository(&repository).unwrap();
    assert_eq!(config.detector.gossip_interval, Duration::from_millis(1000));
    assert_eq!(config.retire_timeout, Duration::from_millis(800));
}

#[test]
fn repository_detector_fails_closed_on_an_out_of_range_override() {
    for (path, value) in [
        ("fabric.detector.dead_node_grace", "10s"),
        ("fabric.session.retire_timeout", "61s"),
    ] {
        let repository = kxed_core::ConfigLoader::testing()
            .with_override(path, value)
            .unwrap()
            .load()
            .unwrap();
        let error = FabricSettings::from_repository(&repository).unwrap_err();
        assert!(error.to_string().contains(path), "{error}");
    }
}

#[test]
fn repository_rejects_the_unit_suffixed_duration_keys() {
    for (path, value) in [
        ("fabric.detector.gossip_interval_ms", 500),
        ("fabric.detector.dead_node_grace_secs", 3600),
        ("fabric.session.retire_timeout_ms", 3000),
    ] {
        let repository = kxed_core::ConfigLoader::testing()
            .with_override(path, value)
            .unwrap()
            .load()
            .unwrap();
        let error = FabricSettings::from_repository(&repository).unwrap_err();
        let leaf = path.rsplit('.').next().unwrap();
        assert!(error.to_string().contains(leaf), "{error}");
    }
}

#[test]
fn repository_rejects_a_bare_integer_duration() {
    let repository = kxed_core::ConfigLoader::testing()
        .with_override("fabric.detector.gossip_interval", 500)
        .unwrap()
        .load()
        .unwrap();
    let error = FabricSettings::from_repository(&repository).unwrap_err();
    assert!(error.to_string().contains("gossip_interval"), "{error}");
}
