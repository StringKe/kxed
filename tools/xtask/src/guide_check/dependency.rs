//! 教程的 `Cargo.toml` 要能原样照抄：kxed 写成 README 快速开始里同一个 git 依赖，并带同一张 `[patch.crates-io]`；
//! README 那一份由 `readme-consumer` 在仓库外构建验证，这里逐项与它比对。构建时再改写成本地 path 依赖。

use toml::{Table, Value};

/// git 依赖上允许出现的键；`version`、`rev`、`branch`、`path` 会让照抄的工程解析到别处。
const ALLOWED_KEYS: &[&str] = &["git", "features", "default-features"];

pub(super) fn check(manifest: &str, readme_manifest: &str) -> Vec<String> {
    let reference: Table = match readme_manifest.parse() {
        Ok(table) => table,
        Err(error) => {
            return vec![format!(
                "the README quick start Cargo.toml does not parse: {error}"
            )]
        }
    };
    let guide: Table = match manifest.parse() {
        Ok(table) => table,
        Err(error) => return vec![format!("the guide Cargo.toml does not parse: {error}")],
    };
    let mut failures = Vec::new();
    let git = reference
        .get("dependencies")
        .and_then(|dependencies| dependencies.get("kxed"))
        .and_then(|kxed| kxed.get("git"));
    match guide
        .get("dependencies")
        .and_then(|dependencies| dependencies.get("kxed"))
    {
        Some(Value::Table(kxed)) => {
            if kxed.get("git") != git {
                failures.push(format!(
                    "kxed must be a git dependency on {}",
                    git.map_or("the README repository".to_owned(), ToString::to_string)
                ));
            }
            for key in kxed
                .keys()
                .filter(|key| !ALLOWED_KEYS.contains(&key.as_str()))
            {
                failures.push(format!(
                    "the kxed dependency must not set `{key}`; copy the README quick start form"
                ));
            }
        }
        Some(other) => failures.push(format!(
            "kxed = {other} must be the git dependency from the README quick start"
        )),
        None => failures.push("the guide Cargo.toml has no kxed under [dependencies]".to_owned()),
    }
    let patches = |table: &Table| {
        table
            .get("patch")
            .and_then(|patch| patch.get("crates-io"))
            .cloned()
    };
    let expected = patches(&reference);
    match patches(&guide) {
        None => failures.push("the guide Cargo.toml has no [patch.crates-io]; copy the table from the README quick start".to_owned()),
        Some(found) if Some(&found) != expected.as_ref() => {
            failures.push(format!("[patch.crates-io] must equal the README quick start table {}", expected.map_or("(missing)".to_owned(), |table| table.to_string().replace('\n', "; "))));
        }
        Some(_) => {}
    }
    failures
}
