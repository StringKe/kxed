use super::version::{check_version_against_gate, ReleaseStage, HOMEPAGE, LICENSE, REPOSITORY};
use serde_json::Value as Json;
use std::path::Path;
use toml::{Table, Value};

pub(super) const REQUIRED_README: &str = "README.md";
pub(super) const REQUIRED_README_LINKS: &[&str] =
    &[HOMEPAGE, REPOSITORY, "https://crates.io/crates/kxed"];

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

pub(super) fn check_package_readme_on_disk(
    name: &str,
    manifest_path: &Path,
    manifest: &Table,
    found: &mut Vec<String>,
) {
    let readme_path = manifest_path
        .parent()
        .map(|dir| dir.join(REQUIRED_README))
        .unwrap_or_else(|| Path::new(REQUIRED_README).to_path_buf());
    let readme_text = std::fs::read_to_string(&readme_path).ok();
    check_package_readme(name, manifest, readme_text.as_deref(), found);
}

pub(super) fn check_package_readme(
    name: &str,
    manifest: &Table,
    readme_text: Option<&str>,
    found: &mut Vec<String>,
) {
    let pkg = manifest.get("package").and_then(Value::as_table);
    let readme_value = pkg.and_then(|p| p.get("readme")).and_then(Value::as_str);
    if readme_value != Some(REQUIRED_README) {
        found.push(format!(
            "{name}: package.readme must be \"{REQUIRED_README}\""
        ));
    }
    if let Some(excludes) = pkg.and_then(|p| p.get("exclude")).and_then(Value::as_array) {
        for pattern in excludes.iter().filter_map(Value::as_str) {
            if !pattern.starts_with('!') && pattern_matches_readme(pattern) {
                found.push(format!(
                    "{name}: package.exclude `{pattern}` must not exclude {REQUIRED_README}"
                ));
            }
        }
    }
    if let Some(includes) = pkg.and_then(|p| p.get("include")).and_then(Value::as_array) {
        let mut included = false;
        for pattern in includes.iter().filter_map(Value::as_str) {
            if let Some(negated) = pattern.strip_prefix('!') {
                if pattern_matches_readme(negated) {
                    included = false;
                }
            } else if pattern_matches_readme(pattern) {
                included = true;
            }
        }
        if !included {
            found.push(format!(
                "{name}: package.include must include {REQUIRED_README}"
            ));
        }
    }
    match readme_text.map(str::trim) {
        None | Some("") => found.push(format!("{name}: {REQUIRED_README} is missing or empty")),
        Some(text) => {
            for url in REQUIRED_README_LINKS {
                if !text.contains(url) {
                    found.push(format!("{name}: {REQUIRED_README} must link to `{url}`"));
                }
            }
        }
    }
}

fn pattern_matches_readme(pattern: &str) -> bool {
    let mut normalized = pattern.trim();
    while let Some(stripped) = normalized
        .strip_prefix("./")
        .or_else(|| normalized.strip_prefix('/'))
    {
        normalized = stripped;
    }
    while let Some(stripped) = normalized.strip_prefix("**/") {
        normalized = stripped;
    }
    if normalized == "**" || normalized == "*" {
        return true;
    }
    if normalized.contains('/') {
        return false;
    }
    wildcard_match(normalized.as_bytes(), REQUIRED_README.as_bytes())
}

fn wildcard_match(pattern: &[u8], text: &[u8]) -> bool {
    let (mut pi, mut ti) = (0, 0);
    let (mut star, mut matched) = (None, 0);
    while ti < text.len() {
        if pi < pattern.len() && (pattern[pi] == b'?' || pattern[pi] == text[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pattern.len() && pattern[pi] == b'*' {
            star = Some(pi);
            matched = ti;
            pi += 1;
        } else if let Some(star_pos) = star {
            pi = star_pos + 1;
            matched += 1;
            ti = matched;
        } else {
            return false;
        }
    }
    while pi < pattern.len() && pattern[pi] == b'*' {
        pi += 1;
    }
    pi == pattern.len()
}
