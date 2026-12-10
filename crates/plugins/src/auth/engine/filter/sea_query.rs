use kxed_core::auth::{AttrValue, AuthzError, ColumnMapping, FilterExpr, FilterOp, FilterPlan};
use std::collections::HashMap;

/// 面向 SeaORM / `sea_query` 的三态 SQL 过滤计划。
#[derive(Debug, Clone)]
pub enum SqlFilterPlan {
    AlwaysAllow,
    AlwaysDeny,
    Condition(sea_orm::sea_query::Condition),
}

/// 将 [`FilterPlan`] 翻译为 [`SqlFilterPlan`]（`sea_query::Condition`）。
/// 对可空列（`nullable == true`）上的 `!=` 显式保留 SQL `NULL` 一致性。
pub fn filter_plan_to_sea_query(
    plan: &FilterPlan,
    mappings: &[ColumnMapping],
) -> Result<SqlFilterPlan, AuthzError> {
    let nullable_cols: HashMap<&str, bool> = mappings
        .iter()
        .map(|m| (m.column_name.as_ref(), m.nullable))
        .collect();
    match plan {
        FilterPlan::AllowAll => Ok(SqlFilterPlan::AlwaysAllow),
        FilterPlan::DenyAll => Ok(SqlFilterPlan::AlwaysDeny),
        FilterPlan::Filter(expr) => {
            let cond = filter_expr_to_sea_query(expr, &nullable_cols)?;
            Ok(SqlFilterPlan::Condition(cond))
        }
    }
}

fn attr_value_to_sea_value(val: &AttrValue) -> Result<sea_orm::sea_query::Value, AuthzError> {
    use sea_orm::sea_query::Value as SeaValue;
    match val {
        AttrValue::Bool(b) => Ok(SeaValue::from(*b)),
        AttrValue::Int(n) => Ok(SeaValue::from(*n)),
        AttrValue::String(s) => Ok(SeaValue::from(s.clone())),
        AttrValue::Entity(uid) => Ok(SeaValue::from(uid.id().to_owned())),
        AttrValue::Set(_) | AttrValue::Null => Err(AuthzError::FilterTranslation(format!(
            "cannot bind non-scalar value `{val:?}` to SQL parameter"
        ))),
    }
}

fn filter_expr_to_sea_query(
    expr: &FilterExpr,
    nullable_cols: &HashMap<&str, bool>,
) -> Result<sea_orm::sea_query::Condition, AuthzError> {
    use sea_orm::sea_query::{Alias, Condition, Expr, ExprTrait};

    match expr {
        FilterExpr::Const(b) => Ok(Condition::all().add(Expr::val(*b))),
        FilterExpr::IsNotNull { column } => {
            Ok(Condition::all().add(Expr::col(Alias::new(column)).is_not_null()))
        }
        FilterExpr::Compare { column, op, value } => {
            let sea_val = attr_value_to_sea_value(value)?;
            let col = Expr::col(Alias::new(column));
            match op {
                FilterOp::Eq => Ok(Condition::all().add(col.eq(sea_val))),
                FilterOp::Ne => {
                    let is_nullable = nullable_cols.get(column.as_str()).copied().unwrap_or(false);
                    if is_nullable {
                        Ok(Condition::any()
                            .add(Expr::col(Alias::new(column)).is_null())
                            .add(col.ne(sea_val)))
                    } else {
                        Ok(Condition::all().add(col.ne(sea_val)))
                    }
                }
                FilterOp::Lt => Ok(Condition::all().add(col.lt(sea_val))),
                FilterOp::Lte => Ok(Condition::all().add(col.lte(sea_val))),
                FilterOp::Gt => Ok(Condition::all().add(col.gt(sea_val))),
                FilterOp::Gte => Ok(Condition::all().add(col.gte(sea_val))),
            }
        }
        FilterExpr::In { column, values } => {
            if values.is_empty() {
                return Ok(Condition::all().add(Expr::val(false)));
            }
            let mut sea_values = Vec::with_capacity(values.len());
            for v in values {
                sea_values.push(attr_value_to_sea_value(v)?);
            }
            Ok(Condition::all().add(Expr::col(Alias::new(column)).is_in(sea_values)))
        }
        FilterExpr::And(items) => {
            if items.is_empty() {
                return Ok(Condition::all().add(Expr::val(true)));
            }
            let mut all = Condition::all();
            for item in items {
                all = all.add(filter_expr_to_sea_query(item, nullable_cols)?);
            }
            Ok(all)
        }
        FilterExpr::Or(items) => {
            if items.is_empty() {
                return Ok(Condition::all().add(Expr::val(false)));
            }
            let mut any = Condition::any();
            for item in items {
                any = any.add(filter_expr_to_sea_query(item, nullable_cols)?);
            }
            Ok(any)
        }
        FilterExpr::Not(inner) => negate_filter_expr_to_sea_query(inner, nullable_cols),
    }
}

