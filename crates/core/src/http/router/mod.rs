//! 基于 `matchit 0.9.2` 的 HTTP 路由器 `Router<S>`。

mod dispatch;
mod method;

pub use dispatch::{any, connect, delete, get, head, on, options, patch, post, put, trace};
pub use method::{MethodFilter, MethodRoute};

use super::body::{Body, MatchedPath, OriginalUri, Request, Response};
use super::extract::PathParams;
use super::handler::Handler;
use super::middleware::{BoxHttpService, Middleware};
use http::StatusCode;
use method::{Endpoint, endpoint_from_handler};
use std::collections::BTreeMap;
use std::sync::Arc;

/// 原生 HTTP 路由器，保持 `{param}`、`{*rest}`、段内前缀与严格尾斜杠语义。
pub struct Router<S = ()> {
    routes: BTreeMap<String, MethodRoute<S>>,
    fallback: Option<Endpoint<S>>,
    layers: Vec<Arc<dyn Middleware>>,
}

impl<S> Clone for Router<S> {
    fn clone(&self) -> Self {
        Self {
            routes: self.routes.clone(),
            fallback: self.fallback.clone(),
            layers: self.layers.clone(),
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
            fallback: None,
            layers: Vec::new(),
        }
    }

    /// 注册或合并同路径的不同 HTTP 方法；若路径语法非法、与已有参数路径冲突或方法重复则 panic。
    pub fn route(mut self, path: &str, method_route: MethodRoute<S>) -> Self {
        if !path.starts_with('/') {
            panic!("route path must start with `/`: {path}");
        }
        if let Some(existing) = self.routes.remove(path) {
            let merged = existing.merge_for_path(path, method_route);
            self.routes.insert(path.to_owned(), merged);
            return self;
        }
        self.routes.insert(path.to_owned(), method_route);
        self.validate_paths();
        self
    }

    /// 合并另一棵路由树；存在路由冲突或双 fallback 时 panic。
    pub fn merge(mut self, mut other: Self) -> Self {
        if !self.layers.is_empty() {
            let self_layers = std::mem::take(&mut self.layers);
            for route in self.routes.values_mut() {
                for layer in &self_layers {
                    route.push_layer(Arc::clone(layer));
                }
            }
            if let Some(fb) = self.fallback.take() {
                self.fallback = Some(Arc::new(move |state: S| {
                    let mut svc = fb(state);
                    for layer in &self_layers {
                        svc = layer.wrap(svc);
                    }
                    svc
                }));
            }
        }
        if !other.layers.is_empty() {
            let other_layers = std::mem::take(&mut other.layers);
            for route in other.routes.values_mut() {
                for layer in &other_layers {
                    route.push_layer(Arc::clone(layer));
                }
            }
            if let Some(fb) = other.fallback.take() {
                other.fallback = Some(Arc::new(move |state: S| {
                    let mut svc = fb(state);
                    for layer in &other_layers {
                        svc = layer.wrap(svc);
                    }
                    svc
                }));
            }
        }
        for (path, route) in other.routes {
            if let Some(existing) = self.routes.remove(&path) {
                let merged = existing.merge_for_path(&path, route);
                self.routes.insert(path, merged);
            } else {
                self.routes.insert(path, route);
            }
        }
        if let Some(fb) = other.fallback {
            if self.fallback.is_some() {
                panic!("cannot merge two `Router`s that both have a fallback");
            }
            self.fallback = Some(fb);
        }
        self.validate_paths();
        self
    }

    /// 将子路由树挂载到路径前缀下，并保留子路由树自身的中间件。
    pub fn nest(self, prefix: &str, mut other: Self) -> Self {
        let prefix = prefix.trim_end_matches('/');
        if !prefix.is_empty() && !prefix.starts_with('/') {
            panic!("nest prefix must start with `/`: {prefix}");
        }
        if !other.layers.is_empty() {
            for route in other.routes.values_mut() {
                for layer in &other.layers {
                    route.push_layer(Arc::clone(layer));
                }
            }
            if let Some(fb) = other.fallback.take() {
                let fb_layers = std::mem::take(&mut other.layers);
                other.fallback = Some(Arc::new(move |state: S| {
                    let mut svc = fb(state);
                    for layer in &fb_layers {
                        svc = layer.wrap(svc);
                    }
                    svc
                }));
            } else {
                other.layers.clear();
            }
        }
        let prefixed_routes = other
            .routes
            .into_iter()
            .map(|(path, route)| {
                let joined = if prefix.is_empty() {
                    path
                } else if path == "/" {
                    prefix.to_owned()
                } else {
                    format!("{prefix}{path}")
                };
                (joined, route)
            })
            .collect();
        self.merge(Self {
            routes: prefixed_routes,
            fallback: other.fallback,
            layers: Vec::new(),
        })
    }

    /// 注册兜底处理函数（未命中任何路由时调用）。
    pub fn fallback<H, T>(mut self, handler: H) -> Self
    where
        H: Handler<T, S>,
        S: Clone + Send + Sync + 'static,
        T: 'static,
    {
        self.fallback = Some(endpoint_from_handler(handler));
        self
    }

    /// 注册类型擦除的兜底服务。
    pub fn fallback_service(mut self, service: BoxHttpService) -> Self {
        self.fallback = Some(Arc::new(move |_state: S| service.clone()));
        self
    }

    /// 将中间件应用到整棵路由树（含 fallback、404 与 405）。
    pub fn layer<M: Middleware>(mut self, middleware: M) -> Self {
        self.layers.push(Arc::new(middleware));
        self
    }

    /// 仅将中间件应用到当前已注册的路由端点，不包裹 fallback。
    pub fn route_layer<M: Middleware>(mut self, middleware: M) -> Self {
        let shared: Arc<dyn Middleware> = Arc::new(middleware);
        for route in self.routes.values_mut() {
            route.push_layer(Arc::clone(&shared));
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
        let fallback = self.fallback.map(|fb| {
            let svc = fb(state);
            Arc::new(move |()| svc.clone()) as Endpoint<()>
        });
        Router {
            routes,
            fallback,
            layers: self.layers,
        }
    }

    fn validate_paths(&self) {
        let mut matcher = matchit::Router::new();
        for path in self.routes.keys() {
            if let Err(err) = matcher.insert(path, ()) {
                panic!("invalid or conflicting route `{path}`: {err}");
            }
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
        let fallback = self.fallback.map(|fb| fb(()));
        let mut service = BoxHttpService::from_fn(move |mut req: Request| {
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
                let mut res = Response::new(Body::empty());
                *res.status_mut() = StatusCode::NOT_FOUND;
                res
            }
        });
        for layer in self.layers {
            service = layer.wrap(service);
        }
        service
    }

    /// 单次调用便捷方法，适合测试或一次性分发。
    pub async fn call_oneshot(&self, req: Request) -> Response {
        self.clone().into_service().call(req).await
    }
}
