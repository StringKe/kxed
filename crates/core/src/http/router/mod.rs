//! 基于 `matchit 0.9.2` 的 HTTP 路由器 `Router<S>`。

mod dispatch;
mod method;
mod prefix;
#[cfg(test)]
mod tests;

pub use dispatch::{any, connect, delete, get, head, on, options, patch, post, put, trace};
pub use method::{MethodFilter, MethodRoute};
pub use prefix::{count_prefix_segments, strip_prefix_segments, strip_request_uri_prefix};

use super::body::{Body, MatchedPath, OriginalUri, Request, Response};
use super::extract::PathParams;
use super::handler::Handler;
use super::middleware::{BoxHttpService, Middleware};
use http::StatusCode;
use method::{Endpoint, endpoint_from_handler};
use prefix::StripPrefixMiddleware;
use std::collections::BTreeMap;
use std::sync::Arc;

enum Fallback<S> {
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

fn default_not_found_response() -> Response {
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
    fallback: Fallback<S>,
}

impl<S> Clone for Router<S> {
    fn clone(&self) -> Self {
        Self {
            routes: self.routes.clone(),
            matcher: self.matcher.clone(),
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
            fallback: Fallback::Default,
        }
    }

    fn insert_or_merge_route(&mut self, path: String, method_route: MethodRoute<S>) {
        if let Some(existing) = self.routes.remove(&path) {
            let merged = existing.merge_for_path(&path, method_route);
            self.routes.insert(path, merged);
            return;
        }
        if let Err(err) = self.matcher.insert(path.clone(), ()) {
            panic!("invalid or conflicting route `{path}`: {err}");
        }
        self.routes.insert(path, method_route);
    }

    /// 注册或合并同路径的不同 HTTP 方法；若路径语法非法、与已有参数路径冲突或方法重复则 panic。
    pub fn route(mut self, path: &str, method_route: MethodRoute<S>) -> Self {
        if !path.starts_with('/') {
            panic!("route path must start with `/`: {path}");
        }
        self.insert_or_merge_route(path.to_owned(), method_route);
        self
    }

    /// 合并另一棵路由树；存在路由冲突或双自定义 fallback 时 panic。
    pub fn merge(mut self, other: Self) -> Self {
        for (path, route) in other.routes {
            self.insert_or_merge_route(path, route);
        }
        self.fallback = match (self.fallback, other.fallback) {
            (Fallback::Custom(_), Fallback::Custom(_)) => {
                panic!("cannot merge two `Router`s that both have a fallback")
            }
            (Fallback::Custom(fb), _) | (_, Fallback::Custom(fb)) => Fallback::Custom(fb),
            (_, Fallback::DefaultLayered(fb))
            | (Fallback::DefaultLayered(fb), Fallback::Default) => Fallback::DefaultLayered(fb),
            (Fallback::Default, Fallback::Default) => Fallback::Default,
        };
        self
    }

