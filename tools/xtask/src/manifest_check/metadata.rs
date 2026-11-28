use super::version::{check_version_against_gate, ReleaseStage, HOMEPAGE, LICENSE, REPOSITORY};
use serde_json::Value as Json;

const VALID_CATEGORIES: &[&str] = &[
    "asynchronous",
    "authentication",
    "caching",
    "command-line-utilities",
    "config",
    "cryptography",
    "database",
    "database-implementations",
    "date-and-time",
    "development-tools",
    "development-tools::procedural-macro-helpers",
    "development-tools::testing",
    "encoding",
    "internationalization",
    "localization",
    "network-programming",
    "parser-implementations",
    "template-engine",
    "web-programming",
    "web-programming::http-client",
    "web-programming::http-server",
    "web-programming::websocket",
];

pub(super) fn check_published_package(
    package: &Json,
    expected_version: &str,
    allowed_stage: ReleaseStage,
    found: &mut Vec<String>,
) {
    let name = package["name"].as_str().unwrap_or("<unnamed>");
    let ver = package["version"].as_str().unwrap_or_default();
    if ver != expected_version || check_version_against_gate(ver, allowed_stage).is_err() {
        found.push(format!(
            "{name}: version `{ver}` must equal `{expected_version}` under Release Stage Gate `{}`",
            allowed_stage.as_str()
        ));
    }
    if package["license"].as_str() != Some(LICENSE) {
        found.push(format!(
            "{name}: license `{}` must be `{LICENSE}`",
            package["license"].as_str().unwrap_or_default()
        ));
    }
    if package["repository"].as_str() != Some(REPOSITORY) {
        found.push(format!("{name}: repository must be `{REPOSITORY}`"));
    }
    if package["homepage"].as_str() != Some(HOMEPAGE) {
        found.push(format!("{name}: homepage must be `{HOMEPAGE}`"));
    }
    let expected_docs = format!("https://docs.rs/{name}");
    if package["documentation"].as_str() != Some(expected_docs.as_str()) {
        found.push(format!("{name}: documentation must be `{expected_docs}`"));
    }
    let description = package["description"].as_str().unwrap_or_default().trim();
    if description.is_empty() {
        found.push(format!("{name}: description must not be empty"));
    }
    let keywords = package["keywords"].as_array().cloned().unwrap_or_default();
    if keywords.is_empty() || keywords.len() > 5 {
        found.push(format!(
            "{name}: must declare 1..=5 keywords (found {})",
            keywords.len()
        ));
    }
    for keyword in keywords.iter().filter_map(Json::as_str) {
        if !is_valid_keyword(keyword) {
            found.push(format!(
                "{name}: keyword `{keyword}` is not a valid crates.io slug"
            ));
        }
    }
    let categories = package["categories"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if categories.is_empty() || categories.len() > 5 {
        found.push(format!(
            "{name}: must declare 1..=5 categories (found {})",
            categories.len()
        ));
    }
    for category in categories.iter().filter_map(Json::as_str) {
        if !VALID_CATEGORIES.contains(&category) {
            found.push(format!(
                "{name}: category `{category}` is not in the crates.io category slug allowlist"
            ));
        }
    }
}

fn is_valid_keyword(keyword: &str) -> bool {
    let bytes = keyword.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 20
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-' || *b == b'_')
}
