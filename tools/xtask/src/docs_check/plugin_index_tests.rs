use super::plugin_index::check;

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

const README: &str = "\
## Integration Plugin

| 包 | 用途 |
| --- | --- |
| [kxed-plugin-auth](auth/README.md) | 认证 |
| [kxed-plugin-i18n](i18n/README.md) | 文案，目录在 [kxed-i18n](i18n/catalog/README.md) |

外部说明 [Auth](auth/README.md#feature) 与 [Search](search/README.md)。

## Livecell 分层

| 包 | 所有权 |
| --- | --- |
| [kxed-livecell](livecell/engine/README.md) | runtime |

## 扩展与验证

| [kxed-plugin-cache](cache/README.md) | 不在索引小节 |
";

#[test]
fn tables_linking_every_package_pass() {
    let packages = names(&["auth", "i18n", "i18n/catalog", "livecell/engine"]);
    assert!(check(README, &packages).is_empty());
}

#[test]
fn an_unlisted_package_and_a_stale_link_both_fail() {
    let packages = names(&["i18n", "i18n/catalog", "livecell/engine", "http-client"]);
    let failures = check(README, &packages);
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(failures[0].contains("plugins/http-client"), "{failures:?}");
    assert!(failures[1].contains("auth/README.md"), "{failures:?}");
}

#[test]
fn links_outside_the_index_sections_and_tables_do_not_count() {
    let packages = names(&[
        "auth",
        "i18n",
        "i18n/catalog",
        "livecell/engine",
        "cache",
        "search",
    ]);
    let failures = check(README, &packages);
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(failures[0].contains("plugins/cache"), "{failures:?}");
    assert!(failures[1].contains("plugins/search"), "{failures:?}");
}
