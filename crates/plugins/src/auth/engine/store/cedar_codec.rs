use super::StoredEntity;
use crate::auth::engine::schema::EntitySchemaProjection;
use cedar_policy::{
    Context, Entities, Entity, EntityId, EntityTypeName, EntityUid as CedarEntityUid,
    RestrictedExpression, Schema,
};
use kxed_core::auth::{AttrValue, AuthContext, AuthzError, EntityUid};
use std::collections::{HashMap, HashSet};
use std::str::FromStr;

/// 将 `kxed_core::auth::EntityUid` 转为 `cedar_policy::EntityUid`。
pub(crate) fn to_cedar_uid(uid: &EntityUid) -> Result<CedarEntityUid, AuthzError> {
    let ty = EntityTypeName::from_str(uid.entity_type()).map_err(|err| {
        AuthzError::InvalidEntityUid(format!(
            "invalid Cedar entity type `{}`: {err}",
            uid.entity_type()
        ))
    })?;
    let id = EntityId::from_str(uid.id()).map_err(|err| {
        AuthzError::InvalidEntityUid(format!("invalid Cedar entity id `{}`: {err}", uid.id()))
    })?;
    Ok(CedarEntityUid::from_type_name_and_id(ty, id))
}

/// 将 `action` 字符串解析为 `cedar_policy::EntityUid`。
/// 支持标准 Cedar UID（`Ns::Action::"Op"`）、命名空间动作（`Ns::Op`）与裸动作名（`Op`）。
pub(crate) fn parse_action_uid(action: &str) -> Result<CedarEntityUid, AuthzError> {
    if action.contains("::\"") {
        return CedarEntityUid::from_str(action).map_err(|err| {
            AuthzError::InvalidEntityUid(format!("invalid Cedar action `{action}`: {err}"))
        });
    }
    if let Some((ns, name)) = action.rsplit_once("::") {
        let ty_str = if ns == "Action" || ns.ends_with("::Action") {
            ns.to_owned()
        } else {
            format!("{ns}::Action")
        };
        let ty = EntityTypeName::from_str(&ty_str).map_err(|err| {
            AuthzError::InvalidEntityUid(format!("invalid action namespace `{ns}`: {err}"))
        })?;
        let id = EntityId::from_str(name).map_err(|err| {
            AuthzError::InvalidEntityUid(format!("invalid action name `{name}`: {err}"))
        })?;
        return Ok(CedarEntityUid::from_type_name_and_id(ty, id));
    }
    let ty = EntityTypeName::from_str("Action").expect("Action is valid");
    let id = EntityId::from_str(action).map_err(|err| {
        AuthzError::InvalidEntityUid(format!("invalid action name `{action}`: {err}"))
    })?;
    Ok(CedarEntityUid::from_type_name_and_id(ty, id))
}

/// 将 `kxed_core::auth::AttrValue` 转为 `cedar_policy::RestrictedExpression`。
pub(crate) fn attr_to_restricted_expr(
    val: &AttrValue,
) -> Result<Option<RestrictedExpression>, AuthzError> {
    match val {
        AttrValue::Null => Ok(None),
        AttrValue::Bool(b) => Ok(Some(RestrictedExpression::new_bool(*b))),
        AttrValue::Int(n) => Ok(Some(RestrictedExpression::new_long(*n))),
        AttrValue::String(s) => Ok(Some(RestrictedExpression::new_string(s.clone()))),
        AttrValue::Entity(uid) => Ok(Some(RestrictedExpression::new_entity_uid(to_cedar_uid(
            uid,
        )?))),
        AttrValue::Set(items) => {
            let mut exprs = Vec::with_capacity(items.len());
            for item in items {
                if let Some(expr) = attr_to_restricted_expr(item)? {
                    exprs.push(expr);
                }
            }
            Ok(Some(RestrictedExpression::new_set(exprs)))
        }
    }
}

/// 将加载出的 `StoredEntity` 列表按当前 Schema 投影后构造为 `cedar_policy::Entities`：
/// 仅保留声明的实体类型、合法父级关系与已声明属性，并执行完整的 Cedar Schema 严格校验。
pub(crate) fn build_cedar_entities(
    stored: &[StoredEntity],
    schema: Option<&Schema>,
    projection: Option<&EntitySchemaProjection>,
) -> Result<Entities, AuthzError> {
    let fallback_types: Option<HashSet<&EntityTypeName>> = match (projection, schema) {
        (None, Some(s)) => Some(s.entity_types().collect()),
        _ => None,
    };
    let mut cedar_entities = Vec::with_capacity(stored.len());
    for item in stored {
        let uid = to_cedar_uid(&item.uid)?;
        let ty = uid.type_name();
        let spec = if let Some(proj) = projection {
            let Some(spec) = proj.get(ty) else {
                continue;
            };
            Some(spec)
        } else {
            if let Some(known) = fallback_types.as_ref() {
                if !known.contains(ty) {
                    continue;
                }
            }
            None
        };
        // 仅将参与 Cedar 求值的强类型 `attrs` 传入 Cedar 实体；
        // `metadata_json` 专用于展示/辅助信息，绝不进入 Cedar 实体属性或策略求值。
        let mut attrs = HashMap::with_capacity(item.attrs.len());
        for (k, v) in &item.attrs {
            if let Some(spec) = spec {
                if !spec.declared_attrs.contains(k) {
                    continue;
                }
            }
            if let Some(expr) = attr_to_restricted_expr(v)? {
                attrs.insert(k.clone(), expr);
            }
        }
        let fallback_ancestors: Option<HashSet<&EntityTypeName>> = match (spec, schema) {
            (None, Some(s)) => s.ancestors(ty).map(Iterator::collect),
            _ => None,
        };
        let mut parents = HashSet::with_capacity(item.parents.len());
        for p in &item.parents {
            let parent_uid = to_cedar_uid(p)?;
            let parent_ty = parent_uid.type_name();
            if let Some(proj) = projection {
                if !proj.contains_type(parent_ty) {
                    continue;
                }
            }
            if let Some(spec) = spec {
                if !spec.allowed_parents.contains(parent_ty) {
                    continue;
                }
            } else {
                if let Some(known) = fallback_types.as_ref() {
                    if !known.contains(parent_ty) {
                        continue;
                    }
                }
                if let Some(allowed) = fallback_ancestors.as_ref() {
                    if !allowed.contains(parent_ty) {
                        continue;
                    }
                }
            }
            parents.insert(parent_uid);
        }
        let entity = Entity::new(uid, attrs, parents).map_err(|err| {
            AuthzError::Internal(format!("failed to construct Cedar entity: {err}"))
        })?;
        cedar_entities.push(entity);
    }
    Entities::from_entities(cedar_entities, schema).map_err(|err| {
        AuthzError::Schema(format!("Cedar entities failed schema validation: {err}"))
    })
}

