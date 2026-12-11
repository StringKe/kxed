//! 内存数据源的树形模式：查询带 `tree_parent` 时只对根行筛选、搜索与分页，有子行的根行标成懒加载，展开时再按父 key 取直接子行。筛选与搜索只作用于根行，子行按同一排序返回。

use super::order::value_at;
use super::{declared_sorts, sort_rows_multi, MemoryRecords};
use crate::sdui::table::query::TableQuery;
use crate::sdui::table::records::{Record, RecordPage};
use crate::sdui::value::cell_text;
use serde_json::Value;
use std::collections::HashSet;

impl MemoryRecords {
    /// 父字段为空或缺席的行是根行；非树形查询下每一行都算根行。
    pub(super) fn is_tree_root(&self, row: &Value, query: &TableQuery) -> bool {
        match query.tree_parent() {
            Some(parent) => cell_text(value_at(row, parent)).is_empty(),
            None => true,
        }
    }

    /// 树形查询下，单趟扫描构建所有非空父 key 集合，供本页记录 O(1) 判定是否有子行。
    pub(super) fn tree_parent_keys(&self, query: &TableQuery) -> Option<HashSet<String>> {
        let parent = query.tree_parent()?;
        let mut keys = HashSet::new();
        for row in &self.rows {
            let p = cell_text(value_at(row, parent));
            if !p.is_empty() {
                keys.insert(p);
            }
        }
        Some(keys)
    }

    /// 树形查询下，结合预构建父 key 集合标记懒加载子行。
    pub(super) fn mark_tree_with(record: Record, parent_keys: Option<&HashSet<String>>) -> Record {
        match parent_keys {
            Some(keys) if !record.key().is_empty() && keys.contains(record.key()) => {
                record.with_lazy_children()
            }
            _ => record,
        }
    }

    pub(super) fn select_children(&self, query: &TableQuery, key: &str) -> RecordPage {
        let Some(parent) = query.tree_parent() else {
            return RecordPage::new([]);
        };
        let mut rows: Vec<&Value> = self
            .rows
            .iter()
            .filter(|row| cell_text(value_at(row, parent)) == key)
            .collect();
        let sorts = declared_sorts(query);
        if !sorts.is_empty() {
            sort_rows_multi(&mut rows, &sorts);
        }
        let parent_keys = (!rows.is_empty())
            .then(|| self.tree_parent_keys(query))
            .flatten();
        let records: Vec<Record> = rows
            .into_iter()
            .enumerate()
            .map(|(index, row)| {
                let record = Record::keyed(row.clone(), &self.key_field, index);
                Self::mark_tree_with(record, parent_keys.as_ref())
            })
            .collect();
        let total = records.len() as u64;
        RecordPage::new(records).with_total(total)
    }
}
