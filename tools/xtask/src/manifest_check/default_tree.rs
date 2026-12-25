//! `kxed` 不开任何 feature 时依赖树里没有被 `[patch.crates-io]` 替换的包，也没有可选插件、Livecell UI、数据库与 Redis 依赖：
//! 这些依赖只经显式 feature 进入；同时服务端全特性依赖树禁止引入旧 HTTP 生态包（含间接依赖）。

use crate::readme_consumer::{forbidden_crates_all_features, pulls_crate, pulls_patched_crate};
use anyhow::Result;

/// 改名成 `kxed-*` 的可选层与驱动副本不在补丁表里，仍要挡在缺省依赖树之外。
const FORBIDDEN_DEFAULT_CRATES: [&str; 6] = [
    "kxed-plugins",
    "kxed-livecell",
    "kxed-sea-orm",
    "kxed-sea-orm-migration",
    "kxed-fred",
    "kxed-llrt",
];

/// 服务端在任何 feature 组合下都禁止引入（含间接依赖）的旧 HTTP 生态包。
/// 注：`tower-http` 在服务端已 0 直接依赖，仅作为 `reqwest` HTTP 客户端的内部传递依赖存在。
const FORBIDDEN_SERVER_HTTP_CRATES: [&str; 2] = ["axum", "axum-core"];

pub(crate) fn violations() -> Result<Vec<String>> {
    let mut found = Vec::new();
    if pulls_patched_crate(&[])? || pulls_crate(&[], &FORBIDDEN_DEFAULT_CRATES)? {
        found.push(
            "crates/kxed/Cargo.toml: the kxed default feature set pulls an optional plugin, Livecell UI, database, or Redis crate; keep them behind opt-in features so a minimal app loads only core and runtime".to_owned(),
        );
    }
    let legacy_http = forbidden_crates_all_features("kxed", &FORBIDDEN_SERVER_HTTP_CRATES)?;
    if !legacy_http.is_empty() {
        found.push(format!(
            "crates/kxed/Cargo.toml: `kxed --all-features` pulls forbidden legacy HTTP crate(s) [{}]; keep axum, axum-core and tower-http out of the server dependency tree (including transitive deps)",
            legacy_http.join(", ")
        ));
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_repository_default_tree_needs_no_patch() {
        assert_eq!(super::violations().unwrap(), Vec::<String>::new());
    }
}
