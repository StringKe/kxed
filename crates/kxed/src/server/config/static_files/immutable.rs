//! `static_files.spa.immutable` / `spas[].immutable`：哪些产物文件可以发一年期不可变缓存头。

use super::{error, ConfigError};
use glob::{MatchOptions, Pattern};
use std::path::Path;

/// `immutable` 的匹配规则：`*`、`?` 不跨 `/`，只有 `**` 跨目录；大小写敏感，与 URL 路径一致。
pub(crate) const IMMUTABLE_MATCH: MatchOptions = MatchOptions {
    case_sensitive: true,
    require_literal_separator: true,
    require_literal_leading_dot: false,
};

pub(super) fn default_spa_immutable() -> Vec<String> {
    vec!["assets/**".to_owned()]
}

/// 入口文件必须每次重验证，否则新版本发布后客户端一年内拿不到新入口，所以任何命中 `index` 的规则启动即失败。
pub(super) fn spa_immutable(
    field: &str,
    values: &[String],
    index: &Path,
) -> Result<Vec<Pattern>, ConfigError> {
    let index = index.to_string_lossy().replace('\\', "/");
    let mut out: Vec<Pattern> = Vec::with_capacity(values.len());
    for (position, raw) in values.iter().enumerate() {
        let value = raw.trim();
        let well_formed = !value.is_empty()
            && !value.starts_with('/')
            && !value.contains('\\')
            && !value
                .split('/')
                .any(|segment| segment.is_empty() || segment == "." || segment == "..");
        let pattern = well_formed
            .then(|| Pattern::new(value).ok())
            .flatten()
            .ok_or_else(|| {
                error(format!(
                    "{field}[{position}] must be a relative glob such as assets/** (no leading /, no . or .. segments)"
                ))
            })?;
        if pattern.matches_with(&index, IMMUTABLE_MATCH) {
            return Err(error(format!(
                "{field}[{position}] matches the index file, which must stay revalidated"
            )));
        }
        if !out
            .iter()
            .any(|existing| existing.as_str() == pattern.as_str())
        {
            out.push(pattern);
        }
    }
    Ok(out)
}
