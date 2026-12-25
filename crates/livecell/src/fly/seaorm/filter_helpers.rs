//! 面向业务自定义与多表漏斗查询的 SeaORM 安全 SQL 帮助函数：
//! 统一参数化绑定、LIKE 转义、分片 `IN`、UTC 半开日期区间、半连接子查询与互斥分组校验。

pub use super::filter_funnel::{FunnelCtx, FunnelOutcome, NarrowIds, QueryFunnel};
pub use super::filter_stage::FilterStage;
use super::filter_values::{invalid_filter_value, like_contains_pattern, like_prefix_pattern};
use super::{StoreError, StoreResult};
use crate::fly::{ResourceError, ResourceErrorKind};
use crate::sdui::{NumberRange, TableQuery, UtcDateRange};
use sea_orm::{
    ColumnTrait, Condition, ExprTrait, Value as SeaValue,
    prelude::{DateTimeUtc, Uuid},
    sea_query::{DynIden, Expr, SelectStatement},
};
use std::collections::HashSet;

/// 分片 `IN` 每片默认大小，兼顾索引下推与数据库绑定参数上限（如 SQLite 999 参数限制）。
pub const DEFAULT_IN_CHUNK_SIZE: usize = 500;
const TOO_BROAD_KEY: &str = "fly-filter-funnel-too-broad";

/// 非空值时生成参数化等值条件 `col = value`。
pub fn eq_if_some<C, V>(column: C, value: Option<V>) -> Option<Condition>
where
    C: ColumnTrait,
    V: Into<SeaValue>,
{
    value.map(|v| Condition::all().add(column.eq(v)))
}

/// 非空文本时生成索引友好的左锚前缀匹配条件 `col LIKE 'escaped%' ESCAPE '\\'`。
pub fn prefix_if_some<C: ColumnTrait>(column: C, needle: Option<&str>) -> Option<Condition> {
    let trimmed = needle.map(str::trim).filter(|s| !s.is_empty())?;
    Some(Condition::all().add(column.like(like_prefix_pattern(trimmed))))
}

/// 非空文本时生成转义后的包含匹配条件 `col LIKE '%escaped%' ESCAPE '\\'`。
pub fn contains_if_some<C: ColumnTrait>(column: C, needle: Option<&str>) -> Option<Condition> {
    let trimmed = needle.map(str::trim).filter(|s| !s.is_empty())?;
    Some(Condition::all().add(column.like(like_contains_pattern(trimmed))))
}

/// 参数化分片 `IN` 条件：空列表返回 `None`；单值用 `=`；超 `chunk_size` 自动拆为 `(col IN (...) OR col IN (...))`。
pub fn in_values_chunked<C, V>(
    column: C,
    values: impl IntoIterator<Item = V>,
    chunk_size: usize,
) -> Option<Condition>
where
    C: ColumnTrait + Copy,
    V: Into<SeaValue>,
{
    let items: Vec<SeaValue> = values.into_iter().map(Into::into).collect();
    in_column_ref_chunked(&column.as_column_ref(), &items, chunk_size)
}

/// 半连接子查询 `EXISTS (SELECT ...)`：跨子表或多跳关联表筛选时避免 `JOIN` 膨胀主表行数与破坏分页。
pub fn exists_subquery(subquery: SelectStatement) -> Condition {
    Condition::all().add(Expr::exists(subquery))
}

/// 反半连接子查询 `NOT EXISTS (SELECT ...)`：筛选不存在某类关联记录的主表行。
pub fn not_exists_subquery(subquery: SelectStatement) -> Condition {
    Condition::all().add(Expr::exists(subquery).not())
}

/// 子查询集合匹配 `col IN (SELECT ...)`：适合聚合或跨表漏斗子查询。
pub fn in_subquery<C: ColumnTrait>(column: C, subquery: SelectStatement) -> Condition {
    Condition::all().add(Expr::col(column).in_subquery(subquery))
}

/// 互斥分组校验：当 `query` 同时命中两个及以上分组的任意筛选键时返回清晰校验错误。
pub fn require_at_most_one_group(
    query: &TableQuery,
    groups: &[(&str, &[&str])],
) -> Result<(), ResourceError> {
    let active: Vec<&str> = groups
        .iter()
        .filter(|(_, keys)| keys.iter().any(|key| query.filter(key).is_some()))
        .map(|(label, _)| *label)
        .collect();
    if active.len() > 1 {
        return Err(ResourceError::new(
            ResourceErrorKind::Invalid,
            format!("以下筛选分组不能同时使用：{}", active.join("、")),
        ));
    }
    Ok(())
}

/// 将 `UtcDateRange` 转为 `DateTimeUtc` 列的半开区间条件 `col >= start_utc AND col < end_exclusive_utc`。
pub fn date_range_utc<C: ColumnTrait + Copy>(
    column: C,
    range: &UtcDateRange,
) -> StoreResult<Option<Condition>> {
    if range.start_unix_secs.is_none() && range.end_exclusive_unix_secs.is_none() {
        return Ok(None);
    }
    let mut cond = Condition::all();
    if let Some(secs) = range.start_unix_secs {
        let dt = DateTimeUtc(
            time::OffsetDateTime::from_unix_timestamp(secs).map_err(|_| invalid_filter_value())?,
        );
        cond = cond.add(column.gte(dt));
    }
    if let Some(secs) = range.end_exclusive_unix_secs {
        let dt = DateTimeUtc(
            time::OffsetDateTime::from_unix_timestamp(secs).map_err(|_| invalid_filter_value())?,
        );
        cond = cond.add(column.lt(dt));
    }
    Ok(Some(cond))
}

