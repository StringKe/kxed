//! `ListSpec` 的 SQL 下推实现：构造全局前缀/包含搜索、扁平筛选后缀与结构化 `filter_rules` 条件。

use super::allowlist::{allowed, column_of, refuse, rejected};
use super::filter_spec::{find_spec, FilterColumnSpec};
use super::rules::{build_filter_rules, ensure_spec_allowed};
use super::values::{
    contains_like, date_bound_expr, in_expr, null_expr, prefix_like, require_text, scalar_to_sea,
};
use super::ListSpec;
use crate::seaorm::found::RouteBinding;
use kxed_core::{AppCtx, AppErr};
use kxed_runtime::procedure::{FilterOp, FilterValue, ListInput, SortDirection};
use sea_orm::sea_query::SimpleExpr;
use sea_orm::{
    ColumnTrait, Condition, EntityTrait, IdenStatic, Iterable, Order, PrimaryKeyToColumn,
    QueryFilter, QueryOrder, Select,
};
use std::str::FromStr;

pub(super) fn scoped<E>(
    ctx: &AppCtx,
    input: &ListInput,
    spec: &ListSpec,
) -> Result<Select<E>, AppErr>
where
    E: RouteBinding,
    E::Column: FromStr,
{
    if input.after.is_some() {
        refuse(
            spec.cursor.is_empty(),
            "after",
            "cursor pagination is not open on this list; use page",
        )?;
        refuse(
            !input.sort.is_empty() || input.group.is_some(),
            "after",
            "cursor pagination orders by its own columns; drop sort and group",
        )?;
    }
    let mut query = if input.trashed {
        E::list_query_with_trashed(ctx)?
    } else {
        E::list_query(ctx)?
    };
    if let Some(parent) = &input.parent {
        let (column, _) = spec
            .parent
            .ok_or_else(|| rejected("parent", "this list has no parent column"))?;
        query = query.filter(column_of::<E>(column, "parent")?.eq(parent.as_str()));
    }
    if let Some(search) = input.search.as_deref().filter(|text| !text.is_empty()) {
        query = query.filter(build_global_search::<E>(spec, search)?);
    }
    for (column, text) in &input.col_search {
        query = query.filter(build_col_search::<E>(spec, column, text)?);
    }
    for (key, value) in &input.filters {
        if let Some(expr) = build_flat_filter::<E>(spec, key, value)? {
            query = query.filter(expr);
        }
    }
    if let Some(cond) = build_filter_rules::<E>(spec, input)? {
        query = query.filter(cond);
    }
    if input.after.is_some() {
        return Ok(query);
    }
    let mut seen_order: Vec<&'static str> = Vec::new();
    let mut last_order = Order::Asc;
    if let Some(group) = &input.group {
        let column = allowed::<E>(spec.group, group, "group")?;
        seen_order.push(column.as_str());
        query = query.order_by_asc(column);
    }
    if !input.sort.is_empty() {
        for key in &input.sort {
            let column = allowed::<E>(spec.sort, &key.column, "sort")?;
            if seen_order.contains(&column.as_str()) {
                continue;
            }
            let order = sea_order(key.direction);
            seen_order.push(column.as_str());
            last_order = order.clone();
            query = query.order_by(column, order);
        }
    } else if let Some((col, direction)) = spec.default_sort {
        let column = column_of::<E>(col, "default_sort")?;
        if !seen_order.contains(&column.as_str()) {
            let order = sea_order(direction);
            seen_order.push(column.as_str());
            last_order = order.clone();
            query = query.order_by(column, order);
        }
    }
    // 页码分页追加主键 tie-breaker 且方向跟随最后排序键，避免相同排序值跨页漂移及混合方向 filesort。
    for key in E::PrimaryKey::iter() {
        let column = key.into_column();
        if !seen_order.contains(&column.as_str()) {
            query = query.order_by(column, last_order.clone());
        }
    }
    Ok(query)
}

fn sea_order(direction: SortDirection) -> Order {
    match direction {
        SortDirection::Asc => Order::Asc,
        SortDirection::Desc => Order::Desc,
    }
}

fn build_global_search<E: EntityTrait>(spec: &ListSpec, search: &str) -> Result<Condition, AppErr>
where
    E::Column: FromStr,
{
    if spec.strict_index {
        refuse(
            !spec.search.is_empty() || spec.search_prefix.is_empty(),
            "search",
            "strict indexed list only allows prefix search",
        )?;
        let mut any = Condition::any();
        for column in spec.search_prefix {
            any = any.add(prefix_like(column_of::<E>(column, "search")?, search));
        }
        return Ok(any);
    }
    refuse(
        spec.search.is_empty() && spec.search_prefix.is_empty(),
        "search",
        "this list has no searchable column",
    )?;
    let mut any = Condition::any();
    for column in spec.search_prefix {
        any = any.add(prefix_like(column_of::<E>(column, "search")?, search));
    }
    for column in spec.search {
        any = any.add(contains_like(column_of::<E>(column, "search")?, search));
    }
    Ok(any)
}

