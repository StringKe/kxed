use super::*;
use std::collections::HashMap;

mod boot;
mod detector;
mod discovery;
mod endpoint;
mod placement;
mod property;
mod psk;
mod session;

#[test]
fn empty_env_loopback() {
    let c = FabricSettings::from_vars(|_| None).unwrap();
    assert_eq!(c.cluster_bind, "127.0.0.1:0".parse().unwrap());
    assert_eq!(c.gossip_bind, "127.0.0.1:0".parse().unwrap());
    assert_eq!(c.cluster_advertise, c.cluster_bind);
    assert!(c.seeds.is_empty());
}

#[test]
fn explicit_bind_enables_seedless_first_node() {
    let c =
        FabricSettings::from_vars(|key| (key == "CLUSTER_BIND").then(|| "127.0.0.1:0".to_string()))
            .unwrap();
    assert!(c.seeds.is_empty());
}

#[test]
fn pod_ip_alone_keeps_loopback_addresses() {
    let c =
        FabricSettings::from_vars(|key| (key == "POD_IP").then(|| "10.0.1.8".to_string())).unwrap();
    assert_eq!(c.cluster_advertise, "127.0.0.1:0".parse().unwrap());
}

#[test]
fn multicast_pod_ip_is_not_a_valid_advertise_address() {
    let result = FabricSettings::from_vars(|key| match key {
        "CLUSTER_BIND" | "GOSSIP_BIND" => Some("0.0.0.0:0".to_string()),
        "POD_IP" => Some("224.0.0.1".to_string()),
        _ => None,
    });
    assert!(result.is_err());
}

#[test]
fn wildcard_refuses_without_pod_ip() {
    let mut values = HashMap::new();
    values.insert("CLUSTER_BIND", "0.0.0.0:7900");
    values.insert("GOSSIP_BIND", "0.0.0.0:7901");
    assert!(FabricSettings::from_vars(|key| values.get(key).map(ToString::to_string)).is_err());
}

#[test]
fn wildcard_with_pod_ip() {
    let mut values = HashMap::new();
    values.insert("CLUSTER_BIND", "0.0.0.0:7900");
    values.insert("GOSSIP_BIND", "0.0.0.0:7901");
    values.insert("POD_IP", "10.0.1.8");
    values.insert("PSK", "wildcard-shared-secret-0123456789ab");
    let config = FabricSettings::from_vars(|key| values.get(key).map(ToString::to_string)).unwrap();
    assert_eq!(config.cluster_advertise, "10.0.1.8:7900".parse().unwrap());
}

#[test]
fn repository_accepts_canonical_fabric_paths() {
    let repository = kxed_core::ConfigLoader::testing()
        .with_override("fabric.cluster.bind", "0.0.0.0:7900")
        .unwrap()
        .with_override("fabric.gossip.bind", "0.0.0.0:7901")
        .unwrap()
        .with_override("fabric.pod_ip", "10.0.1.8")
        .unwrap()
        .with_override("fabric.seeds", ["seed.internal:7901"])
        .unwrap()
        .with_override("fabric.placement.quorum", 2)
        .unwrap()
        .with_override("fabric.psk", "repository-shared-secret-0123456789")
        .unwrap()
        .load()
        .unwrap();
    let config = FabricSettings::from_repository(&repository).unwrap();
    assert_eq!(config.cluster_advertise, "10.0.1.8:7900".parse().unwrap());
    assert_eq!(config.seeds, ["seed.internal:7901"]);
}

#[test]
fn repository_ignores_framework_capability_sections() {
    let repository = kxed_core::ConfigLoader::testing()
        .with_override("server.public.enabled", false)
        .unwrap()
        .with_override("tasks.execution.enabled", true)
        .unwrap()
        .with_override("tasks.scheduling.enabled", false)
        .unwrap()
        .load()
        .unwrap();
    let config = FabricSettings::from_repository(&repository).unwrap();
    assert_eq!(config.capabilities, ProcessCapabilities::ALL);
}

#[test]
fn repository_rejects_unknown_fabric_field() {
    let repository = kxed_core::ConfigLoader::testing()
        .with_override("fabric.clusterr.bind", "127.0.0.1:7900")
        .unwrap()
        .load()
        .unwrap();
    let error = FabricSettings::from_repository(&repository).unwrap_err();
    assert!(error.to_string().contains("clusterr"), "{error}");
}

#[test]
fn ipv6_pod_ip_brackets() {
    let address = socket_addr("2001:db8::1", 7900).unwrap();
    assert_eq!(address, "[2001:db8::1]:7900".parse().unwrap());
}

#[test]
fn seeds_kept_as_hostnames() {
    let config = FabricSettings::from_vars(|key| match key {
        "SEEDS" => Some("kxed-gossip.default.svc.cluster.local:7901".to_string()),
        "PLACEMENT_QUORUM" => Some("2".to_string()),
        _ => None,
    })
    .unwrap();
    assert_eq!(
        config.seeds[0],
        "kxed-gossip.default.svc.cluster.local:7901"
    );
}

#[test]
fn node_id_distinguishes_fixed_hex_from_decimal() {
    let decimal = identity(Some("123"), Some("1")).unwrap();
    let hexadecimal = identity(Some("000000000000000000000000000000ff"), Some("2")).unwrap();
    assert_eq!(decimal.0, NodeId(123));
    assert_eq!(hexadecimal.0, NodeId(255));
    assert!(identity(Some("not-a-node-id"), Some("3")).is_err());
}

/// 环境变量按文本进入 schema：固定 32 位的十六进制 node_id 与带前导零的 cluster.id 不能被当作数字改写。
#[test]
fn environment_identity_keeps_its_text() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__FABRIC__NODE_ID=00000000000000000000000000000010\n\
         KXED__FABRIC__GENERATION=1\n\
         KXED__FABRIC__CLUSTER__ID=007\n",
    )
    .unwrap();
    let repository = kxed_core::ConfigLoader::testing()
        .root(root.path())
        .read_dotenv(true)
        .load()
        .unwrap();
    let config = FabricSettings::from_repository(&repository).unwrap();
    assert_eq!(config.node_id, NodeId(0x10));
    assert_eq!(config.generation, 1);
    assert_eq!(config.cluster_id, "007");
}

#[test]
fn stable_identity_requires_a_positive_explicit_generation() {
    for values in [
        (Some("123"), None),
        (None, Some("1")),
        (Some("123"), Some("0")),
        (Some(""), Some("")),
    ] {
        assert!(identity(values.0, values.1).is_err());
    }
}

/// 未定义的配置键按未知字段 fail-closed 拒绝，不静默忽略。
#[test]
fn unknown_keys_fail_closed_as_unknown_fields() {
    for (path, value) in [
        ("fabric.cluster_id", serde_json::json!("kxed")),
        ("fabric.session.retire_deadline", serde_json::json!("3s")),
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