    /// 将子路由树挂载到路径前缀下：进入子路由前剥离前缀（保留 `OriginalUri`），子路由的 fallback 仅在前缀内生效。
    pub fn nest(mut self, prefix: &str, other: Self) -> Self {
        let prefix = prefix.trim_end_matches('/');
        if !prefix.is_empty() && !prefix.starts_with('/') {
            panic!("nest prefix must start with `/`: {prefix}");
        }
        if prefix.is_empty() {
            return self.merge(other);
        }
        let segment_count = count_prefix_segments(prefix);
        let strip_mw: Arc<dyn Middleware> = Arc::new(StripPrefixMiddleware { segment_count });

        let mut has_root = false;
        let mut has_root_wildcard = false;
        let mut prefixed_routes: Vec<(String, MethodRoute<S>)> =
            Vec::with_capacity(other.routes.len() + 3);

        for (path, mut route) in other.routes {
            route.wrap_for_router_layer(&strip_mw);
            if path == "/" {
                has_root = true;
                prefixed_routes.push((prefix.to_owned(), route.clone()));
                prefixed_routes.push((format!("{prefix}/"), route));
            } else {
                if path.starts_with("/{*") {
                    has_root_wildcard = true;
                }
                prefixed_routes.push((format!("{prefix}{path}"), route));
            }
        }

        match other.fallback {
            Fallback::Default => {}
            Fallback::DefaultLayered(fb) | Fallback::Custom(fb) => {
                let mut fb_route = MethodRoute::from_fallback_endpoint(fb);
                fb_route.wrap_for_router_layer(&strip_mw);
                if !has_root {
                    prefixed_routes.push((prefix.to_owned(), fb_route.clone()));
                    prefixed_routes.push((format!("{prefix}/"), fb_route.clone()));
                }
                if !has_root_wildcard {
                    prefixed_routes.push((format!("{prefix}/{{*__kxed_nest_rest}}"), fb_route));
                }
            }
        }

        for (path, route) in prefixed_routes {
            self.insert_or_merge_route(path, route);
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

    /// 重置自定义兜底服务为默认 404，供子路由挂载时避免接管全站未匹配路径。
    pub fn reset_fallback(mut self) -> Self {
        self.fallback = Fallback::Default;
        self
    }

    /// 将中间件立即应用到当前已注册的路由（含 405）与 fallback（含默认 404），不影响之后新注册的路由。
    pub fn layer<M: Middleware>(mut self, middleware: M) -> Self {
        let shared: Arc<dyn Middleware> = Arc::new(middleware);
        for route in self.routes.values_mut() {
            route.wrap_for_router_layer(&shared);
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

    /// 仅将中间件立即应用到当前已注册的路由端点（含 405），不包裹 fallback 与 404。
    pub fn route_layer<M: Middleware>(mut self, middleware: M) -> Self {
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
            fallback,
        }
    }
}

struct MatchedRouteEntry {
    template: Arc<str>,
    service: BoxHttpService,
}

impl Router<()> {
    /// 编译为可共享的 [`BoxHttpService`]。
    pub fn into_service(self) -> BoxHttpService {
        let mut matcher = matchit::Router::new();
        for (path, route) in self.routes {
            let template: Arc<str> = Arc::from(path.as_str());
            let service = route.into_service(());
            if let Err(err) = matcher.insert(path.clone(), MatchedRouteEntry { template, service })
            {
                panic!("invalid or conflicting route `{path}`: {err}");
            }
        }
        let matcher = Arc::new(matcher);
        let fallback = match self.fallback {
            Fallback::Default => None,
            Fallback::DefaultLayered(fb) | Fallback::Custom(fb) => Some(fb(())),
        };
        BoxHttpService::from_fn(move |mut req: Request| {
            let matcher = Arc::clone(&matcher);
            let fallback = fallback.clone();
            async move {
                if req.extensions().get::<OriginalUri>().is_none() {
                    let uri = req.uri().clone();
                    req.extensions_mut().insert(OriginalUri(uri));
                }
                let path = req.uri().path().to_owned();
                if let Ok(matched) = matcher.at(&path) {
                    let params: Vec<(Box<str>, Box<str>)> = matched
                        .params
                        .iter()
                        .map(|(k, v)| (Box::from(k), Box::from(v)))
                        .collect();
                    req.extensions_mut()
                        .insert(MatchedPath(Arc::clone(&matched.value.template)));
                    req.extensions_mut().insert(PathParams(Arc::from(params)));
                    let endpoint = matched.value.service.clone();
                    return endpoint.call(req).await;
                }
                if let Some(fb) = fallback {
                    return fb.call(req).await;
                }
                default_not_found_response()
            }
        })
    }

    /// 单次调用便捷方法，适合测试或一次性分发。
    pub async fn call_oneshot(&self, req: Request) -> Response {
        self.clone().into_service().call(req).await
    }
}
