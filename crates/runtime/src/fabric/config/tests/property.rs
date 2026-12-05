//! 属性测试：覆盖 Fabric 组网发现模式校验与集群配置判定不变量（对应 fix 534493d95）。

use super::super::discovery::{parse_discovery_mode, FabricDiscoveryMode};
use super::super::process_local::configures_cluster;
use kxed_core::ConfigLoader;
use proptest::prelude::*;
use serde_json::json;

fn random_case_and_pad(base: &'static str) -> impl Strategy<Value = String> {
    (
        prop::collection::vec(any::<bool>(), base.len()),
        "[ \\t]{0,3}",
        "[ \\t]{0,3}",
    )
        .prop_map(move |(upper, lead, trail)| {
            let mixed: String = base
                .chars()
                .zip(upper)
                .map(|(ch, up)| {
                    if up {
                        ch.to_ascii_uppercase()
                    } else {
                        ch.to_ascii_lowercase()
                    }
                })
                .collect();
            format!("{lead}{mixed}{trail}")
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn empty_or_missing_discovery_mode_follows_has_seeds(
        blank in "[ \\t\\r\\n]{0,6}",
        present in any::<bool>(),
        has_seeds in any::<bool>(),
    ) {
        let input = present.then_some(blank.as_str());
        let mode = parse_discovery_mode(input, has_seeds).unwrap();
        let expected = if has_seeds {
            FabricDiscoveryMode::Seeds
        } else {
            FabricDiscoveryMode::None
        };
        prop_assert_eq!(mode, expected);
    }

    #[test]
    fn explicit_none_conflicts_with_seeds_and_explicit_seeds_requires_seeds(
        none_text in random_case_and_pad("none"),
        seeds_text in random_case_and_pad("seeds"),
        has_seeds in any::<bool>(),
    ) {
        let none_res = parse_discovery_mode(Some(&none_text), has_seeds);
        if has_seeds {
            prop_assert!(none_res.is_err());
        } else {
            prop_assert_eq!(none_res.unwrap(), FabricDiscoveryMode::None);
        }

        let seeds_res = parse_discovery_mode(Some(&seeds_text), has_seeds);
        if has_seeds {
            prop_assert_eq!(seeds_res.unwrap(), FabricDiscoveryMode::Seeds);
        } else {
            prop_assert!(seeds_res.is_err());
        }
    }

    #[test]
    fn multicast_and_storage_always_parse_regardless_of_seeds(
        multicast_text in random_case_and_pad("multicast"),
        storage_text in random_case_and_pad("storage"),
        has_seeds in any::<bool>(),
    ) {
        prop_assert_eq!(
            parse_discovery_mode(Some(&multicast_text), has_seeds).unwrap(),
            FabricDiscoveryMode::Multicast
        );
        prop_assert_eq!(
            parse_discovery_mode(Some(&storage_text), has_seeds).unwrap(),
            FabricDiscoveryMode::Storage
        );
    }

    #[test]
    fn unknown_discovery_mode_is_always_rejected(
        raw in "[a-zA-Z0-9_-]{1,16}".prop_filter("exclude valid modes", |s| {
            let lower = s.trim().to_ascii_lowercase();
            !matches!(lower.as_str(), "" | "none" | "seeds" | "multicast" | "storage")
        }),
        has_seeds in any::<bool>(),
    ) {
        prop_assert!(parse_discovery_mode(Some(&raw), has_seeds).is_err());
    }

    #[test]
    fn configures_cluster_matches_seeds_discovery_and_sizing_predicate(
        mode_choice in 0u8..5,
        has_seed in any::<bool>(),
        expected_nodes in prop::option::of(1u16..=5),
        quorum in prop::option::of(1u16..=5),
    ) {
        let mut loader = ConfigLoader::testing();
        let mode_str = match mode_choice {
            0 => None,
            1 => Some(""),
            2 => Some("none"),
            3 => Some("multicast"),
            _ => Some("storage"),
        };
        if let Some(m) = mode_str {
            loader = loader.with_override("fabric.discovery.mode", json!(m)).unwrap();
        }
        if has_seed {
            loader = loader
                .with_override("fabric.seeds", json!("127.0.0.1:7900"))
                .unwrap();
        }
        if let Some(n) = expected_nodes {
            loader = loader
                .with_override("fabric.placement.expected_nodes", json!(n))
                .unwrap();
        }
        if let Some(q) = quorum {
            loader = loader
                .with_override("fabric.placement.quorum", json!(q))
                .unwrap();
        }
        let repo = loader.load().unwrap();
        let actual = configures_cluster(&repo).unwrap();
        let discovering = matches!(mode_choice, 3 | 4);
        let sized = expected_nodes.is_some_and(|n| n > 1) || quorum.is_some_and(|q| q > 1);
        prop_assert_eq!(actual, has_seed || discovering || sized);
    }

    #[test]
    fn proptest_placement_quorum_enforces_majority_and_cluster_bounds(
        quorum in prop::option::of(0u16..=300),
        expected in prop::option::of(0u16..=300),
        clustered in any::<bool>(),
    ) {
        use crate::fabric::config::placement::placement_quorum;
        use crate::fabric::types::MAX_NODES;

        let q_str = quorum.map(|v| v.to_string());
        let e_str = expected.map(|v| v.to_string());
        let res = placement_quorum(q_str.as_deref(), e_str.as_deref(), clustered);

        let expected_ok = match expected {
            Some(0) => false,
            Some(e) if usize::from(e) > MAX_NODES => false,
            _ => match quorum {
                Some(0) => false,
                Some(q) => {
                    usize::from(q) <= MAX_NODES
                        && (!clustered || q >= 2)
                        && (clustered || q <= 1)
                        && expected.is_none_or(|e| u32::from(q) * 2 > u32::from(e) && q <= e)
                }
                None if !clustered => expected.is_none_or(|e| 2 > u32::from(e) && 1 <= e),
                None => expected.is_some_and(|e| {
                    let derived = e / 2 + 1;
                    derived >= 2 && usize::from(derived) <= MAX_NODES && derived <= e
                }),
            },
        };

        prop_assert_eq!(res.is_ok(), expected_ok);
        if let Ok(q) = res {
            prop_assert!(q >= 1 && usize::from(q) <= MAX_NODES);
            if clustered {
                prop_assert!(q >= 2);
            } else {
                prop_assert_eq!(q, 1);
            }
            if let Some(e) = expected {
                prop_assert!(u32::from(q) * 2 > u32::from(e) && q <= e);
            }
        }
    }
}
