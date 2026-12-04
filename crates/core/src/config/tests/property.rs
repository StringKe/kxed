//! 属性测试：覆盖配置段默认值叠加、`effective_value` 与集群指纹通配符展开一致性（对应 fix c5d60cdea）。

use super::super::{ConfigLoader, ConfigSection, SectionCheck};
use proptest::prelude::*;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

#[derive(Debug, Deserialize)]
struct PropClusterSection {
    region: String,
    #[serde(default)]
    disks: BTreeMap<String, PropDisk>,
}

#[derive(Debug, Deserialize)]
struct PropDisk {
    bucket: Option<String>,
    #[allow(dead_code)]
    root: Option<String>,
}

impl ConfigSection for PropClusterSection {
    const NAMESPACE: &'static str = "prop_section_defaults";

    fn defaults() -> Value {
        json!({ "region": "compiled-default" })
    }
}

fn prop_check() -> SectionCheck {
    SectionCheck {
        namespace: PropClusterSection::NAMESPACE,
        type_name: std::any::type_name::<PropClusterSection>,
        type_id: std::any::TypeId::of::<PropClusterSection>,
        cluster_consistent: &["region", "disks.*.bucket"],
        owners: &[],
        secret_keys: &[],
        defaults: PropClusterSection::defaults,
        check: |repository| repository.config::<PropClusterSection>().map(|_| ()),
    }
}

fn ident() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9_]{0,8}"
}

fn disk_map() -> impl Strategy<Value = BTreeMap<String, (Option<String>, Option<String>)>> {
    prop::collection::btree_map(
        ident(),
        (prop::option::of(ident()), prop::option::of(ident())),
        0..=4,
    )
}

fn disks_to_json(disks: &BTreeMap<String, (Option<String>, Option<String>)>) -> Value {
    let mut map = Map::new();
    for (name, (bucket, root)) in disks {
        let mut entry = Map::new();
        if let Some(bucket) = bucket {
            entry.insert("bucket".to_owned(), Value::String(bucket.clone()));
        }
        if let Some(root) = root {
            entry.insert("root".to_owned(), Value::String(root.clone()));
        }
        map.insert(name.clone(), Value::Object(entry));
    }
    Value::Object(map)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn section_defaults_and_explicit_overrides_agree_between_runtime_and_cluster_values(
        default_region in prop::option::of(ident()),
        override_region in prop::option::of(ident()),
        default_disks in disk_map(),
        override_disks in disk_map(),
    ) {
        let mut loader = ConfigLoader::testing();
        if let Some(region) = &default_region {
            loader = loader
                .with_section_default("prop_section_defaults.region", region.as_str())
                .unwrap();
        }
        for (name, (bucket, root)) in &default_disks {
            if let Some(bucket) = bucket {
                loader = loader
                    .with_section_default(
                        &format!("prop_section_defaults.disks.{name}.bucket"),
                        bucket.as_str(),
                    )
                    .unwrap();
            }
            if let Some(root) = root {
                loader = loader
                    .with_section_default(
                        &format!("prop_section_defaults.disks.{name}.root"),
                        root.as_str(),
                    )
                    .unwrap();
            }
        }

        if let Some(region) = &override_region {
            loader = loader
                .with_override("prop_section_defaults.region", region.as_str())
                .unwrap();
        }
        for (name, (bucket, root)) in &override_disks {
            if let Some(bucket) = bucket {
                loader = loader
                    .with_override(
                        &format!("prop_section_defaults.disks.{name}.bucket"),
                        bucket.as_str(),
                    )
                    .unwrap();
            }
            if let Some(root) = root {
                loader = loader
                    .with_override(
                        &format!("prop_section_defaults.disks.{name}.root"),
                        root.as_str(),
                    )
                    .unwrap();
            }
        }

        let repository = loader.load().unwrap();
        let check = prop_check();

        // `effective_defaults` 不应污染已读集合，且应准确反映 section_default。
        let eff_defaults = check.effective_defaults(&repository);
        prop_assert!(!repository.has_read(PropClusterSection::NAMESPACE));
        let expected_default_region = default_region.as_deref().unwrap_or("compiled-default");
        prop_assert_eq!(eff_defaults["region"].as_str(), Some(expected_default_region));

        // 显式覆盖与默认展开必须在 `cluster_values` 与运行期反序列化结果上完全一致。
        let cluster_map: BTreeMap<String, Value> = check
            .cluster_values(&repository)
            .into_iter()
            .collect();
        let parsed = repository.config::<PropClusterSection>().unwrap();

        prop_assert_eq!(
            cluster_map.get("prop_section_defaults.region"),
            Some(&Value::String(parsed.region.clone()))
        );
        for (name, disk) in &parsed.disks {
            let key = format!("prop_section_defaults.disks.{name}.bucket");
            let expected = disk
                .bucket
                .clone()
                .map_or(Value::Null, Value::String);
            prop_assert_eq!(cluster_map.get(&key), Some(&expected));
        }

        // `effective_value` 叠加显式 JSON 后应保留未被覆盖的默认兄弟键。
        let explicit_json = json!({ "disks": disks_to_json(&override_disks) });
        let merged = check.effective_value(&repository, explicit_json);
        prop_assert_eq!(merged["region"].as_str(), Some(expected_default_region));
    }
}
