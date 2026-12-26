//! HTTP 方法过滤器 `MethodFilter` 与方法路由器 `MethodRoute`。

use super::dispatch::{CompiledMethodTable, merge_slot};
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

    /// 当场将中间件套到当前已登记的方法槽位、兜底以及 405 响应上（对齐 axum 0.8，使 `post(h).layer(cors)` 的 OPTIONS 预检经由中间件）。
    pub fn layer<M: Middleware>(mut self, middleware: M) -> Self
    where
        S: 'static,
    {
        let mw: Arc<dyn Middleware> = Arc::new(middleware);
        self.wrap_for_router_layer(&mw);
        self
    }

    /// 是否至少登记了一个显式 HTTP 方法（不含 `fallback`/`any`）。
    pub(crate) fn has_explicit_methods(&self) -> bool {
        self.get.is_some()
            || self.head.is_some()
            || self.post.is_some()
            || self.put.is_some()
            || self.patch.is_some()
            || self.delete.is_some()
            || self.options.is_some()
            || self.trace.is_some()
            || self.connect.is_some()
    }

    /// 仅将中间件套到当前已登记的显式 HTTP 方法槽位上，不包裹 `fallback` 与 405；
    /// 若尚未登记任何显式方法（例如仅 `any(h)`），直接 panic，杜绝静默漏掉认证/限流层。
    pub fn route_layer<M: Middleware>(mut self, middleware: M) -> Self
    where
        S: 'static,
    {
        assert!(
            self.has_explicit_methods(),
            "MethodRoute::route_layer called on a MethodRoute without any explicit HTTP methods"
        );
        let mw: Arc<dyn Middleware> = Arc::new(middleware);
        self.wrap_explicit_methods(&mw);
        self
    }

    /// 供 `Router::nest` 下推内部去前缀层：只包裹已登记方法与兜底，不进入 `not_allowed_layers`，
    /// 避免内部去前缀层污染 405 中间件归属或顶掉合并时后登记的 CORS 层。
    pub(crate) fn wrap_strip_prefix(&mut self, middleware: &Arc<dyn Middleware>)
    where
        S: 'static,
    {
        self.wrap_explicit_methods(middleware);
        wrap_slot(&mut self.fallback, middleware);
    }

    /// 供 `Router::layer` / `Router::route_layer` / `Router::nest` 下推：同时包裹所有已登记方法槽位、兜底与 405 响应。
    pub(crate) fn wrap_for_router_layer(&mut self, middleware: &Arc<dyn Middleware>)
    where
        S: 'static,
    {
        self.wrap_explicit_methods(middleware);
        wrap_slot(&mut self.fallback, middleware);
        self.not_allowed_layers.push(Arc::clone(middleware));
    }

    fn wrap_explicit_methods(&mut self, middleware: &Arc<dyn Middleware>)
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
    }

    pub(crate) fn check_merge_conflicts(
        &self,
        path: Option<&str>,
        other: &Self,
    ) -> Result<(), String> {
        super::dispatch::check_method_conflicts(
            path,
            [
                (self.get.is_some() && other.get.is_some(), "GET"),
                (self.head.is_some() && other.head.is_some(), "HEAD"),
                (self.post.is_some() && other.post.is_some(), "POST"),
                (self.put.is_some() && other.put.is_some(), "PUT"),
                (self.patch.is_some() && other.patch.is_some(), "PATCH"),
                (self.delete.is_some() && other.delete.is_some(), "DELETE"),
                (self.options.is_some() && other.options.is_some(), "OPTIONS"),
                (self.trace.is_some() && other.trace.is_some(), "TRACE"),
                (self.connect.is_some() && other.connect.is_some(), "CONNECT"),
                (self.fallback.is_some() && other.fallback.is_some(), "ANY"),
            ],
        )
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
        // 统一 405 中间件归属规则：内部去前缀层不进入此表；合并同路径方法时，
        // 单侧带 405 层则保留该侧（后登记的 CORS 不会被空层或去前缀层顶掉），双侧都带时只留先登记侧不叠加执行。
        if self.not_allowed_layers.is_empty() {
            self.not_allowed_layers = other.not_allowed_layers;
        }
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
        let slots = [
            (MethodFilter::GET, &mut self.get, "GET"),
            (MethodFilter::HEAD, &mut self.head, "HEAD"),
            (MethodFilter::POST, &mut self.post, "POST"),
            (MethodFilter::PUT, &mut self.put, "PUT"),
            (MethodFilter::PATCH, &mut self.patch, "PATCH"),
            (MethodFilter::DELETE, &mut self.delete, "DELETE"),
            (MethodFilter::OPTIONS, &mut self.options, "OPTIONS"),
            (MethodFilter::TRACE, &mut self.trace, "TRACE"),
            (MethodFilter::CONNECT, &mut self.connect, "CONNECT"),
        ];
        for (bit, slot, name) in slots {
            if filter.contains(bit) {
                merge_slot(slot, Some(ep.clone()), name, None);
            }
        }
    }
}

fn wrap_slot<S: 'static>(slot: &mut Option<Endpoint<S>>, middleware: &Arc<dyn Middleware>) {
    if let Some(ep) = slot.take() {
        let mw = Arc::clone(middleware);
        *slot = Some(Arc::new(move |state: S| mw.wrap(ep(state))));
    }
}
