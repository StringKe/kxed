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

    assert!(parse_discovery_mode(Some("consul")).is_err());
    assert!(parse_multicast_addr(Some("10.0.0.1:7901")).is_err());
    assert!(parse_multicast_addr(Some("239.255.77.88:0")).is_err());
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
