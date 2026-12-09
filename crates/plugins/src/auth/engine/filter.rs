//! 单一内部隔离模块：封装全部 `cedar_policy::tpe` / `pst` 细节。
//!
//! 职责：
//! 1. 通过 Cedar TPE 部分求值，将策略残差严格白名单翻译为 [`kxed_core::auth::FilterPlan`]；
//! 2. 将 [`kxed_core::auth::FilterPlan`] 翻译为 `sea_query::Condition`（供 ORM 下推 SQL `WHERE`）。
//!
//! 安全不变量（fail-closed）：
//! - `error_forbids` 或 `error_permits` 非空立即报错拒绝；
//! - 任何未列入白名单的表达式（`ResidualError`、`Unknown`、`Like`、嵌套 `HasAttr`、实体 `in` 闭包、
//!   未注册列等）一律返回 `Err(AuthzError::FilterTranslation(...))`，绝不降级为空条件放行。

use crate::auth::engine::store::{
    build_cedar_context, build_cedar_entities, parse_action_uid, to_cedar_uid, StoredEntity,
};
use cedar_policy::pst::{BinaryOp, Clause, Expr as PstExpr, Literal, UnaryOp, Var};
use cedar_policy::{
    Decision, EntityTypeName, PartialEntities, PartialEntityUid, PartialRequest, Policy,
    PolicyId, PolicySet, Schema,
};
use kxed_core::auth::{
    AttrType, AttrValue, AuthzError, ColumnMapping, EntityUid, FilterExpr, FilterOp, FilterPlan,
    FilterRequest,
};
use std::collections::HashMap;
use std::str::FromStr;

/// 执行 Cedar TPE 部分求值并将残差翻译为 [`FilterPlan`]。
pub(crate) fn compile_filter_plan(
    schema: &Schema,
    policy_set: &PolicySet,
    policy_names: &HashMap<PolicyId, String>,
    request: &FilterRequest,
    stored_entities: &[StoredEntity],
) -> Result<FilterPlan, AuthzError> {
    let principal_uid = to_cedar_uid(&request.principal)?;
    let action_uid = parse_action_uid(&request.action)?;
    let res_type_name = EntityTypeName::from_str(&request.resource_type).map_err(|err| {
        AuthzError::InvalidEntityUid(format!(
            "invalid resource type `{}`: {err}",
            request.resource_type
        ))
    })?;

    let context = build_cedar_context(&request.context, &request.action, Some((schema, &action_uid)))?;
    let partial_req = PartialRequest::new(
        PartialEntityUid::from_concrete(principal_uid),
        action_uid,
        PartialEntityUid::new(res_type_name, None),
        Some(context),
        schema,
    )
    .map_err(|err| AuthzError::FilterTranslation(format!("failed to build PartialRequest: {err}")))?;

    let concrete_entities = build_cedar_entities(stored_entities, Some(schema))?;
    let partial_entities = PartialEntities::from_concrete(concrete_entities, schema).map_err(|err| {
        AuthzError::FilterTranslation(format!("failed to build PartialEntities: {err}"))
    })?;

    let tpe_resp = policy_set
        .tpe(&partial_req, &partial_entities, schema)
        .map_err(|err| AuthzError::FilterTranslation(format!("TPE evaluation failed: {err}")))?;

    // 1. 严格 fail-closed：error_forbids 或 error_permits 非空立即拒绝。
    let error_forbids: Vec<String> = tpe_resp
        .error_forbids()
        .map(|id| display_policy_id(policy_names, id))
        .collect();
    if !error_forbids.is_empty() {
        return Err(AuthzError::FilterTranslation(format!(
            "forbid policy errored during TPE (fail-closed): [{}]",
            error_forbids.join(", ")
        )));
    }
    let error_permits: Vec<String> = tpe_resp
        .error_permits()
        .map(|id| display_policy_id(policy_names, id))
        .collect();
    if !error_permits.is_empty() {
        return Err(AuthzError::FilterTranslation(format!(
            "permit policy errored during TPE (fail-closed): [{}]",
            error_permits.join(", ")
        )));
    }

    // 2. 静态结论短路。
    if let Some(decision) = tpe_resp.decision() {
        return match decision {
            Decision::Allow => Ok(FilterPlan::AllowAll),
            Decision::Deny => Ok(FilterPlan::DenyAll),
        };
    }

    // 3. 恒真 forbid 立即全拒。
    if tpe_resp.true_forbids().next().is_some() {
        return Ok(FilterPlan::DenyAll);
    }

    // 4. 构建列映射索引。
    let col_index = ColumnIndex::from_mappings(&request.resource_type, &request.column_mappings);
    let has_true_permit = tpe_resp.true_permits().next().is_some();

    let mut permit_exprs = Vec::new();
    if !has_true_permit {
        for pid in tpe_resp.residual_permits() {
            let policy = tpe_resp.get_policy(pid).ok_or_else(|| {
                AuthzError::FilterTranslation(format!("missing residual permit policy `{pid}`"))
            })?;
            permit_exprs.push(translate_residual_policy(&policy, &col_index)?);
        }
    }

    let mut forbid_exprs = Vec::new();
    for pid in tpe_resp.residual_forbids() {
        let policy = tpe_resp.get_policy(pid).ok_or_else(|| {
            AuthzError::FilterTranslation(format!("missing residual forbid policy `{pid}`"))
        })?;
        forbid_exprs.push(translate_residual_policy(&policy, &col_index)?);
    }

    if !has_true_permit && permit_exprs.is_empty() {
        return Ok(FilterPlan::DenyAll);
    }

    let combined = match (has_true_permit, forbid_exprs.is_empty()) {
        (true, true) => FilterExpr::Const(true),
        (true, false) => FilterExpr::negate(FilterExpr::or(forbid_exprs)),
        (false, true) => FilterExpr::or(permit_exprs),
        (false, false) => FilterExpr::and([
            FilterExpr::or(permit_exprs),
            FilterExpr::negate(FilterExpr::or(forbid_exprs)),
        ]),
    };

    Ok(FilterPlan::from_expr(combined))
}

