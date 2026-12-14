use super::{
    declared_group, declared_sorts,
    order::{order, scalar_text, sort_rows_by_specs, value_at},
    MemoryRecords,
};
use crate::sdui::table::records::CursorToken;
use crate::sdui::table::{Record, RecordError, RecordPage, SortDirection, TableQuery};
use serde_json::{json, Value};
use std::{cmp::Ordering, collections::BTreeSet};

const KEYS: &str = "sdui-record-error-cursor-keys";

/// 记录 key 缺失或重复是数据源的配置问题：界面只给联系管理员的说明，原因写进日志给开发者排查。
fn invalid_keys(key_field: &str, reason: &'static str) -> RecordError {
    tracing::warn!(target: "kxed::livecell", key_field, reason, "MemoryRecords cursor pagination needs a unique string, number or bool key on every row");
    RecordError::builtin_permanent(KEYS)
}

impl MemoryRecords {
    pub(super) fn select_cursor(&self, query: &TableQuery) -> Result<RecordPage, RecordError> {
        let columns = columns(query, &self.key_field);
        let key_dir = columns
            .iter()
            .find(|(name, _)| *name == self.key_field)
            .map_or(SortDirection::Ascending, |(_, dir)| *dir);
        let context = json!([
            self.key_field,
            query.search(),
            query.column_searches(),
            query.filters(),
            query.tree_parent(),
            query.tab(),
            query.conditions(),
            query.filter_match(),
            columns
                .iter()
                .map(|(name, direction)| (*name, direction.as_str()))
                .collect::<Vec<_>>(),
            query.per_page()
        ]);
        let boundary = query
            .cursor()
            .map(|token| decode(token, &context, columns.len()))
            .transpose()?;
        let prepared = self.prepare_filter(query);
        let mut rows: Vec<_> = self
            .rows
            .iter()
            .filter(|row| self.matches_prepared(row, &prepared))
            .collect();
        let mut keys = BTreeSet::new();
        for row in &rows {
            let key = row
                .get(&self.key_field)
                .filter(|key| matches!(key, Value::String(_) | Value::Number(_) | Value::Bool(_)))
                .ok_or_else(|| invalid_keys(&self.key_field, "missing_key"))?;
            if !keys.insert(scalar_text(key)) {
                return Err(invalid_keys(&self.key_field, "duplicate_key"));
            }
        }
        sort_rows_by_specs(&mut rows, &columns, None);
        let limit = query.per_page() as usize;
        let (start, end) = match &boundary {
            Some((true, values)) => {
                let end = rows.partition_point(|row| {
                    compare_position(row, values, &columns, &self.key_field, key_dir).is_lt()
                });
                (end.saturating_sub(limit), end)
            }
            Some((false, values)) => {
                let start = rows.partition_point(|row| {
                    !compare_position(row, values, &columns, &self.key_field, key_dir).is_gt()
                });
                (start, start.saturating_add(limit).min(rows.len()))
            }
            None => (0, limit.min(rows.len())),
        };
        let slice = &rows[start..end];
        let previous = if start > 0 {
            let position = slice
                .first()
                .map(|row| position(row, &columns, &self.key_field))
                .or_else(|| boundary.as_ref().map(|(_, values)| values.clone()));
            position
                .map(|position| encode(true, position, &context))
                .transpose()?
        } else {
            None
        };
        let next = if end < rows.len() {
            let position = slice
                .last()
                .map(|row| position(row, &columns, &self.key_field))
                .or_else(|| boundary.as_ref().map(|(_, values)| values.clone()));
            position
                .map(|position| encode(false, position, &context))
                .transpose()?
        } else {
            None
        };
        let parent_keys = (!slice.is_empty())
            .then(|| self.tree_parent_keys(query))
            .flatten();
        Ok(RecordPage::new(
            slice
                .iter()
                .enumerate()
                .map(|(index, row)| Record::keyed((*row).clone(), &self.key_field, start + index))
                .map(|record| Self::mark_tree_with(record, parent_keys.as_ref())),
        )
        .with_cursors(previous, next)
        .with_groups(self.groups(query, &rows, start, slice.len()))
        .with_summaries(self.summaries(&rows)))
    }
}

fn columns<'a>(query: &'a TableQuery, key: &'a str) -> Vec<(&'a str, SortDirection)> {
    let mut columns: Vec<(&'a str, SortDirection)> = Vec::new();
    if let Some(group) = declared_group(query) {
        columns.push((group.column(), group.direction()));
    }
    for sort in declared_sorts(query) {
        if !columns.iter().any(|(name, _)| *name == sort.column()) {
            columns.push((sort.column(), sort.direction()));
        }
    }
    // 主键 tie-breaker 去重且方向跟随最后排序/分组键，与 SQL 端索引同向扫描保持一致。
    if !columns.iter().any(|(name, _)| *name == key) {
        let tie_dir = columns
            .last()
            .map_or(SortDirection::Ascending, |(_, dir)| *dir);
        columns.push((key, tie_dir));
    }
    columns
}

fn compare_position(
    row: &Value,
    position: &[Value],
    columns: &[(&str, SortDirection)],
    key: &str,
    key_dir: SortDirection,
) -> Ordering {
    for (&(column, direction), boundary) in columns.iter().zip(position) {
        let result = order(Some(value(row, column)), Some(boundary), direction);
        if !result.is_eq() {
            return result;
        }
    }
    let ord = scalar_text(value(row, key)).as_str().cmp(
        position
            .last()
            .and_then(Value::as_str)
            .expect("validated cursor key"),
    );
    match key_dir {
        SortDirection::Ascending => ord,
        SortDirection::Descending => ord.reverse(),
    }
}

fn value<'a>(row: &'a Value, column: &str) -> &'a Value {
    value_at(row, column).unwrap_or(&Value::Null)
}

fn position(row: &Value, columns: &[(&str, SortDirection)], key: &str) -> Vec<Value> {
    let mut values: Vec<_> = columns
        .iter()
        .map(|(column, _)| value(row, column).clone())
        .collect();
    values.push(Value::String(scalar_text(value(row, key))));
    values
}

fn encode(before: bool, position: Vec<Value>, context: &Value) -> Result<String, RecordError> {
    CursorToken::encode(before, position, context)
        .map_err(|_| RecordError::builtin_permanent("sdui-record-error-cursor-size"))
}

fn decode(token: &str, context: &Value, columns: usize) -> Result<(bool, Vec<Value>), RecordError> {
    let invalid = || RecordError::builtin_permanent("sdui-record-error-cursor-invalid");
    let CursorToken { before, position } =
        CursorToken::decode(token, context).map_err(|_| invalid())?;
    if position.len() != columns + 1 || position.last().and_then(Value::as_str).is_none() {
        return Err(invalid());
    }
    Ok((before, position))
}
