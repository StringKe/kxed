use super::{FEATURES, about};
use crate::app::App;
use kxed_core::ConfigLoader;
use std::collections::BTreeSet;

#[test]
fn about_registers_every_new_facade_feature_without_duplicates() {
    let mut seen = BTreeSet::new();
    for (name, _) in FEATURES {
        assert!(seen.insert(*name), "duplicate feature `{name}` in FEATURES");
    }
    for expected in [
        "identity",
        "identity-sql",
        "identity-sqlite",
        "identity-postgres",
        "identity-mysql",
        "rollups",
        "spreadsheet",
        "spreadsheet-xlsx",
        "mail",
        "rpc-jsonrpc",
        "client-meta",
        "client-meta-ip",
        "client-meta-device",
        "client-meta-update",
        "batch-ingest",
        "batch-ingest-redis",
        "utils-crypto",
        "utils-draw",
    ] {
        assert!(seen.contains(expected), "missing feature `{expected}`");
    }
}

#[test]
fn about_reports_fabric_topology_discovery_mode_and_membership_backend() {
    let single = App::new().config(ConfigLoader::testing());
    let json = about(&single).unwrap().to_json();
    assert_eq!(json["fabric_topology"], "单实例");
    assert_eq!(json["fabric_discovery_mode"], "none");
    assert_eq!(json["fabric_membership_backend"], "chitchat");

    let clustered = App::new().config(
        ConfigLoader::testing()
            .with_override("fabric.discovery.mode", "multicast")
            .unwrap()
            .with_override("fabric.membership.backend", "static")
            .unwrap()
            .with_override("fabric.placement.expected_nodes", 2)
            .unwrap(),
    );
    let json = about(&clustered).unwrap().to_json();
    assert_eq!(json["fabric_topology"], "多实例");
    assert_eq!(json["fabric_discovery_mode"], "multicast");
    assert_eq!(json["fabric_membership_backend"], "static");
}