fn display_policy_id(names: &HashMap<PolicyId, String>, pid: &PolicyId) -> String {
    names
        .get(pid)
        .cloned()
        .unwrap_or_else(|| pid.to_string())
}

#[derive(Debug, Clone)]
enum TargetColumn {
    PrimaryKey { column: String, entity_type: String },
    Scalar { column: String, attr_type: AttrType },
    EntityRef { column: String, entity_type: String },
}

impl TargetColumn {
    fn column_name(&self) -> &str {
        match self {
            Self::PrimaryKey { column, .. }
            | Self::Scalar { column, .. }
            | Self::EntityRef { column, .. } => column,
        }
    }
}

struct ColumnIndex {
    resource_type: String,
    primary_key: String,
    attrs: HashMap<String, TargetColumn>,
}

impl ColumnIndex {
    fn from_mappings(resource_type: &str, mappings: &[ColumnMapping]) -> Self {
        let mut attrs = HashMap::with_capacity(mappings.len());
        let mut primary_key = "id".to_owned();
        for m in mappings {
            if m.attr_name == "id" {
                primary_key = m.column_name.to_string();
            }
            let target = match &m.attr_type {
                AttrType::Entity(entity_type) => TargetColumn::EntityRef {
                    column: m.column_name.to_string(),
                    entity_type: entity_type.clone(),
                },
                other => TargetColumn::Scalar {
                    column: m.column_name.to_string(),
                    attr_type: other.clone(),
                },
            };
            attrs.insert(m.attr_name.to_string(), target);
        }
        Self {
            resource_type: resource_type.to_owned(),
            primary_key,
            attrs,
        }
    }
}

fn translate_residual_policy(
    policy: &Policy,
    cols: &ColumnIndex,
) -> Result<FilterExpr, AuthzError> {
    let pst_policy = policy.to_pst().map_err(|err| {
        AuthzError::FilterTranslation(format!(
            "failed to convert residual policy `{}` to PST: {err}",
            policy.id()
        ))
    })?;

    let clauses = pst_policy.body().clauses();
    if clauses.is_empty() {
        return Ok(FilterExpr::Const(true));
    }

    let mut exprs = Vec::with_capacity(clauses.len());
    for clause in clauses {
        match clause {
            Clause::When(expr) => exprs.push(translate_bool_expr(expr, cols)?),
            Clause::Unless(expr) => exprs.push(FilterExpr::negate(translate_bool_expr(expr, cols)?)),
        }
    }
    Ok(FilterExpr::and(exprs))
}

fn extract_target_column(
    expr: &PstExpr,
    cols: &ColumnIndex,
) -> Result<Option<TargetColumn>, AuthzError> {
    match expr {
        PstExpr::Var(Var::Resource) => Ok(Some(TargetColumn::PrimaryKey {
            column: cols.primary_key.clone(),
            entity_type: cols.resource_type.clone(),
        })),
        PstExpr::GetAttr { expr: inner, attr } => {
            if matches!(inner.as_ref(), PstExpr::Var(Var::Resource)) {
                let target = cols.attrs.get(attr.as_str()).ok_or_else(|| {
                    AuthzError::FilterTranslation(format!(
                        "resource attribute `resource.{attr}` is not registered in ColumnMapping"
                    ))
                })?;
                Ok(Some(target.clone()))
            } else {
                Ok(None)
            }
        }
        _ => Ok(None),
    }
}

