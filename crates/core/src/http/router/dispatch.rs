//! 已编译的方法转发表（`GET` 自动支持 `HEAD` 并剥离响应体；405 自动生成 `Allow` 头）与顶层快捷构造器。

use super::method::{MethodFilter, MethodRoute};
use crate::http::body::{Body, Request, Response};
use crate::http::handler::Handler;
use crate::http::middleware::{BoxHttpService, Middleware};
use http::header::{ALLOW, HeaderValue};
use http::{Method, StatusCode};
use std::sync::Arc;

pub(super) struct CompiledMethodTable {
    get: Option<BoxHttpService>,
    head: Option<BoxHttpService>,
    post: Option<BoxHttpService>,
    put: Option<BoxHttpService>,
    patch: Option<BoxHttpService>,
    delete: Option<BoxHttpService>,
    options: Option<BoxHttpService>,
    trace: Option<BoxHttpService>,
    connect: Option<BoxHttpService>,
    fallback: Option<BoxHttpService>,
    allow_header: Option<HeaderValue>,
    not_allowed: BoxHttpService,
}

impl CompiledMethodTable {
    #[expect(clippy::too_many_arguments)]
    pub(super) fn new(
        get: Option<BoxHttpService>,
        head: Option<BoxHttpService>,
        post: Option<BoxHttpService>,
        put: Option<BoxHttpService>,
        patch: Option<BoxHttpService>,
        delete: Option<BoxHttpService>,
        options: Option<BoxHttpService>,
        trace: Option<BoxHttpService>,
        connect: Option<BoxHttpService>,
        fallback: Option<BoxHttpService>,
        not_allowed_layers: Vec<Arc<dyn Middleware>>,
    ) -> Self {
        let mut allowed = Vec::new();
        if get.is_some() {
            allowed.push("GET");
            allowed.push("HEAD");
        } else if head.is_some() {
            allowed.push("HEAD");
        }
        if post.is_some() {
            allowed.push("POST");
        }
        if put.is_some() {
            allowed.push("PUT");
        }
        if patch.is_some() {
            allowed.push("PATCH");
        }
        if delete.is_some() {
            allowed.push("DELETE");
        }
        if options.is_some() {
            allowed.push("OPTIONS");
        }
        if trace.is_some() {
            allowed.push("TRACE");
        }
        if connect.is_some() {
            allowed.push("CONNECT");
        }
        let allow_header = (!allowed.is_empty())
            .then(|| HeaderValue::from_str(&allowed.join(",")).ok())
            .flatten();
        let allow_for_405 = allow_header.clone();
        let mut not_allowed = BoxHttpService::from_fn(move |_req: Request| {
            let allow_header = allow_for_405.clone();
            async move {
                let mut res = Response::new(Body::empty());
                *res.status_mut() = StatusCode::METHOD_NOT_ALLOWED;
                if let Some(value) = allow_header {
                    res.headers_mut().insert(ALLOW, value);
                }
                res
            }
        });
        for layer in not_allowed_layers {
            not_allowed = layer.wrap(not_allowed);
        }
        Self {
            get,
            head,
            post,
            put,
            patch,
            delete,
            options,
            trace,
            connect,
            fallback,
            allow_header,
            not_allowed,
        }
    }

    pub(super) async fn dispatch(&self, req: Request) -> Response {
        let method = req.method().clone();
        if method == Method::HEAD {
            if let Some(svc) = &self.head {
                return svc.call(req).await;
            }
            if let Some(svc) = &self.get {
                // 响应体剥离与 Content-Length 补齐由外层 `strip_head_response_body` 统一且幂等执行，
                // 避免流式 GET 先被换成空体后被外层误补 `Content-Length: 0`。
                return svc.call(req).await;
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
        if let Some(svc) = matched {
            return svc.call(req).await;
        }
        if let Some(svc) = &self.fallback {
            let mut res = svc.call(req).await;
            if let Some(allow) = &self.allow_header
                && !res.headers().contains_key(ALLOW)
            {
                res.headers_mut().insert(ALLOW, allow.clone());
            }
            return res;
        }
        self.not_allowed.call(req).await
    }
}

pub(super) fn merge_slot<T>(dst: &mut Option<T>, src: Option<T>, method: &str, path: Option<&str>) {
    if let Some(src) = src {
        if dst.is_some() {
            match path {
                Some(path) => panic!("Overlapping method route for `{method} {path}`"),
                None => panic!("Overlapping method route for `{method}`"),
            }
        }
        *dst = Some(src);
    }
}

pub(super) fn check_method_conflicts(
    path: Option<&str>,
    checks: [(bool, &'static str); 10],
) -> Result<(), String> {
    for (conflict, method) in checks {
        if conflict {
            return Err(match path {
                Some(p) => format!("Handler for `{method} {p}` already exists"),
                None => format!(
                    "Overlapping method route. Cannot merge two method routes that both define `{method}`"
                ),
            });
        }
    }
    Ok(())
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
