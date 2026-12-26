//! 基于 `matchit 0.9.2` 的 HTTP 路由器 `Router<S>`。

mod dispatch;
mod method;
mod nested;
mod prefix;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_round2;
#[cfg(test)]
mod tests_round3;

pub use dispatch::{any, connect, delete, get, head, on, options, patch, post, put, trace};
pub use method::{MethodFilter, MethodRoute};
pub use prefix::{count_prefix_segments, strip_prefix_segments, strip_request_uri_prefix};

use super::body::{Body, Request, Response};
use super::handler::Handler;
use super::middleware::{BoxHttpService, Middleware};
use http::StatusCode;
use method::{Endpoint, endpoint_from_handler};
use nested::{NestedFallback, compile_router_service, normalize_fallback_prefix};
use prefix::StripPrefixMiddleware;
use std::collections::BTreeMap;
use std::sync::Arc;

pub(super) enum Fallback<S> {
    /// 默认 404，尚未被任何 `Router::layer` 包裹。
    Default,
    /// 默认 404，已被 `Router::layer` 包裹；与另一棵同样无自定义 fallback 的路由树合并时不 panic。
    DefaultLayered(Endpoint<S>),
    /// 用户显式通过 `fallback` / `fallback_service` 注册的兜底处理。
    Custom(Endpoint<S>),
}

impl<S> Clone for Fallback<S> {
    fn clone(&self) -> Self {
        match self {
            Self::Default => Self::Default,
            Self::DefaultLayered(ep) => Self::DefaultLayered(Arc::clone(ep)),
            Self::Custom(ep) => Self::Custom(Arc::clone(ep)),
        }
    }
}

pub(super) fn default_not_found_response() -> Response {
    let mut res = Response::new(Body::empty());
    *res.status_mut() = StatusCode::NOT_FOUND;
    res
}

fn default_not_found_endpoint<S: 'static>() -> Endpoint<S> {
    Arc::new(|_state: S| BoxHttpService::from_fn(|_req| async { default_not_found_response() }))
}

fn wrap_endpoint<S: 'static>(ep: Endpoint<S>, middleware: &Arc<dyn Middleware>) -> Endpoint<S> {
    let mw = Arc::clone(middleware);
    Arc::new(move |state: S| mw.wrap(ep(state)))
}

/// 原生 HTTP 路由器，保持 `{param}`、`{*rest}`、段内前缀与严格尾斜杠语义。
pub struct Router<S = ()> {
    routes: BTreeMap<String, MethodRoute<S>>,
    matcher: matchit::Router<()>,
    nested_fallbacks: Vec<NestedFallback<S>>,
    fallback: Fallback<S>,
}

