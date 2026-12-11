use super::backend_kind::failures;
use std::path::Path;

#[test]
fn rejects_missing_sql_or_valkey_aliases_on_backend_kind() {
    let lines = [
        "pub enum DemoBackendKind {",
        "    Memory,",
        "    Database,",
        "    Redis,",
        "}",
    ];
    let found = failures(Path::new("crates/plugins/src/demo/config.rs"), &lines);
    assert_eq!(found.len(), 2);
    assert!(found[0].contains("Database must carry #[serde(alias = \"sql\")]"));
    assert!(found[1].contains("Redis must carry #[serde(alias = \"valkey\")]"));
}

#[test]
fn accepts_backend_kind_with_required_aliases() {
    let lines = [
        "pub enum DemoBackendKind {",
        "    #[default]",
        "    Memory,",
        "    #[serde(alias = \"sql\")]",
        "    Database,",
        "    #[serde(alias = \"valkey\")]",
        "    Redis,",
        "}",
    ];
    assert!(failures(Path::new("crates/plugins/src/demo/config.rs"), &lines).is_empty());
}

#[test]
fn rejects_redis_keys_star_in_plugin_code() {
    let lines = [
        "pub async fn bad() {",
        "    let script = \"return redis.call('KEYS *')\";",
        "}",
    ];
    let found = failures(Path::new("crates/plugins/src/demo/redis.rs"), &lines);
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("forbids Redis KEYS * scan"));
}

#[test]
fn ignores_keys_star_in_comments_and_tests() {
    let lines = [
        "/// 绝不使用 `KEYS *` 扫描。",
        "pub fn ok() {}",
        "#[cfg(test)]",
        "mod tests {",
        "    const BAD: &str = \"KEYS *\";",
        "}",
    ];
    assert!(failures(Path::new("crates/plugins/src/demo/redis.rs"), &lines).is_empty());
}
