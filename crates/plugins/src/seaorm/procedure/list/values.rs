//! `ListSpec` SQL 下推的值类型转换、日期半开区间计算与 LIKE 转义辅助函数。

use super::allowlist::{refuse, rejected};
use kxed_core::AppErr;
use kxed_runtime::procedure::{FilterOp, FilterRule, FilterValue, MAX_FILTER_IN_VALUES};
use sea_orm::sea_query::{ColumnType, Expr, ExprTrait, LikeExpr, SimpleExpr};
use sea_orm::{ColumnTrait, Condition};
use time::format_description::well_known::Rfc3339;
use time::macros::format_description;
use time::{Date, OffsetDateTime, PrimitiveDateTime, UtcOffset};

const DAY: &[time::format_description::FormatItem<'static>] =
    format_description!("[year]-[month]-[day]");

pub(super) fn prefix_like<C: ColumnTrait>(column: C, text: &str) -> SimpleExpr {
    let escaped = escape_like(text);
    Expr::col(column).like(LikeExpr::new(format!("{escaped}%")).escape('\\'))
}

pub(super) fn contains_like<C: ColumnTrait>(column: C, text: &str) -> SimpleExpr {
    let escaped = escape_like(text);
    Expr::col(column).like(LikeExpr::new(format!("%{escaped}%")).escape('\\'))
}

fn escape_like(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

pub(super) fn in_expr<C: ColumnTrait>(
    column: C,
    values: &[String],
    negated: bool,
    field: &str,
) -> Result<SimpleExpr, AppErr> {
    if values.len() > MAX_FILTER_IN_VALUES {
        return Err(rejected(
            field,
            &format!("at most {MAX_FILTER_IN_VALUES} values are allowed"),
        ));
    }
    if values.is_empty() {
        return Ok(Expr::val(negated));
    }
    if negated {
        Ok(column.is_not_in(values.iter().map(String::as_str)))
    } else {
        Ok(column.is_in(values.iter().map(String::as_str)))
    }
}

pub(super) fn scalar_to_sea(value: &FilterValue, field: &str) -> Result<sea_orm::Value, AppErr> {
    match value {
        FilterValue::Bool(flag) => Ok(sea_orm::Value::from(*flag)),
        FilterValue::Number(num) => {
            if num.is_finite()
                && num.fract() == 0.0
                && *num >= -9_007_199_254_740_991.0
                && *num <= 9_007_199_254_740_991.0
            {
                Ok(sea_orm::Value::from(*num as i64))
            } else {
                Ok(sea_orm::Value::from(*num))
            }
        }
        FilterValue::Text(text) => Ok(sea_orm::Value::from(text.as_str())),
        FilterValue::Many(_) => Err(rejected(field, "expected a scalar filter value")),
    }
}

pub(super) fn require_scalar(
    value: Option<&FilterValue>,
    field: &str,
) -> Result<sea_orm::Value, AppErr> {
    let val = value.ok_or_else(|| rejected(field, "missing filter value"))?;
    scalar_to_sea(val, field)
}

pub(super) fn require_many(
    value: Option<&FilterValue>,
    field: &str,
) -> Result<Vec<String>, AppErr> {
    match value {
        Some(FilterValue::Many(items)) => Ok(items.clone()),
        Some(FilterValue::Text(text)) => Ok(vec![text.clone()]),
        Some(FilterValue::Number(num)) => Ok(vec![num.to_string()]),
        Some(FilterValue::Bool(flag)) => Ok(vec![flag.to_string()]),
        None => Err(rejected(field, "missing filter values")),
    }
}

pub(super) fn require_text<'a>(
    value: Option<&'a FilterValue>,
    field: &str,
) -> Result<&'a str, AppErr> {
    match value {
        Some(FilterValue::Text(text)) => Ok(text.as_str()),
        _ => Err(rejected(field, "expected a text filter value")),
    }
}

pub(super) fn null_expr<C: ColumnTrait>(
    column: C,
    value: &FilterValue,
    field: &str,
) -> Result<SimpleExpr, AppErr> {
    let is_null = match value {
        FilterValue::Bool(flag) => *flag,
        FilterValue::Text(text) => match text.trim().to_ascii_lowercase().as_str() {
            "true" | "1" => true,
            "false" | "0" => false,
            _ => return Err(rejected(field, "null filter expects boolean value")),
        },
        _ => return Err(rejected(field, "null filter expects boolean value")),
    };
    Ok(if is_null {
        column.is_null()
    } else {
        column.is_not_null()
    })
}

