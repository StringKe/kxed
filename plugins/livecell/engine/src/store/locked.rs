//! 按禁用或只读渲染的字段路径：浏览器发来的写入落在锁定路径上或其下时不落地，整值写到锁定路径的祖先时同样不落地，
//! 因为整值会连锁定的子路径一起覆盖。两边都是 `item_path` 的身份形态；两种查找只在有序集合里按前缀取，不拼字符串。

use super::budget::index;
use super::identity::{self, RawId};
use super::merge::CollectionBase;
use super::merged_ids::MergedWalk;
use serde_json::Value;
use std::collections::BTreeSet;
use std::ops::Bound;

/// 浏览器写入按位置与身份两种形态比对锁定，身份按此刻的合并视图沿 `path` 逐层算。返回 None 表示整条丢弃；
/// 否则给出写入前要把补给条目的 id 写成 store 覆写的数组（按位置的路径）：其下有锁定、条目缺 `id` 时，
/// 现算的身份会随增删与改写别的条目移动，固定之后同一条消息里后续的按位置写入仍对得上原条目。
pub(super) fn check(
    paths: &BTreeSet<String>,
    store: &Value,
    path: &str,
    base: &CollectionBase<'_>,
    whole_value: bool,
    collection: bool,
) -> Option<Vec<String>> {
    if drops(paths, path, whole_value) {
        return None;
    }
    let segments: Vec<&str> = path.split('.').collect();
    let mut walk = MergedWalk::new(base.state(), store);
    let mut prefix = String::with_capacity(path.len());
    let mut named = String::with_capacity(path.len());
    let mut unpinned = Vec::new();
    for (position, &segment) in segments.iter().enumerate() {
        let offset = index(segment).filter(|_| position > 0);
        let ids = walk.visit(offset.is_some(), Some(segment));
        let text = offset.and_then(|offset| {
            let ids = ids.or_else(|| declared(base, &prefix))?;
            if lacking(&ids) && overwrites(paths, &named) {
                unpinned.push(prefix.clone());
            }
            identity::lock_segment(&ids, offset)
        });
        // 改条目的 `id` 会改掉它的身份，锁定登记随之对不上。
        let item_id = segment == "id" && position > 1 && index(segments[position - 1]).is_some();
        if item_id && drops(paths, &named, true) {
            return None;
        }
        if position > 0 {
            prefix.push('.');
            named.push('.');
        }
        prefix.push_str(segment);
        named.push_str(text.as_deref().unwrap_or(segment));
    }
    if collection {
        let ids = walk.visit(true, None).or_else(|| declared(base, path));
        if ids.is_some_and(|ids| lacking(&ids)) && overwrites(paths, &named) {
            unpinned.push(path.to_string());
        }
    }
    (!drops(paths, &named, whole_value)).then_some(unpinned)
}

fn declared<'b>(base: &'b CollectionBase<'_>, path: &str) -> Option<Vec<RawId<'b>>> {
    Some(base.declared(path)?.iter().map(identity::raw_id).collect())
}

fn lacking(ids: &[RawId<'_>]) -> bool {
    ids.iter().any(|id| matches!(id, Some(None)))
}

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
