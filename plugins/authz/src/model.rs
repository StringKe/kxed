use crate::{AuthorizationConfig, ObjectMatch};
use casbin::function_map::{dynamic_to_str, OperatorFunction};
use casbin::rhai::Dynamic;
use casbin::{
    CachedApi, CachedEnforcer, CoreApi, DefaultCache, DefaultModel, MemoryAdapter, MgmtApi,
};
use kxed_core::access::permission_matches;
use kxed_core::plugin::{PluginError, PluginResult};
use kxed_core::GuardName;
use std::collections::BTreeMap;

/// `r.roles` 与 `r.perms` 是 `GuardAccess` 给出的角色与权限，以换行连接；grant 名不含空白。
const DOMAIN_RBAC_MODEL: &str = r#"
[request_definition]
r = sub, dom, obj, act, roles, perms

[policy_definition]
p = kind, sub, dom, obj, act, eft

[role_definition]
g = _, _, _

[policy_effect]
e = some(where (p.eft == allow)) && !some(where (p.eft == deny))

[matchers]
m = (p.dom == "*" || r.dom == p.dom) && ((p.kind == "identity" && r.sub == p.sub) || (p.kind == "role" && r.sub != p.sub && (g(r.sub, p.sub, r.dom) || hasGrant(r.roles, p.sub))) || (p.kind == "permission" && hasPermission(r.perms, p.sub))) && keyMatch(r.obj, p.obj) && (p.act == "*" || r.act == p.act)
"#;

pub(crate) async fn build_enforcers(
    config: &AuthorizationConfig,
    default: &GuardName,
) -> PluginResult<BTreeMap<GuardName, CachedEnforcer>> {
    let mut policies = BTreeMap::<&GuardName, Vec<Vec<String>>>::new();
    for policy in &config.policies {
        let guard = policy.guard.as_ref().unwrap_or(default);
        policies
            .entry(guard)
            .or_default()
            .extend(policy_rows(policy));
    }
    let mut grouping = BTreeMap::<&GuardName, Vec<Vec<String>>>::new();
    for rule in &config.grouping {
        let guard = rule.guard.as_ref().unwrap_or(default);
        let row = vec![rule.subject.clone(), rule.role.clone(), rule.domain.clone()];
        grouping.entry(guard).or_default().push(row);
    }
    let mut enforcers = BTreeMap::new();
    for (guard, rows) in policies {
        let roles = grouping.remove(guard).unwrap_or_default();
        enforcers.insert(guard.clone(), build_enforcer(config, rows, roles).await?);
    }
    Ok(enforcers)
}

async fn build_enforcer(
    config: &AuthorizationConfig,
    policies: Vec<Vec<String>>,
    grouping: Vec<Vec<String>>,
) -> PluginResult<CachedEnforcer> {
    let model = DefaultModel::from_str(DOMAIN_RBAC_MODEL)
        .await
        .map_err(|_| initialization_error())?;
    let mut enforcer = CachedEnforcer::new(model, MemoryAdapter::default())
        .await
        .map_err(|_| initialization_error())?;
    enforcer.set_cache(Box::new(DefaultCache::new(config.cache_capacity)));
    enforcer.add_function("hasGrant", OperatorFunction::Arg2(has_grant));
    enforcer.add_function("hasPermission", OperatorFunction::Arg2(has_permission));
    if !enforcer
        .add_policies(policies)
        .await
        .map_err(|_| initialization_error())?
    {
        return Err(initialization_error());
    }
    if !grouping.is_empty()
        && !enforcer
            .add_grouping_policies(grouping)
            .await
            .map_err(|_| initialization_error())?
    {
        return Err(initialization_error());
    }
    Ok(enforcer)
}

fn has_grant(roles: Dynamic, role: Dynamic) -> Dynamic {
    let role = dynamic_to_str(&role);
    dynamic_to_str(&roles)
        .split('\n')
        .any(|granted| granted == role)
        .into()
}

fn has_permission(permissions: Dynamic, permission: Dynamic) -> Dynamic {
    let permission = dynamic_to_str(&permission);
    dynamic_to_str(&permissions)
        .split('\n')
        .any(|grant| permission_matches(grant, &permission))
        .into()
}

fn policy_rows(policy: &crate::PolicyRule) -> Vec<Vec<String>> {
    let row = |object: String| {
        vec![
            policy.principal.kind().to_owned(),
            policy.principal.name().to_owned(),
            policy.domain.clone(),
            object,
            policy.action.as_str().to_owned(),
            policy.effect.as_str().to_owned(),
        ]
    };
    match (policy.object.as_str(), policy.object_match) {
        (_, ObjectMatch::Exact) => vec![row(policy.object.clone())],
        ("/", ObjectMatch::Prefix) => vec![row("/*".to_owned())],
        (_, ObjectMatch::Prefix) => vec![
            row(policy.object.clone()),
            row(format!("{}/*", policy.object)),
        ],
    }
}

fn initialization_error() -> PluginError {
    PluginError::message("authorization engine initialization failed")
}