fn build_col_search<E: EntityTrait>(
    spec: &ListSpec,
    column: &str,
    text: &str,
) -> Result<SimpleExpr, AppErr>
where
    E::Column: FromStr,
{
    if spec.search_prefix.contains(&column) {
        return Ok(prefix_like(column_of::<E>(column, "col_search")?, text));
    }
    if !spec.strict_index && spec.search.contains(&column) {
        return Ok(contains_like(column_of::<E>(column, "col_search")?, text));
    }
    Err(rejected(
        "col_search",
        &format!("`{column}` is not listed for col_search"),
    ))
}

fn build_flat_filter<E: EntityTrait>(
    spec: &ListSpec,
    key: &str,
    value: &FilterValue,
) -> Result<Option<SimpleExpr>, AppErr>
where
    E::Column: FromStr,
{
    if let Some(col_spec) = find_spec(spec.filter_specs, key) {
        ensure_spec_allowed(spec, col_spec, "filters")?;
        let column = column_of::<E>(col_spec.column, "filters")?;
        return match value {
            FilterValue::Many(values) => {
                refuse(
                    !col_spec.allows_op(FilterOp::In),
                    "filters",
                    &format!("`{key}` does not allow `in`"),
                )?;
                Ok(Some(in_expr(column, values, false, "filters")?))
            }
            scalar => {
                refuse(
                    !col_spec.allows_op(FilterOp::Eq),
                    "filters",
                    &format!("`{key}` does not allow `eq`"),
                )?;
                Ok(Some(column.eq(scalar_to_sea(scalar, "filters")?)))
            }
        };
    }
    if !spec.strict_index && spec.filter.contains(&key) {
        let column = column_of::<E>(key, "filters")?;
        return Ok(Some(match value {
            FilterValue::Many(values) => in_expr(column, values, false, "filters")?,
            scalar => column.eq(scalar_to_sea(scalar, "filters")?),
        }));
    }
    for (suffix, op) in [
        ("_from", FilterOp::Gte),
        ("_to", FilterOp::Lt),
        ("_min", FilterOp::Gte),
        ("_max", FilterOp::Lte),
        ("_prefix", FilterOp::Prefix),
        ("_contains", FilterOp::Contains),
        ("_ne", FilterOp::Ne),
        ("_null", FilterOp::IsNull),
    ] {
        if let Some(base) = key.strip_suffix(suffix) {
            if let Some(col_spec) = find_spec(spec.filter_specs, base) {
                return apply_flat_suffix::<E>(spec, col_spec, suffix, op, value);
            }
        }
    }
    Err(rejected(
        "filters",
        &format!("`{key}` is not listed for filters"),
    ))
}

fn apply_flat_suffix<E: EntityTrait>(
    spec: &ListSpec,
    col_spec: &FilterColumnSpec,
    suffix: &str,
    op: FilterOp,
    value: &FilterValue,
) -> Result<Option<SimpleExpr>, AppErr>
where
    E::Column: FromStr,
{
    ensure_spec_allowed(spec, col_spec, "filters")?;
    refuse(
        spec.strict_index && op == FilterOp::Contains,
        "filters",
        "contains filter is not allowed in strict index mode",
    )?;
    refuse(
        !col_spec.allows_op(op),
        "filters",
        &format!("`{}` does not allow `{suffix}`", col_spec.column),
    )?;
    let column = column_of::<E>(col_spec.column, "filters")?;
    match suffix {
        "_from" | "_to" => {
            let FilterValue::Text(text) = value else {
                return Err(rejected("filters", "date range filter expects a string"));
            };
            if text.trim().is_empty() {
                return Ok(None);
            }
            date_bound_expr(column, text.trim(), suffix == "_from", "filters").map(Some)
        }
        "_min" => Ok(Some(column.gte(scalar_to_sea(value, "filters")?))),
        "_max" => Ok(Some(column.lte(scalar_to_sea(value, "filters")?))),
        "_prefix" => {
            let text = require_text(Some(value), "filters")?;
            Ok((!text.is_empty()).then(|| prefix_like(column, text)))
        }
        "_contains" => {
            let text = require_text(Some(value), "filters")?;
            Ok((!text.is_empty()).then(|| contains_like(column, text)))
        }
        "_ne" => Ok(Some(column.ne(scalar_to_sea(value, "filters")?))),
        "_null" => Ok(Some(null_expr(column, value, "filters")?)),
        _ => unreachable!(),
    }
}
