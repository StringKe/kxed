//! 内部隔离模块：封装 `cedar_policy::tpe` / `pst` 残差翻译与 `sea_query` 下推。
//! 全程坚持 fail-closed，任何求值错误或未白名单表达式一律返回 `FilterTranslation` 错误。

#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"), test))]
mod sea_query;
mod translate;

#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"), test))]
pub use sea_query::{filter_plan_to_sea_query, SqlFilterPlan};

use crate::auth::engine::schema::EntitySchemaProjection;
use crate::auth::engine::store::{
    build_cedar_context, build_cedar_entities, parse_action_uid, to_cedar_uid, StoredEntity,
};
use cedar_policy::{
    Decision, EntityTypeName, PartialEntities, PartialEntityUid, PartialRequest, PolicyId,
    PolicySet, Schema,
};
use kxed_core::auth::{AttrType, AuthzError, ColumnMapping, FilterExpr, FilterPlan, FilterRequest};
use std::collections::HashMap;
use std::str::FromStr;
use translate::translate_residual_policy;

/// 执行 Cedar TPE 部分求值并将残差翻译为 [`FilterPlan`]。
pub(crate) fn compile_filter_plan(
    schema: &Schema,
    entity_projection: Option<&EntitySchemaProjection>,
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

    let context = build_cedar_context(
        &request.context,
        &request.action,
        Some((schema, &action_uid)),
    )?;
    let partial_req = PartialRequest::new(
        PartialEntityUid::from_concrete(principal_uid),
        action_uid,
        PartialEntityUid::new(res_type_name, None),
        Some(context),
        schema,
    )
    .map_err(|err| {
        AuthzError::FilterTranslation(format!("failed to build PartialRequest: {err}"))
    })?;

    let concrete_entities = build_cedar_entities(stored_entities, Some(schema), entity_projection)?;
    let partial_entities =
        PartialEntities::from_concrete(concrete_entities, schema).map_err(|err| {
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
    names.get(pid).cloned().unwrap_or_else(|| pid.to_string())
}

#[derive(Debug, Clone)]
pub(super) enum TargetColumn {
    PrimaryKey { column: String, entity_type: String },
    Scalar { column: String, attr_type: AttrType },
    EntityRef { column: String, entity_type: String },
}

impl TargetColumn {
    pub(super) fn column_name(&self) -> &str {
        match self {
            Self::PrimaryKey { column, .. }
            | Self::Scalar { column, .. }
            | Self::EntityRef { column, .. } => column,
        }
    }
}

pub(super) struct ColumnIndex {
    pub(super) resource_type: String,
    pub(super) primary_key: String,
    pub(super) attrs: HashMap<String, TargetColumn>,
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
