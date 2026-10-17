use crate::config::{check_grouping_keys, check_policy_keys};
use crate::{
    AuthorizationConfig, GroupingRule, ObjectMatch, PolicyEffect, PolicyPrincipal, PolicyRule,
};
use kxed_core::access::{matches_permission, Grants};
use kxed_core::plugin::{PluginError, PluginResult};
use kxed_core::GuardName;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Bound;

/// 一个 guard 的策略按 principal 与 object 建索引：裁决只查身份实际持有的 principal 在请求路径各级前缀上的条目，
/// 耗时取决于身份命中的 principal 数与路径段数，与该 guard 其他 principal 的策略数无关。
#[derive(Default)]
pub(crate) struct GuardPolicies {
    identities: HashMap<Box<str>, Objects>,
    roles: HashMap<Box<str>, Objects>,
    permissions: BTreeMap<Box<str>, Objects>,
    grouping: HashMap<Box<str>, RoleLinks>,
}

/// 一个 domain 内 subject 直接持有的角色。
type RoleLinks = HashMap<Box<str>, Vec<Box<str>>>;

#[derive(Default)]
struct Objects(HashMap<Box<str>, Targets>);

#[derive(Default)]
struct Targets {
    exact: Vec<Rule>,
    prefix: Vec<Rule>,
}

struct Rule {
    domain: Box<str>,
    action: Box<str>,
    effect: PolicyEffect,
}

pub(crate) struct Request<'a> {
    pub subject: &'a str,
    pub domain: &'a str,
    pub object: &'a str,
    pub action: &'a str,
    pub grants: &'a Grants,
    /// 受限 token 的 abilities；`Some` 时只有被它覆盖的 permission allow 生效。
    pub abilities: Option<&'a [String]>,
}

#[derive(Default)]
struct Verdict {
    allow: bool,
    deny: bool,
}

/// 只有写了 policy 的 guard 才有条目；grouping 指向没有 policy 的 guard 不会生效，启动时拒绝。
pub(crate) fn compile(
    config: &AuthorizationConfig,
    default: &GuardName,
) -> PluginResult<BTreeMap<GuardName, GuardPolicies>> {
    let rejected = |message: &str| PluginError::message(format!("authorization {message}"));
    check_policy_keys(&config.policies, |policy| {
        Some(resolve(&policy.guard, default))
    })
    .map_err(rejected)?;
    check_grouping_keys(&config.grouping, |rule| Some(resolve(&rule.guard, default)))
        .map_err(rejected)?;
    let mut guards = BTreeMap::<GuardName, GuardPolicies>::new();
    for policy in &config.policies {
        let guard = resolve(&policy.guard, default);
        guards.entry(guard.clone()).or_default().insert(policy);
    }
    for rule in &config.grouping {
        let guard = resolve(&rule.guard, default);
        let Some(policies) = guards.get_mut(guard) else {
            return Err(
                format!("authorization grouping names guard {guard} without policies").into(),
            );
        };
        policies.link(rule);
    }
    Ok(guards)
}

fn resolve<'a>(guard: &'a Option<GuardName>, default: &'a GuardName) -> &'a GuardName {
    guard.as_ref().unwrap_or(default)
}

impl GuardPolicies {
    /// 只有 identity policy 的 guard 与 grants 无关，不必向 `GuardAccess` 取数。
    pub(crate) fn needs_grants(&self) -> bool {
        !self.roles.is_empty() || !self.permissions.is_empty()
    }

    /// 有任一 allow 命中且没有 deny 命中才放行。受限 token 的 identity 与 role allow 不生效，deny 照常。
    pub(crate) fn decide(&self, request: &Request<'_>) -> bool {
        let mut verdict = Verdict::default();
        let account_allow = request.abilities.is_none();
        if let Some(objects) = self.identities.get(request.subject) {
            objects.apply(request, account_allow, &mut verdict);
        }
        if !self.roles.is_empty() {
            let inherited = self.inherited_roles(request.subject, request.domain);
            // grouping 的环会让 subject 继承与自己同名的角色，这类角色不适用；GuardAccess 明确给出的角色照常生效。
            let inherited = inherited
                .into_iter()
                .filter(|role| *role != request.subject);
            for role in inherited.chain(request.grants.roles()) {
                if let Some(objects) = self.roles.get(role) {
                    objects.apply(request, account_allow, &mut verdict);
                }
            }
        }
        if !self.permissions.is_empty() {
            for grant in request.grants.permissions() {
                self.apply_permission(grant, request, &mut verdict);
            }
        }
        verdict.allow && !verdict.deny
    }

