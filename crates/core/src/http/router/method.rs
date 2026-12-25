//! HTTP 方法过滤器 `MethodFilter` 与方法路由器 `MethodRoute`。

use super::dispatch::CompiledMethodTable;
use crate::http::handler::{Handler, handler_into_service};
use crate::http::middleware::{BoxHttpService, Middleware};
use http::Method;
use std::sync::Arc;

bitflags::bitflags! {
    /// HTTP 方法位掩码过滤器。
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct MethodFilter: u16 {
        const DELETE  = 1 << 0;
        const GET     = 1 << 1;
        const HEAD    = 1 << 2;
        const OPTIONS = 1 << 3;
        const PATCH   = 1 << 4;
        const POST    = 1 << 5;
        const PUT     = 1 << 6;
        const TRACE   = 1 << 7;
        const CONNECT = 1 << 8;
    }
}

impl MethodFilter {
    pub const fn or(self, other: Self) -> Self {
        self.union(other)
    }

    pub fn from_method(method: &Method) -> Option<Self> {
        match *method {
            Method::DELETE => Some(Self::DELETE),
            Method::GET => Some(Self::GET),
            Method::HEAD => Some(Self::HEAD),
            Method::OPTIONS => Some(Self::OPTIONS),
            Method::PATCH => Some(Self::PATCH),
            Method::POST => Some(Self::POST),
            Method::PUT => Some(Self::PUT),
            Method::TRACE => Some(Self::TRACE),
            Method::CONNECT => Some(Self::CONNECT),
            _ => None,
        }
    }
}

pub(crate) type Endpoint<S> = Arc<dyn Fn(S) -> BoxHttpService + Send + Sync>;

pub(crate) fn endpoint_from_handler<H, T, S>(handler: H) -> Endpoint<S>
where
    H: Handler<T, S>,
    S: Clone + Send + Sync + 'static,
    T: 'static,
{
    Arc::new(move |state: S| handler_into_service(handler.clone(), state))
}

/// 单路径上的多方法分发器；注册 `GET` 自动支持 `HEAD` 并剥离响应体，405 自动生成 `Allow` 头。
pub struct MethodRoute<S = ()> {
    get: Option<Endpoint<S>>,
    head: Option<Endpoint<S>>,
    post: Option<Endpoint<S>>,
    put: Option<Endpoint<S>>,
    patch: Option<Endpoint<S>>,
    delete: Option<Endpoint<S>>,
    options: Option<Endpoint<S>>,
    trace: Option<Endpoint<S>>,
    connect: Option<Endpoint<S>>,
    fallback: Option<Endpoint<S>>,
    /// 仅由 `Router::layer` / `Router::route_layer` 注入，用于包裹 405 响应；
    /// `MethodRoute::layer` 当场包裹已登记方法槽位，不进入此处，避免合并串方法且 405 不经过 `MethodRoute::layer`。
    not_allowed_layers: Vec<Arc<dyn Middleware>>,
}

impl<S> Clone for MethodRoute<S> {
    fn clone(&self) -> Self {
        Self {
            get: self.get.clone(),
            head: self.head.clone(),
            post: self.post.clone(),
            put: self.put.clone(),
            patch: self.patch.clone(),
            delete: self.delete.clone(),
            options: self.options.clone(),
            trace: self.trace.clone(),
            connect: self.connect.clone(),
            fallback: self.fallback.clone(),
            not_allowed_layers: self.not_allowed_layers.clone(),
        }
    }
}

impl<S> Default for MethodRoute<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S> std::fmt::Debug for MethodRoute<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MethodRoute").finish_non_exhaustive()
    }
}

macro_rules! method_builder {
    ($name:ident, $filter:ident) => {
        pub fn $name<H, T>(self, handler: H) -> Self
        where
            H: Handler<T, S>,
            S: Clone + Send + Sync + 'static,
            T: 'static,
        {
            self.on(MethodFilter::$filter, handler)
        }
    };
}

