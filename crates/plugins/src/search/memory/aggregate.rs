use super::matching::{compare_values, matches};
use crate::analytics::{
    AnalyticsQuery, AnalyticsRows, Comparison, Dimension, Interval, Metric,
};
use crate::search::SortOrder;
use jiff::civil::Date;
use jiff::{tz::TimeZone, Timestamp};
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

/// 与 SQL 聚合语义对齐：null 与缺失值不参与指标，没有维度时空集合也返回一行。
pub(super) fn aggregate<'a>(
    documents: impl Iterator<Item = &'a Value>,
    query: &AnalyticsQuery,
) -> AnalyticsRows {
    let metrics = query.metrics();
    let mut groups: Vec<(Vec<Value>, Vec<Accumulator>)> = Vec::new();
    let mut positions: HashMap<String, usize> = HashMap::new();
    for document in documents {
        if !query.all_filters().all(|filter| matches(document, filter)) {
            continue;
        }
        let dimensions: Vec<Value> = query
            .dimensions()
            .iter()
            .map(|dimension| dimension_value(document, dimension))
            .collect();
        let key = Value::Array(dimensions.clone()).to_string();
        let position = *positions.entry(key).or_insert_with(|| {
            groups.push((dimensions, metrics.iter().map(Accumulator::new).collect()));
            groups.len() - 1
        });
        for (accumulator, metric) in groups[position].1.iter_mut().zip(metrics) {
            accumulator.add(metric, document);
        }
    }
    if groups.is_empty() && query.dimensions().is_empty() {
        groups.push((Vec::new(), metrics.iter().map(Accumulator::new).collect()));
    }
    let offset = query.dimensions().len();
    let mut rows: Vec<Vec<Value>> = groups
        .into_iter()
        .map(|(mut row, accumulators)| {
            row.extend(accumulators.into_iter().map(Accumulator::finish));
            row
        })
        .filter(|row| {
            query.havings().iter().all(|having| {
                let index = offset + metric_index(metrics, &having.metric);
                row[index]
                    .as_f64()
                    .is_some_and(|value| compare(value, having.comparison, having.value))
            })
        })
        .collect();
    let columns = query.column_names();
    let orders: Vec<(usize, SortOrder)> = query
        .orders()
        .iter()
        .filter_map(|order| {
            let index = columns.iter().position(|column| *column == order.column)?;
            Some((index, order.order))
        })
        .collect();
    rows.sort_by(|left, right| {
        let requested = orders.iter().map(|(index, order)| {
            let ordering = compare_values(&left[*index], &right[*index]);
            match order {
                SortOrder::Asc => ordering,
                SortOrder::Desc => ordering.reverse(),
            }
        });
        let dimensions = (0..offset).map(|index| compare_values(&left[index], &right[index]));
        requested
            .chain(dimensions)
            .find(|ordering| *ordering != Ordering::Equal)
            .unwrap_or(Ordering::Equal)
    });
    let limit = query.row_limit() as usize;
    let truncated = rows.len() > limit;
    rows.truncate(limit);
    AnalyticsRows {
        columns: AnalyticsRows::columns_of(query),
        rows,
        truncated,
    }
}

fn metric_index(metrics: &[Metric], metric: &Metric) -> usize {
    metrics
        .iter()
        .position(|candidate| candidate == metric)
        .unwrap_or_default()
}

fn compare(value: f64, comparison: Comparison, expected: f64) -> bool {
    match comparison {
        Comparison::Eq => value == expected,
        Comparison::Gt => value > expected,
        Comparison::Gte => value >= expected,
        Comparison::Lt => value < expected,
        Comparison::Lte => value <= expected,
    }
}

fn dimension_value(document: &Value, dimension: &Dimension) -> Value {
    match dimension {
        Dimension::Field(field) => document.get(field).cloned().unwrap_or(Value::Null),
        Dimension::TimeBucket { field, interval } => document
            .get(field)
            .and_then(Value::as_str)
            .and_then(|text| bucket(text, *interval))
            .map_or(Value::Null, Value::String),
    }
}

/// 时间字段在文档里是 RFC 3339 文本，先换算到 UTC 再截断到桶起点。
fn bucket(text: &str, interval: Interval) -> Option<String> {
    use std::str::FromStr;
    let at = Timestamp::from_str(text)
        .ok()?
        .to_zoned_datetime(TimeZone::UTC);
    let date = at.date();
    let start = match interval {
        Interval::Minute => date.at(at.hour(), at.minute(), 0, 0),
        Interval::Hour => date.at(at.hour(), 0, 0, 0),
        Interval::Day => date.at(0, 0, 0, 0),
        Interval::Week => date
            .checked_sub(jiff::Span::new().days(i64::from(at.weekday().to_monday_one_offset() - 1)))
            .ok()?
            .at(0, 0, 0, 0),
        Interval::Month => Date::new(at.year(), at.month(), 1).ok()?.at(0, 0, 0, 0),
    };
    Some(
        start
            .to_zoned_datetime(TimeZone::UTC)
            .ok()?
            .strftime("%Y-%m-%dT%H:%M:%SZ")
            .to_string(),
    )
}

enum Accumulator {
    Count(u64),
    Distinct(HashSet<String>),
    Sum(Option<f64>),
    Avg(f64, u64),
    Min(Option<f64>),
    Max(Option<f64>),
}

impl Accumulator {
    fn new(metric: &Metric) -> Self {
        match metric {
            Metric::Count => Self::Count(0),
            Metric::CountDistinct(_) => Self::Distinct(HashSet::new()),
            Metric::Sum(_) => Self::Sum(None),
            Metric::Avg(_) => Self::Avg(0.0, 0),
            Metric::Min(_) => Self::Min(None),
            Metric::Max(_) => Self::Max(None),
        }
    }

    fn add(&mut self, metric: &Metric, document: &Value) {
        let value = metric
            .source_field()
            .and_then(|field| document.get(field))
            .filter(|value| !value.is_null());
        let number = value.and_then(Value::as_f64);
        match (self, number) {
            (Self::Count(count), _) => *count += 1,
            (Self::Distinct(seen), _) => {
                if let Some(value) = value {
                    seen.insert(value.to_string());
                }
            }
            (Self::Sum(total), Some(number)) => *total = Some(total.unwrap_or(0.0) + number),
            (Self::Avg(total, count), Some(number)) => {
                *total += number;
                *count += 1;
            }
            (Self::Min(least), Some(number)) => {
                *least = Some(least.map_or(number, |m| m.min(number)))
            }
            (Self::Max(most), Some(number)) => *most = Some(most.map_or(number, |m| m.max(number))),
            _ => {}
        }
    }

    fn finish(self) -> Value {
        match self {
            Self::Count(count) => Value::from(count),
            Self::Distinct(seen) => Value::from(seen.len() as u64),
            Self::Avg(_, 0) => Value::Null,
            Self::Avg(total, count) => Value::from(total / count as f64),
            Self::Sum(value) | Self::Min(value) | Self::Max(value) => {
                value.map_or(Value::Null, Value::from)
            }
        }
    }
}
