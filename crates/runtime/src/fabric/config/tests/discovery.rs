use super::super::discovery::{
    parse_advertise_cidr, parse_discovery_mode, parse_multicast_addr, select_interface_ip,
    FabricDiscoveryMode,
};
use super::*;
use std::net::IpAddr;

#[test]
fn advertise_cidr_selects_a_unique_matching_unicast_and_rejects_ambiguity() {
    let candidates: Vec<IpAddr> = [
        "127.0.0.1",
        "169.254.1.9",
        "10.24.1.15",
        "172.18.0.1",
        "203.0.113.9",
    ]
    .into_iter()
    .map(|ip| ip.parse().unwrap())
    .collect();

    let subnet = parse_advertise_cidr(Some("10.24.0.0/16")).unwrap().unwrap();
    assert_eq!(
        select_interface_ip(subnet, false, &candidates).unwrap(),
        "10.24.1.15".parse::<IpAddr>().unwrap()
    );

    let private = parse_advertise_cidr(Some("private")).unwrap().unwrap();
    let ambiguous = select_interface_ip(private, false, &candidates)
        .unwrap_err()
        .to_string();
    assert!(
        ambiguous.contains("matched multiple interface addresses"),
        "{ambiguous}"
    );

    let single_private = [
        "10.24.1.15".parse().unwrap(),
        "203.0.113.9".parse().unwrap(),
    ];
    assert_eq!(
        select_interface_ip(private, false, &single_private).unwrap(),
        "10.24.1.15".parse::<IpAddr>().unwrap()
    );

    let unmatched = parse_advertise_cidr(Some("192.168.0.0/16"))
        .unwrap()
        .unwrap();
    let missing = select_interface_ip(unmatched, false, &candidates)
        .unwrap_err()
        .to_string();
    assert!(missing.contains("matched no active"), "{missing}");
}

#[test]
fn discovery_mode_requires_expected_nodes_and_enables_clustered_startup() {
    let missing = FabricSettings::from_vars(|key| match key {
        "DISCOVERY_MODE" => Some("multicast".to_owned()),
        _ => None,
    })
    .unwrap_err()
    .to_string();
    assert!(
        missing.contains("fabric.placement.expected_nodes"),
        "{missing}"
    );

    let multicast = FabricSettings::from_vars(|key| match key {
        "DISCOVERY_MODE" => Some("multicast".to_owned()),
        "PLACEMENT_EXPECTED_NODES" => Some("2".to_owned()),
        _ => None,
    })
    .unwrap();
    assert_eq!(multicast.discovery_mode, FabricDiscoveryMode::Multicast);
    assert!(multicast.starts_clustered());
    assert_eq!(multicast.placement_quorum, 2);
    assert_eq!(multicast.cluster_bind, "127.0.0.1:0".parse().unwrap());
    assert!(multicast.psk.is_none());

    assert!(parse_discovery_mode(Some("consul"), false).is_err());
    assert!(parse_multicast_addr(Some("10.0.0.1:7901")).is_err());
    assert!(parse_multicast_addr(Some("239.255.77.88:0")).is_err());
}

