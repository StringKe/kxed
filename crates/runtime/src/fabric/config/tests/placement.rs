use super::*;

#[test]
fn seedless_config_defaults_to_a_quorum_of_one() {
    let config = FabricSettings::from_vars(|_| None).unwrap();
    assert_eq!(config.placement_quorum, 1);
}

#[test]
fn clustered_config_refuses_a_quorum_below_two() {
    for quorum in [None, Some("1"), Some("0"), Some("x")] {
        let result = FabricSettings::from_vars(|key| match key {
            "SEEDS" => Some("seed.internal:7901".to_string()),
            "PLACEMENT_QUORUM" => quorum.map(str::to_string),
            _ => None,
        });
        assert!(
            result.is_err(),
            "quorum {quorum:?} must be rejected with seeds"
        );
    }
    let config = FabricSettings::from_vars(|key| match key {
        "SEEDS" => Some("seed.internal:7901".to_string()),
        "PLACEMENT_QUORUM" => Some("2".to_string()),
        _ => None,
    })
    .unwrap();
    assert_eq!(config.placement_quorum, 2);
}

#[test]
fn seedless_config_refuses_a_quorum_it_can_never_reach() {
    let result =
        FabricSettings::from_vars(|key| (key == "PLACEMENT_QUORUM").then(|| "2".to_string()));
    assert!(result.is_err());
}

#[test]
fn repository_quorum_follows_the_same_fail_closed_rule() {
    let repository = kxed_core::ConfigLoader::testing()
        .with_override("fabric.seeds", ["seed.internal:7901"])
        .unwrap()
        .load()
        .unwrap();
    let error = FabricSettings::from_repository(&repository).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("fabric.placement.expected_nodes"),
        "{error}"
    );
    let repository = kxed_core::ConfigLoader::testing()
        .with_override("fabric.seeds", ["seed.internal:7901"])
        .unwrap()
        .with_override("fabric.placement.quorum", 3)
        .unwrap()
        .load()
        .unwrap();
    let config = FabricSettings::from_repository(&repository).unwrap();
    assert_eq!(config.placement_quorum, 3);
}

fn clustered(
    quorum: Option<&str>,
    expected: Option<&str>,
) -> Result<FabricSettings, FabricConfigError> {
    let (quorum, expected) = (quorum.map(str::to_string), expected.map(str::to_string));
    FabricSettings::from_vars(move |key| match key {
        "SEEDS" => Some("seed.internal:7901".to_string()),
        "PLACEMENT_QUORUM" => quorum.clone(),
        "PLACEMENT_EXPECTED_NODES" => expected.clone(),
        _ => None,
    })
}

/// 运维只声明规模：quorum 缺省取严格多数派 `expected_nodes / 2 + 1`。
#[test]
fn an_omitted_quorum_is_the_majority_of_the_declared_cluster_size() {
    for (expected, quorum) in [
        ("2", 2),
        ("3", 2),
        ("4", 3),
        ("5", 3),
        ("12", 7),
        ("32", 17),
    ] {
        let config = clustered(None, Some(expected)).unwrap();
        assert_eq!(config.placement_quorum, quorum, "expected_nodes {expected}");
        config.validate_for_boot().unwrap();
    }
    let error = clustered(None, Some("1")).unwrap_err();
    assert!(error.to_string().contains(">= 2"), "{error}");
}

/// seeds 非空、两项都缺时无从推出多数派：fail-closed，错误只报字段路径。
#[test]
fn a_clustered_config_without_quorum_or_size_fails_closed() {
    let error = clustered(None, None).unwrap_err().to_string();
    assert!(error.contains("fabric.placement.expected_nodes"), "{error}");
    assert!(!error.contains("seed.internal"), "{error}");
}

/// 显式 quorum 优先于推导，仍按声明的规模做多数派校验。
#[test]
fn an_explicit_quorum_wins_over_the_derived_one_and_is_still_checked() {
    assert_eq!(clustered(Some("4"), Some("5")).unwrap().placement_quorum, 4);
    assert!(clustered(Some("2"), Some("5")).is_err());
}

/// repository 路径：环境变量覆盖的规模同样推出 quorum。
#[test]
fn repository_derives_the_quorum_from_the_environment_size() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__FABRIC__SEEDS=seed.internal:7901\nKXED__FABRIC__PLACEMENT__EXPECTED_NODES=4\n",
    )
    .unwrap();
    let repository = kxed_core::ConfigLoader::testing()
        .root(root.path())
        .read_dotenv(true)
        .load()
        .unwrap();
    let config = FabricSettings::from_repository(&repository).unwrap();
    assert_eq!(config.placement_quorum, 3);
}