/// 将 `NOT (expr)` 按德摩根定律下推到原子谓词，消除可空列在 SQL 三值逻辑（3VL）下
/// `NOT (UNKNOWN) = UNKNOWN` 吞行及 `NOT (col != v)` 重复叠加 `IS NULL` 的语义偏差。
fn negate_filter_expr_to_sea_query(
    inner: &FilterExpr,
    nullable_cols: &HashMap<&str, bool>,
) -> Result<sea_orm::sea_query::Condition, AuthzError> {
    use sea_orm::sea_query::{Alias, Condition, Expr, ExprTrait};

    match inner {
        FilterExpr::Const(b) => Ok(Condition::all().add(Expr::val(!b))),
        FilterExpr::Not(double) => filter_expr_to_sea_query(double, nullable_cols),
        FilterExpr::IsNotNull { column } => {
            Ok(Condition::all().add(Expr::col(Alias::new(column)).is_null()))
        }
        FilterExpr::And(items) => {
            if items.is_empty() {
                return Ok(Condition::all().add(Expr::val(false)));
            }
            let mut any = Condition::any();
            for item in items {
                any = any.add(negate_filter_expr_to_sea_query(item, nullable_cols)?);
            }
            Ok(any)
        }
        FilterExpr::Or(items) => {
            if items.is_empty() {
                return Ok(Condition::all().add(Expr::val(true)));
            }
            let mut all = Condition::all();
            for item in items {
                all = all.add(negate_filter_expr_to_sea_query(item, nullable_cols)?);
            }
            Ok(all)
        }
        FilterExpr::Compare { column, op, value } => {
            let is_nullable = nullable_cols.get(column.as_str()).copied().unwrap_or(false);
            let sea_val = attr_value_to_sea_value(value)?;
            let col = Expr::col(Alias::new(column));
            match op {
                FilterOp::Eq => {
                    if is_nullable {
                        Ok(Condition::any()
                            .add(Expr::col(Alias::new(column)).is_null())
                            .add(col.ne(sea_val)))
                    } else {
                        Ok(Condition::all().add(col.ne(sea_val)))
                    }
                }
                // `col != v` 对可空列已含 `col IS NULL`，其逻辑取反为 `col IS NOT NULL AND col = v`（即 `col = v`）。
                FilterOp::Ne => Ok(Condition::all().add(col.eq(sea_val))),
                FilterOp::Lt | FilterOp::Lte | FilterOp::Gt | FilterOp::Gte => {
                    let inner_cond = filter_expr_to_sea_query(inner, nullable_cols)?;
                    if is_nullable {
                        Ok(Condition::any()
                            .add(Expr::col(Alias::new(column)).is_null())
                            .add(inner_cond.not()))
                    } else {
                        Ok(inner_cond.not())
                    }
                }
            }
        }
        FilterExpr::In { column, values } => {
            if values.is_empty() {
                return Ok(Condition::all().add(Expr::val(true)));
            }
            let is_nullable = nullable_cols.get(column.as_str()).copied().unwrap_or(false);
            let inner_cond = filter_expr_to_sea_query(inner, nullable_cols)?;
            if is_nullable {
                Ok(Condition::any()
                    .add(Expr::col(Alias::new(column)).is_null())
                    .add(inner_cond.not()))
            } else {
                Ok(inner_cond.not())
            }
        }
    }
}
