//! 精确域名路由树注册：`Router::host`、`Router::hosts`、`Router::host_from_config` 及多站点内部表项结构。

use super::group::FinalizedGroup;
use super::host_config::validate_config_key;
use super::host_dispatch::normalize_host_binding;
use super::host_pattern::HostPatternMatcher;
use super::site_layer::SitePolicyLayer;
use super::site_policy::SitePolicyScope;
use super::{RouteGroup, Router};
use crate::server::WsRoute;
use kxed_core::catch_route_conflict;
use kxed_core::command::{RouteInfo, RouteKind};
use kxed_core::http::Router as CoreRouter;
use std::collections::HashSet;
use std::sync::Arc;

/// 域名路由子树的绑定方式：静态域名或启动期从 `ConfigRepository` 解析的配置键。
pub(super) enum HostBinding {
    Static(String),
    ConfigKey(String),
}

/// 一条已收尾闭包的精确域名路由子树；静态与配置键绑定共享同一套合并、冲突与保留路径校验。
pub(super) struct HostEntry {
    pub(super) binding: HostBinding,
    pub(super) inner: CoreRouter,
    pub(super) ws: Vec<WsRoute>,
    pub(super) table: Vec<RouteInfo>,
    pub(super) site_policies: SitePolicyScope,
}

/// 一条已收尾闭包的泛域名模板路由子树。
pub(super) struct PatternHostEntry {
    pub(super) matcher: HostPatternMatcher,
    pub(super) inner: CoreRouter,
    pub(super) ws: Vec<WsRoute>,
    pub(super) table: Vec<RouteInfo>,
    pub(super) site_policies: SitePolicyScope,
}

/// 已按当前配置解析合并后的生效精确域名路由树。
pub(super) struct ResolvedHostTree {
    pub(super) host: String,
    pub(super) inner: CoreRouter,
    pub(super) ws: Vec<WsRoute>,
}

/// 已解析校验后的生效泛域名模板路由树。
pub(super) struct ResolvedPatternTree {
    pub(super) matcher: HostPatternMatcher,
    pub(super) inner: CoreRouter,
    pub(super) ws: Vec<WsRoute>,
}

/// 启动期解析后的全部多站点产物：精确 Host 子树、泛域名子树与按需装配的前置 `SitePolicyLayer`。
pub(super) struct ResolvedSites {
    pub(super) exact_hosts: Vec<ResolvedHostTree>,
    pub(super) pattern_hosts: Vec<ResolvedPatternTree>,
    pub(super) site_policy_layer: Option<SitePolicyLayer>,
}

impl Router {
    /// 按静态域名注册独立隔离的路由子树：域名不区分大小写，入站请求自动剥离合法 `:port` 与尾点后匹配。
    /// 隔离不变量：命中已注册域名的请求只在该域名路由树内匹配，未命中直接返回 404，不回退默认路由树或插件默认路由；
    /// 顶层 `Router::layer` 不作用于域名子树，重复注册同一域名时自动合并（路径冲突收成启动错误）。
    pub fn host(&mut self, host: &str, configure: impl FnOnce(&mut RouteGroup)) -> &mut Self {
        let normalized = match normalize_host_binding(host) {
            Ok(normalized) => normalized,
            Err(reason) => {
                self.startup_errors
                    .push(format!("Router::host({host:?}): {reason}"));
                return self;
            }
        };
        if self.has_redirect_for(&normalized) {
            self.startup_errors.push(format!(
                "host {normalized:?} cannot have both a host_redirect and business routes"
            ));
            return self;
        }
        let label = format!("host {normalized:?}");
        self.register_host(HostBinding::Static(normalized), &label, configure)
    }

    /// 将同一组路由一次构建并挂载到多个静态域名：校验列表非空、规范化每个域名并拒绝同调用内重复或与 `host_redirect` 冲突。
    /// 闭包 `configure` 只执行一次，生成的路由子树共享挂到全部域名并复用与 [`Router::host`] 相同的合并与冲突检测。
    pub fn hosts(&mut self, hosts: &[&str], configure: impl FnOnce(&mut RouteGroup)) -> &mut Self {
        if hosts.is_empty() {
            self.startup_errors
                .push("Router::hosts: host list must not be empty".to_owned());
            return self;
        }
        let mut normalized_hosts = Vec::with_capacity(hosts.len());
        let mut seen = HashSet::with_capacity(hosts.len());
        let mut had_error = false;
        for raw in hosts {
            let normalized = match normalize_host_binding(raw) {
                Ok(host) => host,
                Err(reason) => {
                    self.startup_errors
                        .push(format!("Router::hosts({raw:?}): {reason}"));
                    had_error = true;
                    continue;
                }
            };
            if !seen.insert(normalized.clone()) {
                self.startup_errors
                    .push(format!("Router::hosts: duplicate host {normalized:?}"));
                had_error = true;
                continue;
            }
            if self.has_redirect_for(&normalized) {
                self.startup_errors.push(format!(
                    "host {normalized:?} cannot have both a host_redirect and business routes"
                ));
                had_error = true;
                continue;
            }
            normalized_hosts.push(normalized);
        }
        if had_error {
            return self;
        }
        let label = format!("hosts {normalized_hosts:?}");
        let Some(finalized) = self.build_host_group(&label, configure) else {
            return self;
        };
        let FinalizedGroup {
            inner,
            ws,
            table,
            error_formatters,
            site_policies,
            #[cfg(feature = "openapi")]
            api_docs,
        } = finalized;
        let inner = Router::apply_error_formatters(inner, error_formatters);
        #[cfg(feature = "openapi")]
        self.api_docs.merge(api_docs);

        let last_index = normalized_hosts.len() - 1;
        let mut shared = Some((inner, ws, table, site_policies));
        for (index, host) in normalized_hosts.into_iter().enumerate() {
            let (host_inner, host_ws, host_table, host_policies) = if index == last_index {
                shared.take().expect("shared host group exists")
            } else {
                let (inner_ref, ws_ref, table_ref, policy_ref) =
                    shared.as_ref().expect("shared host group exists");
                (
                    inner_ref.clone(),
                    ws_ref.iter().map(clone_ws_route).collect(),
                    table_ref.clone(),
                    policy_ref.clone(),
                )
            };
            self.attach_static_host(host, host_inner, host_ws, host_table, host_policies);
        }
        self
    }

