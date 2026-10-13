//! 教程的 `Cargo.toml` 要能原样照抄：kxed 写成 README 快速开始里同一个 git 依赖；启用网络 SQL feature 时
//! 带上 README「依赖补丁」节同一张 `[patch.crates-io]`，其余组合不带。构建时再改写成本地 path 依赖。

use crate::readme_consumer::{patch_fence, NETWORK_SQL_FEATURES};
use crate::support;
use toml::{Table, Value};

/// git 依赖上允许出现的键；`version`、`rev`、`branch`、`path` 会让照抄的工程解析到别处。
const ALLOWED_KEYS: &[&str] = &["git", "features", "default-features"];

pub(super) fn check(manifest: &str, readme_manifest: &str) -> Vec<String> {
    let fence = std::fs::read_to_string(support::workspace_root().join("README.md"))
        .map_err(anyhow::Error::from)
        .and_then(|readme| patch_fence(&readme));
    match fence {
        Ok(fence) => check_against(manifest, readme_manifest, &fence),
        Err(error) => vec![format!("the README patch table is unavailable: {error:#}")],
    }
}

pub(super) fn check_against(
    manifest: &str,
    readme_manifest: &str,
    patch_fence: &str,
) -> Vec<String> {
    let parse = |source: &str, what: &str| {
        source
            .parse::<Table>()
            .map_err(|error| format!("{what} does not parse: {error}"))
    };
    let (reference, fence, guide) = match (
        parse(readme_manifest, "the README quick start Cargo.toml"),
        parse(patch_fence, "the README patch table"),
        parse(manifest, "the guide Cargo.toml"),
    ) {
        (Ok(reference), Ok(fence), Ok(guide)) => (reference, fence, guide),
        (reference, fence, guide) => {
            return [reference.err(), fence.err(), guide.err()]
                .into_iter()
                .flatten()
                .collect()
        }
    };
    let mut failures = Vec::new();
    let git = reference
        .get("dependencies")
        .and_then(|dependencies| dependencies.get("kxed"))
        .and_then(|kxed| kxed.get("git"));
    let mut network_sql = Vec::new();
    let kxed_in = |section: &str| guide.get(section).and_then(|table| table.get("kxed"));
    match kxed_in("dependencies") {
        Some(kxed) => check_kxed(kxed, git, "", &mut failures, &mut network_sql),
        None => failures.push("the guide Cargo.toml has no kxed under [dependencies]".to_owned()),
    }
    if let Some(kxed) = kxed_in("dev-dependencies") {
        check_kxed(
            kxed,
            git,
            "[dev-dependencies] ",
            &mut failures,
            &mut network_sql,
        );
    }
    let patches = |table: &Table| {
        table
            .get("patch")
            .and_then(|patch| patch.get("crates-io"))
            .cloned()
    };
    let expected = patches(&fence);
    match (patches(&guide), network_sql.is_empty()) {
        (None, false) => failures.push(format!(
            "the guide enables {} and needs [patch.crates-io]; copy the README 依赖补丁 table",
            network_sql.join(", ")
        )),
        (Some(found), false) if Some(&found) != expected.as_ref() => {
            failures.push(format!(
                "[patch.crates-io] must equal the README 依赖补丁 table {}",
                expected.map_or("(missing)".to_owned(), |table| table
                    .to_string()
                    .replace('\n', "; "))
            ));
        }
        (Some(_), true) => failures.push(
            "the guide enables no network SQL feature and must not carry [patch.crates-io]"
                .to_owned(),
        ),
        _ => {}
    }
    failures
}

/// `[dev-dependencies]` 里的 kxed 只为测试多开 features，来源与允许的键同 `[dependencies]`。
fn check_kxed(
    kxed: &Value,
    git: Option<&Value>,
    section: &str,
    failures: &mut Vec<String>,
    network_sql: &mut Vec<String>,
) {
    let Value::Table(kxed) = kxed else {
        failures.push(format!(
            "{section}kxed = {kxed} must be the git dependency from the README quick start"
        ));
        return;
    };
    if kxed.get("git") != git {
        failures.push(format!(
            "{section}kxed must be a git dependency on {}",
            git.map_or("the README repository".to_owned(), ToString::to_string)
        ));
    }
    for key in kxed
        .keys()
        .filter(|key| !ALLOWED_KEYS.contains(&key.as_str()))
    {
        failures.push(format!(
            "the {section}kxed dependency must not set `{key}`; copy the README quick start form"
        ));
    }
    let features = kxed
        .get("features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    network_sql.extend(
        features
            .filter(|feature| NETWORK_SQL_FEATURES.contains(feature))
            .map(str::to_owned),
    );
}
