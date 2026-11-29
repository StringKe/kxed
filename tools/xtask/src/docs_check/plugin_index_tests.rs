use super::plugin_index::{check, run, README};
use super::Tracked;
use crate::support;

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

const SAMPLE_README: &str = "\
## Integration Plugin

| 插件（模块） | facade feature | 用途 |
| --- | --- | --- |
| [认证（`auth`）](AUTH-README.md) | `auth` | 认证 |
| [出站 HTTP（`http-client`）](HTTP-CLIENT.md) | `http-client` | 出站 HTTP |

外部说明 [Search（`search`）](SEARCH.md)。

| facade feature | 密码学后端 | 说明 |
| --- | --- | --- |
| `tls` | aws-lc-rs | 不带文档链接的补充表不计为插件 |

## Livecell 分层

| 模块（`kxed-livecell`） | facade feature | 所有权 |
| --- | --- | --- |
| [引擎（`engine`）](../../livecell/README.md) | `livecell` | runtime |
| [SDUI 组件库（`sdui`）](../../livecell/docs/SDUI.md) | `livecell-sdui` | components |
| [Fly 管理后台（`fly`）](../../livecell/docs/FLY.md) | `livecell-fly` | admin |

## 扩展与验证

| [缓存（`cache`）](CACHE.md) | `cache` | 不在索引小节 |
";

#[test]
fn tables_listing_every_module_and_livecell_layer_pass() {
    let modules = names(&["auth", "http_client"]);
    assert!(check(SAMPLE_README, &modules).is_empty());
}

#[test]
fn an_unlisted_module_a_stale_entry_and_missing_livecell_layer_all_fail() {
    let modules = names(&["http_client", "state_machine"]);
    let missing_fly = SAMPLE_README.replace(
        "| [Fly 管理后台（`fly`）](../../livecell/docs/FLY.md) | `livecell-fly` | admin |\n",
        "",
    );
    let failures = check(&missing_fly, &modules);
    assert_eq!(failures.len(), 3, "{failures:?}");
    assert!(
        failures[0].contains("crates/plugins/src/state_machine"),
        "{failures:?}"
    );
    assert!(failures[1].contains("lists `auth`"), "{failures:?}");
    assert!(failures[2].contains("does not list `fly`"), "{failures:?}");
}

#[test]
fn links_outside_the_index_sections_and_tables_do_not_count() {
    let modules = names(&["auth", "http_client", "cache", "search"]);
    let failures = check(SAMPLE_README, &modules);
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(
        failures[0].contains("crates/plugins/src/cache"),
        "{failures:?}"
    );
    assert!(
        failures[1].contains("crates/plugins/src/search"),
        "{failures:?}"
    );
}

#[test]
fn current_workspace_plugin_index_passes_against_crates_plugins_src() {
    let root = support::workspace_root();
    let tracked = Tracked::from_git(&root).unwrap();
    assert!(tracked.is_file(README), "{README} must be tracked");
    let failures = run(&root, &tracked).unwrap();
    assert!(failures.is_empty(), "{failures:#?}");
}
