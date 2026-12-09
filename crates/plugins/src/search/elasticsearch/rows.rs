use crate::analytics::{AnalyticsQuery, AnalyticsRows, Comparison};
use crate::search::SortOrder;
use serde_json::Value;
use std::cmp::Ordering;

/// having 作用于已算出的指标列，与 `MemoryEngine` 的比较语义一致：null 指标不满足任何条件。
pub(super) fn keep(query: &AnalyticsQuery, row: &[Value]) -> bool {
    let offset = query.dimensions().len();
    query.havings().iter().all(|having| {
        let Some(index) = query.metrics().iter().position(|m| *m == having.metric) else {
            return false;
        };
        row.get(offset + index)
            .and_then(Value::as_f64)
            .is_some_and(|value| match having.comparison {
                Comparison::Eq => value == having.value,
                Comparison::Gt => value > having.value,
                Comparison::Gte => value >= having.value,
                Comparison::Lt => value < having.value,
                Comparison::Lte => value <= having.value,
            })
    })
}

/// 输入已按维度升序（composite 的天然顺序）；稳定排序后并列行保持维度升序。
pub(super) fn finish(query: &AnalyticsQuery, mut rows: Vec<Vec<Value>>) -> AnalyticsRows {
    let columns = query.column_names();
    let orders: Vec<(usize, SortOrder)> = query
        .orders()
        .iter()
        .filter_map(|order| {
            let index = columns.iter().position(|column| *column == order.column)?;
            Some((index, order.order))
        })
        .collect();
    if !orders.is_empty() {
        rows.sort_by(|left, right| {
            orders
                .iter()
                .map(|(index, order)| {
                    let ordering = compare(&left[*index], &right[*index]);
                    match order {
                        SortOrder::Asc => ordering,
                        SortOrder::Desc => ordering.reverse(),
                    }
                })
                .find(|ordering| *ordering != Ordering::Equal)
                .unwrap_or(Ordering::Equal)
        });
    }
    let limit = query.row_limit() as usize;
    let truncated = rows.len() > limit;
    rows.truncate(limit);
    AnalyticsRows {
        columns: AnalyticsRows::columns_of(query),
        rows,
        truncated,
    }
}

fn compare(left: &Value, right: &Value) -> Ordering {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => match (left.as_i64(), right.as_i64()) {
            (Some(left), Some(right)) => left.cmp(&right),
            _ => left
                .as_f64()
                .partial_cmp(&right.as_f64())
                .unwrap_or(Ordering::Equal),
        },
        (Value::String(left), Value::String(right)) => left.cmp(right),
        (Value::Bool(left), Value::Bool(right)) => left.cmp(right),
        _ => Ordering::Equal,
    }
}