impl<S> MethodRoute<S> {
    pub fn new() -> Self {
        Self {
            get: None,
            head: None,
            post: None,
            put: None,
            patch: None,
            delete: None,
            options: None,
            trace: None,
            connect: None,
            fallback: None,
            not_allowed_layers: Vec::new(),
        }
    }

    pub(crate) fn from_fallback_endpoint(endpoint: Endpoint<S>) -> Self {
        let mut route = Self::new();
        route.fallback = Some(endpoint);
        route
    }

    pub fn on<H, T>(mut self, filter: MethodFilter, handler: H) -> Self
    where
        H: Handler<T, S>,
        S: Clone + Send + Sync + 'static,
        T: 'static,
    {
        let ep = endpoint_from_handler(handler);
        self.set_endpoint(filter, ep);
        self
    }

    method_builder!(get, GET);
    method_builder!(head, HEAD);
    method_builder!(post, POST);
    method_builder!(put, PUT);
    method_builder!(patch, PATCH);
    method_builder!(delete, DELETE);
    method_builder!(options, OPTIONS);
    method_builder!(trace, TRACE);
    method_builder!(connect, CONNECT);

    pub fn any<H, T>(mut self, handler: H) -> Self
    where
        H: Handler<T, S>,
        S: Clone + Send + Sync + 'static,
        T: 'static,
    {
        self.fallback = Some(endpoint_from_handler(handler));
        self
    }

    pub fn fallback<H, T>(self, handler: H) -> Self
    where
        H: Handler<T, S>,
        S: Clone + Send + Sync + 'static,
        T: 'static,
    {
        self.any(handler)
    }

    /// 当场将中间件套到当前已登记的方法槽位上，不包裹后续合并进来的其他方法，也不包裹 405。
    pub fn layer<M: Middleware>(mut self, middleware: M) -> Self
    where
        S: 'static,
    {
        let mw: Arc<dyn Middleware> = Arc::new(middleware);
        self.wrap_registered_slots(&mw);
        self
    }

    pub fn route_layer<M: Middleware>(self, middleware: M) -> Self
    where
        S: 'static,
    {
        self.layer(middleware)
    }

    /// 供 `Router::layer` / `Router::route_layer` / `Router::nest` 下推：同时包裹所有已登记方法槽位与 405 响应。
    pub(crate) fn wrap_for_router_layer(&mut self, middleware: &Arc<dyn Middleware>)
    where
        S: 'static,
    {
        self.wrap_registered_slots(middleware);
        self.not_allowed_layers.push(Arc::clone(middleware));
    }

    fn wrap_registered_slots(&mut self, middleware: &Arc<dyn Middleware>)
    where
        S: 'static,
    {
        wrap_slot(&mut self.get, middleware);
        wrap_slot(&mut self.head, middleware);
        wrap_slot(&mut self.post, middleware);
        wrap_slot(&mut self.put, middleware);
        wrap_slot(&mut self.patch, middleware);
        wrap_slot(&mut self.delete, middleware);
        wrap_slot(&mut self.options, middleware);
        wrap_slot(&mut self.trace, middleware);
        wrap_slot(&mut self.connect, middleware);
        wrap_slot(&mut self.fallback, middleware);
    }

    pub fn merge(self, other: Self) -> Self {
        self.merge_inner(None, other)
    }

    pub(crate) fn merge_for_path(self, path: &str, other: Self) -> Self {
        self.merge_inner(Some(path), other)
    }

    fn merge_inner(mut self, path: Option<&str>, other: Self) -> Self {
        merge_slot(&mut self.get, other.get, "GET", path);
        merge_slot(&mut self.head, other.head, "HEAD", path);
        merge_slot(&mut self.post, other.post, "POST", path);
        merge_slot(&mut self.put, other.put, "PUT", path);
        merge_slot(&mut self.patch, other.patch, "PATCH", path);
        merge_slot(&mut self.delete, other.delete, "DELETE", path);
        merge_slot(&mut self.options, other.options, "OPTIONS", path);
        merge_slot(&mut self.trace, other.trace, "TRACE", path);
        merge_slot(&mut self.connect, other.connect, "CONNECT", path);
        merge_slot(&mut self.fallback, other.fallback, "ANY", path);
        self.not_allowed_layers.extend(other.not_allowed_layers);
        self
    }

