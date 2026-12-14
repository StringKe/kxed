use super::ListSpec;
use crate::seaorm::found::RouteBinding;
use kxed_core::{AppCtx, AppErr, FieldViolation, StatusCode};
use kxed_runtime::procedure::{FilterValue, ListInput, SortDirection};
use sea_orm::sea_query::{Expr, ExprTrait, LikeExpr};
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
        refuse(
            spec.search.is_empty(),
            "search",
            "this list has no searchable column",
        )?;
        let mut any = Condition::any();
        for column in spec.search {
            any = any.add(like(column_of::<E>(column, "search")?, search));
        }
        query = query.filter(any);
    }
    for (column, text) in &input.col_search {
        let column = allowed::<E>(spec.search, column, "col_search")?;
        query = query.filter(like(column, text));
    }
    for (column, value) in &input.filters {
        let column = allowed::<E>(spec.filter, column, "filters")?;
        query = query.filter(match value {
            FilterValue::Bool(flag) => column.eq(*flag),
            FilterValue::Number(number) => column.eq(*number),
            FilterValue::Text(text) => column.eq(text.as_str()),
            FilterValue::Many(values) => column.is_in(values.iter().map(String::as_str)),
        });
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

fn like<C: ColumnTrait>(column: C, text: &str) -> sea_orm::sea_query::SimpleExpr {
    let escaped = text
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    Expr::col(column).like(LikeExpr::new(format!("%{escaped}%")).escape('\\'))
}

pub(super) fn allowed<E: EntityTrait>(
    listed: &[&str],
    column: &str,
    field: &str,
) -> Result<E::Column, AppErr>
where
    E::Column: FromStr,
{
    if !listed.contains(&column) {
        return Err(rejected(
            field,
            &format!("`{column}` is not listed for {field}"),
        ));
    }
    column_of::<E>(column, field)
}

fn column_of<E: EntityTrait>(column: &str, field: &str) -> Result<E::Column, AppErr>
where
    E::Column: FromStr,
{
    E::Column::from_str(column).map_err(|_| {
        AppErr::wiring(format!(
            "ListSpec names `{column}` for {field}, which is not a column of the entity"
        ))
    })
}

fn refuse(condition: bool, field: &str, message: &str) -> Result<(), AppErr> {
    if condition {
        Err(rejected(field, message))
    } else {
        Ok(())
    }
}

pub(super) fn rejected(field: &str, message: &str) -> AppErr {
    AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, message.to_owned())
        .with_code(kxed_core::VALIDATION_FAILED)
        .with_violation(FieldViolation::new(
            field,
            "not_allowed",
            message.to_owned(),
        ))
}
