//! 生产代码里出现过的指标名与错误码候选词；测试、xtask 与 benchmark 只引用这些名字，不产生它们。

use super::{read, Tracked};
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

const PRODUCTION_ROOTS: &[&str] = &["crates/", "capabilities/", "plugins/"];

pub fn is_production(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    path.ends_with(".rs")
        && PRODUCTION_ROOTS.iter().any(|root| path.starts_with(root))
        && !path.contains("/tests/")
        && !path.contains("/benches/")
        && name != "tests.rs"
        && !name.ends_with("_tests.rs")
}

/// 非注释行里以任一前缀开头的完整标识符。
pub fn words(root: &Path, tracked: &Tracked, prefixes: &[&str]) -> Result<BTreeSet<String>> {
    let mut words = BTreeSet::new();
    for path in tracked.files().filter(|path| is_production(path)) {
        words.extend(scan(&read(root, path)?, prefixes));
    }
    Ok(words)
}

pub fn scan(source: &str, prefixes: &[&str]) -> BTreeSet<String> {
    let mut words = BTreeSet::new();
    for line in source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
    {
        let mut previous = ' ';
        for (start, character) in line.char_indices() {
            let boundary = !(previous.is_ascii_alphanumeric() || previous == '_');
            previous = character;
            if boundary
                && prefixes
                    .iter()
                    .any(|prefix| line[start..].starts_with(prefix))
            {
                words.insert(identifier(&line[start..]).to_owned());
            }
        }
    }
    words
}

/// 开头由小写字母、数字与下划线组成的部分。
pub fn identifier(text: &str) -> &str {
    let end = text
        .find(|character: char| {
            !(character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_')
        })
        .unwrap_or(text.len());
    &text[..end]
}
