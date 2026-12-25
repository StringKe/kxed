//! 多站点策略收集、域名重定向规则与前置策略查找表，供 `SitePolicyLayer` 无锁解析站点与路径前缀策略。

use super::Router;
use super::host::HostBinding;
use super::host_dispatch::normalize_host_binding;
use super::host_pattern::HostPatternMatcher;
use axum::http::StatusCode;
use kxed_core::{PathPrefixTable, canonical_path, matches_path_prefix};
use kxed_web_site::{HostCaptures, SitePolicy};
use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::Arc;

/// 声明式域名重定向规则：仅允许 301/302/307/308，且源目标主机名必须不同。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HostRedirectRule {
    pub(crate) from_host: String,
    pub(crate) to_host: String,
    pub(crate) status: StatusCode,
}

impl HostRedirectRule {
    pub(crate) fn new(from_host: &str, to_host: &str, status: StatusCode) -> Result<Self, String> {
        if !matches!(
            status,
            StatusCode::MOVED_PERMANENTLY
                | StatusCode::FOUND
                | StatusCode::TEMPORARY_REDIRECT
                | StatusCode::PERMANENT_REDIRECT
        ) {
            return Err(format!(
                "Router::host_redirect({from_host:?}, {to_host:?}): status {status} must be 301, 302, 307, or 308"
            ));
        }
        let from = normalize_host_binding(from_host)
            .map_err(|reason| format!("Router::host_redirect source {from_host:?}: {reason}"))?;
        let to = normalize_host_binding(to_host)
            .map_err(|reason| format!("Router::host_redirect target {to_host:?}: {reason}"))?;
        if from == to {
            return Err(format!(
                "Router::host_redirect({from:?}, {to:?}): source and target host must differ"
            ));
        }
        Ok(Self {
            from_host: from,
            to_host: to,
            status,
        })
    }
}

/// 单个站点（默认站点、精确 Host 或模式 Host）内收集到的站点级与路径前缀级 `SitePolicy`。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct SitePolicyScope {
    pub(super) base: SitePolicy,
    pub(super) paths: Vec<(String, SitePolicy)>,
}

impl SitePolicyScope {
    pub(super) fn is_empty(&self) -> bool {
        self.base.is_default() && self.paths.is_empty()
    }

    pub(super) fn merge_base(&mut self, policy: &SitePolicy) {
        if !policy.is_default() {
            self.base = self.base.merge_overlay(policy);
        }
    }

    pub(super) fn insert_path(&mut self, prefix: String, policy: SitePolicy) {
        if policy.is_default() {
            return;
        }
        if let Some((_, existing)) = self.paths.iter_mut().find(|(known, _)| *known == prefix) {
            *existing = existing.merge_overlay(&policy);
        } else {
            self.paths.push((prefix, policy));
        }
    }

    pub(super) fn merge_host_policies(
        exact_policies: &mut Vec<(String, Self)>,
        extras: Vec<(String, SitePolicy)>,
    ) {
        for (host, policy) in extras {
            if let Some((_, scope)) = exact_policies.iter_mut().find(|(known, _)| *known == host) {
                scope.merge_base(&policy);
            } else {
                let mut scope = Self::default();
                scope.merge_base(&policy);
                exact_policies.push((host, scope));
            }
        }
    }

    /// 合并同一站点重复注册的策略集合。
    pub(super) fn merge_from(&mut self, other: Self) {
        self.merge_base(&other.base);
        for (prefix, policy) in other.paths {
            self.insert_path(prefix, policy);
        }
    }

    /// 将子路径组收集到的策略上浮到父级作用域；空前缀组直接并入当前层基准策略。
    pub(super) fn absorb_group(&mut self, same_prefix: bool, group_prefix: &str, child: Self) {
        if same_prefix {
            self.merge_from(child);
            return;
        }
        let group_base = child.base;
        if !group_base.is_default() {
            self.insert_path(group_prefix.to_owned(), group_base.clone());
        }
        for (sub_prefix, sub_policy) in child.paths {
            let merged = if group_base.is_default() {
                sub_policy
            } else {
                group_base.merge_overlay(&sub_policy)
            };
            self.insert_path(sub_prefix, merged);
        }
    }

