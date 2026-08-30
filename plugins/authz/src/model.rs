use crate::{AuthorizationConfig, ObjectMatch};
use casbin::{
    CachedApi, CachedEnforcer, CoreApi, DefaultCache, DefaultModel, MemoryAdapter, MgmtApi,
};
use kxed_core::plugin::{PluginError, PluginResult};

const DOMAIN_RBAC_MODEL: &str = r#"
[request_definition]
r = sub, dom, obj, act

[policy_definition]
p = kind, sub, dom, obj, act, eft

[role_definition]
g = _, _, _

[policy_effect]
e = some(where (p.eft == allow)) && !some(where (p.eft == deny))

[matchers]
m = r.dom == p.dom && ((p.kind == "identity" && r.sub == p.sub) || (p.kind == "role" && r.sub != p.sub && g(r.sub, p.sub, r.dom))) && keyMatch(r.obj, p.obj) && (p.act == "*" || r.act == p.act)
"#;

pub(crate) async fn build_enforcer(config: &AuthorizationConfig) -> PluginResult<CachedEnforcer> {
    let model = DefaultModel::from_str(DOMAIN_RBAC_MODEL)
        .await
        .map_err(|_| initialization_error())?;
    let mut enforcer = CachedEnforcer::new(model, MemoryAdapter::default())
        .await
        .map_err(|_| initialization_error())?;
    enforcer.set_cache(Box::new(DefaultCache::new(config.cache_capacity)));

    let policies = config
        .policies
        .iter()
        .flat_map(policy_rows)
        .collect::<Vec<_>>();
    if !policies.is_empty()
        && !enforcer
            .add_policies(policies)
            .await
            .map_err(|_| initialization_error())?
    {
        return Err(initialization_error());
    }

    let grouping = config
        .grouping
        .iter()
        .map(|rule| vec![rule.subject.clone(), rule.role.clone(), rule.domain.clone()])
        .collect::<Vec<_>>();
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
