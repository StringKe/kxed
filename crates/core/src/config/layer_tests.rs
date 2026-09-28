use super::*;
use serde::Deserialize;
use serde_json::json;
use std::fs;

#[derive(Deserialize)]
struct Listing {
    paths: Vec<String>,
    rules: Vec<Rule>,
}

#[derive(Deserialize)]
struct Rule {
    name: String,
    weight: u64,
}

impl ConfigSection for Listing {
    const NAMESPACE: &'static str = "listing";

    fn defaults() -> serde_json::Value {
        json!({ "paths": ["/default"], "rules": [] })
    }
}

#[test]
fn an_empty_list_written_by_the_operator_replaces_a_non_empty_default() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("config")).unwrap();
    fs::write(root.path().join("config/listing.toml"), "paths = []\n").unwrap();
    let repository = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .load()
        .unwrap();
    assert!(repository.section::<Listing>().unwrap().paths.is_empty());

    let overridden = ConfigLoader::testing()
        .with_override("listing.paths", Vec::<String>::new())
        .unwrap()
        .load()
        .unwrap();
    assert!(overridden.section::<Listing>().unwrap().paths.is_empty());
}

/// 规则表按条目数线性加载；逐标量重建 cache 的实现在这个规模下要数分钟。
#[test]
fn a_rule_table_of_sixty_five_thousand_entries_loads_in_one_pass() {
    let rules: Vec<_> = (0..65_536_u64)
        .map(|index| json!({ "name": format!("rule-{index}"), "weight": index }))
        .collect();
    let repository = ConfigLoader::testing()
        .with_override("listing.rules", rules)
        .unwrap()
        .load()
        .unwrap();
    let listing = repository.section::<Listing>().unwrap();
    assert_eq!(listing.rules.len(), 65_536);
    let last = listing.rules.last().unwrap();
    assert_eq!((last.name.as_str(), last.weight), ("rule-65535", 65_535));
    assert_eq!(listing.paths, ["/default"]);
}