    /// 在启动期预合并站点级与各级路径前缀策略，运行时只需查表与一次 `Arc::clone`。
    pub(crate) fn compile(mut self) -> Option<CompiledSitePolicy> {
        if self.is_empty() {
            return None;
        }
        let base_is_default = self.base.is_default();
        self.paths.sort_by_key(|(prefix, _)| prefix.len());
        let paths = if self.paths.is_empty() {
            None
        } else {
            let mut resolved: Vec<(String, SitePolicy)> = Vec::with_capacity(self.paths.len());
            for (prefix, overlay) in self.paths {
                let mut effective = self.base.clone();
                for (parent_prefix, parent_policy) in &resolved {
                    if matches_path_prefix(&prefix, parent_prefix) {
                        effective = parent_policy.clone();
                    }
                }
                effective = effective.merge_overlay(&overlay);
                resolved.push((prefix, effective));
            }
            let table = PathPrefixTable::new(
                resolved
                    .into_iter()
                    .map(|(prefix, policy)| (prefix, Arc::new(policy))),
            );
            Some(table)
        };
        let base = (!base_is_default).then(|| Arc::new(self.base));
        Some(CompiledSitePolicy { base, paths })
    }
}

/// 单个站点的预编译策略表：最长段边界路径前缀优先，未命中或非法路径回退站点级策略。
pub(crate) struct CompiledSitePolicy {
    base: Option<Arc<SitePolicy>>,
    paths: Option<PathPrefixTable<Arc<SitePolicy>>>,
}

impl CompiledSitePolicy {
    pub(crate) fn for_uri_path(&self, raw_path: &str) -> Option<Arc<SitePolicy>> {
        if let Some(paths) = &self.paths {
            if let Some(canonical) = canonical_path(raw_path) {
                if let Some(policy) = paths.get(canonical.as_ref()) {
                    return Some(Arc::clone(policy));
                }
            }
        }
        self.base.as_ref().map(Arc::clone)
    }
}

struct PatternPolicyEntry {
    matcher: HostPatternMatcher,
    policy: Option<CompiledSitePolicy>,
}

/// 前置站点策略查找表：统一承载声明式重定向、泛域名参数提取与站点/路径级 `SitePolicy` 合并。
pub(crate) struct SitePolicyTable {
    redirects: HashMap<String, HostRedirectRule>,
    exact_hosts: HashMap<String, Option<CompiledSitePolicy>>,
    patterns: Vec<PatternPolicyEntry>,
    default_site: Option<CompiledSitePolicy>,
}

impl SitePolicyTable {
    /// 仅当应用声明了 `host_redirect`、`host_pattern` 或任意非默认 `SitePolicy` 时返回 `Some`，普通单站点应用零开销。
    pub(crate) fn build(
        default_site: SitePolicyScope,
        exact_hosts: Vec<(String, SitePolicyScope)>,
        patterns: Vec<(HostPatternMatcher, SitePolicyScope)>,
        redirects: Vec<HostRedirectRule>,
    ) -> Option<Self> {
        let default_compiled = default_site.compile();
        let mut exact_has_policy = false;
        let mut exact_map = HashMap::with_capacity(exact_hosts.len());
        for (host, scope) in exact_hosts {
            let compiled = scope.compile();
            if compiled.is_some() {
                exact_has_policy = true;
            }
            exact_map.insert(host, compiled);
        }
        let mut pattern_entries: Vec<PatternPolicyEntry> = patterns
            .into_iter()
            .map(|(matcher, scope)| PatternPolicyEntry {
                matcher,
                policy: scope.compile(),
            })
            .collect();
        pattern_entries.sort_by_key(|entry| Reverse(entry.matcher.literal_count()));

        let redirect_map: HashMap<String, HostRedirectRule> = redirects
            .into_iter()
            .map(|rule| (rule.from_host.clone(), rule))
            .collect();

        let active = !redirect_map.is_empty()
            || !pattern_entries.is_empty()
            || default_compiled.is_some()
            || exact_has_policy;
        active.then_some(Self {
            redirects: redirect_map,
            exact_hosts: exact_map,
            patterns: pattern_entries,
            default_site: default_compiled,
        })
    }

