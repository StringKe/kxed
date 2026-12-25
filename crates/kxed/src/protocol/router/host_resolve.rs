//! 域名路由子树、泛域名模板与域名重定向的启动期解析、冲突检查、`routes` 视图与离线打包。

use super::Router;
use super::host::{HostBinding, ResolvedHostTree, ResolvedPatternTree, ResolvedSites};
use super::host_config::resolve_config_host;
use super::host_dispatch::HostDispatch;
use super::site_layer::SitePolicyLayer;
use super::site_policy::{SitePolicyScope, SitePolicyTable};
use crate::protocol::mount_ws_routes;
use crate::server::{Runtime, WsRoute};
use axum::Router as AxumRouter;
use kxed_core::command::RouteInfo;
use kxed_core::{ConfigRepository, catch_route_conflict, claims_reserved_http_path};
use serde_json::Value;
use std::sync::Arc;

type SitePolicyApplier =
    Box<dyn FnOnce(AxumRouter, Option<AxumRouter>) -> (AxumRouter, Option<AxumRouter>) + Send>;

impl Router {
    /// 在 `check_unclaimed` 之前认领已配置的 `host_from_config` 精确键路径，避免默认 `config.strict = true` 误报未认领。
    pub(crate) fn claim_host_config_keys(&self, repository: &ConfigRepository) {
        for entry in &self.host_entries {
            if let HostBinding::ConfigKey(key) = &entry.binding {
                if repository.contains(key).unwrap_or(false) {
                    let _ = repository.get::<Value>(key);
                }
            }
        }
    }

    /// 供 `config check`、`TransportPlugin::build` 与 `routes` 共用的只读解析与冲突校验，返回生效的 `(host, routes)` 列表。
    pub(crate) fn check_host_routes(
        &self,
        repository: &ConfigRepository,
    ) -> Result<Vec<(String, Vec<RouteInfo>)>, String> {
        let mut merged: Vec<(String, AxumRouter, Vec<String>, Vec<RouteInfo>)> = Vec::new();
        for entry in &self.host_entries {
            let Some(host) = resolve_binding(&entry.binding, repository)? else {
                continue;
            };
            if self.has_redirect_for(&host) {
                return Err(redirect_conflict_error(&host));
            }
            if let Some((_, router, ws_paths, table)) =
                merged.iter_mut().find(|(known, ..)| *known == host)
            {
                for route in &entry.ws {
                    if ws_paths.iter().any(|path| path == &route.path) {
                        return Err(format!(
                            "duplicate WebSocket route {} for host {host:?}",
                            route.path
                        ));
                    }
                    ws_paths.push(route.path.clone());
                }
                let current = router.clone();
                let incoming = entry.inner.clone();
                *router = catch_route_conflict(move || current.merge(incoming))
                    .map_err(|reason| format!("conflicting routes for host {host:?}: {reason}"))?;
                table.extend(entry.table.iter().cloned());
            } else {
                let ws_paths = entry.ws.iter().map(|route| route.path.clone()).collect();
                merged.push((host, entry.inner.clone(), ws_paths, entry.table.clone()));
            }
        }
        for (host, router, ..) in &merged {
            check_reserved("host", host, router)?;
        }
        let mut output: Vec<(String, Vec<RouteInfo>)> = merged
            .into_iter()
            .map(|(host, _, _, table)| (host, table))
            .collect();
        for entry in &self.host_patterns {
            check_reserved("host pattern", entry.matcher.pattern(), &entry.inner)?;
            output.push((entry.matcher.pattern().to_owned(), entry.table.clone()));
        }
        for rule in &self.host_redirects {
            output.push((
                rule.from_host.clone(),
                vec![RouteInfo::http(
                    Vec::new(),
                    format!("/* -> {} ({})", rule.to_host, rule.status.as_u16()),
                )],
            ));
        }
        Ok(output)
    }

