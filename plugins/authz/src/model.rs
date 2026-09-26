use crate::config::{check_grouping_keys, check_policy_keys};
use crate::{AuthorizationConfig, ObjectMatch, PolicyPrincipal};
use casbin::function_map::{dynamic_to_str, OperatorFunction};
use casbin::rhai::Dynamic;
use casbin::{Cache, CoreApi, DefaultCache, DefaultModel, Enforcer, MemoryAdapter, MgmtApi};
use kxed_core::access::{permission_matches, Grants};
use kxed_core::plugin::{PluginError, PluginResult};
use kxed_core::{GuardName, Identity};
use sha2::{Digest, Sha256};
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
m = (p.dom == "*" || r.dom == p.dom) && ((p.kind == "identity" && r.sub == p.sub) || (p.kind == "role" && ((r.sub != p.sub && g(r.sub, p.sub, r.dom)) || hasGrant(r.roles, p.sub))) || (p.kind == "permission" && hasPermission(r.perms, p.sub))) && objectMatch(r.obj, p.obj) && (p.act == "*" || r.act == p.act)
"#;

/// Casbin 的 `CachedEnforcer` 只按请求的固定密钥 64 位哈希缓存决定，碰撞可离线构造；
/// 这里用完整请求的 SHA-256 作 key，命中即等价于同一请求。
pub(crate) struct Engine {
    enforcer: Enforcer,
    decisions: DefaultCache<[u8; 32], bool>,
    needs_grants: bool,
}

impl Engine {
    /// 只有 identity policy 的 guard 与 grants 无关，不必向 `GuardAccess` 取数。
    pub(crate) fn needs_grants(&self) -> bool {
        self.needs_grants
    }

    pub(crate) fn enforce(
        &self,
        identity: &Identity,
        object: &str,
        action: &str,
        grants: &Grants,
    ) -> casbin::Result<bool> {
        let key = decision_key(identity, object, action, grants);
        if let Some(allowed) = self.decisions.get(&key) {
            return Ok(allowed);
        }
        let join = |items: &mut dyn Iterator<Item = &str>| items.collect::<Vec<_>>().join("\n");
        let request = (
            identity.subject(),
            identity.tenant().unwrap_or(""),
            object,
            action,
            join(&mut grants.roles()),
            join(&mut grants.permissions()),
        );
        let allowed = self.enforcer.enforce(request)?;
        self.decisions.set(key, allowed);
        Ok(allowed)
    }
}

pub(crate) async fn build_engines(
    config: &AuthorizationConfig,
    default: &GuardName,
) -> PluginResult<BTreeMap<GuardName, Engine>> {
    let rejected = |message: &str| PluginError::message(format!("authorization {message}"));
    check_policy_keys(&config.policies, |policy| {
        Some(resolve(&policy.guard, default))
    })
    .map_err(rejected)?;
    check_grouping_keys(&config.grouping, |rule| Some(resolve(&rule.guard, default)))
        .map_err(rejected)?;
    let mut policies = BTreeMap::<&GuardName, (Vec<Vec<String>>, bool)>::new();
    for policy in &config.policies {
        let (rows, needs_grants) = policies.entry(resolve(&policy.guard, default)).or_default();
        rows.extend(policy_rows(policy));
        *needs_grants |= !matches!(policy.principal, PolicyPrincipal::Identity(_));
    }
    let mut grouping = BTreeMap::<&GuardName, Vec<Vec<String>>>::new();
    for rule in &config.grouping {
        let row = vec![rule.subject.clone(), rule.role.clone(), rule.domain.clone()];
        grouping
            .entry(resolve(&rule.guard, default))
            .or_default()
            .push(row);
    }
    let mut engines = BTreeMap::new();
    for (guard, (rows, needs_grants)) in policies {
        let roles = grouping.remove(guard).unwrap_or_default();
        let enforcer = build_enforcer(rows, roles).await?;
        let decisions = DefaultCache::new(config.cache_capacity);
        engines.insert(
            guard.clone(),
            Engine {
                enforcer,
                decisions,
                needs_grants,
            },
        );
    }
    if let Some(guard) = grouping.keys().next() {
        return Err(format!("authorization grouping names guard {guard} without policies").into());
    }
    Ok(engines)
}

fn resolve<'a>(guard: &'a Option<GuardName>, default: &'a GuardName) -> &'a GuardName {
    guard.as_ref().unwrap_or(default)
}

async fn build_enforcer(
    policies: Vec<Vec<String>>,
    grouping: Vec<Vec<String>>,
) -> PluginResult<Enforcer> {
    let model = DefaultModel::from_str(DOMAIN_RBAC_MODEL)
        .await
        .map_err(initialization_error)?;
    let mut enforcer = Enforcer::new(model, MemoryAdapter::default())
        .await
        .map_err(initialization_error)?;
    enforcer.add_function("hasGrant", OperatorFunction::Arg2(has_grant));
    enforcer.add_function("hasPermission", OperatorFunction::Arg2(has_permission));
    enforcer.add_function("objectMatch", OperatorFunction::Arg2(object_match));
    if !enforcer
        .add_policies(policies)
        .await
        .map_err(initialization_error)?
    {
        return Err(PluginError::message(
            "authorization engine rejected duplicate policy rows",
        ));
    }
    if !grouping.is_empty()
        && !enforcer
            .add_grouping_policies(grouping)
            .await
            .map_err(initialization_error)?
    {
        return Err(PluginError::message(
            "authorization engine rejected duplicate grouping rows",
        ));
    }
    Ok(enforcer)
}

/// 各字段带长度前缀，不同字段组合不会拼出同一段输入。
fn decision_key(identity: &Identity, object: &str, action: &str, grants: &Grants) -> [u8; 32] {
    let mut digest = Sha256::new();
    for field in [
        identity.subject(),
        identity.tenant().unwrap_or(""),
        object,
        action,
    ] {
        absorb(&mut digest, field);
    }
    digest.update((grants.roles().count() as u64).to_le_bytes());
    grants.roles().for_each(|role| absorb(&mut digest, role));
    digest.update((grants.permissions().count() as u64).to_le_bytes());
    grants
        .permissions()
        .for_each(|permission| absorb(&mut digest, permission));
    digest.finalize().into()
}

fn absorb(digest: &mut Sha256, field: &str) {
    digest.update((field.len() as u64).to_le_bytes());
    digest.update(field.as_bytes());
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

/// Casbin `keyMatch` 按 `*` 的字节下标切片请求路径，遇到多字节字符会 panic；policy object 不含 `*`，
/// 唯一的 `*` 是 prefix 编译出的尾部，按字节前缀比较即可。
fn object_match(object: Dynamic, pattern: Dynamic) -> Dynamic {
    let (object, pattern) = (dynamic_to_str(&object), dynamic_to_str(&pattern));
    match pattern.strip_suffix('*') {
        Some(prefix) => object.starts_with(prefix),
        None => object == pattern,
    }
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

fn initialization_error(error: casbin::Error) -> PluginError {
    PluginError::message(format!(
        "authorization engine initialization failed: {error}"
    ))
}