/// 将 `UtcDateRange` 转为整数秒时间戳列的半开区间条件 `col >= start_secs AND col < end_exclusive_secs`。
pub fn date_range_unix_secs<C: ColumnTrait + Copy>(
    column: C,
    range: &UtcDateRange,
) -> Option<Condition> {
    if range.start_unix_secs.is_none() && range.end_exclusive_unix_secs.is_none() {
        return None;
    }
    let mut cond = Condition::all();
    if let Some(secs) = range.start_unix_secs {
        cond = cond.add(column.gte(secs));
    }
    if let Some(secs) = range.end_exclusive_unix_secs {
        cond = cond.add(column.lt(secs));
    }
    Some(cond)
}

/// 将 `NumberRange<T>` 转为参数化闭区间条件 `col >= min AND col <= max`。
pub fn number_range<C, T>(column: C, range: NumberRange<T>) -> Option<Condition>
where
    C: ColumnTrait + Copy,
    T: Into<SeaValue>,
{
    if range.min.is_none() && range.max.is_none() {
        return None;
    }
    let mut cond = Condition::all();
    if let Some(min) = range.min {
        cond = cond.add(column.gte(min));
    }
    if let Some(max) = range.max {
        cond = cond.add(column.lte(max));
    }
    Some(cond)
}

pub(super) fn in_column_ref_chunked(
    column: &(DynIden, DynIden),
    values: &[SeaValue],
    chunk_size: usize,
) -> Option<Condition> {
    if values.is_empty() {
        return None;
    }
    if values.len() == 1 {
        return Some(Condition::all().add(Expr::col(column.clone()).eq(values[0].clone())));
    }
    let step = chunk_size.max(1);
    if values.len() <= step {
        return Some(Condition::all().add(Expr::col(column.clone()).is_in(values.to_vec())));
    }
    let mut group = Condition::any();
    for chunk in values.chunks(step) {
        group = group.add(Expr::col(column.clone()).is_in(chunk.to_vec()));
    }
    Some(group)
}

pub(super) fn collect_dedup_bounded<T, I>(values: I, max_ids: usize) -> StoreResult<Vec<SeaValue>>
where
    T: Into<SeaValue>,
    I: IntoIterator<Item = T>,
{
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut fallback: Vec<SeaValue> = Vec::new();
    for item in values {
        let val: SeaValue = item.into();
        let is_new = match scalar_key(&val) {
            Some(key) => seen.insert(key),
            None => {
                !fallback.contains(&val) && {
                    fallback.push(val.clone());
                    true
                }
            }
        };
        if is_new {
            if out.len() >= max_ids {
                return Err(too_broad_error());
            }
            out.push(val);
        }
    }
    Ok(out)
}

pub(super) fn intersect_values(left: &[SeaValue], right: &[SeaValue]) -> Vec<SeaValue> {
    let mut right_keys = HashSet::with_capacity(right.len());
    let mut right_fallback = Vec::new();
    for val in right {
        match scalar_key(val) {
            Some(key) => {
                right_keys.insert(key);
            }
            None => right_fallback.push(val),
        }
    }
    left.iter()
        .filter(|val| match scalar_key(val) {
            Some(key) => right_keys.contains(&key),
            None => right_fallback.contains(val),
        })
        .cloned()
        .collect()
}

pub(super) fn extract_i64(value: &SeaValue) -> Option<i64> {
    match value {
        SeaValue::BigInt(Some(v)) => Some(*v),
        SeaValue::Int(Some(v)) => Some(i64::from(*v)),
        SeaValue::SmallInt(Some(v)) => Some(i64::from(*v)),
        SeaValue::TinyInt(Some(v)) => Some(i64::from(*v)),
        SeaValue::BigUnsigned(Some(v)) => i64::try_from(*v).ok(),
        SeaValue::Unsigned(Some(v)) => Some(i64::from(*v)),
        SeaValue::SmallUnsigned(Some(v)) => Some(i64::from(*v)),
        SeaValue::TinyUnsigned(Some(v)) => Some(i64::from(*v)),
        _ => None,
    }
}

pub(super) fn extract_string(value: &SeaValue) -> Option<String> {
    match value {
        SeaValue::String(Some(v)) => Some(v.clone()),
        SeaValue::Char(Some(c)) => Some(c.to_string()),
        _ => None,
    }
}

#[derive(Hash, PartialEq, Eq)]
enum ScalarKey {
    Bool(bool),
    Signed(i64),
    Unsigned(u64),
    String(String),
    Uuid(Uuid),
    Bytes(Vec<u8>),
}

fn scalar_key(value: &SeaValue) -> Option<ScalarKey> {
    if let Some(n) = extract_i64(value) {
        return Some(ScalarKey::Signed(n));
    }
    match value {
        SeaValue::BigUnsigned(Some(v)) => Some(ScalarKey::Unsigned(*v)),
        SeaValue::Bool(Some(v)) => Some(ScalarKey::Bool(*v)),
        SeaValue::String(Some(s)) => Some(ScalarKey::String(s.clone())),
        SeaValue::Char(Some(c)) => Some(ScalarKey::String(c.to_string())),
        SeaValue::Uuid(Some(u)) => Some(ScalarKey::Uuid(*u)),
        SeaValue::Bytes(Some(b)) => Some(ScalarKey::Bytes(b.clone())),
        _ => None,
    }
}

fn too_broad_error() -> StoreError {
    ResourceError::builtin(ResourceErrorKind::Invalid, TOO_BROAD_KEY).into()
}
