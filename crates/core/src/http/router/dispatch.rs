//! 已编译的方法转发表（`GET` 自动支持 `HEAD` 并剥离响应体；405 自动生成 `Allow` 头）与顶层快捷构造器。

use super::method::{MethodFilter, MethodRoute};
use crate::http::body::{Body, Request, Response};
use crate::http::handler::Handler;
use crate::http::middleware::BoxHttpService;
use http::header::{ALLOW, CONTENT_LENGTH, HeaderValue};
use http::{Method, StatusCode};

pub(super) struct CompiledMethodTable {
    pub(super) get: Option<BoxHttpService>,
    pub(super) head: Option<BoxHttpService>,
    pub(super) post: Option<BoxHttpService>,
    pub(super) put: Option<BoxHttpService>,
    pub(super) patch: Option<BoxHttpService>,
    pub(super) delete: Option<BoxHttpService>,
    pub(super) options: Option<BoxHttpService>,
    pub(super) trace: Option<BoxHttpService>,
    pub(super) connect: Option<BoxHttpService>,
    pub(super) fallback: Option<BoxHttpService>,
}

impl CompiledMethodTable {
    pub(super) async fn dispatch(&self, req: Request) -> Response {
        let method = req.method().clone();
        if method == Method::HEAD {
            if let Some(svc) = &self.head {
                return svc.call(req).await;
            }
            if let Some(svc) = &self.get {
                let res = svc.call(req).await;
                let (mut parts, body) = res.into_parts();
                if !parts.headers.contains_key(CONTENT_LENGTH)
                    && let Some(len) = http_body::Body::size_hint(&body).exact()
                {
                    parts.headers.insert(CONTENT_LENGTH, HeaderValue::from(len));
                }
                return Response::from_parts(parts, Body::empty());
            }
        }
        let matched = match method {
            Method::GET => self.get.as_ref(),
            Method::POST => self.post.as_ref(),
            Method::PUT => self.put.as_ref(),
            Method::PATCH => self.patch.as_ref(),
            Method::DELETE => self.delete.as_ref(),
            Method::OPTIONS => self.options.as_ref(),
            Method::TRACE => self.trace.as_ref(),
            Method::CONNECT => self.connect.as_ref(),
            _ => None,
        };
        if let Some(svc) = matched.or(self.fallback.as_ref()) {
            return svc.call(req).await;
        }
        self.method_not_allowed()
    }

    fn method_not_allowed(&self) -> Response {
        let mut allowed = Vec::new();
        if self.get.is_some() {
            allowed.push("GET");
            allowed.push("HEAD");
        } else if self.head.is_some() {
            allowed.push("HEAD");
        }
        if self.post.is_some() {
            allowed.push("POST");
        }
        if self.put.is_some() {
            allowed.push("PUT");
        }
        if self.patch.is_some() {
            allowed.push("PATCH");
        }
        if self.delete.is_some() {
            allowed.push("DELETE");
        }
        if self.options.is_some() {
            allowed.push("OPTIONS");
        }
        if self.trace.is_some() {
            allowed.push("TRACE");
        }
        if self.connect.is_some() {
            allowed.push("CONNECT");
        }
        let mut res = Response::new(Body::empty());
        *res.status_mut() = StatusCode::METHOD_NOT_ALLOWED;
        if let Ok(value) = HeaderValue::from_str(&allowed.join(",")) {
            res.headers_mut().insert(ALLOW, value);
        }
        res
    }
}

macro_rules! top_level_method {
    ($name:ident, $filter:ident) => {
        pub fn $name<H, T, S>(handler: H) -> MethodRoute<S>
        where
            H: Handler<T, S>,
            S: Clone + Send + Sync + 'static,
            T: 'static,
        {
            MethodRoute::new().on(MethodFilter::$filter, handler)
        }
    };
}

top_level_method!(get, GET);
top_level_method!(head, HEAD);
top_level_method!(post, POST);
top_level_method!(put, PUT);
top_level_method!(patch, PATCH);
top_level_method!(delete, DELETE);
top_level_method!(options, OPTIONS);
top_level_method!(trace, TRACE);
top_level_method!(connect, CONNECT);

pub fn on<H, T, S>(filter: MethodFilter, handler: H) -> MethodRoute<S>
where
    H: Handler<T, S>,
    S: Clone + Send + Sync + 'static,
    T: 'static,
{
    MethodRoute::new().on(filter, handler)
}

pub fn any<H, T, S>(handler: H) -> MethodRoute<S>
where
    H: Handler<T, S>,
    S: Clone + Send + Sync + 'static,
    T: 'static,
{
    MethodRoute::new().any(handler)
}
