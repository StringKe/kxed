//! 内存数据源：整份数据常驻进程，筛选、搜索、排序、分组与分页都在本地完成。
//! 适合示例、测试与小数据集，大数据集由产品自己的 `RecordSource` 承担。

mod cursor;
mod filter_eval;
mod filter_parse;
mod order;
#[cfg(test)]
mod tests;
mod tree;

use super::group::RecordGroup;
use super::page::{Record, RecordError, RecordPage};
use super::RecordSource;
use crate::sdui::table::query::{
    FilterCondition, FilterMatch, SortDirection, TableCapabilities, TableGroup, TableQuery,
    TableSort,
};
use filter_eval::{conditions_match, flat_filter_matches};
use order::{scalar_text, scalars, sort_rows_by_specs, value_at};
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
        let prepared = self.prepare_filter(query);
        let mut rows: Vec<&Value> = self
            .rows
            .iter()
            .filter(|row| self.matches_prepared(row, &prepared))
            .collect();
        let total = rows.len() as u64;
        let offset = query.offset().min(total) as usize;
        let take = query.per_page() as usize;
        let page_len = rows.len().saturating_sub(offset).min(take);
        let specs = effective_sort_specs(query);
        if !specs.is_empty() {
            // 无分组且无全表汇总时只需前 offset+page_len 条有序，大数据集下走 Top-K 局部排序。
            let top_k = (declared_group(query).is_none() && self.summarize.is_none())
                .then_some(offset.saturating_add(page_len));
            if top_k != Some(0) {
                sort_rows_by_specs(&mut rows, &specs, top_k);
            }
        }
        let parent_keys = (page_len > 0)
            .then(|| self.tree_parent_keys(query))
            .flatten();
        let records: Vec<Record> = rows
            .iter()
            .skip(offset)
            .take(take)
            .enumerate()
            .map(|(index, row)| Record::keyed((*row).clone(), &self.key_field, offset + index))
            .map(|record| Self::mark_tree_with(record, parent_keys.as_ref()))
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
            groups.push(
                RecordGroup::new(label, visible_start - offset, visible_end - visible_start)
                    .with_summaries(self.summaries(&rows[start..start + len])),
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

    /// 预编译一次查询过滤条件，避免在遍历每行时重复小写化搜索词与重复检查能力白名单。
    pub(super) fn prepare_filter<'a>(&self, query: &'a TableQuery) -> PreparedFilter<'a> {
        let declared = query.capabilities();
        let filters = query
            .filters()
            .iter()
            .filter(|(name, _)| declared.is_none_or(|allowed| allowed.allows_filter(name)))
            .map(|(name, expected)| (name.as_str(), expected))
            .collect();
        let column_searches = query
            .column_searches()
            .iter()
            .filter(|(column, _)| {
                declared.is_none_or(|allowed| allowed.allows_column_search(column))
            })
            .map(|(column, needle)| (column.as_str(), needle.to_lowercase()))
            .collect();
        let max_conditions = declared.map_or(usize::MAX, |allowed| allowed.max_filter_conditions());
        let conditions = query
            .conditions()
            .iter()
            .filter(|cond| {
                declared.is_none_or(|allowed| allowed.allows_advanced_filter(&cond.field, cond.op))
            })
            .take(max_conditions)
            .collect();
        let filter_match = match query.filter_match() {
            FilterMatch::Any if declared.is_some_and(|allowed| !allowed.allows_filter_or()) => {
                FilterMatch::All
            }
            other => other,
        };
        let search_lower = (!query.search().is_empty()).then(|| query.search().to_lowercase());
        PreparedFilter {
            query,
            declared,
            filters,
            conditions,
            filter_match,
            column_searches,
            search_lower,
        }
    }

    pub(super) fn matches_prepared(&self, row: &Value, prepared: &PreparedFilter<'_>) -> bool {
        self.is_tree_root(row, prepared.query)
            && prepared
                .filters
                .iter()
                .all(|(name, expected)| flat_filter_matches(row, name, expected))
            && conditions_match(row, &prepared.conditions, prepared.filter_match)
            && prepared
                .column_searches
                .iter()
                .all(|(column, needle)| column_matches_lower(row, column, needle))
            && self.search_matches_lower(row, prepared.search_lower.as_deref(), prepared.declared)
    }

    fn search_matches_lower(
        &self,
        row: &Value,
        needle: Option<&str>,
        declared: Option<&TableCapabilities>,
    ) -> bool {
        let Some(needle) = needle else {
            return true;
        };
        if !self.searchable.is_empty() {
            return self
                .searchable
                .iter()
                .any(|field| column_matches_lower(row, field, needle));
        }
        match declared {
            Some(allowed) => allowed
                .searchable_columns()
                .any(|field| column_matches_lower(row, field, needle)),
            None => scalars(row).any(|text| text.to_lowercase().contains(needle)),
        }
    }
}

pub(super) struct PreparedFilter<'a> {
    query: &'a TableQuery,
    declared: Option<&'a TableCapabilities>,
    filters: Vec<(&'a str, &'a Value)>,
    conditions: Vec<&'a FilterCondition>,
    filter_match: FilterMatch,
    column_searches: Vec<(&'a str, String)>,
    search_lower: Option<String>,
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

/// 合并分组键与多列排序键为单趟排序规格并去重，消除分组场景下的二次全量排序。
pub(super) fn effective_sort_specs(query: &TableQuery) -> Vec<(&str, SortDirection)> {
    let mut specs = Vec::new();
    if let Some(group) = declared_group(query) {
        specs.push((group.column(), group.direction()));
    }
    for sort in declared_sorts(query) {
        if !specs.iter().any(|(col, _)| *col == sort.column()) {
            specs.push((sort.column(), sort.direction()));
        }
    }
    specs
}

fn column_matches_lower(row: &Value, column: &str, needle_lower: &str) -> bool {
    value_at(row, column)
        .is_some_and(|value| scalar_text(value).to_lowercase().contains(needle_lower))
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
