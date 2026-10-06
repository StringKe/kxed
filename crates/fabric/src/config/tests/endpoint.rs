use super::*;

fn binds(cluster: &str, gossip: Option<&str>) -> Result<FabricConfig, ConfigError> {
    let (cluster, gossip) = (cluster.to_string(), gossip.map(str::to_string));
    FabricConfig::from_vars(move |key| match key {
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
        FabricConfig::from_vars(|key| (key == "CLUSTER_BIND").then(String::new)).unwrap();
    assert_eq!(standalone.cluster_bind, "127.0.0.1:0".parse().unwrap());
    assert_eq!(standalone.gossip_bind, "127.0.0.1:0".parse().unwrap());
    let clustered = FabricConfig::from_vars(|key| match key {
        "CLUSTER_SEEDS" => Some("127.0.0.1:7911".to_string()),
        "PLACEMENT_EXPECTED_NODES" => Some("2".to_string()),
        _ => None,
    })
    .unwrap();
    assert_eq!(clustered.cluster_bind, "127.0.0.1:7900".parse().unwrap());
    assert_eq!(clustered.gossip_bind, "127.0.0.1:7901".parse().unwrap());
}

#[test]
fn repository_defaults_the_cluster_bind_by_seeds_and_keeps_an_explicit_one() {
    fn load(overrides: &[(&str, serde_json::Value)]) -> FabricConfig {
        let mut loader = kxed_core::ConfigLoader::testing();
        for (key, value) in overrides {
            loader = loader.with_override(key, value).unwrap();
        }
        FabricConfig::from_repository(&loader.load().unwrap()).unwrap()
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

/// repository 路径与 env 路径同一条推导；显式 gossip bind 仍然优先。
#[test]
fn repository_derives_the_gossip_bind_unless_it_is_given() {
    let derived = kxed_core::ConfigLoader::testing()
        .with_override("fabric.cluster.bind", "127.0.0.1:9200")
        .unwrap()
        .load()
        .unwrap();
    let config = FabricConfig::from_repository(&derived).unwrap();
    assert_eq!(config.gossip_bind, "127.0.0.1:9201".parse().unwrap());
    let explicit = kxed_core::ConfigLoader::testing()
        .with_override("fabric.cluster.bind", "127.0.0.1:9200")
        .unwrap()
        .with_override("fabric.gossip.bind", "127.0.0.1:9400")
        .unwrap()
        .load()
        .unwrap();
    let config = FabricConfig::from_repository(&explicit).unwrap();
    assert_eq!(config.gossip_bind, "127.0.0.1:9400".parse().unwrap());
}
