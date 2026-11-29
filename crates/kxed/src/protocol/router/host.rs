//! 域名隔离路由树：`Router::host` 与 `Router::host_from_config` 按规范化请求 Host 独立路由与隔离中间件。

use super::group::FinalizedGroup;
use super::host_config::{resolve_config_host, validate_config_key};
use super::host_dispatch::{normalize_host_binding, HostDispatch};
use super::{RouteGroup, Router};
use crate::runtime::WsRoute;
use axum::Router as AxumRouter;
use kxed_core::command::{RouteInfo, RouteKind};
use kxed_core::{catch_route_conflict, claims_reserved_http_path, ConfigRepository};
use serde_json::Value;

/// 域名路由子树的绑定方式：静态域名或启动期从 `ConfigRepository` 解析的配置键。
pub(super) enum HostBinding {
    Static(String),
    ConfigKey(String),
}

/// 一条已收尾闭包的域名路由子树；静态与配置键绑定共享同一套合并、冲突与保留路径校验。
pub(super) struct HostEntry {
    pub(super) binding: HostBinding,
    pub(super) inner: AxumRouter,
    pub(super) ws: Vec<WsRoute>,
    pub(super) table: Vec<RouteInfo>,
}

/// 已按当前配置解析合并后的生效域名路由树，供 Transport 装配 HTTP 与 WebSocket 分发器。
pub(crate) struct ResolvedHostTree {
    pub(crate) host: String,
    pub(crate) inner: AxumRouter,
    pub(crate) ws: Vec<WsRoute>,
    pub(crate) table: Vec<RouteInfo>,
}

impl Router {
    /// 按静态域名注册独立隔离的路由子树：域名不区分大小写，入站请求自动剥离合法 `:port` 与尾点后匹配。
    /// 隔离不变量：命中已注册域名的请求只在该域名路由树内匹配，未命中直接返回 404，绝不回退默认路由树或插件默认路由；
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
        let label = format!("host {normalized:?}");
        self.register_host(HostBinding::Static(normalized), &label, configure)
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

    fn register_host(
        &mut self,
        binding: HostBinding,
        label: &str,
        configure: impl FnOnce(&mut RouteGroup),
    ) -> &mut Self {
        let mut group = RouteGroup::scoped(String::new());
        if let Err(reason) = catch_route_conflict(|| configure(&mut group)) {
            self.startup_errors
                .push(format!("route group for {label} panicked: {reason}"));
            return self;
        }
        let Some(finalized) = self.finalize_group(group, label) else {
            return self;
        };
        let FinalizedGroup {
            inner,
            ws,
            mut table,
            #[cfg(feature = "openapi")]
            api_docs,
        } = finalized;
        if let HostBinding::Static(host) = &binding {
            if let Some(existing) = self
                .host_entries
                .iter_mut()
                .find(|entry| matches!(&entry.binding, HostBinding::Static(known) if known == host))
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
                match catch_route_conflict(move || current.merge(inner)) {
                    Ok(merged) => {
                        existing.inner = merged;
                        existing.table.extend(table);
                        #[cfg(feature = "openapi")]
                        self.api_docs.merge(api_docs);
                    }
                    Err(reason) => self
                        .startup_errors
                        .push(format!("conflicting routes for host {host:?}: {reason}")),
                }
                return self;
            }
        }
        self.host_entries.push(HostEntry {
            binding,
            inner,
            ws,
            table,
        });
        #[cfg(feature = "openapi")]
        self.api_docs.merge(api_docs);
        self
    }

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
            if claims_reserved_http_path(router) {
                return Err(format!(
                    "route conflict for host {host:?}: /healthz, /readyz, and /metrics are reserved by kxed"
                ));
            }
        }
        Ok(merged
            .into_iter()
            .map(|(host, _, _, table)| (host, table))
            .collect())
    }

    /// 消费全部域名路由子树并按当前配置解析合并，供 `TransportPlugin::start` 构造运行时分发器。
    pub(crate) fn take_resolved_hosts(
        &mut self,
        repository: &ConfigRepository,
    ) -> Result<Vec<ResolvedHostTree>, String> {
        let entries = std::mem::take(&mut self.host_entries);
        let mut resolved: Vec<ResolvedHostTree> = Vec::new();
        for entry in entries {
            let Some(host) = resolve_binding(&entry.binding, repository)? else {
                continue;
            };
            if let Some(existing) = resolved.iter_mut().find(|tree| tree.host == host) {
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
                existing.table.extend(entry.table);
            } else {
                resolved.push(ResolvedHostTree {
                    host,
                    inner: entry.inner,
                    ws: entry.ws,
                    table: entry.table,
                });
            }
        }
        for tree in &resolved {
            if claims_reserved_http_path(&tree.inner) {
                return Err(format!(
                    "route conflict for host {:?}: /healthz, /readyz, and /metrics are reserved by kxed",
                    tree.host
                ));
            }
        }
        Ok(resolved)
    }

    /// 全部域名子树中的路由元信息，供 `App::route_names` 收集命名路由而不把专属域名路径混入默认路由冲突检查。
    pub(crate) fn host_route_infos(&self) -> impl Iterator<Item = &RouteInfo> {
        self.host_entries
            .iter()
            .flat_map(|entry| entry.table.iter())
    }

    /// 本路由表（默认路由或任意生效域名子树）是否登记了 WebSocket 路由，供 `separate_ws` 与 `about` 判定。
    pub(crate) fn has_ws_routes(&self, repository: &ConfigRepository) -> bool {
        if !self.ws.is_empty() {
            return true;
        }
        self.host_entries.iter().any(|entry| {
            !entry.ws.is_empty()
                && resolve_binding(&entry.binding, repository).is_ok_and(|host| host.is_some())
        })
    }

    /// 将仅含静态 `Router::host` 的路由表打包为 `kxed::axum::Router`，供 `Router::into_axum` 离线与单测直接使用。
    pub(super) fn into_static_axum(mut self) -> Result<AxumRouter, String> {
        let mut trees = Vec::with_capacity(self.host_entries.len());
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
            if claims_reserved_http_path(&entry.inner) {
                return Err(format!(
                    "route conflict for host {host:?}: /healthz, /readyz, and /metrics are reserved by kxed"
                ));
            }
            trees.push((host, entry.inner));
        }
        Ok(match HostDispatch::from_routers(trees) {
            Some(dispatch) => dispatch.wrap(self.inner),
            None => self.inner,
        })
    }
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
