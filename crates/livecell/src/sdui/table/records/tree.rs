//! 树形记录的遍历与构造。表格只认已经取回的节点：懒加载的子行没取回之前不参与选中、授权与渲染。

use super::page::Record;
use crate::sdui::value::cell_text;
use serde_json::Value;
use std::collections::BTreeMap;

/// 把按 `parent_field` 指向父记录的扁平行建成一棵完整展开的树，适合一次取回全部节点的数据源。
/// 父字段为空、缺席或指向集合外的行是根行；身份按 `key_field` 取，重复身份与成环的行被丢弃。
pub fn tree_records(
    rows: impl IntoIterator<Item = Value>,
    key_field: &str,
    parent_field: &str,
) -> Vec<Record> {
    let rows: Vec<Value> = rows.into_iter().collect();
    let keys: Vec<String> = rows
        .iter()
        .map(|row| cell_text(row.get(key_field)))
        .collect();
    let mut children: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut roots = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let parent = cell_text(row.get(parent_field));
        if parent.is_empty() || !keys.contains(&parent) || parent == keys[index] {
            roots.push(index);
        } else {
            children.entry(parent).or_default().push(index);
        }
    }
    let mut used = vec![false; rows.len()];
    roots
        .into_iter()
        .filter_map(|index| build(index, &rows, &keys, &children, &mut used))
        .collect()
}

fn build(
    index: usize,
    rows: &[Value],
    keys: &[String],
    children: &BTreeMap<String, Vec<usize>>,
    used: &mut [bool],
) -> Option<Record> {
    if keys[index].is_empty() || used[index] {
        return None;
    }
    used[index] = true;
    let nested: Vec<Record> = children
        .get(&keys[index])
        .into_iter()
        .flatten()
        .filter_map(|child| build(*child, rows, keys, children, used))
        .collect();
    Some(Record::new(keys[index].clone(), rows[index].clone()).with_children(nested))
}

/// 深度优先访问全部已取回的节点，`depth` 从 0 起。
pub(crate) fn walk<'a>(
    records: &'a [Record],
    depth: usize,
    visit: &mut impl FnMut(&'a Record, usize),
) {
    for record in records {
        visit(record, depth);
        if let Some(children) = record.children() {
            walk(children, depth + 1, visit);
        }
    }
}

pub(crate) fn find<'a>(records: &'a [Record], key: &str) -> Option<&'a Record> {
    let mut found = None;
    walk(records, 0, &mut |record, _| {
        if found.is_none() && record.key() == key {
            found = Some(record);
        }
    });
    found
}

pub(crate) fn find_mut<'a>(records: &'a mut [Record], key: &str) -> Option<&'a mut Record> {
    for record in records.iter_mut() {
        if record.key() == key {
            return Some(record);
        }
        if let Some(found) = record
            .children_mut()
            .and_then(|children| find_mut(children, key))
        {
            return Some(found);
        }
    }
    None
}

/// 从根到目标节点（含）的一串 key，找不到时为空。
pub(crate) fn lineage(records: &[Record], key: &str) -> Vec<String> {
    for record in records {
        if record.key() == key {
            return vec![key.to_string()];
        }
        if let Some(children) = record.children() {
            let mut path = lineage(children, key);
            if !path.is_empty() {
                path.insert(0, record.key().to_string());
                return path;
            }
        }
    }
    Vec::new()
}

/// 一个节点全部已取回的后代 key。
pub(crate) fn descendants(record: &Record) -> Vec<String> {
    let mut keys = Vec::new();
    if let Some(children) = record.children() {
        walk(children, 0, &mut |child, _| {
            keys.push(child.key().to_string())
        });
    }
    keys
}