    fn insert(&mut self, policy: &PolicyRule) {
        let objects = match &policy.principal {
            PolicyPrincipal::Identity(name) => self.identities.entry(name.as_str().into()),
            PolicyPrincipal::Role(name) => self.roles.entry(name.as_str().into()),
            PolicyPrincipal::Permission(name) => {
                self.permissions
                    .entry(name.as_str().into())
                    .or_default()
                    .insert(policy);
                return;
            }
        };
        objects.or_default().insert(policy);
    }

    fn link(&mut self, rule: &GroupingRule) {
        self.grouping
            .entry(rule.domain.as_str().into())
            .or_default()
            .entry(rule.subject.as_str().into())
            .or_default()
            .push(rule.role.as_str().into());
    }

    /// grouping 在请求 domain 内的传递闭包；GuardAccess 给出的角色不再沿 grouping 继承。
    fn inherited_roles(&self, subject: &str, domain: &str) -> HashSet<&str> {
        let mut found = HashSet::new();
        let Some(links) = self.grouping.get(domain) else {
            return found;
        };
        let mut pending: Vec<&[Box<str>]> =
            links.get(subject).map(Vec::as_slice).into_iter().collect();
        while let Some(roles) = pending.pop() {
            for role in roles {
                if found.insert(&**role) {
                    if let Some(next) = links.get(role) {
                        pending.push(next);
                    }
                }
            }
        }
        found
    }

    /// 通配 grant 只可能覆盖以其前缀开头的权限名，在有序表上按前缀取区间。
    fn apply_permission(&self, grant: &str, request: &Request<'_>, verdict: &mut Verdict) {
        let Some(prefix) = grant.strip_suffix('*') else {
            if let Some(objects) = self.permissions.get(grant) {
                objects.apply(request, ability_allows(request, grant), verdict);
            }
            return;
        };
        let range = self
            .permissions
            .range::<str, _>((Bound::Included(prefix), Bound::Unbounded));
        for (name, objects) in range.take_while(|(name, _)| name.starts_with(prefix)) {
            if matches_permission(grant, name) {
                objects.apply(request, ability_allows(request, name), verdict);
            }
        }
    }
}

/// policy 的 permission 名必须同时被 abilities 覆盖，allow 才生效。
fn ability_allows(request: &Request<'_>, permission: &str) -> bool {
    request.abilities.is_none_or(|abilities| {
        abilities
            .iter()
            .any(|ability| ability == permission || matches_permission(ability, permission))
    })
}

impl Objects {
    fn insert(&mut self, policy: &PolicyRule) {
        let rule = Rule {
            domain: policy.domain.as_str().into(),
            action: policy.action.as_str().into(),
            effect: policy.effect,
        };
        let targets = self.0.entry(policy.object.as_str().into()).or_default();
        match policy.object_match {
            ObjectMatch::Exact => targets.exact.push(rule),
            ObjectMatch::Prefix => targets.prefix.push(rule),
        }
    }

    /// prefix 条目覆盖自身与以 `/` 分隔的下级路径，候选只有 `/`、请求路径本身和它在每个 `/` 前的前缀。
    /// 规则不以 `/` 结尾，`/x/` 按 `/x` 裁决，否则只写 exact deny 的路径可被尾斜杠绕过。
    fn apply(&self, request: &Request<'_>, allow: bool, verdict: &mut Verdict) {
        let path = match request.object.strip_suffix('/') {
            Some(trimmed) if !trimmed.is_empty() => trimmed,
            _ => request.object,
        };
        if let Some(targets) = self.0.get(path) {
            Rule::apply_all(&targets.exact, request, allow, verdict);
            Rule::apply_all(&targets.prefix, request, allow, verdict);
        }
        let ancestors = path
            .match_indices('/')
            .map(|(index, _)| &path[..index.max(1)]);
        for ancestor in ancestors.filter(|ancestor| *ancestor != path) {
            if let Some(targets) = self.0.get(ancestor) {
                Rule::apply_all(&targets.prefix, request, allow, verdict);
            }
        }
    }
}

impl Rule {
    /// `allow` 为 false 时只记 deny。
    fn apply_all(rules: &[Rule], request: &Request<'_>, allow: bool, verdict: &mut Verdict) {
        for rule in rules {
            let domain = &*rule.domain == "*" || &*rule.domain == request.domain;
            // axum 用 GET handler 响应未单独注册的 HEAD，HEAD 必须同时受 GET 规则约束。
            let action = &*rule.action == "*"
                || &*rule.action == request.action
                || (request.action == "HEAD" && &*rule.action == "GET");
            if domain && action {
                match rule.effect {
                    PolicyEffect::Allow if allow => verdict.allow = true,
                    PolicyEffect::Allow => {}
                    PolicyEffect::Deny => verdict.deny = true,
                }
            }
        }
    }
}
