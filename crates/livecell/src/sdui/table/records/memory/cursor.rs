use super::{
    declared_group, declared_sort,
    order::{order, scalar_text, value_at},
    MemoryRecords,
};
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
        let context = json!([
            self.key_field,
            query.search(),
            query.column_searches(),
            query.filters(),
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
        let mut rows: Vec<_> = self
            .rows
            .iter()
            .filter(|row| self.matches(row, query))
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
        rows.sort_by(|left, right| compare_rows(left, right, &columns, &self.key_field));
        let limit = query.per_page() as usize;
        let (start, end) = match &boundary {
            Some((true, values)) => {
                let end = rows.partition_point(|row| {
                    compare_position(row, values, &columns, &self.key_field).is_lt()
                });
                (end.saturating_sub(limit), end)
            }
            Some((false, values)) => {
                let start = rows.partition_point(|row| {
                    !compare_position(row, values, &columns, &self.key_field).is_gt()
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
        Ok(RecordPage::new(
            slice
                .iter()
                .enumerate()
                .map(|(index, row)| Record::keyed((*row).clone(), &self.key_field, start + index))
                .map(|record| self.mark_tree(record, query)),
        )
        .with_cursors(previous, next)
        .with_groups(self.groups(query, &rows, start, slice.len()))
        .with_summaries(self.summaries(&rows)))
    }
}

fn columns<'a>(query: &'a TableQuery, key: &'a str) -> Vec<(&'a str, SortDirection)> {
    let mut columns = Vec::new();
    if let Some(group) = declared_group(query) {
        columns.push((group.column(), group.direction()));
    }
    if let Some(sort) = declared_sort(query) {
        columns.push((sort.column(), sort.direction()));
    }
    columns.push((key, SortDirection::Ascending));
    columns
}

fn compare_rows(
    left: &Value,
    right: &Value,
    columns: &[(&str, SortDirection)],
    key: &str,
) -> Ordering {
    for &(column, direction) in columns {
        let result = order(
            Some(value(left, column)),
            Some(value(right, column)),
            direction,
        );
        if !result.is_eq() {
            return result;
        }
    }
    scalar_text(value(left, key)).cmp(&scalar_text(value(right, key)))
}

fn compare_position(
    row: &Value,
    position: &[Value],
    columns: &[(&str, SortDirection)],
    key: &str,
) -> Ordering {
    for (&(column, direction), boundary) in columns.iter().zip(position) {
        let result = order(Some(value(row, column)), Some(boundary), direction);
        if !result.is_eq() {
            return result;
        }
    }
    scalar_text(value(row, key)).as_str().cmp(
        position
            .last()
            .and_then(Value::as_str)
            .expect("validated cursor key"),
    )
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
    let token = json!({"v":1,"before":before,"position":position,"context":context}).to_string();
    if token.len() > 16_384 {
        return Err(RecordError::builtin_permanent(
            "sdui-record-error-cursor-size",
        ));
    }
    Ok(token)
}

fn decode(token: &str, context: &Value, columns: usize) -> Result<(bool, Vec<Value>), RecordError> {
    let invalid = || RecordError::builtin_permanent("sdui-record-error-cursor-invalid");
    if token.len() > 16_384 {
        return Err(invalid());
    }
    let token: Value = serde_json::from_str(token).map_err(|_| invalid())?;
    if token.get("v") != Some(&json!(1)) || token.get("context") != Some(context) {
        return Err(invalid());
    }
    let before = token
        .get("before")
        .and_then(Value::as_bool)
        .ok_or_else(invalid)?;
    let position = token
        .get("position")
        .and_then(Value::as_array)
        .ok_or_else(invalid)?;
    if position.len() != columns + 1 || position.last().and_then(Value::as_str).is_none() {
        return Err(invalid());
    }
    Ok((before, position.clone()))
}
