//! 双向核对 `crates/kxed/Cargo.toml` 的 `[features]` 与 `crates/kxed/src/app/cli/builtin/about/mod.rs` 的 `features!(...)` 清单完全一致。

use anyhow::{Context, Result};
use std::collections::BTreeSet;
use toml::{Table, Value};

const IGNORED_FEATURES: &[&str] = &["default", "fuzz"];

pub(crate) fn violations(facade_manifest: &str, about_source: &str) -> Result<Vec<String>> {
    let manifest: Table = facade_manifest
        .parse()
        .context("crates/kxed/Cargo.toml is not valid TOML")?;
    let declared: BTreeSet<String> = manifest
        .get("features")
        .and_then(Value::as_table)
        .into_iter()
        .flatten()
        .map(|(name, _)| name.clone())
        .filter(|name| !IGNORED_FEATURES.contains(&name.as_str()))
        .collect();
    let listed = extract_about_features(about_source)?;

    let mut found = Vec::new();
    for missing in declared.difference(&listed) {
        found.push(format!(
            "crates/kxed/src/app/cli/builtin/about/mod.rs: feature `{missing}` is declared in crates/kxed/Cargo.toml but missing from `features!(...)`"
        ));
    }
    for extra in listed.difference(&declared) {
        found.push(format!(
            "crates/kxed/src/app/cli/builtin/about/mod.rs: feature `{extra}` is listed in `features!(...)` but not declared in crates/kxed/Cargo.toml"
        ));
    }
    Ok(found)
}

fn extract_about_features(source: &str) -> Result<BTreeSet<String>> {
    let start = source
        .find("features!(")
        .context("about.rs does not contain a `features!(...)` invocation")?;
    let rest = &source[start + "features!(".len()..];
    let end = rest
        .find(");")
        .context("about.rs `features!(...)` invocation is not terminated with `);`")?;
    let body = &rest[..end];
    let mut names = BTreeSet::new();
    let mut cursor = body;
    while let Some(open) = cursor.find('"') {
        let after = &cursor[open + 1..];
        let Some(close) = after.find('"') else {
            break;
        };
        names.insert(after[..close].to_owned());
        cursor = &after[close + 1..];
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::violations;

    #[test]
    fn detects_missing_and_extra_features_in_about_rs() {
        let manifest = r#"
[features]
default = []
fuzz = []
auth = []
cache = []
"#;
        let ok = "features!(\"auth\", \"cache\");";
        assert!(violations(manifest, ok).unwrap().is_empty());

        let missing = "features!(\"auth\");";
        let found = violations(manifest, missing).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("`cache`"), "{found:?}");

        let extra = "features!(\"auth\", \"cache\", \"ghost\");";
        let found = violations(manifest, extra).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("`ghost`"), "{found:?}");
    }
}
