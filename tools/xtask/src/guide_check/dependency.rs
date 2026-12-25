//! 教程里的 `Cargo.toml` 统一使用与根 `[workspace.package] version` 一致的 crates.io 版本写法，
//! 不得包含 `git`、`rev`、`branch`、`path` 或 `[patch.crates-io]`。

use crate::support;
use toml::{Table, Value};

const ALLOWED_KEYS: &[&str] = &["version", "features", "default-features"];

pub(super) fn check(manifest: &str, readme_manifest: &str) -> Vec<String> {
    let root_text = match std::fs::read_to_string(support::workspace_root().join("Cargo.toml")) {
        Ok(text) => text,
        Err(error) => return vec![format!("reading root Cargo.toml failed: {error}")],
    };
    let root_table: Table = match root_text.parse() {
        Ok(table) => table,
        Err(error) => return vec![format!("root Cargo.toml does not parse: {error}")],
    };
    let Some(expected_version) = root_table
        .get("workspace")
        .and_then(|ws| ws.get("package"))
        .and_then(|pkg| pkg.get("version"))
        .and_then(Value::as_str)
    else {
        return vec!["root Cargo.toml omits [workspace.package] version".to_owned()];
    };
    check_against(manifest, readme_manifest, expected_version)
}

pub(super) fn check_against(
    manifest: &str,
    readme_manifest: &str,
    expected_version: &str,
) -> Vec<String> {
    let parse = |source: &str, what: &str| {
        source
            .parse::<Table>()
            .map_err(|error| format!("{what} does not parse: {error}"))
    };
    let (reference, guide) = match (
        parse(readme_manifest, "the README quick start Cargo.toml"),
        parse(manifest, "the guide Cargo.toml"),
    ) {
        (Ok(reference), Ok(guide)) => (reference, guide),
        (reference, guide) => {
            return [reference.err(), guide.err()]
                .into_iter()
                .flatten()
                .collect();
        }
    };
    let mut failures = Vec::new();
    match reference
        .get("dependencies")
        .and_then(|deps| deps.get("kxed"))
    {
        Some(kxed) => check_kxed(
            kxed,
            expected_version,
            "README [dependencies] ",
            &mut failures,
        ),
        None => {
            failures.push("the README quick start Cargo.toml has no kxed dependency".to_owned())
        }
    }
    let kxed_in = |section: &str| guide.get(section).and_then(|table| table.get("kxed"));
    match kxed_in("dependencies") {
        Some(kxed) => check_kxed(kxed, expected_version, "", &mut failures),
        None => failures.push("the guide Cargo.toml has no kxed under [dependencies]".to_owned()),
    }
    if let Some(kxed) = kxed_in("dev-dependencies") {
        check_kxed(kxed, expected_version, "[dev-dependencies] ", &mut failures);
    }
    if guide
        .get("patch")
        .and_then(|p| p.get("crates-io"))
        .is_some()
    {
        failures.push(
            "the guide Cargo.toml must not carry [patch.crates-io]; crates.io releases build without local patches".to_owned(),
        );
    }
    failures
}

fn check_kxed(kxed: &Value, expected_version: &str, section: &str, failures: &mut Vec<String>) {
    match kxed {
        Value::String(version) => {
            if version != expected_version {
                failures.push(format!(
                    "{section}kxed version `{version}` must equal `{expected_version}`"
                ));
            }
        }
        Value::Table(table) => {
            match table.get("version").and_then(Value::as_str) {
                Some(version) if version == expected_version => {}
                Some(version) => failures.push(format!(
                    "{section}kxed version `{version}` must equal `{expected_version}`"
                )),
                None => failures.push(format!(
                    "{section}kxed must set `version = \"{expected_version}\"`"
                )),
            }
            for key in table
                .keys()
                .filter(|key| !ALLOWED_KEYS.contains(&key.as_str()))
            {
                failures.push(format!(
                    "the {section}kxed dependency must not set `{key}`; use crates.io version form"
                ));
            }
        }
        other => failures.push(format!(
            "{section}kxed = {other} must be `\"{expected_version}\"` or `{{ version = \"{expected_version}\", ... }}`"
        )),
    }
}
