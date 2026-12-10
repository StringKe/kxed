use super::{ColumnIndex, TargetColumn};
use cedar_policy::pst::{BinaryOp, Clause, Expr as PstExpr, Literal, UnaryOp, Var};
use cedar_policy::Policy;
use kxed_core::auth::{AttrType, AttrValue, AuthzError, EntityUid, FilterExpr, FilterOp};

pub(super) fn translate_residual_policy(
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
            Clause::Unless(expr) => {
                exprs.push(FilterExpr::negate(translate_bool_expr(expr, cols)?))
            }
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
        (
            TargetColumn::Scalar {
                attr_type: AttrType::String,
                ..
            },
            LiteralVal::String(s),
        ) => Ok(Some(AttrValue::String(s.clone()))),
        (
            TargetColumn::Scalar {
                attr_type: AttrType::Long,
                ..
            },
            LiteralVal::Long(n),
        ) => Ok(Some(AttrValue::Int(*n))),
        (
            TargetColumn::Scalar {
                attr_type: AttrType::Bool,
                ..
            },
            LiteralVal::Bool(b),
        ) => Ok(Some(AttrValue::Bool(*b))),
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
    let (col, lit, effective_op) = if let (Some(col), Some(lit)) =
        (extract_target_column(left, cols)?, extract_literal(right))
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
            AuthzError::FilterTranslation(format!("set contains non-literal element: `{item:?}`"))
        })?;
        if let Some(val) = literal_to_attr_value(col, &lit)? {
            values.push(val);
        }
    }

    Ok(FilterExpr::in_values(col.column_name(), values))
}