#[derive(Debug, Clone)]
enum LiteralVal {
    Bool(bool),
    Long(i64),
    String(String),
    EntityUid { entity_type: String, id: String },
}

fn extract_literal(expr: &PstExpr) -> Option<LiteralVal> {
    match expr {
        PstExpr::Literal(Literal::Bool(b)) => Some(LiteralVal::Bool(*b)),
        PstExpr::Literal(Literal::Long(n)) => Some(LiteralVal::Long(*n)),
        PstExpr::Literal(Literal::String(s)) => Some(LiteralVal::String(s.to_string())),
        PstExpr::Literal(Literal::EntityUID(uid)) => Some(LiteralVal::EntityUid {
            entity_type: uid.ty.to_string(),
            id: uid.eid.to_string(),
        }),
        _ => None,
    }
}

fn literal_to_attr_value(
    col: &TargetColumn,
    lit: &LiteralVal,
) -> Result<Option<AttrValue>, AuthzError> {
    match (col, lit) {
        (TargetColumn::Scalar { attr_type: AttrType::String, .. }, LiteralVal::String(s)) => {
            Ok(Some(AttrValue::String(s.clone())))
        }
        (TargetColumn::Scalar { attr_type: AttrType::Long, .. }, LiteralVal::Long(n)) => {
            Ok(Some(AttrValue::Int(*n)))
        }
        (TargetColumn::Scalar { attr_type: AttrType::Bool, .. }, LiteralVal::Bool(b)) => {
            Ok(Some(AttrValue::Bool(*b)))
        }
        (
            TargetColumn::EntityRef { entity_type, .. }
            | TargetColumn::PrimaryKey { entity_type, .. },
            LiteralVal::EntityUid {
                entity_type: lit_ty,
                id,
            },
        ) => {
            if entity_type == lit_ty {
                let uid = EntityUid::new(entity_type.clone(), id.clone())?;
                Ok(Some(AttrValue::Entity(uid)))
            } else {
                Ok(None)
            }
        }
        _ => Err(AuthzError::FilterTranslation(format!(
            "incompatible column `{col:?}` and literal `{lit:?}`"
        ))),
    }
}

fn translate_bool_expr(expr: &PstExpr, cols: &ColumnIndex) -> Result<FilterExpr, AuthzError> {
    match expr {
        PstExpr::Literal(Literal::Bool(b)) => Ok(FilterExpr::Const(*b)),

        PstExpr::GetAttr { .. } => {
            if let Some(TargetColumn::Scalar {
                column,
                attr_type: AttrType::Bool,
            }) = extract_target_column(expr, cols)?
            {
                Ok(FilterExpr::eq(column, true))
            } else {
                Err(AuthzError::FilterTranslation(format!(
                    "cannot use non-boolean expression `{expr}` directly as predicate"
                )))
            }
        }

        // `resource has attr` -> `col IS NOT NULL`（仅允许单层属性）。
        PstExpr::HasAttr { expr: inner, attrs } => {
            if matches!(inner.as_ref(), PstExpr::Var(Var::Resource)) && attrs.tail.is_empty() {
                let attr = attrs.head.as_str();
                let target = cols.attrs.get(attr).ok_or_else(|| {
                    AuthzError::FilterTranslation(format!(
                        "`resource has {attr}` references unmapped attribute"
                    ))
                })?;
                Ok(FilterExpr::is_not_null(target.column_name()))
            } else {
                Err(AuthzError::FilterTranslation(format!(
                    "nested or non-resource `has` expression is not translatable: `{expr}`"
                )))
            }
        }

        PstExpr::UnaryOp {
            op: UnaryOp::Not,
            expr: inner,
        } => Ok(FilterExpr::negate(translate_bool_expr(inner, cols)?)),

        PstExpr::BinaryOp { op, left, right } => translate_binary_op(*op, left, right, cols),

        other => Err(AuthzError::FilterTranslation(format!(
            "unsupported residual AST node (fail-closed): `{other:?}`"
        ))),
    }
}