#[cfg(feature = "testing")]
thread_local! {
    static ROUTER_CLONE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// 测试辅助：返回当前线程内 `Router::clone` 的累计调用次数，避免进程全局计数器在并发测试间串扰。
#[cfg(feature = "testing")]
pub fn router_clone_count() -> usize {
    ROUTER_CLONE_COUNT.with(std::cell::Cell::get)
}

impl<S> Clone for Router<S> {
    fn clone(&self) -> Self {
        #[cfg(feature = "testing")]
        ROUTER_CLONE_COUNT.with(|c| c.set(c.get() + 1));
        Self {
            routes: self.routes.clone(),
            matcher: self.matcher.clone(),
            nested_fallbacks: self.nested_fallbacks.clone(),
            fallback: self.fallback.clone(),
        }
    }
}

impl<S: 'static> Default for Router<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S> std::fmt::Debug for Router<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Router")
            .field("routes", &self.routes.keys().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

impl<S: 'static> Router<S> {
    pub fn new() -> Self {
        Self {
            routes: BTreeMap::new(),
            matcher: matchit::Router::new(),
            nested_fallbacks: Vec::new(),
            fallback: Fallback::Default,
        }
    }

    /// 原地增量注册或合并同路径方法；冲突时返回 `Err` 且保持现有路由表不变，避免外层全表 clone。
    pub fn try_route(&mut self, path: &str, method_route: MethodRoute<S>) -> Result<(), String> {
        if !path.starts_with('/') {
            return Err(format!("route path must start with `/`: {path}"));
        }
        if let Some(existing) = self.routes.get(path) {
            existing.check_merge_conflicts(Some(path), &method_route)?;
            let existing = self.routes.remove(path).expect("checked");
            let merged = existing.merge_for_path(path, method_route);
            self.routes.insert(path.to_owned(), merged);
            return Ok(());
        }
        self.matcher
            .insert(path.to_owned(), ())
            .map_err(|err| format!("invalid or conflicting route `{path}`: {err}"))?;
        self.routes.insert(path.to_owned(), method_route);
        Ok(())
    }

    /// 注册或合并同路径的不同 HTTP 方法；若路径语法非法、与已有参数路径冲突或方法重复则 panic。
    pub fn route(mut self, path: &str, method_route: MethodRoute<S>) -> Self {
        if let Err(err) = self.try_route(path, method_route) {
            panic!("{err}");
        }
        self
    }

    /// 原地合并另一棵路由树；发生冲突时返回 `Err` 且不破坏已有路由。
    pub fn try_merge(&mut self, other: Self) -> Result<(), String> {
        if matches!(
            (&self.fallback, &other.fallback),
            (Fallback::Custom(_), Fallback::Custom(_))
        ) {
            return Err("cannot merge two `Router`s that both have a fallback".to_owned());
        }
        let mut staged_matcher = self.matcher.clone();
        for (path, route) in &other.routes {
            if let Some(existing) = self.routes.get(path) {
                existing.check_merge_conflicts(Some(path), route)?;
            } else {
                staged_matcher
                    .insert(path.clone(), ())
                    .map_err(|err| format!("invalid or conflicting route `{path}`: {err}"))?;
            }
        }
        self.matcher = staged_matcher;
        for (path, route) in other.routes {
            if let Some(existing) = self.routes.remove(&path) {
                let merged = existing.merge_for_path(&path, route);
                self.routes.insert(path, merged);
            } else {
                self.routes.insert(path, route);
            }
        }
        self.nested_fallbacks.extend(other.nested_fallbacks);
        let prev = std::mem::replace(&mut self.fallback, Fallback::Default);
        self.fallback = match (prev, other.fallback) {
            (Fallback::Custom(fb), _) | (_, Fallback::Custom(fb)) => Fallback::Custom(fb),
            (_, Fallback::DefaultLayered(fb))
            | (Fallback::DefaultLayered(fb), Fallback::Default) => Fallback::DefaultLayered(fb),
            (Fallback::Default, Fallback::Default) => Fallback::Default,
        };
        Ok(())
    }

    /// 合并另一棵路由树；存在路由冲突或双自定义 fallback 时 panic。
    pub fn merge(mut self, other: Self) -> Self {
        if let Err(err) = self.try_merge(other) {
            panic!("{err}");
        }
        self
    }

    /// 原地将子路由树挂载到路径前缀下：剥离前缀并保留 `OriginalUri`，仅将自定义兜底写入独立嵌套兜底表。
    pub fn try_nest(&mut self, prefix: &str, other: Self) -> Result<(), String> {
        let prefix = prefix.trim_end_matches('/');
        if !prefix.is_empty() && !prefix.starts_with('/') {
            return Err(format!("nest prefix must start with `/`: {prefix}"));
        }
        if prefix.is_empty() {
            return self.try_merge(other);
        }
        let segment_count = count_prefix_segments(prefix);
        let strip_mw: Arc<dyn Middleware> = Arc::new(StripPrefixMiddleware { segment_count });

        let mut prefixed_routes: Vec<(String, MethodRoute<S>)> =
            Vec::with_capacity(other.routes.len());
        let mut staged_matcher = self.matcher.clone();
        for (path, mut route) in other.routes {
            route.wrap_strip_prefix(&strip_mw);
            let full = if path == "/" {
                prefix.to_owned()
            } else {
                format!("{prefix}{path}")
            };
            if let Some(existing) = self.routes.get(&full) {
                existing.check_merge_conflicts(Some(&full), &route)?;
            } else {
                staged_matcher
                    .insert(full.clone(), ())
                    .map_err(|err| format!("invalid or conflicting route `{full}`: {err}"))?;
            }
            prefixed_routes.push((full, route));
        }

        let mut incoming_fallbacks: Vec<NestedFallback<S>> =
            Vec::with_capacity(other.nested_fallbacks.len() + 1);
        for mut nested_fb in other.nested_fallbacks {
            nested_fb.prefix = format!("{prefix}{}", nested_fb.prefix);
            nested_fb.wrap(&strip_mw);
            incoming_fallbacks.push(nested_fb);
        }
        if let Fallback::Custom(fb) = other.fallback {
            incoming_fallbacks.push(NestedFallback {
                prefix: prefix.to_owned(),
                endpoint: wrap_endpoint(fb, &strip_mw),
            });
        }
        let mut seen_prefixes: Vec<String> = self
            .nested_fallbacks
            .iter()
            .map(|fb| normalize_fallback_prefix(&fb.prefix))
            .collect();
        for fb in &incoming_fallbacks {
            let norm = normalize_fallback_prefix(&fb.prefix);
            if seen_prefixes.contains(&norm) {
                return Err(format!(
                    "conflicting nested fallback for prefix `{}`",
                    fb.prefix
                ));
            }
            seen_prefixes.push(norm);
        }

        self.matcher = staged_matcher;
        for (full, route) in prefixed_routes {
            if let Some(existing) = self.routes.remove(&full) {
                self.routes
                    .insert(full.clone(), existing.merge_for_path(&full, route));
            } else {
                self.routes.insert(full, route);
            }
        }
        self.nested_fallbacks.extend(incoming_fallbacks);
        Ok(())
    }

    /// 将子路由树挂载到路径前缀下：进入子路由前剥离前缀（保留 `OriginalUri`），子路由的自定义 fallback 仅在前缀内生效。
    pub fn nest(mut self, prefix: &str, other: Self) -> Self {
        if let Err(err) = self.try_nest(prefix, other) {
            panic!("{err}");
        }
        self
    }

    /// 注册兜底处理函数（未命中任何路由时调用）。
    pub fn fallback<H, T>(mut self, handler: H) -> Self
    where
        H: Handler<T, S>,
        S: Clone + Send + Sync + 'static,
        T: 'static,
    {
        self.fallback = Fallback::Custom(endpoint_from_handler(handler));
        self
    }

    /// 注册类型擦除的兜底服务。
    pub fn fallback_service(mut self, service: BoxHttpService) -> Self {
        self.fallback = Fallback::Custom(Arc::new(move |_state: S| service.clone()));
        self
    }

    /// 重置自定义兜底与嵌套兜底为默认 404，供子路由挂载时避免接管全站未匹配路径。
    pub fn reset_fallback(mut self) -> Self {
        self.fallback = Fallback::Default;
        self.nested_fallbacks.clear();
        self
    }

    /// 将中间件立即应用到当前已注册的路由（含 405）、嵌套兜底与 fallback（含默认 404），不影响之后新注册的路由。
    pub fn layer<M: Middleware>(mut self, middleware: M) -> Self {
        let shared: Arc<dyn Middleware> = Arc::new(middleware);
        for route in self.routes.values_mut() {
            route.wrap_for_router_layer(&shared);
        }
        for nested_fb in &mut self.nested_fallbacks {
            nested_fb.wrap(&shared);
        }
        self.fallback = match self.fallback {
            Fallback::Default => {
                Fallback::DefaultLayered(wrap_endpoint(default_not_found_endpoint(), &shared))
            }
            Fallback::DefaultLayered(fb) => Fallback::DefaultLayered(wrap_endpoint(fb, &shared)),
            Fallback::Custom(fb) => Fallback::Custom(wrap_endpoint(fb, &shared)),
        };
        self
    }

    /// 仅将中间件立即应用到当前已注册的路由端点（含 405），不包裹 fallback 与嵌套兜底；在零路由 Router 上调用会 panic。
    pub fn route_layer<M: Middleware>(mut self, middleware: M) -> Self {
        assert!(
            !self.routes.is_empty(),
            "Adding a route_layer to a router without any routes has no effect"
        );
        let shared: Arc<dyn Middleware> = Arc::new(middleware);
        for route in self.routes.values_mut() {
            route.wrap_for_router_layer(&shared);
        }
        self
    }

    /// 绑定状态并将 `Router<S>` 转为无状态 `Router<()>`。
    pub fn with_state(self, state: S) -> Router<()>
    where
        S: Clone + Send + Sync + 'static,
    {
        let routes = self
            .routes
            .into_iter()
            .map(|(path, route)| (path, route.with_state(state.clone())))
            .collect();
        let nested_fallbacks = self
            .nested_fallbacks
            .into_iter()
            .map(|fb| fb.with_state(state.clone()))
            .collect();
        let bind_ep = |fb: Endpoint<S>| -> Endpoint<()> {
            let svc = fb(state.clone());
            Arc::new(move |()| svc.clone()) as Endpoint<()>
        };
        let fallback = match self.fallback {
            Fallback::Default => Fallback::Default,
            Fallback::DefaultLayered(fb) => Fallback::DefaultLayered(bind_ep(fb)),
            Fallback::Custom(fb) => Fallback::Custom(bind_ep(fb)),
        };
        Router {
            routes,
            matcher: self.matcher,
            nested_fallbacks,
            fallback,
        }
    }
}

impl Router<()> {
    /// 编译为可共享的 [`BoxHttpService`]。
    pub fn into_service(self) -> BoxHttpService {
        compile_router_service(self.routes, self.nested_fallbacks, self.fallback)
    }

    /// 单次调用便捷方法，适合测试或一次性分发。
    pub async fn call_oneshot(&self, req: Request) -> Response {
        self.clone().into_service().call(req).await
    }
}
