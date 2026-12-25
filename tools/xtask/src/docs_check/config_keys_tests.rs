use super::config_keys::{Keys, check, documented, is_reference, namespaces_in};

const REFERENCE: &str = "# 配置参考\n\n| Config key | Environment key | 默认值 |\n|---|---|---|\n| `audit.actor_id_type` | `KXED__AUDIT__ACTOR_ID_TYPE` | `bigint` |\n| `server.tcp.listeners.<name>.bind` | 无 | 缺省取 `server.tcp.bind` |\n| `static_files.mounts[].dir` | 无 | 必填 |\n| `auth.stateful.*` | 无 | 见认证合同 |\n| `redis.reconnect_min_delay` | 无 | `100ms` |\n| `cache.backend`、`fabric.psk`、`object_store.region_hint` | 无 | 无 |\n\n| 拓扑 | 必须给出的键 |\n|---|---|\n| `cache.not_a_definition` | 教程表格 |\n";

const SECTION: &str = "impl ConfigSection for Settings {\n    const NAMESPACE: &'static str = \"object_store.s3\";\n}\n";

fn keys() -> Keys {
    Keys::new(documented(REFERENCE), namespaces_in(SECTION))
}

fn failures(prose: &str) -> Vec<String> {
    check("docs/guide/01-start.md", prose, &keys())
}

#[test]
fn only_key_tables_in_reference_documents_define_keys() {
    assert!(is_reference("docs/reference/CONFIGURATION.md"));
    assert!(is_reference("crates/plugins/docs/auth-readme.md"));
    assert!(!is_reference("docs/guide/01-start.md"));
    let listed = documented(REFERENCE);
    assert!(
        listed.contains(&"audit.actor_id_type".to_owned()),
        "{listed:?}"
    );
    assert!(
        !listed.contains(&"cache.not_a_definition".to_owned()),
        "{listed:?}"
    );
    assert_eq!(namespaces_in(SECTION), ["object_store.s3"]);
}

#[test]
fn listed_keys_their_sections_and_patterns_pass() {
    let prose = [
        "`audit.actor_id_type`",
        "`audit`",
        "`server.tcp`",
        "`server.tcp.listeners.main.bind`",
        "`server.tcp.listeners.<name>`",
        "`static_files.mounts`",
        "`static_files.mounts[*].dir`",
        "`auth.stateful.operation_timeout`",
        "`redis.reconnect_*`",
        "`server.*`",
        "`object_store.s3`",
        "`object_store.s3.*`",
    ];
    assert_eq!(failures(&prose.join("、")), Vec::<String>::new());
}

#[test]
fn file_names_api_names_and_other_roots_are_not_checked() {
    let prose = "`server.toml`、`static_files.rs`、`audit.css`、`fabric.tell`、`presence.evict_node`、`billing.plan`、`Server.bind`、`server.bind = \"0\"`";
    assert_eq!(failures(prose), Vec::<String>::new());
}

#[test]
fn a_key_missing_from_every_table_fails_with_its_line() {
    let found = failures(
        "审计列\n\n类型由 `audit.actor_id_kind` 配置，`server.tcp.listeners.main.port` 同样不存在。\n",
    );
    assert_eq!(found.len(), 2, "{found:#?}");
    assert!(
        found[0]
            .starts_with("docs/guide/01-start.md:3: `audit.actor_id_kind` reads as a config key"),
        "{found:#?}"
    );
    assert!(
        found[0]
            .ends_with("add it to NOT_CONFIG_KEYS in config_keys.rs when it is not a config key"),
        "{found:#?}"
    );
    assert!(
        found[1].contains("`server.tcp.listeners.main.port`"),
        "{found:#?}"
    );
    assert_eq!(
        failures("`redis.retry_*` 与 `cache.not_a_definition`").len(),
        2
    );
}