    pub fn with_state(self, state: S) -> MethodRoute<()>
    where
        S: Clone + Send + Sync + 'static,
    {
        let bind = |slot: Option<Endpoint<S>>| -> Option<Endpoint<()>> {
            slot.map(|ep| {
                let svc = ep(state.clone());
                Arc::new(move |()| svc.clone()) as Endpoint<()>
            })
        };
        MethodRoute {
            get: bind(self.get),
            head: bind(self.head),
            post: bind(self.post),
            put: bind(self.put),
            patch: bind(self.patch),
            delete: bind(self.delete),
            options: bind(self.options),
            trace: bind(self.trace),
            connect: bind(self.connect),
            fallback: bind(self.fallback),
            not_allowed_layers: self.not_allowed_layers,
        }
    }

    pub(crate) fn into_service(self, state: S) -> BoxHttpService
    where
        S: Clone + Send + Sync + 'static,
    {
        let build = |slot: Option<Endpoint<S>>| slot.map(|ep| ep(state.clone()));
        let table = Arc::new(CompiledMethodTable::new(
            build(self.get),
            build(self.head),
            build(self.post),
            build(self.put),
            build(self.patch),
            build(self.delete),
            build(self.options),
            build(self.trace),
            build(self.connect),
            build(self.fallback),
            self.not_allowed_layers,
        ));
        BoxHttpService::from_fn(move |req| {
            let table = Arc::clone(&table);
            async move { table.dispatch(req).await }
        })
    }

    fn set_endpoint(&mut self, filter: MethodFilter, ep: Endpoint<S>) {
        if filter.contains(MethodFilter::GET) {
            merge_slot(&mut self.get, Some(ep.clone()), "GET", None);
        }
        if filter.contains(MethodFilter::HEAD) {
            merge_slot(&mut self.head, Some(ep.clone()), "HEAD", None);
        }
        if filter.contains(MethodFilter::POST) {
            merge_slot(&mut self.post, Some(ep.clone()), "POST", None);
        }
        if filter.contains(MethodFilter::PUT) {
            merge_slot(&mut self.put, Some(ep.clone()), "PUT", None);
        }
        if filter.contains(MethodFilter::PATCH) {
            merge_slot(&mut self.patch, Some(ep.clone()), "PATCH", None);
        }
        if filter.contains(MethodFilter::DELETE) {
            merge_slot(&mut self.delete, Some(ep.clone()), "DELETE", None);
        }
        if filter.contains(MethodFilter::OPTIONS) {
            merge_slot(&mut self.options, Some(ep.clone()), "OPTIONS", None);
        }
        if filter.contains(MethodFilter::TRACE) {
            merge_slot(&mut self.trace, Some(ep.clone()), "TRACE", None);
        }
        if filter.contains(MethodFilter::CONNECT) {
            merge_slot(&mut self.connect, Some(ep), "CONNECT", None);
        }
    }
}

fn wrap_slot<S: 'static>(slot: &mut Option<Endpoint<S>>, middleware: &Arc<dyn Middleware>) {
    if let Some(ep) = slot.take() {
        let mw = Arc::clone(middleware);
        *slot = Some(Arc::new(move |state: S| mw.wrap(ep(state))));
    }
}

fn merge_slot<T>(dst: &mut Option<T>, src: Option<T>, method: &str, path: Option<&str>) {
    if let Some(src) = src {
        if dst.is_some() {
            match path {
                Some(path) => panic!("overlapping method route for `{method} {path}`"),
                None => panic!("overlapping method route for `{method}`"),
            }
        }
        *dst = Some(src);
    }
}