fn translate_binary_op(
    op: BinaryOp,
    left: &PstExpr,
    right: &PstExpr,
    cols: &ColumnIndex,
) -> Result<FilterExpr, AuthzError> {
    match op {
        BinaryOp::And => Ok(FilterExpr::and([
            translate_bool_expr(left, cols)?,
            translate_bool_expr(right, cols)?,
        ])),
        BinaryOp::Or => Ok(FilterExpr::or([
            translate_bool_expr(left, cols)?,
            translate_bool_expr(right, cols)?,
        ])),
        BinaryOp::Eq
        | BinaryOp::NotEq
        | BinaryOp::Less
        | BinaryOp::LessEq
        | BinaryOp::Greater
        | BinaryOp::GreaterEq => translate_comparison(op, left, right, cols),

        BinaryOp::Contains => {
            let col = extract_target_column(right, cols)?.ok_or_else(|| {
                AuthzError::FilterTranslation(format!(
                    "`contains` argument must be a mapped resource column, got `{right:?}`"
                ))
            })?;
            translate_col_in_set(&col, left)
        }

        BinaryOp::In => {
            if let (Some(col @ TargetColumn::Scalar { .. }), PstExpr::Set(_)) =
                (extract_target_column(left, cols)?, right)
            {
                translate_col_in_set(&col, right)
            } else {
                Err(AuthzError::FilterTranslation(format!(
                    "unsupported `in` expression (entity hierarchy closure cannot be pushed down): `{left:?} in {right:?}`"
                )))
            }
        }

        other => Err(AuthzError::FilterTranslation(format!(
            "unsupported binary operator `{other:?}` in residual"
        ))),
    }
}

fn translate_comparison(
    op: BinaryOp,
    left: &PstExpr,
    right: &PstExpr,
    cols: &ColumnIndex,
) -> Result<FilterExpr, AuthzError> {
    let (col, lit, effective_op) =
        if let (Some(col), Some(lit)) = (extract_target_column(left, cols)?, extract_literal(right))
        {
            (col, lit, op)
        } else if let (Some(lit), Some(col)) =
            (extract_literal(left), extract_target_column(right, cols)?)
        {
            let flipped = match op {
                BinaryOp::Eq => BinaryOp::Eq,
                BinaryOp::NotEq => BinaryOp::NotEq,
                BinaryOp::Less => BinaryOp::Greater,
                BinaryOp::LessEq => BinaryOp::GreaterEq,
                BinaryOp::Greater => BinaryOp::Less,
                BinaryOp::GreaterEq => BinaryOp::LessEq,
                _ => unreachable!(),
            };
            (col, lit, flipped)
        } else {
            return Err(AuthzError::FilterTranslation(format!(
                "comparison must be between mapped column and literal: `{left:?}` {op:?} `{right:?}`"
            )));
        };

    let val_opt = literal_to_attr_value(&col, &lit)?;
    let Some(val) = val_opt else {
        return match effective_op {
            BinaryOp::Eq => Ok(FilterExpr::Const(false)),
            BinaryOp::NotEq => Ok(FilterExpr::Const(true)),
            _ => Err(AuthzError::FilterTranslation(
                "ordering comparison between mismatched entity types is disallowed".to_owned(),
            )),
        };
    };

    let filter_op = match effective_op {
        BinaryOp::Eq => FilterOp::Eq,
        BinaryOp::NotEq => FilterOp::Ne,
        BinaryOp::Less => FilterOp::Lt,
        BinaryOp::LessEq => FilterOp::Lte,
        BinaryOp::Greater => FilterOp::Gt,
        BinaryOp::GreaterEq => FilterOp::Gte,
        _ => unreachable!(),
    };
    Ok(FilterExpr::compare(col.column_name(), filter_op, val))
}

fn translate_col_in_set(col: &TargetColumn, set_expr: &PstExpr) -> Result<FilterExpr, AuthzError> {
    let PstExpr::Set(items) = set_expr else {
        return Err(AuthzError::FilterTranslation(format!(
            "set membership requires a literal set, got `{set_expr:?}`"
        )));
    };

    let mut values = Vec::with_capacity(items.len());
    for item in items {
        let lit = extract_literal(item).ok_or_else(|| {
            AuthzError::FilterTranslation(format!(
                "set contains non-literal element: `{item:?}`"
            ))
        })?;
        if let Some(val) = literal_to_attr_value(col, &lit)? {
            values.push(val);
        }
    }

    Ok(FilterExpr::in_values(col.column_name(), values))
}

/// 面向 SeaORM / `sea_query` 的三态 SQL 过滤计划。
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"), test))]
#[derive(Debug, Clone)]
pub enum SqlFilterPlan {
    AlwaysAllow,
    AlwaysDeny,
    Condition(sea_orm::sea_query::Condition),
}

/// 将 [`FilterPlan`] 翻译为 [`SqlFilterPlan`]（`sea_query::Condition`）。
///
/// 对可空列（`nullable == true`）上的 `!=` 显式保留 SQL `NULL` 一致性。
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"), test))]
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

#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"), test))]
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

#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"), test))]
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
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"), test))]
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