    pub(crate) fn redirect_for(&self, host: &str) -> Option<&HostRedirectRule> {
        self.redirects.get(host)
    }

    /// 按「精确 Host > 固定段数多的模式 > 注册在先的模式 > 默认站点」确定站点，并解析最终 `HostCaptures` 与 `SitePolicy`。
    pub(crate) fn resolve_host(
        &self,
        host: Option<&str>,
        raw_path: &str,
    ) -> (Option<HostCaptures>, Option<Arc<SitePolicy>>) {
        let (params, compiled) = if let Some(host) = host {
            if let Some(exact) = self.exact_hosts.get(host) {
                (None, exact.as_ref())
            } else if let Some((params, policy)) = self.match_pattern(host) {
                (Some(params), policy)
            } else {
                (None, self.default_site.as_ref())
            }
        } else {
            (None, self.default_site.as_ref())
        };
        let policy = compiled.and_then(|site| site.for_uri_path(raw_path));
        (params, policy)
    }

    fn match_pattern(&self, host: &str) -> Option<(HostCaptures, Option<&CompiledSitePolicy>)> {
        for entry in &self.patterns {
            if let Some(params) = entry.matcher.extract(host) {
                return Some((params, entry.policy.as_ref()));
            }
        }
        None
    }
}

impl<Scope> Router<Scope> {
    /// 声明当前作用域的站点策略：在顶层绑定默认站点级策略，在 `host`/`hosts`/`host_pattern` 闭包内绑定该站点级策略，
    /// 在 `group("/prefix", ..)` 内绑定该路径前缀级策略并在运行时叠加在所属站点级策略之上。
    pub fn with_site_policy(&mut self, policy: SitePolicy) -> &mut Self {
        self.site_policies.merge_base(&policy);
        self
    }
}

impl Router {
    /// 仅为单个精确域名声明前置 [`SitePolicy`]，不创建隔离路由子树（请求仍落入默认路由树与 `LivecellPlugin` / `FlyAccountPlugin`）。
    pub fn host_site_policy(&mut self, host: &str, policy: SitePolicy) -> &mut Self {
        self.hosts_site_policy([host], policy)
    }

    /// 仅为多个精确域名声明前置 [`SitePolicy`]，不创建隔离路由子树；若同一域名另有 `host`/`hosts`/`host_from_config` 路由子树，两处策略自动合并。
    pub fn hosts_site_policy<I, S>(&mut self, hosts: I, policy: SitePolicy) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut normalized = Vec::new();
        for raw in hosts {
            let raw = raw.as_ref();
            match normalize_host_binding(raw) {
                Ok(host) => {
                    if !normalized.contains(&host) {
                        normalized.push(host);
                    }
                }
                Err(reason) => {
                    self.startup_errors
                        .push(format!("Router::hosts_site_policy({raw:?}): {reason}"));
                }
            }
        }
        if !policy.is_default() {
            for host in normalized {
                self.host_site_policies.push((host, policy.clone()));
            }
        }
        self
    }

    /// 声明式域名重定向：命中 `from_host` 时在前置层直接返回 `301`/`302`/`307`/`308`，原样保留编码路径与查询串跳转到 `to_host`，零 Session/Auth 开销。
    /// 禁止自跳转、重复注册同一源域名或与同源域名的业务路由树冲突。
    pub fn host_redirect(
        &mut self,
        from_host: &str,
        to_host: &str,
        status: StatusCode,
    ) -> &mut Self {
        let rule = match HostRedirectRule::new(from_host, to_host, status) {
            Ok(rule) => rule,
            Err(reason) => {
                self.startup_errors.push(reason);
                return self;
            }
        };
        if self.has_redirect_for(&rule.from_host) {
            self.startup_errors.push(format!(
                "Router::host_redirect({:?}): duplicate redirect for host {:?}",
                rule.from_host, rule.from_host
            ));
            return self;
        }
        if self.host_entries.iter().any(
            |entry| matches!(&entry.binding, HostBinding::Static(known) if known == &rule.from_host),
        ) {
            self.startup_errors.push(format!(
                "host {:?} cannot have both a host_redirect and business routes",
                rule.from_host
            ));
            return self;
        }
        self.host_redirects.push(rule);
        self
    }
}
