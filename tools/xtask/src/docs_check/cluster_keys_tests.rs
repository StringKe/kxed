use super::cluster_keys::{check, registered};
use std::collections::BTreeSet;

const SECTION: &str = "/// config_section!(Doc, cluster_consistent = [\"ignored\"]);\nkxed_core::config_section!(\n    AuditSection,\n    cluster_consistent = [\"actor_id_type\", \"actor_id_length\"]\n);\n\nimpl ConfigSection for AuditSection {\n    const NAMESPACE: &'static str = \"audit\";\n}\n";

const DOCUMENT: &str = "## 预检\n\n### 集群一致键\n\n| 键 | 不一致的后果 |\n|---|---|\n| `fabric.cluster_id` | 实例互不入网 |\n| `audit.actor_id_type`、`audit.actor_id_length` | 审计列类型不符 |\n\n## 键\n\n| key | env | contract |\n| --- | --- | --- |\n| `fabric.cluster_id` | `KXED__FABRIC__CLUSTER_ID` | 集群内必须一致 |\n| `dispatch.timeout` | `KXED__DISPATCH__TIMEOUT` | 所以集群内各进程必须一致 |\n| `residents.quorum` | `KXED__RESIDENTS__QUORUM` | 集群内各实例必须一致 |\n| `server.bind` | `KXED__SERVER__BIND` | 每台不同 |\n";

#[test]
fn registered_keys_carry_the_section_namespace() {
    assert_eq!(
        registered("a.rs", SECTION).unwrap(),
        ["audit.actor_id_type", "audit.actor_id_length"]
    );
    let plain = "kxed_core::config_section!(Plain);\nconst NAMESPACE: &'static str = \"plain\";\n";
    assert!(registered("b.rs", plain).unwrap().is_empty());
    let unpaired = "kxed_core::config_section!(Far, cluster_consistent = [\"key\"]);\n";
    assert!(
        registered("c.rs", unpaired)
            .unwrap_err()
            .contains("0 `const NAMESPACE`")
    );
}

#[test]
fn derived_sections_use_their_explicit_or_default_namespace() {
    let derived = "#[derive(ConfigSection)]\n#[config(namespace = \"store\")]\n#[config(cluster_consistent = [\"bucket\"])]\npub struct ObjectStoreConfig {\n    #[config(default = \"a\")]\n    bucket: String,\n}\n\n#[derive(ConfigSection)]\n#[config(cluster_consistent = [\"dir\", \"default_locale\"])]\npub struct HTTPCacheConfig {\n    dir: String,\n}\n";
    assert_eq!(
        registered("d.rs", derived).unwrap(),
        [
            "store.bucket",
            "http_cache.dir",
            "http_cache.default_locale"
        ]
    );
    let without = "#[derive(ConfigSection)]\n#[config(namespace = \"plain\")]\npub struct Plain {\n    #[config(default = 1)]\n    size: u32,\n}\n";
    assert!(registered("e.rs", without).unwrap().is_empty());
}

#[test]
fn the_key_table_and_consistent_rows_must_match_the_registrations() {
    let mut keys: BTreeSet<String> = registered("a.rs", SECTION).unwrap().into_iter().collect();
    keys.insert("fabric.cluster_id".to_owned());
    let expected = [
        "docs/reference/CONFIGURATION.md:15: `dispatch.timeout` is documented as cluster-wide consistent but no config_section! registers it, so the config check fingerprint misses drift",
        "docs/reference/CONFIGURATION.md:16: `residents.quorum` is documented as cluster-wide consistent but no config_section! registers it, so the config check fingerprint misses drift",
    ];
    let phrases = [
        "集群内必须一致",
        "集群内各进程必须一致",
        "集群内各实例必须一致",
    ];
    for first in phrases {
        for second in phrases {
            let source = DOCUMENT
                .replace("集群内各实例必须一致", second)
                .replace("所以集群内各进程必须一致", &format!("所以{first}"));
            assert_eq!(check(&source, &keys), expected, "{first}, {second}");
        }
    }
    keys.insert("dispatch.timeout".to_owned());
    keys.insert("residents.quorum".to_owned());
    keys.remove("audit.actor_id_length");
    assert_eq!(
        check(DOCUMENT, &keys),
        [
            "docs/reference/CONFIGURATION.md:7: `dispatch.timeout` is registered as cluster_consistent but missing from the 集群一致键 table",
            "docs/reference/CONFIGURATION.md:7: `residents.quorum` is registered as cluster_consistent but missing from the 集群一致键 table",
            "docs/reference/CONFIGURATION.md:7: `audit.actor_id_length` is in the 集群一致键 table but no config_section! registers it as cluster_consistent",
        ]
    );
    assert!(
        check("没有表。\n", &BTreeSet::new())[0]
            .contains("has no table under a `集群一致键` heading")
    );
}