#[test]
fn discovery_modes_support_explicit_four_variants_and_reject_conflicts() {
    assert_eq!(FabricDiscoveryMode::None.as_str(), "none");
    assert_eq!(FabricDiscoveryMode::Seeds.as_str(), "seeds");
    assert_eq!(FabricDiscoveryMode::Multicast.as_str(), "multicast");
    assert_eq!(FabricDiscoveryMode::Storage.as_str(), "storage");
    assert!(!FabricDiscoveryMode::None.is_enabled());
    assert!(FabricDiscoveryMode::Seeds.is_enabled());
    assert!(FabricDiscoveryMode::Multicast.is_enabled());
    assert!(FabricDiscoveryMode::Storage.is_enabled());

    let standalone = FabricSettings::from_vars(|_| None).unwrap();
    assert_eq!(standalone.discovery_mode, FabricDiscoveryMode::None);
    assert!(!standalone.starts_clustered());

    let implicit_seeds = FabricSettings::from_vars(|key| match key {
        "SEEDS" => Some("127.0.0.1:7911".to_owned()),
        "PLACEMENT_EXPECTED_NODES" => Some("2".to_owned()),
        _ => None,
    })
    .unwrap();
    assert_eq!(implicit_seeds.discovery_mode, FabricDiscoveryMode::Seeds);
    assert!(implicit_seeds.starts_clustered());

    let explicit_seeds = FabricSettings::from_vars(|key| match key {
        "DISCOVERY_MODE" => Some("seeds".to_owned()),
        "SEEDS" => Some("127.0.0.1:7911".to_owned()),
        "PLACEMENT_EXPECTED_NODES" => Some("2".to_owned()),
        _ => None,
    })
    .unwrap();
    assert_eq!(explicit_seeds.discovery_mode, FabricDiscoveryMode::Seeds);
    assert!(explicit_seeds.starts_clustered());

    let missing_seeds = FabricSettings::from_vars(|key| match key {
        "DISCOVERY_MODE" => Some("seeds".to_owned()),
        "PLACEMENT_EXPECTED_NODES" => Some("2".to_owned()),
        _ => None,
    })
    .unwrap_err()
    .to_string();
    assert_eq!(
        missing_seeds,
        "fabric.discovery.mode = \"seeds\" requires non-empty fabric.seeds"
    );

    let conflict = FabricSettings::from_vars(|key| match key {
        "DISCOVERY_MODE" => Some("none".to_owned()),
        "SEEDS" => Some("127.0.0.1:7911".to_owned()),
        "PLACEMENT_EXPECTED_NODES" => Some("2".to_owned()),
        _ => None,
    })
    .unwrap_err()
    .to_string();
    assert!(
        conflict.contains("conflicts with non-empty fabric.seeds"),
        "{conflict}"
    );

    let storage = FabricSettings::from_vars(|key| match key {
        "DISCOVERY_MODE" => Some("storage".to_owned()),
        "PLACEMENT_EXPECTED_NODES" => Some("3".to_owned()),
        _ => None,
    })
    .unwrap();
    assert_eq!(storage.discovery_mode, FabricDiscoveryMode::Storage);
    assert!(storage.starts_clustered());
    assert_eq!(storage.cluster_bind, "127.0.0.1:0".parse().unwrap());

    let repo_implicit = kxed_core::ConfigLoader::testing()
        .with_override("fabric.seeds", ["127.0.0.1:7911"])
        .unwrap()
        .with_override("fabric.placement.expected_nodes", 2)
        .unwrap()
        .load()
        .unwrap();
    let repo_implicit = FabricSettings::from_repository(&repo_implicit).unwrap();
    assert_eq!(repo_implicit.discovery_mode, FabricDiscoveryMode::Seeds);

    let repo_conflict = kxed_core::ConfigLoader::testing()
        .with_override("fabric.discovery.mode", "none")
        .unwrap()
        .with_override("fabric.seeds", ["127.0.0.1:7911"])
        .unwrap()
        .with_override("fabric.placement.expected_nodes", 2)
        .unwrap()
        .load()
        .unwrap();
    let err = FabricSettings::from_repository(&repo_conflict)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("conflicts with non-empty fabric.seeds"),
        "{err}"
    );

    let repo_none = kxed_core::ConfigLoader::testing()
        .with_override("fabric.discovery.mode", "none")
        .unwrap()
        .with_override("fabric.seeds", "")
        .unwrap()
        .load()
        .unwrap();
    let repo_none = FabricSettings::from_repository(&repo_none).unwrap();
    assert_eq!(repo_none.discovery_mode, FabricDiscoveryMode::None);
    assert!(!repo_none.starts_clustered());

    let mut direct = FabricSettings::standalone_default();
    direct.discovery_mode = FabricDiscoveryMode::Seeds;
    direct.placement_quorum = 2;
    assert_eq!(
        direct.validate_for_boot().unwrap_err().to_string(),
        "fabric.discovery.mode = \"seeds\" requires non-empty fabric.seeds"
    );
}

#[test]
fn membership_backend_defaults_to_chitchat_and_parses_static() {
    let default_cfg = FabricSettings::from_vars(|_| None).unwrap();
    assert_eq!(
        default_cfg.membership_backend,
        FabricMembershipBackend::Chitchat
    );

    let static_cfg = FabricSettings::from_vars(|key| match key {
        "MEMBERSHIP_BACKEND" => Some("static".to_owned()),
        _ => None,
    })
    .unwrap();
    assert_eq!(
        static_cfg.membership_backend,
        FabricMembershipBackend::Static
    );
    assert_eq!(static_cfg.membership_backend.as_str(), "static");

    let err = FabricSettings::from_vars(|key| match key {
        "MEMBERSHIP_BACKEND" => Some("etcd".to_owned()),
        _ => None,
    })
    .unwrap_err()
    .to_string();
    assert!(err.contains("fabric.membership.backend"), "{err}");
}