#[test]
fn quorum_must_be_a_strict_majority_of_the_declared_cluster_size() {
    let config = FabricSettings::from_vars(|key| match key {
        "SEEDS" => Some("seed.internal:7901".to_string()),
        "PLACEMENT_QUORUM" => Some("7".to_string()),
        "PLACEMENT_EXPECTED_NODES" => Some("12".to_string()),
        _ => None,
    })
    .unwrap();
    assert_eq!(config.placement_quorum, 7);

    let error = FabricSettings::from_vars(|key| match key {
        "SEEDS" => Some("seed.internal:7901".to_string()),
        "PLACEMENT_QUORUM" => Some("6".to_string()),
        "PLACEMENT_EXPECTED_NODES" => Some("12".to_string()),
        _ => None,
    })
    .unwrap_err();
    assert!(error.to_string().contains("expected_nodes"), "{error}");

    let config = FabricSettings::from_vars(|key| match key {
        "SEEDS" => Some("seed.internal:7901".to_string()),
        "PLACEMENT_QUORUM" => Some("2".to_string()),
        _ => None,
    })
    .unwrap();
    assert_eq!(config.placement_quorum, 2, "不声明规模时保持既有行为");
}

#[test]
fn a_quorum_larger_than_the_cluster_can_ever_be_fails_closed() {
    let quorum = |quorum: &str, expected: Option<&str>| {
        let (quorum, expected) = (quorum.to_string(), expected.map(str::to_string));
        FabricSettings::from_vars(move |key| match key {
            "SEEDS" => Some("seed.internal:7901".to_string()),
            "PLACEMENT_QUORUM" => Some(quorum.clone()),
            "PLACEMENT_EXPECTED_NODES" => expected.clone(),
            _ => None,
        })
    };
    let error = quorum("33", None).unwrap_err();
    assert!(error.to_string().contains("32-member"), "{error}");
    assert_eq!(quorum("32", None).unwrap().placement_quorum, 32);
    let error = quorum("4", Some("3")).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("must not exceed fabric.placement.expected_nodes"),
        "{error}"
    );
    assert_eq!(quorum("3", Some("3")).unwrap().placement_quorum, 3);

    let mut direct = quorum("2", None).unwrap();
    direct.placement_quorum = 40;
    assert!(direct.validate_for_boot().is_err());
}

#[test]
fn expected_nodes_fails_closed_without_echoing_the_input() {
    for value in ["0", "-1", "many", " "] {
        let result = FabricSettings::from_vars(|key| match key {
            "SEEDS" => Some("seed.internal:7901".to_string()),
            "PLACEMENT_QUORUM" => Some("2".to_string()),
            "PLACEMENT_EXPECTED_NODES" => Some(value.to_string()),
            _ => None,
        });
        match result {
            Ok(config) => assert!(
                value.trim().is_empty(),
                "expected_nodes {value:?} must be rejected, got quorum {}",
                config.placement_quorum
            ),
            Err(error) => {
                let text = error.to_string();
                assert!(text.contains("fabric.placement.expected_nodes"), "{text}");
                assert!(!text.contains(value.trim()), "错误文案不得回显输入：{text}");
            }
        }
    }
}

#[test]
fn repository_expected_nodes_wins_over_the_section_default() {
    let repository = kxed_core::ConfigLoader::testing()
        .with_override("fabric.seeds", ["seed.internal:7901"])
        .unwrap()
        .with_override("fabric.placement.quorum", 2)
        .unwrap()
        .with_override("fabric.placement.expected_nodes", 5)
        .unwrap()
        .load()
        .unwrap();
    let error = FabricSettings::from_repository(&repository).unwrap_err();
    assert!(error.to_string().contains("expected_nodes"), "{error}");

    let repository = kxed_core::ConfigLoader::testing()
        .with_override("fabric.seeds", ["seed.internal:7901"])
        .unwrap()
        .with_override("fabric.placement.quorum", 3)
        .unwrap()
        .with_override("fabric.placement.expected_nodes", 5)
        .unwrap()
        .load()
        .unwrap();
    let config = FabricSettings::from_repository(&repository).unwrap();
    assert_eq!(config.placement_quorum, 3);
}

#[test]
fn expected_nodes_cannot_exceed_the_runtime_cluster_limit() {
    let ok = clustered(None, Some("32")).unwrap();
    assert_eq!(ok.placement_quorum, 17);
    ok.validate_for_boot().unwrap();

    for over in ["33", "63", "64"] {
        let error = clustered(None, Some(over)).unwrap_err().to_string();
        assert!(error.contains("fabric.placement.expected_nodes"), "{error}");
        assert!(error.contains("32-member"), "{error}");
        assert!(!error.contains(over), "错误文案不得回显输入：{error}");
    }
}