    fn take_resolved_sites(
        &mut self,
        repository: &ConfigRepository,
    ) -> Result<ResolvedSites, String> {
        let entries = std::mem::take(&mut self.host_entries);
        let pattern_entries = std::mem::take(&mut self.host_patterns);
        let redirects = std::mem::take(&mut self.host_redirects);
        let default_site = std::mem::take(&mut self.site_policies);
        let host_site_policies = std::mem::take(&mut self.host_site_policies);

        let mut exact_hosts: Vec<(ResolvedHostTree, SitePolicyScope)> = Vec::new();
        for entry in entries {
            let Some(host) = resolve_binding(&entry.binding, repository)? else {
                continue;
            };
            if redirects.iter().any(|rule| rule.from_host == host) {
                return Err(redirect_conflict_error(&host));
            }
            if let Some((existing, scope)) =
                exact_hosts.iter_mut().find(|(tree, _)| tree.host == host)
            {
                for route in entry.ws {
                    if existing.ws.iter().any(|known| known.path == route.path) {
                        return Err(format!(
                            "duplicate WebSocket route {} for host {host:?}",
                            route.path
                        ));
                    }
                    existing.ws.push(route);
                }
                let current = existing.inner.clone();
                let incoming = entry.inner;
                existing.inner = catch_route_conflict(move || current.merge(incoming))
                    .map_err(|reason| format!("conflicting routes for host {host:?}: {reason}"))?;
                scope.merge_from(entry.site_policies);
            } else {
                exact_hosts.push((
                    ResolvedHostTree {
                        host,
                        inner: entry.inner,
                        ws: entry.ws,
                    },
                    entry.site_policies,
                ));
            }
        }
        for (tree, _) in &exact_hosts {
            check_reserved("host", &tree.host, &tree.inner)?;
        }
        for entry in &pattern_entries {
            check_reserved("host pattern", entry.matcher.pattern(), &entry.inner)?;
        }

        let mut exact_trees = Vec::with_capacity(exact_hosts.len());
        let mut exact_policies = Vec::with_capacity(exact_hosts.len());
        for (tree, scope) in exact_hosts {
            exact_policies.push((tree.host.clone(), scope));
            exact_trees.push(tree);
        }
        SitePolicyScope::merge_host_policies(&mut exact_policies, host_site_policies);
        let mut pattern_trees = Vec::with_capacity(pattern_entries.len());
        let mut pattern_policies = Vec::with_capacity(pattern_entries.len());
        for entry in pattern_entries {
            pattern_policies.push((entry.matcher.clone(), entry.site_policies));
            pattern_trees.push(ResolvedPatternTree {
                matcher: entry.matcher,
                inner: entry.inner,
                ws: entry.ws,
            });
        }
        let site_policy_layer =
            SitePolicyTable::build(default_site, exact_policies, pattern_policies, redirects)
                .map(SitePolicyLayer::new);
        Ok(ResolvedSites {
            exact_hosts: exact_trees,
            pattern_hosts: pattern_trees,
            site_policy_layer,
        })
    }

    /// 解析并装配运行时所需的 HTTP/WS `HostDispatch` 与前置 `SitePolicyLayer` 包装器，供 `TransportPlugin::prepare_servers` 使用。
    pub(crate) fn prepare_host_transport(
        &mut self,
        repository: &ConfigRepository,
        runtime: Arc<Runtime>,
        public_enabled: bool,
        separate_ws: bool,
    ) -> Result<HostTransportParts, String> {
        let resolved = self.take_resolved_sites(repository)?;
        if !public_enabled {
            return Ok((None, None, None));
        }
        let (http_exact, ws_exact) = split_http_ws(
            resolved
                .exact_hosts
                .into_iter()
                .map(|tree| (tree.host, tree.inner, tree.ws)),
            &runtime,
            separate_ws,
        );
        let (http_patterns, ws_patterns) = split_http_ws(
            resolved
                .pattern_hosts
                .into_iter()
                .map(|tree| (tree.matcher, tree.inner, tree.ws)),
            &runtime,
            separate_ws,
        );
        let http_dispatch = HostDispatch::from_trees(http_exact, http_patterns);
        let ws_dispatch = separate_ws
            .then(|| HostDispatch::from_trees(ws_exact, ws_patterns))
            .flatten();
        let site_policy = resolved.site_policy_layer.map(|layer| {
            let passive = layer.passive_clone();
            let enforce_applier: SitePolicyApplier = Box::new(move |http, separate| {
                (
                    http.layer(layer.clone()),
                    separate.map(|router| router.layer(layer)),
                )
            });
            let passive_applier: SitePolicyApplier = Box::new(move |http, separate| {
                (
                    http.layer(passive.clone()),
                    separate.map(|router| router.layer(passive)),
                )
            });
            (enforce_applier, passive_applier)
        });
        Ok((http_dispatch, ws_dispatch, site_policy))
    }

    /// 全部精确与泛域名子树中的路由元信息，供 `App::route_names` 收集命名路由而不把专属域名路径混入默认路由冲突检查。
    pub(crate) fn host_route_infos(&self) -> impl Iterator<Item = &RouteInfo> {
        self.all_host_route_infos()
    }

