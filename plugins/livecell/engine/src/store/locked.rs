//! 按禁用或只读渲染的字段路径：浏览器发来的写入落在锁定路径上或其下时不落地，整值写到锁定路径的祖先时同样不落地，
//! 因为整值会连锁定的子路径一起覆盖。两边都是 `item_path` 的身份形态；两种查找只在有序集合里按前缀取，不拼字符串。

use std::collections::BTreeSet;
use std::ops::Bound;

/// `whole_value` 是整值写入（`field:` 与 `$field.select` 这类），集合操作只改条目，不算覆盖祖先。
pub(super) fn drops(locked: &BTreeSet<String>, path: &str, whole_value: bool) -> bool {
    covered(locked, path) || (whole_value && overwrites(locked, path))
}

/// `path` 本身或它按 `.` 切开的某一级前缀被锁定。
fn covered(locked: &BTreeSet<String>, path: &str) -> bool {
    path.match_indices('.')
        .map(|(end, _)| &path[..end])
        .chain([path])
        .any(|prefix| locked.contains(prefix))
}

/// 某条锁定路径以 `path.` 开头。以 `path` 开头的键在有序集合里连续排在 `path` 之后，遇到第一个不以它开头的键即可停。
fn overwrites(locked: &BTreeSet<String>, path: &str) -> bool {
    locked
        .range::<str, _>((Bound::Excluded(path), Bound::Unbounded))
        .take_while(|locked| locked.starts_with(path))
        .any(|locked| locked.as_bytes().get(path.len()) == Some(&b'.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(paths: &[&str]) -> BTreeSet<String> {
        paths.iter().map(|path| path.to_string()).collect()
    }

    #[test]
    fn a_lock_covers_its_path_and_descendants_but_not_a_sibling_sharing_the_prefix() {
        let locked = set(&["lines"]);
        assert!(drops(&locked, "lines", false));
        assert!(drops(&locked, "lines.0.qty", false));
        assert!(!drops(&locked, "linesNote", true));
        assert!(!drops(&locked, "lines-extra.0", true));
    }

    #[test]
    fn whole_value_writes_to_an_ancestor_are_dropped_and_collection_operations_are_not() {
        let locked = set(&["lines.0.parts", "lines-extra"]);
        assert!(drops(&locked, "lines.0", true));
        assert!(drops(&locked, "lines", true));
        assert!(!drops(&locked, "lines", false));
        assert!(!drops(&locked, "lines.1", true));
        assert!(!drops(&locked, "lines.0.partsNote", true));
        assert!(drops(&locked, "lines.0.parts.2.name", false));
    }
}
