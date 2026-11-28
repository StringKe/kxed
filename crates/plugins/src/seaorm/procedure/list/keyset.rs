//! `after` 游标：按 [`super::ListSpec::after`] 声明的列升序翻页，游标值是这些列在上一页最后一行的取值。
//! 列只支持整数、浮点、布尔与文本，时间与 uuid 这类列要换成可比较的整数或文本列。

use super::{allowed, rejected};
use crate::seaorm::found::RouteBinding;
use kxed_core::{AppErr, Cursor};
use sea_orm::sea_query::sea_value_to_json_value;
use sea_orm::{ColumnTrait, Condition, ModelTrait, QueryFilter, QueryOrder, Select, Value};
use serde_json::Value as Json;
use std::str::FromStr;

/// 空串是第一页。
pub(super) fn parse(after: &str, columns: &[&str]) -> Result<Option<Vec<Value>>, AppErr> {
    if after.is_empty() {
        return Ok(None);
    }
    let cursor = Cursor::parse(after)?;
    if cursor.values().len() != columns.len() {
        return Err(rejected("after", "cursor does not match the list columns"));
    }
    cursor
        .values()
        .iter()
        .map(value_of)
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

fn value_of(value: &Json) -> Result<Value, AppErr> {
    match value {
        Json::Bool(flag) => Ok((*flag).into()),
        Json::String(text) => Ok(text.clone().into()),
        Json::Number(number) => match (number.as_i64(), number.as_u64(), number.as_f64()) {
            (Some(integer), _, _) => Ok(integer.into()),
            (_, Some(integer), _) => Ok(integer.into()),
            (_, _, Some(float)) => Ok(float.into()),
            _ => Err(rejected("after", "cursor holds an unsupported number")),
        },
        _ => Err(rejected("after", "cursor holds an unsupported value")),
    }
}

/// `(c1, c2) > (v1, v2)` 的展开：`c1 > v1 OR (c1 = v1 AND c2 > v2)`，并按这些列升序。
pub(super) fn apply<E>(
    mut query: Select<E>,
    columns: &[&str],
    after: Option<Vec<Value>>,
) -> Result<Select<E>, AppErr>
where
    E: RouteBinding,
    E::Column: FromStr,
{
    let resolved: Vec<E::Column> = columns
        .iter()
        .map(|column| allowed::<E>(columns, column, "after"))
        .collect::<Result<_, _>>()?;
    if let Some(values) = after {
        let mut either = Condition::any();
        for stop in 0..resolved.len() {
            let mut all = Condition::all();
            for (column, value) in resolved.iter().zip(&values).take(stop) {
                all = all.add(column.eq(value.clone()));
            }
            all = all.add(resolved[stop].gt(values[stop].clone()));
            either = either.add(all);
        }
        query = query.filter(either);
    }
    for column in resolved {
        query = query.order_by_asc(column);
    }
    Ok(query)
}

/// 取回 `per_page + 1` 行时，多出的那一行证明还有下一页，游标是留下的最后一行的列值。
pub(super) fn next_of<E>(
    rows: &mut Vec<E::Model>,
    per_page: u32,
    columns: &[&str],
) -> Result<Option<Cursor>, AppErr>
where
    E: RouteBinding,
    E::Model: ModelTrait<Entity = E>,
    E::Column: FromStr,
{
    if rows.len() <= per_page as usize {
        return Ok(None);
    }
    rows.truncate(per_page as usize);
    let Some(last) = rows.last() else {
        return Ok(None);
    };
    let values = columns
        .iter()
        .map(|column| {
            let column = allowed::<E>(columns, column, "after")?;
            Ok(sea_value_to_json_value(&last.get(column)))
        })
        .collect::<Result<Vec<_>, AppErr>>()?;
    Ok(Some(Cursor::new(values)))
}
