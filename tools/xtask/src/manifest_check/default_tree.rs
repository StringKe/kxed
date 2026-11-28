//! `kxed` 不开任何 feature 时依赖树里没有被 `[patch.crates-io]` 替换的包，也没有 sea-orm 副本：
//! 数据库、对象存储这类依赖只经显式 feature 进入。

use crate::readme_consumer::{pulls_crate, pulls_patched_crate};
use anyhow::Result;

/// 改名成 `kxed-*` 的 sea-orm 副本不在补丁表里，仍要挡在缺省依赖树之外。
const DATABASE_COPIES: [&str; 2] = ["kxed-sea-orm", "kxed-sea-orm-migration"];

pub(crate) fn violations() -> Result<Vec<String>> {
    if pulls_patched_crate(&[])? || pulls_crate(&[], &DATABASE_COPIES)? {
        return Ok(vec![
            "crates/kxed/Cargo.toml: the kxed default feature set pulls a database or object storage crate; keep them behind opt-in features so a minimal app loads no database dependency".to_owned(),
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
