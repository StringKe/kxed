use super::super::{ConfigLoader, ConfigSection, SectionCheck};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug, Deserialize)]
struct ClusterDefaultSection {
    region: String,
    #[serde(default)]
    disks: std::collections::BTreeMap<String, DiskEntry>,
}

#[derive(Debug, Deserialize)]
struct DiskEntry {
    bucket: Option<String>,
    root: Option<String>,
}

impl ConfigSection for ClusterDefaultSection {
    const NAMESPACE: &'static str = "section_defaults_cluster";

    fn defaults() -> Value {
        json!({ "region": "us-east-1" })
    }
}

fn cluster_check() -> SectionCheck {
    SectionCheck {
        namespace: ClusterDefaultSection::NAMESPACE,
        type_name: std::any::type_name::<ClusterDefaultSection>,
        type_id: std::any::TypeId::of::<ClusterDefaultSection>,
        cluster_consistent: &["region", "disks.*.bucket"],
        owners: &[],
        secret_keys: &[],
        defaults: ClusterDefaultSection::defaults,
        check: |repository| repository.config::<ClusterDefaultSection>().map(|_| ()),
    }
}

/// 未显式配置时，`with_section_default` 在运行期、effective_defaults 与 cluster_values 三处一致生效。
#[test]
fn section_defaults_apply_to_effective_defaults_and_cluster_values() {
    let repository = ConfigLoader::testing()
        .with_section_default("section_defaults_cluster.region", "eu-west-1")
        .unwrap()
        .with_section_default(
            "section_defaults_cluster.disks.media.bucket",
            "default-media",
        )
        .unwrap()
        .load()
        .unwrap();
    let check = cluster_check();

    // `effective_defaults` 不计入显式配置也不计入已读路径。
    let defaults = check.effective_defaults(&repository);
    assert_eq!(defaults["region"], json!("eu-west-1"));
    assert_eq!(defaults["disks"]["media"]["bucket"], json!("default-media"));
    assert!(!repository.contains("section_defaults_cluster").unwrap());
    assert!(!repository.has_read("section_defaults_cluster"));

    let runtime = repository.config::<ClusterDefaultSection>().unwrap();
    assert_eq!(runtime.region, "eu-west-1");
    assert_eq!(
        runtime.disks["media"].bucket.as_deref(),
        Some("default-media")
    );
    assert_eq!(runtime.disks["media"].root, None);

    let values = check.cluster_values(&repository);
    assert_eq!(
        values,
        vec![
            (
                "section_defaults_cluster.region".to_owned(),
                json!("eu-west-1")
            ),
            (
                "section_defaults_cluster.disks.media.bucket".to_owned(),
                json!("default-media")
            ),
        ]
    );
}

/// 显式配置优先于 `with_section_default`；不同的 `section_default` 产出不同的集群值。
#[test]
fn explicit_values_override_section_defaults_and_distinct_defaults_diverge() {
    let check = cluster_check();

    let first = ConfigLoader::testing()
        .with_section_default("section_defaults_cluster.region", "eu-west-1")
        .unwrap()
        .load()
        .unwrap();
    let second = ConfigLoader::testing()
        .with_section_default("section_defaults_cluster.region", "ap-east-1")
        .unwrap()
        .load()
        .unwrap();
    assert_ne!(check.cluster_values(&first), check.cluster_values(&second));

    let explicit = ConfigLoader::testing()
        .with_section_default("section_defaults_cluster.region", "eu-west-1")
        .unwrap()
        .with_section_default(
            "section_defaults_cluster.disks.archive.bucket",
            "default-arc",
        )
        .unwrap()
        .with_default("section_defaults_cluster.region", "us-west-2")
        .unwrap()
        .with_override("section_defaults_cluster.disks.archive.root", "storage")
        .unwrap()
        .load()
        .unwrap();

    let runtime = explicit.config::<ClusterDefaultSection>().unwrap();
    assert_eq!(runtime.region, "us-west-2");
    assert_eq!(
        runtime.disks["archive"].bucket.as_deref(),
        Some("default-arc")
    );
    assert_eq!(runtime.disks["archive"].root.as_deref(), Some("storage"));

    let values = check.cluster_values(&explicit);
    assert_eq!(
        values,
        vec![
            (
                "section_defaults_cluster.region".to_owned(),
                json!("us-west-2")
            ),
            (
                "section_defaults_cluster.disks.archive.bucket".to_owned(),
                json!("default-arc")
            ),
        ]
    );
}

#[derive(Debug, Deserialize)]
struct IndexedClusterSection {
    #[serde(default)]
    seeds: Vec<String>,
    #[serde(default)]
    nested: Value,
}

impl ConfigSection for IndexedClusterSection {
    const NAMESPACE: &'static str = "section_defaults_indexed";

    fn defaults() -> Value {
        json!({
            "seeds": ["seed-a", "seed-b"],
            "nested": { "a": 1, "b": 2 }
        })
    }
}

/// 保留 JSON pointer 的数组索引回退语义（`/0`），并验证 `effective_value` 对象逐键合并与覆盖。
#[test]
fn cluster_values_preserve_array_index_fallback_and_effective_value_overlays_objects() {
    let check = SectionCheck {
        namespace: IndexedClusterSection::NAMESPACE,
        type_name: std::any::type_name::<IndexedClusterSection>,
        type_id: std::any::TypeId::of::<IndexedClusterSection>,
        cluster_consistent: &["seeds.0", "seeds.1"],
        owners: &[],
        secret_keys: &[],
        defaults: IndexedClusterSection::defaults,
        check: |repository| repository.config::<IndexedClusterSection>().map(|_| ()),
    };

    let compiled = ConfigLoader::testing().load().unwrap();
    let compiled_runtime = compiled.config::<IndexedClusterSection>().unwrap();
    assert_eq!(compiled_runtime.seeds, ["seed-a", "seed-b"]);
    assert_eq!(compiled_runtime.nested, json!({ "a": 1, "b": 2 }));
    assert_eq!(
        check.cluster_values(&compiled),
        vec![
            (
                "section_defaults_indexed.seeds.0".to_owned(),
                json!("seed-a")
            ),
            (
                "section_defaults_indexed.seeds.1".to_owned(),
                json!("seed-b")
            ),
        ]
    );

    let with_default = ConfigLoader::testing()
        .with_section_default("section_defaults_indexed.seeds", json!(["alt-0", "alt-1"]))
        .unwrap()
        .with_section_default("section_defaults_indexed.nested.b", 20)
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(
        check.cluster_values(&with_default),
        vec![
            (
                "section_defaults_indexed.seeds.0".to_owned(),
                json!("alt-0")
            ),
            (
                "section_defaults_indexed.seeds.1".to_owned(),
                json!("alt-1")
            ),
        ]
    );

    let merged = check.effective_value(
        &with_default,
        json!({ "nested": { "c": 30 }, "seeds": ["explicit-0"] }),
    );
    assert_eq!(
        merged,
        json!({
            "seeds": ["explicit-0"],
            "nested": { "a": 1, "b": 20, "c": 30 }
        })
    );
}
