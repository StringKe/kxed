use crate::fabric::config::{FabricDetector, FabricSettings};
use std::time::Duration;

#[test]
fn detector_defaults_match_the_documented_contract() {
    let config = FabricSettings::from_vars(|_| None).unwrap();
    assert_eq!(config.detector, FabricDetector::default());
    assert_eq!(config.detector.phi_threshold, 8.0);
    assert_eq!(config.detector.gossip_interval, Duration::from_millis(500));
    assert_eq!(config.detector.dead_node_grace, Duration::from_secs(3600));
    assert_eq!(config.detector.deletion_grace, Duration::from_secs(900));
    assert_eq!(config.retire_timeout, Duration::from_secs(3));
}

#[test]
fn detector_reads_the_configured_values() {
    let config = FabricSettings::from_vars(|key| match key {
        "DETECTOR_PHI_THRESHOLD" => Some("12.5".to_string()),
        "DETECTOR_GOSSIP_INTERVAL" => Some("200ms".to_string()),
        "DETECTOR_DEAD_NODE_GRACE" => Some("10m".to_string()),
        "DETECTOR_DELETION_GRACE" => Some("5m".to_string()),
        _ => None,
    })
    .unwrap();
    assert_eq!(config.detector.phi_threshold, 12.5);
    assert_eq!(config.detector.gossip_interval, Duration::from_millis(200));
    assert_eq!(config.detector.dead_node_grace, Duration::from_secs(600));
    assert_eq!(config.detector.deletion_grace, Duration::from_secs(300));
}

#[test]
fn detector_sampling_intervals_follow_the_configured_gossip_interval() {
    for value in ["50ms", "500ms", "5s"] {
        let config = FabricSettings::from_vars(|key| {
            (key == "DETECTOR_GOSSIP_INTERVAL").then(|| value.to_string())
        })
        .unwrap();
        assert_eq!(
            config.detector.initial_interval(),
            config.detector.gossip_interval
        );
        assert_eq!(
            config.detector.max_interval(),
            config.detector.gossip_interval * 10
        );
    }
}

#[test]
fn detector_out_of_range_fails_closed_without_echoing_the_input() {
    const PHI: &str = "fabric.detector.phi_threshold";
    const GOSSIP: &str = "fabric.detector.gossip_interval";
    const GRACE: &str = "fabric.detector.dead_node_grace";
    const DELETION: &str = "fabric.detector.deletion_grace";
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
        ("DETECTOR_DELETION_GRACE", DELETION, "59s"),
        ("DETECTOR_DELETION_GRACE", DELETION, "4201s"),
        (
            "DETECTOR_DELETION_GRACE",
            DELETION,
            "invalid-secret-duration",
        ),
        ("DETECTOR_DELETION_GRACE", DELETION, "-1s"),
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
        .with_default("fabric.detector.deletion_grace", "15m")
        .unwrap()
        .with_override("fabric.detector.deletion_grace", "2m")
        .unwrap()
        .load()
        .unwrap();
    let config = FabricSettings::from_repository(&repository).unwrap();
    assert_eq!(config.detector.gossip_interval, Duration::from_millis(1000));
    assert_eq!(config.retire_timeout, Duration::from_millis(800));
    assert_eq!(config.detector.deletion_grace, Duration::from_secs(120));
}

#[test]
fn repository_detector_fails_closed_on_an_out_of_range_override() {
    for (path, value) in [
        ("fabric.detector.dead_node_grace", "10s"),
        ("fabric.detector.deletion_grace", "59s"),
        ("fabric.detector.deletion_grace", "4201s"),
        ("fabric.detector.deletion_grace", "invalid-secret-duration"),
        ("fabric.session.retire_timeout", "61s"),
    ] {
        let repository = kxed_core::ConfigLoader::testing()
            .with_override(path, value)
            .unwrap()
            .load()
            .unwrap();
        let error = FabricSettings::from_repository(&repository).unwrap_err();
        assert!(error.to_string().contains(path), "{error}");
        assert!(!error.to_string().contains(value), "{error}");
    }
}

#[test]
fn deletion_grace_bounds_follow_the_configured_dead_node_grace() {
    for (dead, deletion, accepted) in [
        ("1m", "1m", true),
        ("1m", "11m", true),
        ("1m", "661s", false),
        ("24h", "87000s", true),
        ("24h", "87001s", false),
    ] {
        let repository = kxed_core::ConfigLoader::testing()
            .with_override("fabric.detector.dead_node_grace", dead)
            .unwrap()
            .with_override("fabric.detector.deletion_grace", deletion)
            .unwrap()
            .load()
            .unwrap();
        let result = FabricSettings::from_repository(&repository);
        assert_eq!(result.is_ok(), accepted, "dead={dead}, deletion={deletion}");
        if let Ok(config) = result {
            assert!(config.validate_for_boot().is_ok());
        }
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
