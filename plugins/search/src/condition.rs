use crate::{Filter, FilterValue, Scope};
use kxed_plugin_seaorm::sea_orm::sea_query::{Alias, Condition, Expr, ExprTrait};
use kxed_plugin_seaorm::sea_orm::Value;
use std::ops::Bound;

/// 把 scope 过滤翻译成 `table.field` 上的 SQL 条件；`Scope::global()` 翻译为无条件。
pub fn scope_condition(table: &str, scope: &Scope) -> Condition {
    filters_condition(table, scope.as_filters())
}

pub(crate) fn filters_condition<'a>(
    table: &str,
    filters: impl IntoIterator<Item = &'a Filter>,
) -> Condition {
    filters
        .into_iter()
        .fold(Condition::all(), |condition, filter| {
            condition.add(filter_condition(table, filter))
        })
}

pub(crate) fn column(table: &str, field: &str) -> Expr {
    Expr::col((Alias::new(table), Alias::new(field)))
}

pub(crate) fn sql_value(value: &FilterValue) -> Value {
    match value {
        FilterValue::Bool(value) => Value::from(*value),
        FilterValue::Int(value) => Value::from(*value),
        FilterValue::Float(value) => Value::from(*value),
        FilterValue::Text(value) => Value::from(value.clone()),
    }
}

fn filter_condition(table: &str, filter: &Filter) -> Condition {
    match filter {
        Filter::Eq(field, value) => column(table, field).eq(sql_value(value)).into(),
        Filter::In(field, values) => column(table, field)
            .is_in(values.iter().map(sql_value))
            .into(),
        Filter::Range {
            field,
            lower,
            upper,
        } => {
            let mut condition = Condition::all();
            match lower {
                Bound::Included(value) => {
                    condition = condition.add(column(table, field).gte(sql_value(value)))
                }
                Bound::Excluded(value) => {
                    condition = condition.add(column(table, field).gt(sql_value(value)))
                }
                Bound::Unbounded => {}
            }
            match upper {
                Bound::Included(value) => {
                    condition = condition.add(column(table, field).lte(sql_value(value)))
                }
                Bound::Excluded(value) => {
                    condition = condition.add(column(table, field).lt(sql_value(value)))
                }
                Bound::Unbounded => {}
            }
            condition
        }
    }
}
