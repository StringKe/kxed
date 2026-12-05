//! 内存数据源：整份数据常驻进程，筛选、搜索、排序、分组与分页都在本地完成。
//! 适合示例、测试与小数据集，大数据集由产品自己的 `RecordSource` 承担。

mod cursor;
mod order;
mod tree;

use super::group::RecordGroup;
use super::page::{Record, RecordError, RecordPage};
use super::RecordSource;
use crate::sdui::table::query::{
    SortDirection, TableCapabilities, TableGroup, TableQuery, TableSort,
};
use order::{filter_matches, order, scalar_text, scalars, value_at};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

/// 汇总计算：给定一批记录，返回列名到汇总值的映射。整表汇总与每组汇总走同一个闭包。
type Summarize = Arc<dyn Fn(&[&Value]) -> BTreeMap<String, Value> + Send + Sync>;

pub struct MemoryRecords {
    rows: Vec<Value>,
    key_field: String,
    searchable: Vec<String>,
    summarize: Option<Summarize>,
}

impl MemoryRecords {
    pub fn new(rows: impl IntoIterator<Item = Value>) -> Self {
        Self {
            rows: rows.into_iter().collect(),
            key_field: "id".to_string(),
            searchable: Vec::new(),
            summarize: None,
        }
    }

    /// 行身份取自哪个字段，默认 `id`。
    pub fn key_field(mut self, field: impl Into<String>) -> Self {
        self.key_field = field.into();
        self
    }

    /// 全局搜索命中哪些路径。不指定时，带能力声明的查询只比对声明了单列搜索的键，服务端直接构造、不带声明的查询比对记录里全部顶层标量。
    pub fn searchable(mut self, fields: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.searchable = fields.into_iter().map(Into::into).collect();
        self
    }

    /// 汇总怎么算。整表汇总收到全部命中记录，每组汇总收到该组的全部记录，两者都不受分页限制，翻页不会改变汇总值。
    pub fn summarize(
        mut self,
        summarize: impl Fn(&[&Value]) -> BTreeMap<String, Value> + Send + Sync + 'static,
    ) -> Self {
        self.summarize = Some(Arc::new(summarize));
        self
    }

    fn select(&self, query: &TableQuery) -> RecordPage {
        let rows = self.ordered(query);
        let total = rows.len() as u64;
        let offset = query.offset().min(total) as usize;
        let take = query.per_page() as usize;
        let records: Vec<Record> = rows
            .iter()
            .skip(offset)
            .take(take)
            .enumerate()
            .map(|(index, row)| Record::keyed((*row).clone(), &self.key_field, offset + index))
            .map(|record| self.mark_tree(record, query))
            .collect();
        let has_more = (offset + records.len()) < total as usize;
        let groups = self.groups(query, &rows, offset, records.len());
        let page = RecordPage::new(records)
            .with_more(has_more)
            .with_summaries(self.summaries(&rows))
            .with_groups(groups);
        if query.is_simple_pagination() {
            page
        } else {
            page.with_total(total)
        }
    }

    /// 先按排序列排，再按分组列稳定重排。排序是稳定的，两趟之后组之间归分组维度，组内顺序仍归排序维度。
    fn ordered(&self, query: &TableQuery) -> Vec<&Value> {
        let mut rows: Vec<&Value> = self
            .rows
            .iter()
            .filter(|row| self.matches(row, query))
            .collect();
        let sorts = declared_sorts(query);
        if !sorts.is_empty() {
            sort_rows_multi(&mut rows, &sorts);
        }
        if let Some(group) = declared_group(query) {
            sort_rows(&mut rows, group.column(), group.direction());
        }
        rows
    }

    /// 本页落在哪些组里。组汇总覆盖整组而不是可见的那一段，翻页因此不会改变组汇总。
    fn groups(
        &self,
        query: &TableQuery,
        rows: &[&Value],
        offset: usize,
        length: usize,
    ) -> Vec<RecordGroup> {
        let Some(group) = declared_group(query) else {
            return Vec::new();
        };
        let end = offset.saturating_add(length);
        let mut groups = Vec::new();
        for (label, start, len) in runs(rows, group.column()) {
            let visible_start = start.max(offset);
            let visible_end = (start + len).min(end);
            if visible_start >= visible_end {
                continue;
            }
            let members: Vec<&Value> = rows[start..start + len].to_vec();
            groups.push(
                RecordGroup::new(label, visible_start - offset, visible_end - visible_start)
                    .with_summaries(self.summaries(&members)),
            );
        }
        groups
    }

