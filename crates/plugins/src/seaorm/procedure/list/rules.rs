//! `ListInput::filter_rules` 的白名单校验与结构化 SQL 条件生成。

use super::ListSpec;
use super::allowlist::{column_of, refuse, rejected};
use super::filter_spec::{FilterColumnSpec, FilterSpecKind, find_spec};
use super::values::{
    between_condition, contains_like, in_expr, prefix_like, range_op_expr, require_many,
    require_scalar, require_text,
};
use kxed_core::AppErr;
use kxed_runtime::procedure::{FilterMatch, FilterOp, FilterRule, ListInput};
use sea_orm::{ColumnTrait, Condition, EntityTrait};
use std::str::FromStr;

pub(super) fn build_filter_rules<E: EntityTrait>(
    spec: &ListSpec,
    input: &ListInput,
) -> Result<Option<Condition>, AppErr>
where
    E::Column: FromStr,
{
    refuse(
        input.filter_rules.len() > spec.max_filter_rules,
        "filter_rules",
        &format!("at most {} filter rules are allowed", spec.max_filter_rules),
    )?;
    if input.filter_match == FilterMatch::Any {
        refuse(
            !spec.allow_filter_or || spec.strict_index,
            "filter_match",
            "OR filter combination is not allowed on this list",
        )?;
    }
    if input.filter_rules.is_empty() {
        return Ok(None);
    }
    let mut group = match input.filter_match {
        FilterMatch::All => Condition::all(),
        FilterMatch::Any => Condition::any(),
    };
    for rule in &input.filter_rules {
        group = group.add(rule_condition::<E>(spec, input.filter_match, rule)?);
    }
    Ok(Some(group))
}

fn rule_condition<E: EntityTrait>(
    spec: &ListSpec,
    filter_match: FilterMatch,
    rule: &FilterRule,
) -> Result<Condition, AppErr>
where
    E::Column: FromStr,
{
    let col_spec = find_spec(spec.filter_specs, &rule.field);
    let kind = if let Some(col_spec) = col_spec {
        ensure_spec_allowed(spec, col_spec, "filter_rules")?;
        refuse(
            spec.strict_index && rule.op == FilterOp::Contains,
            "filter_rules",
            "contains filter is not allowed in strict index mode",
        )?;
        refuse(
            !col_spec.allows_op(rule.op),
            "filter_rules",
            &format!("`{}` does not allow `{}`", rule.field, rule.op.as_str()),
        )?;
        refuse(
            filter_match == FilterMatch::Any && !col_spec.allow_or,
            "filter_match",
            &format!("`{}` does not allow OR filter combination", rule.field),
        )?;
        Some(col_spec.kind)
    } else if !spec.strict_index && spec.filter.contains(&rule.field.as_str()) {
        refuse(
            !matches!(rule.op, FilterOp::Eq | FilterOp::In),
            "filter_rules",
            &format!("`{}` only allows eq and in", rule.field),
        )?;
        None
    } else {
        return Err(rejected(
            "filter_rules",
            &format!("`{}` is not listed for filter_rules", rule.field),
        ));
    };
    let column = column_of::<E>(&rule.field, "filter_rules")?;
    let is_date = kind == Some(FilterSpecKind::DateRange);
    let expr = match rule.op {
        FilterOp::Eq => column.eq(require_scalar(rule.value.as_ref(), "filter_rules")?),
        FilterOp::Ne => column.ne(require_scalar(rule.value.as_ref(), "filter_rules")?),
        FilterOp::In | FilterOp::NotIn => {
            let items = require_many(rule.value.as_ref(), "filter_rules")?;
            in_expr(column, &items, rule.op == FilterOp::NotIn, "filter_rules")?
        }
        FilterOp::Gt | FilterOp::Gte | FilterOp::Lt | FilterOp::Lte => {
            range_op_expr(column, rule.op, rule.value.as_ref(), is_date)?
        }
        FilterOp::Between => return between_condition(column, rule, is_date),
        FilterOp::Prefix => prefix_like(column, require_text(rule.value.as_ref(), "filter_rules")?),
        FilterOp::Contains => {
            contains_like(column, require_text(rule.value.as_ref(), "filter_rules")?)
        }
        FilterOp::IsNull | FilterOp::IsNotNull => {
            refuse(
                rule.value.is_some() || rule.value_to.is_some(),
                "filter_rules",
                "null operator does not accept a value",
            )?;
            if rule.op == FilterOp::IsNull {
                column.is_null()
            } else {
                column.is_not_null()
            }
        }
    };
    Ok(Condition::all().add(expr))
}

pub(super) fn ensure_spec_allowed(
    spec: &ListSpec,
    col_spec: &FilterColumnSpec,
    field: &str,
) -> Result<(), AppErr> {
    refuse(
        spec.strict_index && !col_spec.indexed,
        field,
        &format!(
            "`{}` is not indexed and cannot be filtered in strict index mode",
            col_spec.column
        ),
    )
}