    /// 从 `ConfigRepository` 的配置键动态绑定域名隔离路由树：非空字符串经规范化后生效，空字符串或 `null` 表示禁用该域名路由组。
    /// 缺键、非字符串或非法域名在 `config check`、`routes` 与启动期统一报配置错误；隔离语义与 [`Router::host`] 相同。
    pub fn host_from_config(
        &mut self,
        config_key: &str,
        configure: impl FnOnce(&mut RouteGroup),
    ) -> &mut Self {
        if let Err(reason) = validate_config_key(config_key) {
            self.startup_errors.push(format!(
                "Router::host_from_config({config_key:?}): {reason}"
            ));
            return self;
        }
        let label = format!("host_from_config({config_key:?})");
        self.register_host(
            HostBinding::ConfigKey(config_key.to_owned()),
            &label,
            configure,
        )
    }

    pub(super) fn has_redirect_for(&self, host: &str) -> bool {
        self.host_redirects
            .iter()
            .any(|rule| rule.from_host == host)
    }

    pub(super) fn build_host_group(
        &mut self,
        label: &str,
        configure: impl FnOnce(&mut RouteGroup),
    ) -> Option<FinalizedGroup> {
        let mut group = RouteGroup::scoped(String::new());
        if let Err(reason) = catch_route_conflict(|| configure(&mut group)) {
            self.startup_errors
                .push(format!("route group for {label} panicked: {reason}"));
            return None;
        }
        for (path, _, _) in &mut group.auth_decls {
            *path = format!("{label} {path}");
        }
        self.finalize_group(group, label)
    }

    fn register_host(
        &mut self,
        binding: HostBinding,
        label: &str,
        configure: impl FnOnce(&mut RouteGroup),
    ) -> &mut Self {
        let Some(finalized) = self.build_host_group(label, configure) else {
            return self;
        };
        let FinalizedGroup {
            inner,
            ws,
            table,
            error_formatters,
            site_policies,
            #[cfg(feature = "openapi")]
            api_docs,
        } = finalized;
        let inner = Router::apply_error_formatters(inner, error_formatters);
        match binding {
            HostBinding::Static(host) => {
                if self.attach_static_host(host, inner, ws, table, site_policies) {
                    #[cfg(feature = "openapi")]
                    self.api_docs.merge(api_docs);
                }
            }
            HostBinding::ConfigKey(key) => {
                self.host_entries.push(HostEntry {
                    binding: HostBinding::ConfigKey(key),
                    inner,
                    ws,
                    table,
                    site_policies,
                });
                #[cfg(feature = "openapi")]
                self.api_docs.merge(api_docs);
            }
        }
        self
    }

    fn attach_static_host(
        &mut self,
        host: String,
        inner: CoreRouter,
        ws: Vec<WsRoute>,
        mut table: Vec<RouteInfo>,
        site_policies: SitePolicyScope,
    ) -> bool {
        if let Some(existing) = self
            .host_entries
            .iter_mut()
            .find(|entry| matches!(&entry.binding, HostBinding::Static(known) if *known == host))
        {
            for route in ws {
                if existing.ws.iter().any(|known| known.path == route.path) {
                    self.startup_errors.push(format!(
                        "duplicate WebSocket route {} for host {host:?}",
                        route.path
                    ));
                    table.retain(|info| info.kind != RouteKind::Ws || info.path != route.path);
                } else {
                    existing.ws.push(route);
                }
            }
            let current = existing.inner.clone();
            return match catch_route_conflict(move || current.merge(inner)) {
                Ok(merged) => {
                    existing.inner = merged;
                    existing.table.extend(table);
                    existing.site_policies.merge_from(site_policies);
                    true
                }
                Err(reason) => {
                    self.startup_errors
                        .push(format!("conflicting routes for host {host:?}: {reason}"));
                    false
                }
            };
        }
        self.host_entries.push(HostEntry {
            binding: HostBinding::Static(host),
            inner,
            ws,
            table,
            site_policies,
        });
        true
    }
}

fn clone_ws_route(route: &WsRoute) -> WsRoute {
    WsRoute {
        path: route.path.clone(),
        handler: Arc::clone(&route.handler),
        get: route.get.as_ref().map(Arc::clone),
        protocols: route.protocols.clone(),
    }
}