/// 将 `AuthContext` 与当前 `action_id` 转为 `cedar_policy::Context`。
pub(crate) fn build_cedar_context(
    auth_ctx: &AuthContext,
    action_id: &str,
    schema_action: Option<(&Schema, &CedarEntityUid)>,
) -> Result<Context, AuthzError> {
    let mut map: HashMap<String, RestrictedExpression> = HashMap::new();
    map.insert(
        "action_id".to_owned(),
        RestrictedExpression::new_string(action_id.to_owned()),
    );
    map.insert(
        "is_restricted_token".to_owned(),
        RestrictedExpression::new_bool(auth_ctx.is_restricted_token),
    );
    let abilities: Vec<RestrictedExpression> = auth_ctx
        .token_abilities
        .iter()
        .map(|s| RestrictedExpression::new_string(s.clone()))
        .collect();
    map.insert(
        "token_abilities".to_owned(),
        RestrictedExpression::new_set(abilities),
    );
    map.insert(
        "is_cookie_session".to_owned(),
        RestrictedExpression::new_bool(auth_ctx.is_cookie_session),
    );

    if let Some(tenant) = &auth_ctx.tenant {
        map.insert(
            "tenant".to_owned(),
            RestrictedExpression::new_string(tenant.clone()),
        );
    }
    if let Some(recent) = &auth_ctx.recent_auth {
        let mut rec = HashMap::new();
        rec.insert(
            "verified".to_owned(),
            RestrictedExpression::new_bool(recent.verified),
        );
        rec.insert(
            "age_secs".to_owned(),
            RestrictedExpression::new_long(recent.age_secs.min(i64::MAX as u64) as i64),
        );
        rec.insert(
            "factor".to_owned(),
            RestrictedExpression::new_string(recent.factor.clone()),
        );
        let rec_expr = RestrictedExpression::new_record(rec).map_err(|err| {
            AuthzError::Internal(format!("failed to build recent_auth context record: {err}"))
        })?;
        map.insert("recent_auth".to_owned(), rec_expr);
    }
    if let Some(impersonator) = &auth_ctx.impersonator {
        map.insert(
            "impersonator".to_owned(),
            RestrictedExpression::new_string(impersonator.to_string()),
        );
    }
    if let Some(on_behalf_of) = &auth_ctx.on_behalf_of {
        map.insert(
            "on_behalf_of".to_owned(),
            RestrictedExpression::new_entity_uid(to_cedar_uid(on_behalf_of)?),
        );
    }
    if let Some(scheme) = &auth_ctx.auth_scheme {
        map.insert(
            "auth_scheme".to_owned(),
            RestrictedExpression::new_string(scheme.clone()),
        );
    }
    if let Some(ip) = auth_ctx.client_ip {
        map.insert(
            "client_ip".to_owned(),
            RestrictedExpression::new_string(ip.to_string()),
        );
    }
    if let Some(cred_id) = &auth_ctx.credential_id {
        map.insert(
            "credential_id".to_owned(),
            RestrictedExpression::new_string(cred_id.clone()),
        );
    }
    if let Some(req_id) = &auth_ctx.request_id {
        map.insert(
            "request_id".to_owned(),
            RestrictedExpression::new_string(req_id.clone()),
        );
    }
    if let Some(reason) = &auth_ctx.system_call_reason {
        map.insert(
            "system_call_reason".to_owned(),
            RestrictedExpression::new_string(reason.clone()),
        );
    }
    // `auth_ctx.metadata` 专用于请求辅助元数据，绝不扁平化进 Cedar Context 顶层属性。

    let ctx = Context::from_pairs(map)
        .map_err(|err| AuthzError::Schema(format!("invalid Cedar context: {err}")))?;
    match schema_action {
        Some((schema, action_uid)) => {
            let json_val = ctx.to_json_value().map_err(|err| {
                AuthzError::Schema(format!("serialize Cedar context failed: {err}"))
            })?;
            Context::from_json_value(json_val, Some((schema, action_uid))).map_err(|err| {
                AuthzError::Schema(format!("Cedar context schema validation failed: {err}"))
            })
        }
        None => Ok(ctx),
    }
}