pub(super) fn between_condition<C: ColumnTrait>(
    column: C,
    rule: &FilterRule,
    is_date: bool,
) -> Result<Condition, AppErr> {
    refuse(
        rule.value.is_none() && rule.value_to.is_none(),
        "filter_rules",
        "between requires at least one bound",
    )?;
    if !is_date {
        if let (Some(from), Some(to)) = (&rule.value, &rule.value_to) {
            return Ok(Condition::all().add(column.between(
                scalar_to_sea(from, "filter_rules")?,
                scalar_to_sea(to, "filter_rules")?,
            )));
        }
    }
    let mut cond = Condition::all();
    if let Some(from) = &rule.value {
        cond = cond.add(range_op_expr(column, FilterOp::Gte, Some(from), is_date)?);
    }
    if let Some(to) = &rule.value_to {
        cond = cond.add(range_op_expr(column, FilterOp::Lte, Some(to), is_date)?);
    }
    Ok(cond)
}

pub(super) fn range_op_expr<C: ColumnTrait>(
    column: C,
    op: FilterOp,
    value: Option<&FilterValue>,
    is_date: bool,
) -> Result<SimpleExpr, AppErr> {
    let val = value.ok_or_else(|| rejected("filter_rules", "missing filter value"))?;
    if is_date {
        if let FilterValue::Text(text) = val {
            let trimmed = text.trim();
            if let Ok(date) = Date::parse(trimmed, DAY) {
                let next = date
                    .next_day()
                    .ok_or_else(|| rejected("filter_rules", "date out of range"))?;
                return Ok(match op {
                    FilterOp::Gte => column.gte(date_value(column, date)),
                    FilterOp::Lt => column.lt(date_value(column, date)),
                    FilterOp::Gt => column.gte(date_value(column, next)),
                    FilterOp::Lte => column.lt(date_value(column, next)),
                    _ => unreachable!(),
                });
            }
            if let Ok(ts) = OffsetDateTime::parse(trimmed, &Rfc3339) {
                let tv = timestamp_value(column, ts, trimmed);
                return Ok(match op {
                    FilterOp::Gt => column.gt(tv),
                    FilterOp::Gte => column.gte(tv),
                    FilterOp::Lt => column.lt(tv),
                    FilterOp::Lte => column.lte(tv),
                    _ => unreachable!(),
                });
            }
        }
    }
    let sea = scalar_to_sea(val, "filter_rules")?;
    Ok(match op {
        FilterOp::Gt => column.gt(sea),
        FilterOp::Gte => column.gte(sea),
        FilterOp::Lt => column.lt(sea),
        FilterOp::Lte => column.lte(sea),
        _ => unreachable!(),
    })
}

pub(super) fn date_bound_expr<C: ColumnTrait>(
    column: C,
    text: &str,
    is_from: bool,
    field: &str,
) -> Result<SimpleExpr, AppErr> {
    if let Ok(date) = Date::parse(text, DAY) {
        if is_from {
            return Ok(column.gte(date_value(column, date)));
        }
        let next = date
            .next_day()
            .ok_or_else(|| rejected(field, "date out of range"))?;
        return Ok(column.lt(date_value(column, next)));
    }
    if let Ok(ts) = OffsetDateTime::parse(text, &Rfc3339) {
        let val = timestamp_value(column, ts, text);
        return Ok(if is_from {
            column.gte(val)
        } else {
            column.lte(val)
        });
    }
    Err(rejected(field, "invalid date range value"))
}

fn date_value<C: ColumnTrait>(column: C, date: Date) -> sea_orm::Value {
    match column.def().get_column_type() {
        ColumnType::Date => sea_orm::Value::from(date),
        ColumnType::DateTime | ColumnType::Timestamp => sea_orm::Value::from(date.midnight()),
        ColumnType::TimestampWithTimeZone => sea_orm::Value::from(date.midnight().assume_utc()),
        ColumnType::Integer
        | ColumnType::BigInteger
        | ColumnType::SmallInteger
        | ColumnType::TinyInteger
        | ColumnType::Unsigned
        | ColumnType::BigUnsigned => {
            sea_orm::Value::from(date.midnight().assume_utc().unix_timestamp())
        }
        _ => sea_orm::Value::from(date.format(DAY).unwrap_or_default()),
    }
}

fn timestamp_value<C: ColumnTrait>(column: C, ts: OffsetDateTime, raw: &str) -> sea_orm::Value {
    let utc = ts.to_offset(UtcOffset::UTC);
    match column.def().get_column_type() {
        ColumnType::Date => sea_orm::Value::from(utc.date()),
        ColumnType::DateTime | ColumnType::Timestamp => {
            sea_orm::Value::from(PrimitiveDateTime::new(utc.date(), utc.time()))
        }
        ColumnType::TimestampWithTimeZone => sea_orm::Value::from(utc),
        ColumnType::Integer
        | ColumnType::BigInteger
        | ColumnType::SmallInteger
        | ColumnType::TinyInteger
        | ColumnType::Unsigned
        | ColumnType::BigUnsigned => sea_orm::Value::from(utc.unix_timestamp()),
        _ => sea_orm::Value::from(raw),
    }
}
