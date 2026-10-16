//! 配置键只经 `KXED__<NS>__<PATH>` 设置，只差一个下划线的变量被加载器静默忽略：compose 里与配置键对应的宿主变量写同一个名字，
//! 生产代码读的单下划线 `KXED_<NAME>` 只有加载器选择器与进程引导变量。

use super::{read, sources, Tracked};
use anyhow::Result;
use std::path::Path;

const DEPLOY: &str = "deploy/";
/// 单下划线变量只用于加载器选择器与进程引导；宿主专属的端口与镜像变量只出现在 compose 与脚本里。
pub const BOOTSTRAP: &[&str] = &[
    "KXED_ENV",
    "KXED_CONFIG_DIR",
    "KXED_LOG_FORMAT",
    "KXED_BUILD_REVISION",
];
/// `testing` feature 的测试支持代码按路径算生产代码，它读的 `KXED_TEST_*` 不是配置键。
const TEST_PREFIX: &str = "KXED_TEST_";
const READERS: &[&str] = &["env::var(", "env::var_os(", "option_env!(", ": &str = "];

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut failures = Vec::new();
    for path in tracked.files() {
        let compose =
            path.starts_with(DEPLOY) && (path.ends_with(".yaml") || path.ends_with(".yml"));
        if compose {
            failures.extend(compose_failures(path, &read(root, path)?));
        } else if sources::is_production(path) {
            failures.extend(reader_failures(path, &read(root, path)?));
        }
    }
    Ok(failures)
}

/// `KXED__APP__KEY: ${KXED_APP_KEY:-}` 这类只差下划线的映射：宿主变量写成键名本身；`${KXED_PUBLIC_IP}` 这类宿主专属值不受限。
pub fn compose_failures(path: &str, source: &str) -> Vec<String> {
    let mut failures = Vec::new();
    for (index, line) in source.lines().enumerate() {
        let entry = line.trim_start().trim_start_matches("- ").trim_start();
        let key = variable(entry);
        if !key.starts_with("KXED__") {
            continue;
        }
        let Some((_, value)) = entry[key.len()..].split_once("${") else {
            continue;
        };
        let host = variable(value);
        if host != key && host == key.replace("__", "_") {
            failures.push(format!("{path}:{}: `{key}` is filled from host variable `{host}`; name the host variable `{key}` too", index + 1));
        }
    }
    failures
}

/// 生产代码以字面量读取或定义的 `KXED_<NAME>`（不含 `KXED__` 配置键变量与 `KXED_TEST_*`）必须在 [`BOOTSTRAP`] 里；
/// 注释行与内联的 `#[cfg(test)] mod .. {` 之后不算生产代码。
pub fn reader_failures(path: &str, source: &str) -> Vec<String> {
    let mut failures = Vec::new();
    let lines: Vec<&str> = source.lines().collect();
    let end = lines
        .windows(2)
        .position(|pair| {
            pair[0].trim() == "#[cfg(test)]"
                && pair[1].trim_start().starts_with("mod ")
                && pair[1].trim_end().ends_with('{')
        })
        .unwrap_or(lines.len());
    for (index, line) in lines[..end].iter().enumerate() {
        if line.trim_start().starts_with("//") {
            continue;
        }
        for reader in READERS {
            for (at, _) in line.match_indices(reader) {
                let Some(literal) = line[at + reader.len()..].trim_start().strip_prefix('"') else {
                    continue;
                };
                let name = variable(literal);
                let whole = literal[name.len()..].starts_with('"');
                if whole
                    && name.starts_with("KXED_")
                    && !name.starts_with("KXED__")
                    && !name.starts_with(TEST_PREFIX)
                    && !BOOTSTRAP.contains(&name)
                {
                    failures.push(format!("{path}:{}: reads `{name}`; set config keys through `KXED__<NS>__<PATH>`, single-underscore names are only {}", index + 1, BOOTSTRAP.join(", ")));
                }
            }
        }
    }
    failures
}

/// 开头的大写变量名（大写字母、数字与下划线）。
fn variable(text: &str) -> &str {
    let end = text
        .find(|character: char| {
            !(character.is_ascii_uppercase() || character.is_ascii_digit() || character == '_')
        })
        .unwrap_or(text.len());
    &text[..end]
}