    fn summaries(&self, rows: &[&Value]) -> BTreeMap<String, Value> {
        match &self.summarize {
            Some(summarize) => summarize(rows),
            None => BTreeMap::new(),
        }
    }

    /// 未声明的筛选与单列搜索直接跳过，隐藏字段因此不能被逐字符筛选出取值。
    fn matches(&self, row: &Value, query: &TableQuery) -> bool {
        let declared = query.capabilities();
        self.is_tree_root(row, query)
            && query
                .filters()
                .iter()
                .filter(|(name, _)| declared.is_none_or(|allowed| allowed.allows_filter(name)))
                .all(|(name, expected)| filter_matches(value_at(row, name), expected))
            && query
                .column_searches()
                .iter()
                .filter(|(column, _)| {
                    declared.is_none_or(|allowed| allowed.allows_column_search(column))
                })
                .all(|(column, needle)| column_matches(row, column, needle))
            && self.search_matches(row, query.search(), declared)
    }

    fn search_matches(
        &self,
        row: &Value,
        search: &str,
        declared: Option<&TableCapabilities>,
    ) -> bool {
        if search.is_empty() {
            return true;
        }
        let needle = search.to_lowercase();
        if !self.searchable.is_empty() {
            return self
                .searchable
                .iter()
                .any(|field| column_matches(row, field, &needle));
        }
        match declared {
            Some(allowed) => allowed
                .searchable_columns()
                .any(|field| column_matches(row, field, &needle)),
            None => scalars(row).any(|text| text.to_lowercase().contains(&needle)),
        }
    }
}

/// 排序与分组同样只认声明过的列：按隐藏列排序会从行序泄露它的取值。
pub(super) fn declared_sorts(query: &TableQuery) -> Vec<&TableSort> {
    query
        .sorts()
        .iter()
        .filter(|sort| {
            query
                .capabilities()
                .is_none_or(|allowed| allowed.allows_sort(sort.column()))
        })
        .collect()
}

pub(super) fn declared_group(query: &TableQuery) -> Option<&TableGroup> {
    query.group().filter(|group| {
        query
            .capabilities()
            .is_none_or(|allowed| allowed.allows_group(group.column()))
    })
}

impl RecordSource for MemoryRecords {
    async fn load(&self, query: &TableQuery) -> Result<RecordPage, RecordError> {
        if query.uses_cursor() {
            self.select_cursor(query)
        } else {
            Ok(self.select(query))
        }
    }

    async fn children(&self, query: &TableQuery, parent: &str) -> Result<RecordPage, RecordError> {
        Ok(self.select_children(query, parent))
    }
}

fn sort_rows(rows: &mut [&Value], column: &str, direction: SortDirection) {
    rows.sort_by(|left, right| order(value_at(left, column), value_at(right, column), direction));
}

fn sort_rows_multi(rows: &mut [&Value], sorts: &[&TableSort]) {
    rows.sort_by(|left, right| {
        for sort in sorts {
            let ord = order(
                value_at(left, sort.column()),
                value_at(right, sort.column()),
                sort.direction(),
            );
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        }
        std::cmp::Ordering::Equal
    });
}

fn column_matches(row: &Value, column: &str, needle: &str) -> bool {
    let needle = needle.to_lowercase();
    value_at(row, column).is_some_and(|value| scalar_text(value).to_lowercase().contains(&needle))
}

/// 已按分组列排好序的记录里，连续同值的一段就是一组。
fn runs(rows: &[&Value], column: &str) -> Vec<(String, usize, usize)> {
    let mut runs: Vec<(String, usize, usize)> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let label = value_at(row, column).map_or_else(String::new, scalar_text);
        match runs.last_mut() {
            Some(run) if run.0 == label => run.2 += 1,
            _ => runs.push((label, index, 1)),
        }
    }
    runs
}
