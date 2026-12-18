use super::config_defaults::{
    check, check_code, coded_defaults, defaults, is_checked_document, run, Stated,
};

const SECTION: &str = "impl ConfigSection for CacheConfig {\n    const NAMESPACE: &'static str = \"cache\";\n\n    fn defaults() -> Value {\n        json!({\n            \"backend\": \"auto\",\n            \"max_entries\": 65_536,\n            // 进程内后端的缺省；Redis 段另算。\n            \"time_to_idle\": null,\n            \"limit\": DEFAULT_LIMIT,\n            \"routes\": [],\n            \"redis\": { \"prefix\": \"default\", \"refresh\": duration_text(ONE), \"retry\": true }\n        })\n    }\n\n    fn validate(&self) -> Result<(), ConfigError> {\n        let _ = json!({ \"backend\": \"memory\" });\n        Ok(())\n    }\n}\n";

const REFERENCE: &str = "| Config key | Environment key | 默认值或合同 |\n|---|---|---|\n| `cache.backend` | `KXED__CACHE__BACKEND` | `auto`，可选 `memory` |\n| `redis.url` | `KXED__REDIS__URL` | 空串，表示不使用 Redis |\n| `session.cookie.protection.key_base64` | `KXED__X` | `mode` 为 `signed` 时必填 |\n| `security.rate_limit.redis_timeout` | `KXED__Y` | `\"100ms\"`；超时返回 503 |\n| `static_files.mounts[].index_html` | `KXED__Z` | `false` |\n| `object_store.s3.allow_http`、`virtual_hosted_style` | `KXED__W` | `false` |\n";

const README: &str = "| key | default | contract |\n|---|---|---|\n| `cache.backend` | `auto` | 选择后端 |\n| `redis.url` | `\"\"` | 连接串 |\n| `session.cookie.protection.key_base64` | `null` | 必填条件 |\n| `security.rate_limit.redis_timeout` | `100ms` | 期限 |\n| `static_files.mounts[*].index_html` | `false` | 首页 |\n\n| 门禁 | 适用请求 |\n|---|---|\n| `cache.backend` | `memory` |\n";

fn stated(sources: &[(&str, &str)]) -> Vec<Stated> {
    sources
        .iter()
        .flat_map(|(document, source)| defaults(document, source))
        .collect()
}

#[test]
fn only_values_that_open_the_default_cell_are_recorded() {
    let found = defaults("docs/reference/CONFIGURATION.md", REFERENCE);
    let pairs: Vec<(&str, &str)> = found
        .iter()
        .map(|entry| (entry.key.as_str(), entry.value.as_str()))
        .collect();
    assert_eq!(
        pairs,
        [
            ("cache.backend", "auto"),
            ("security.rate_limit.redis_timeout", "100ms"),
            ("static_files.mounts.index_html", "false"),
        ]
    );
    assert_eq!(found[0].line, 3);
}

#[test]
fn equal_defaults_across_tables_pass() {
    let found = stated(&[
        ("docs/reference/CONFIGURATION.md", REFERENCE),
        ("plugins/cache/README.md", README),
    ]);
    let failures = check(&found);
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn tables_without_a_default_column_are_ignored() {
    let found = defaults("plugins/cache/README.md", README);
    let memory = found.iter().any(|entry| entry.value == "memory");
    assert!(!memory);
}

#[test]
fn a_different_default_fails_and_names_every_place() {
    let drifted = README.replace("`auto` | 选择", "`memory` | 选择");
    let failures = check(&stated(&[
        ("docs/reference/CONFIGURATION.md", REFERENCE),
        ("plugins/cache/README.md", drifted.as_str()),
    ]));
    assert_eq!(failures.len(), 1, "{failures:?}");
    let failure = &failures[0];
    assert!(
        failure.starts_with("docs/reference/CONFIGURATION.md:3: `cache.backend`"),
        "{failure}"
    );
    assert!(
        failure.contains("docs/reference/CONFIGURATION.md:3 `auto`"),
        "{failure}"
    );
    assert!(
        failure.contains("plugins/cache/README.md:3 `memory`"),
        "{failure}"
    );
}

#[test]
fn literal_defaults_in_code_are_read_with_their_nested_keys_and_lines() {
    let found = coded_defaults("plugins/cache/src/config.rs", SECTION);
    let triples: Vec<(&str, &str, usize)> = found
        .iter()
        .map(|entry| (entry.key.as_str(), entry.value.as_str(), entry.line))
        .collect();
    assert_eq!(
        triples,
        [
            ("cache.backend", "auto", 6),
            ("cache.max_entries", "65536", 7),
            ("cache.time_to_idle", "null", 9),
            ("cache.redis.prefix", "default", 12),
            ("cache.redis.retry", "true", 12),
        ]
    );
    let two = SECTION.replace(
        "fn defaults",
        "const NAMESPACE: &'static str = \"other\";\n    fn defaults",
    );
    assert!(coded_defaults("x.rs", &two).is_empty());
}

#[test]
fn a_document_that_disagrees_with_the_code_default_fails() {
    let coded = coded_defaults("plugins/cache/src/config.rs", SECTION);
    let agreeing = defaults("plugins/cache/README.md", README);
    assert!(check_code(&agreeing, &coded).is_empty());
    let drifted = README.replace("`auto` | 选择", "`memory` | 选择");
    let failures = check_code(&defaults("plugins/cache/README.md", &drifted), &coded);
    assert_eq!(
        failures,
        [
            "plugins/cache/README.md:3: `cache.backend` is documented as `memory` but defaults() in plugins/cache/src/config.rs:6 returns `auto`; correct the document or the code",
        ]
    );
}

#[test]
fn standalone_example_readmes_are_not_checked_against_framework_defaults() {
    let drift = README.replace("`auto` | 选择", "`memory` | 选择");
    for (document, checked) in [
        ("docs/reference/CONFIGURATION.md", true),
        ("crates/plugins/docs/MAIL.md", true),
        ("docs/guide/30-rollups.md", true),
        ("examples/mailer/README.md", false),
        ("examples/mailer/nested/README.md", false),
        ("CHANGELOG.md", false),
    ] {
        assert_eq!(is_checked_document(document), checked, "{document}");
        for (source, changed) in [(README, false), (drift.as_str(), true)] {
            let (repo, tracked) = super::tests::repository(&[
                ("crates/plugins/src/cache/config.rs", SECTION),
                (document, source),
            ]);
            let failures = run(repo.path(), &tracked).unwrap();
            assert_eq!(
                failures.len(),
                usize::from(checked && changed),
                "{document}: {failures:?}"
            );
        }
    }
}
