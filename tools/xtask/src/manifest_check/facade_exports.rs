//! 核对 `crates/plugins/src/<domain>/mod.rs` 的顶层公开导出项是否完整再导出到 `crates/kxed/src/plugins/<domain>.rs`（支持 `// facade-omit: <name>` 显式豁免）。

use std::collections::BTreeSet;
use std::path::Path;

/// 对单个插件域比对 `plugin_mod_source` 与 `facade_source`，返回漏导出的符号违规列表。
pub(crate) fn domain_violations(
    domain: &str,
    plugin_mod_source: &str,
    facade_source: &str,
) -> Vec<String> {
    if facade_source.contains(&format!("kxed_plugins::{domain}::*")) {
        return Vec::new();
    }
    let exported = extract_public_exports(plugin_mod_source);
    let reexported = extract_public_exports(facade_source);
    let omitted = extract_omissions(facade_source);

    let mut found = Vec::new();
    for symbol in exported {
        if symbol.starts_with("__") || symbol == "testing" {
            continue;
        }
        if !reexported.contains(&symbol) && !omitted.contains(&symbol) {
            found.push(format!(
                "crates/kxed/src/plugins/{domain}.rs: missing facade re-export `{symbol}` exported by crates/plugins/src/{domain}/mod.rs (re-export it or document `// facade-omit: {symbol}`)"
            ));
        }
    }
    found
}

/// 扫描仓库内所有与 `crates/kxed/src/plugins/<domain>.rs` 成对的插件模块。
pub(crate) fn workspace_violations(root: &Path) -> Vec<String> {
    let facade_dir = root.join("crates/kxed/src/plugins");
    let Ok(entries) = std::fs::read_dir(&facade_dir) else {
        return Vec::new();
    };
    let mut domains = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if stem == "mod" || path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        domains.push((stem.to_owned(), path));
    }
    domains.sort_by(|a, b| a.0.cmp(&b.0));

    let mut found = Vec::new();
    for (domain, facade_path) in domains {
        let plugin_mod = root.join(format!("crates/plugins/src/{domain}/mod.rs"));
        if !plugin_mod.is_file() {
            continue;
        }
        let (Ok(plugin_src), Ok(facade_src)) = (
            std::fs::read_to_string(&plugin_mod),
            std::fs::read_to_string(&facade_path),
        ) else {
            continue;
        };
        found.extend(domain_violations(&domain, &plugin_src, &facade_src));
    }
    found
}

fn extract_omissions(source: &str) -> BTreeSet<String> {
    let mut omitted = BTreeSet::new();
    for line in source.lines() {
        let Some((_, rest)) = line.split_once("facade-omit:") else {
            continue;
        };
        for token in rest.split([',', ' ', '\t']) {
            let ident = token.trim();
            if is_ident(ident) {
                omitted.insert(ident.to_owned());
            }
        }
    }
    omitted
}

fn extract_public_exports(source: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let cleaned = strip_comments(source);
    let mut in_test = false;
    let mut doc_hidden = false;
    let mut brace_depth: usize = 0;
    let mut buf = String::new();
    let mut collecting_use = false;

    for raw in cleaned.lines() {
        let line = raw.trim();
        let opens = line.bytes().filter(|&b| b == b'{').count();
        let closes = line.bytes().filter(|&b| b == b'}').count();
        let starts_at_top = brace_depth == 0;

        if starts_at_top && line.starts_with("#[cfg(test)]") {
            in_test = true;
            brace_depth = brace_depth.saturating_add(opens).saturating_sub(closes);
            continue;
        }
        if starts_at_top && line.starts_with("#[doc(hidden)]") {
            doc_hidden = true;
            brace_depth = brace_depth.saturating_add(opens).saturating_sub(closes);
            continue;
        }
        if starts_at_top && line.starts_with("#[") {
            brace_depth = brace_depth.saturating_add(opens).saturating_sub(closes);
            continue;
        }
        if collecting_use {
            buf.push(' ');
            buf.push_str(line);
            if line.contains(';') {
                if !in_test && !doc_hidden {
                    parse_pub_use_statement(&buf, &mut names);
                }
                buf.clear();
                collecting_use = false;
                in_test = false;
                doc_hidden = false;
            }
            brace_depth = brace_depth.saturating_add(opens).saturating_sub(closes);
            continue;
        }
        if starts_at_top {
            if !in_test && !doc_hidden {
                if let Some(rest) = line.strip_prefix("pub use ") {
                    if rest.contains(';') {
                        parse_pub_use_statement(rest, &mut names);
                    } else {
                        buf.push_str(rest);
                        collecting_use = true;
                    }
                } else {
                    for kw in [
                        "pub struct ",
                        "pub enum ",
                        "pub trait ",
                        "pub fn ",
                        "pub async fn ",
                        "pub const ",
                        "pub type ",
                    ] {
                        if let Some(rest) = line.strip_prefix(kw) {
                            let ident = take_ident(rest);
                            if !ident.is_empty() {
                                names.insert(ident.to_owned());
                            }
                        }
                    }
                }
            }
            if !collecting_use && !line.is_empty() {
                in_test = false;
                doc_hidden = false;
            }
        }
        brace_depth = brace_depth.saturating_add(opens).saturating_sub(closes);
    }
    names
}

fn parse_pub_use_statement(statement: &str, out: &mut BTreeSet<String>) {
    let trimmed = statement.trim().trim_end_matches(';').trim();
    if let Some(open) = trimmed.find('{') {
        if let Some(close) = trimmed.rfind('}') {
            for item in trimmed[open + 1..close].split(',') {
                insert_use_leaf(item, out);
            }
            return;
        }
    }
    insert_use_leaf(trimmed, out);
}

fn insert_use_leaf(item: &str, out: &mut BTreeSet<String>) {
    let item = item.trim();
    if item.is_empty() || item == "self" || item == "*" {
        return;
    }
    let leaf = if let Some((_, alias)) = item.rsplit_once(" as ") {
        alias.trim()
    } else {
        item.rsplit("::").next().unwrap_or(item).trim()
    };
    if is_ident(leaf) {
        out.insert(leaf.to_owned());
    }
}

fn strip_comments(source: &str) -> String {
    source
        .lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

fn take_ident(text: &str) -> &str {
    let end = text
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(text.len());
    &text[..end]
}

fn is_ident(text: &str) -> bool {
    !text.is_empty()
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !text.as_bytes()[0].is_ascii_digit()
}

#[cfg(test)]
mod tests {
    use super::domain_violations;

    #[test]
    fn catches_missing_features_page_and_honors_explicit_omit() {
        let plugin_mod = r#"
pub use config::FeaturesConfig;
pub use fly::FeaturesPage;
pub use plugin::FeaturesPlugin;
"#;
        let missing_facade = r#"
pub use kxed_plugins::features::{FeaturesConfig, FeaturesPlugin};
"#;
        let found = domain_violations("features", plugin_mod, missing_facade);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("FeaturesPage"), "{found:?}");

        let omitted_facade = r#"
// facade-omit: FeaturesPage
pub use kxed_plugins::features::{FeaturesConfig, FeaturesPlugin};
"#;
        assert!(domain_violations("features", plugin_mod, omitted_facade).is_empty());

        let complete_facade = r#"
pub use kxed_plugins::features::{FeaturesConfig, FeaturesPage, FeaturesPlugin};
"#;
        assert!(domain_violations("features", plugin_mod, complete_facade).is_empty());
    }
}