    /// 本路由表（默认路由或任意生效精确/泛域名子树）是否登记了 WebSocket 路由，供 `separate_ws` 与 `about` 判定。
    pub(crate) fn has_ws_routes(&self, repository: &ConfigRepository) -> bool {
        if !self.ws.is_empty() || self.host_patterns.iter().any(|entry| !entry.ws.is_empty()) {
            return true;
        }
        self.host_entries.iter().any(|entry| {
            !entry.ws.is_empty()
                && resolve_binding(&entry.binding, repository).is_ok_and(|host| host.is_some())
        })
    }

    /// 将仅含静态域名、泛域名、域名重定向与站点策略的路由表打包为 `kxed::axum::Router`，供 `Router::into_axum` 离线与单测使用。
    pub(super) fn into_static_axum(mut self) -> Result<AxumRouter, String> {
        let mut exact_trees = Vec::with_capacity(self.host_entries.len());
        let mut exact_policies = Vec::with_capacity(self.host_entries.len());
        for entry in std::mem::take(&mut self.host_entries) {
            let host = match entry.binding {
                HostBinding::Static(host) => host,
                HostBinding::ConfigKey(key) => {
                    return Err(format!(
                        "Router::into_axum cannot resolve Router::host_from_config({key:?}) without App configuration"
                    ));
                }
            };
            if !entry.ws.is_empty() {
                return Err(
                    "Router::into_axum cannot discard registered WebSocket routes".to_owned(),
                );
            }
            check_reserved("host", &host, &entry.inner)?;
            exact_policies.push((host.clone(), entry.site_policies));
            exact_trees.push((host, entry.inner));
        }

        let mut pattern_trees = Vec::with_capacity(self.host_patterns.len());
        let mut pattern_policies = Vec::with_capacity(self.host_patterns.len());
        for entry in std::mem::take(&mut self.host_patterns) {
            if !entry.ws.is_empty() {
                return Err(
                    "Router::into_axum cannot discard registered WebSocket routes".to_owned(),
                );
            }
            check_reserved("host pattern", entry.matcher.pattern(), &entry.inner)?;
            pattern_policies.push((entry.matcher.clone(), entry.site_policies));
            pattern_trees.push((entry.matcher, entry.inner));
        }

        let default_site = std::mem::take(&mut self.site_policies);
        let redirects = std::mem::take(&mut self.host_redirects);
        let extras = std::mem::take(&mut self.host_site_policies);
        SitePolicyScope::merge_host_policies(&mut exact_policies, extras);
        let mut router = match HostDispatch::from_trees(exact_trees, pattern_trees) {
            Some(dispatch) => dispatch.wrap(self.inner),
            None => self.inner,
        };
        if let Some(table) =
            SitePolicyTable::build(default_site, exact_policies, pattern_policies, redirects)
        {
            router = router.layer(SitePolicyLayer::new(table));
        }
        Ok(router)
    }
}

pub(crate) type HostTransportParts = (
    Option<HostDispatch>,
    Option<HostDispatch>,
    Option<(SitePolicyApplier, SitePolicyApplier)>,
);

type SplitHostRouters<K> = (Vec<(K, AxumRouter)>, Vec<(K, AxumRouter)>);

fn split_http_ws<K: Clone>(
    trees: impl IntoIterator<Item = (K, AxumRouter, Vec<WsRoute>)>,
    runtime: &Arc<Runtime>,
    separate_ws: bool,
) -> SplitHostRouters<K> {
    let mut http_trees = Vec::new();
    let mut ws_trees = Vec::new();
    for (key, inner, ws) in trees {
        if separate_ws {
            let ws_router = mount_ws_routes(AxumRouter::new(), &ws, runtime.clone());
            ws_trees.push((key.clone(), ws_router));
            http_trees.push((key, inner));
        } else {
            let http_router = if ws.is_empty() {
                inner
            } else {
                mount_ws_routes(inner, &ws, runtime.clone())
            };
            http_trees.push((key, http_router));
        }
    }
    (http_trees, ws_trees)
}

fn check_reserved(kind: &str, name: &str, router: &AxumRouter) -> Result<(), String> {
    if claims_reserved_http_path(router) {
        return Err(format!(
            "route conflict for {kind} {name:?}: /healthz, /readyz, and /metrics are reserved by kxed"
        ));
    }
    Ok(())
}

fn redirect_conflict_error(host: &str) -> String {
    format!("host {host:?} cannot have both a host_redirect and business routes")
}

fn resolve_binding(
    binding: &HostBinding,
    repository: &ConfigRepository,
) -> Result<Option<String>, String> {
    match binding {
        HostBinding::Static(host) => Ok(Some(host.clone())),
        HostBinding::ConfigKey(key) => resolve_config_host(repository, key),
    }
}
