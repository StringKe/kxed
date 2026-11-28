use super::*;

fn binds(cluster: &str, gossip: Option<&str>) -> Result<FabricSettings, FabricConfigError> {
    let (cluster, gossip) = (cluster.to_string(), gossip.map(str::to_string));
    FabricSettings::from_vars(move |key| match key {
        "CLUSTER_BIND" => Some(cluster.clone()),
        "GOSSIP_BIND" => gossip.clone(),
        _ => None,
    })
}

#[test]
fn the_gossip_port_defaults_to_the_cluster_port_plus_one() {
    let config = binds("127.0.0.1:9100", None).unwrap();
    assert_eq!(config.gossip_bind, "127.0.0.1:9101".parse().unwrap());
    assert_eq!(config.gossip_advertise, config.gossip_bind);
    let config = binds("[::1]:9100", None).unwrap();
    assert_eq!(config.gossip_bind, "[::1]:9101".parse().unwrap());
    let config = binds("127.0.0.1:9100", Some("127.0.0.1:9300")).unwrap();
    assert_eq!(config.gossip_bind, "127.0.0.1:9300".parse().unwrap());
}

#[test]
fn an_ephemeral_cluster_port_keeps_the_gossip_port_ephemeral() {
    let config = binds("127.0.0.1:0", None).unwrap();
    assert_eq!(config.gossip_bind, "127.0.0.1:0".parse().unwrap());
}

#[test]
fn the_last_port_requires_an_explicit_gossip_bind() {
    let error = binds("127.0.0.1:65535", None).unwrap_err().to_string();
    assert!(error.contains("fabric.gossip.bind"), "{error}");
    assert!(binds("127.0.0.1:65535", Some("127.0.0.1:65534")).is_ok());
}

#[test]
fn an_unset_cluster_bind_follows_whether_the_process_has_seeds() {
    let standalone =
        FabricSettings::from_vars(|key| (key == "CLUSTER_BIND").then(String::new)).unwrap();
    assert_eq!(standalone.cluster_bind, "127.0.0.1:0".parse().unwrap());
    assert_eq!(standalone.gossip_bind, "127.0.0.1:0".parse().unwrap());
    let clustered = FabricSettings::from_vars(|key| match key {
        "SEEDS" => Some("127.0.0.1:7911".to_string()),
        "PLACEMENT_EXPECTED_NODES" => Some("2".to_string()),
        _ => None,
    })
    .unwrap();
    assert_eq!(clustered.cluster_bind, "127.0.0.1:7900".parse().unwrap());
    assert_eq!(clustered.gossip_bind, "127.0.0.1:7901".parse().unwrap());
}

#[test]
fn repository_defaults_the_cluster_bind_by_seeds_and_keeps_an_explicit_one() {
    fn load(overrides: &[(&str, serde_json::Value)]) -> FabricSettings {
        let mut loader = kxed_core::ConfigLoader::testing();
        for (key, value) in overrides {
            loader = loader.with_override(key, value).unwrap();
        }
        FabricSettings::from_repository(&loader.load().unwrap()).unwrap()
    }
    let standalone = load(&[]);
    assert_eq!(standalone.cluster_bind, "127.0.0.1:0".parse().unwrap());
    assert_eq!(standalone.gossip_bind, "127.0.0.1:0".parse().unwrap());
    let seeds = ("fabric.seeds", serde_json::json!(["127.0.0.1:7911"]));
    let expected = ("fabric.placement.expected_nodes", serde_json::json!(2));
    let clustered = load(&[seeds, expected]);
    assert_eq!(clustered.cluster_bind, "127.0.0.1:7900".parse().unwrap());
    assert_eq!(clustered.gossip_bind, "127.0.0.1:7901".parse().unwrap());
    let bind = ("fabric.cluster.bind", serde_json::json!("127.0.0.1:7900"));
    let explicit = load(&[bind]);
    assert_eq!(explicit.cluster_bind, "127.0.0.1:7900".parse().unwrap());
    assert_eq!(explicit.gossip_bind, "127.0.0.1:7901".parse().unwrap());
}

fn repository_error(overrides: &[(&str, &str)]) -> String {
    let mut loader = kxed_core::ConfigLoader::testing();
    for (key, value) in overrides {
        loader = loader.with_override(key, *value).unwrap();
    }
    FabricSettings::from_repository(&loader.load().unwrap())
        .unwrap_err()
        .to_string()
}

/// 报错点名出问题的端点，并给出真正生效的配置键与 `KXED__FABRIC__*` 环境变量。
#[test]
fn a_wildcard_bind_without_advertise_names_the_keys_that_fix_it() {
    let cluster = repository_error(&[("fabric.cluster.bind", "0.0.0.0:7900")]);
    assert_eq!(
        cluster,
        "fabric.cluster.bind is a wildcard address; set fabric.cluster.advertise (KXED__FABRIC__CLUSTER__ADVERTISE), fabric.pod_ip (KXED__FABRIC__POD_IP), or fabric.advertise_cidr (KXED__FABRIC__ADVERTISE_CIDR) to the unicast address peers dial"
    );
    let gossip = repository_error(&[
        ("fabric.cluster.bind", "127.0.0.1:7900"),
        ("fabric.gossip.bind", "0.0.0.0:7901"),
    ]);
    assert!(
        gossip.starts_with("fabric.gossip.bind is a wildcard address"),
        "{gossip}"
    );
    assert!(
        gossip.contains("KXED__FABRIC__GOSSIP__ADVERTISE"),
        "{gossip}"
    );
}

#[test]
fn an_undialable_advertise_names_its_endpoint() {
    let gossip = repository_error(&[
        ("fabric.cluster.bind", "127.0.0.1:7900"),
        ("fabric.gossip.advertise", "239.1.1.1:7901"),
    ]);
    assert!(
        gossip
            .starts_with("fabric.gossip.advertise must not be an unspecified or multicast address"),
        "{gossip}"
    );
    let mut config = FabricSettings::with_ephemeral_ports().unwrap();
    config.cluster_advertise = "0.0.0.0:7900".parse().unwrap();
    let boot = config.validate_for_boot().unwrap_err().to_string();
    assert!(
        boot.starts_with("fabric.cluster.advertise must not be"),
        "{boot}"
    );
    assert!(boot.contains("KXED__FABRIC__CLUSTER__ADVERTISE"), "{boot}");
}

/// repository 路径与 env 路径同一条推导；显式 gossip bind 仍然优先。
#[test]
fn repository_derives_the_gossip_bind_unless_it_is_given() {
    let derived = kxed_core::ConfigLoader::testing()
        .with_override("fabric.cluster.bind", "127.0.0.1:9200")
        .unwrap()
        .load()
        .unwrap();
    let config = FabricSettings::from_repository(&derived).unwrap();
    assert_eq!(config.gossip_bind, "127.0.0.1:9201".parse().unwrap());
    let explicit = kxed_core::ConfigLoader::testing()
        .with_override("fabric.cluster.bind", "127.0.0.1:9200")
        .unwrap()
        .with_override("fabric.gossip.bind", "127.0.0.1:9400")
        .unwrap()
        .load()
        .unwrap();
    let config = FabricSettings::from_repository(&explicit).unwrap();
    assert_eq!(config.gossip_bind, "127.0.0.1:9400".parse().unwrap());
}
