//! 内存数据源的树形模式：查询带 `tree_parent` 时只对根行筛选、搜索与分页，有子行的根行标成懒加载，展开时再按父 key 取直接子行。筛选与搜索只作用于根行，子行按同一排序返回。

use super::order::value_at;
use super::{declared_sorts, sort_rows_multi, MemoryRecords};
use crate::sdui::table::query::TableQuery;
use crate::sdui::table::records::{Record, RecordPage};
use crate::sdui::value::cell_text;
use serde_json::Value;

impl MemoryRecords {
    /// 父字段为空或缺席的行是根行；非树形查询下每一行都算根行。
    pub(super) fn is_tree_root(&self, row: &Value, query: &TableQuery) -> bool {
        match query.tree_parent() {
            Some(parent) => cell_text(value_at(row, parent)).is_empty(),
            None => true,
        }
    }

    /// 树形查询下，有子行的记录标成懒加载，首列据此渲染展开按钮。
    pub(super) fn mark_tree(&self, record: Record, query: &TableQuery) -> Record {
        let Some(parent) = query.tree_parent() else {
            return record;
        };
        if self.has_children(record.key(), parent) {
            record.with_lazy_children()
        } else {
            record
        }
    }

    fn has_children(&self, key: &str, parent: &str) -> bool {
        !key.is_empty()
            && self
                .rows
                .iter()
                .any(|row| cell_text(value_at(row, parent)) == key)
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
        let records: Vec<Record> = rows
            .into_iter()
            .enumerate()
            .map(|(index, row)| {
                let record = Record::keyed(row.clone(), &self.key_field, index);
                self.mark_tree(record, query)
            })
            .collect();
        let total = records.len() as u64;
        RecordPage::new(records).with_total(total)
    }
}
