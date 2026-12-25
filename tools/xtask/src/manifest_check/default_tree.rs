//! `kxed` 不开任何 feature 时依赖树里没有被 `[patch.crates-io]` 替换的包，也没有可选插件、Livecell UI、数据库与 Redis 依赖：
//! 这些依赖只经显式 feature 进入。

use crate::readme_consumer::{pulls_crate, pulls_patched_crate};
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

pub(crate) fn violations() -> Result<Vec<String>> {
    if pulls_patched_crate(&[])? || pulls_crate(&[], &FORBIDDEN_DEFAULT_CRATES)? {
        return Ok(vec![
            "crates/kxed/Cargo.toml: the kxed default feature set pulls an optional plugin, Livecell UI, database, or Redis crate; keep them behind opt-in features so a minimal app loads only core and runtime".to_owned(),
        ]);
    }
    Ok(Vec::new())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_repository_default_tree_needs_no_patch() {
        assert_eq!(super::violations().unwrap(), Vec::<String>::new());
    }
}
