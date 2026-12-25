use kxed_core::http::header::{
    ACCESS_CONTROL_ALLOW_CREDENTIALS, ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS,
    ACCESS_CONTROL_ALLOW_ORIGIN, ACCESS_CONTROL_REQUEST_METHOD, ORIGIN, VARY,
};
use kxed_core::http::middleware::{BoxHttpService, Middleware};
use kxed_core::http::{Body, HeaderName, HeaderValue, Method, Request, Response, StatusCode};
use std::collections::BTreeSet;
use std::sync::Arc;

const ALLOWED_METHODS: HeaderValue =
    HeaderValue::from_static("GET,HEAD,POST,PUT,PATCH,DELETE,OPTIONS");
const PREFLIGHT_VARY: HeaderValue = HeaderValue::from_static(
    "origin, access-control-request-method, access-control-request-headers",
);
const ORIGIN_VARY: HeaderValue = HeaderValue::from_static("origin");

/// 自研 CORS 中间件配置：支持 `*` 或显式源白名单、凭据头与允许的请求头列表。
#[derive(Clone)]
pub(crate) struct CorsPolicy {
    allow_any_origin: bool,
    allowed_origins: Arc<[HeaderValue]>,
    allow_headers: Option<HeaderValue>,
    allow_credentials: bool,
}

impl CorsPolicy {
    pub(crate) fn new(
        allow_any_origin: bool,
        allowed_origins: Vec<HeaderValue>,
        allow_headers: Vec<HeaderName>,
        allow_credentials: bool,
    ) -> Self {
        let allow_headers = if allow_headers.is_empty() {
            None
        } else {
            let joined = allow_headers
                .iter()
                .map(HeaderName::as_str)
                .collect::<Vec<_>>()
                .join(",");
            HeaderValue::from_str(&joined).ok()
        };
        Self {
            allow_any_origin,
            allowed_origins: allowed_origins.into(),
            allow_headers,
            allow_credentials,
        }
    }

    fn resolve_origin(&self, request: &Request) -> Option<HeaderValue> {
        if self.allow_any_origin {
            return Some(HeaderValue::from_static("*"));
        }
        let origin = request.headers().get(ORIGIN)?;
        self.allowed_origins
            .iter()
            .find(|allowed| *allowed == origin)
            .cloned()
    }

    fn build_preflight(&self, request: &Request) -> Response {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::OK;
        response.headers_mut().append(VARY, PREFLIGHT_VARY);
        let headers = response.headers_mut();
        if let Some(origin) = self.resolve_origin(request) {
            headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, origin);
            if self.allow_credentials {
                headers.insert(
                    ACCESS_CONTROL_ALLOW_CREDENTIALS,
                    HeaderValue::from_static("true"),
                );
            }
            headers.insert(ACCESS_CONTROL_ALLOW_METHODS, ALLOWED_METHODS);
            if let Some(allow_headers) = &self.allow_headers {
                headers.insert(ACCESS_CONTROL_ALLOW_HEADERS, allow_headers.clone());
            }
        }
        response
    }

    fn decorate_response(&self, origin: Option<HeaderValue>, response: &mut Response) {
        let headers = response.headers_mut();
        if !self.allow_any_origin {
            headers.append(VARY, ORIGIN_VARY);
        }
        if let Some(origin) = origin {
            headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, origin);
            if self.allow_credentials {
                headers.insert(
                    ACCESS_CONTROL_ALLOW_CREDENTIALS,
                    HeaderValue::from_static("true"),
                );
            }
        }
    }
}

/// 仅将同时携带 `Origin` 与 `Access-Control-Request-Method` 的预检请求交由 CORS 层直接应答，普通 `OPTIONS` 请求继续进入限流与业务路由；
/// 命中 `exempt_path_prefixes` 或 `exempt_paths` 的请求整个绕过 CORS 层。
#[derive(Clone)]
pub(crate) struct PreflightLayer {
    cors: CorsPolicy,
    exempt_prefixes: Arc<[String]>,
    exempt_paths: Arc<BTreeSet<Box<str>>>,
}

impl PreflightLayer {
    pub(crate) fn new(
        cors: CorsPolicy,
        exempt_prefixes: Vec<String>,
        exempt_paths: BTreeSet<Box<str>>,
    ) -> Self {
        Self {
            cors,
            exempt_prefixes: exempt_prefixes.into(),
            exempt_paths: Arc::new(exempt_paths),
        }
    }

    /// 路径无法规范化时不豁免，避免 `%2f`、点段等写法借道。
    fn is_exempt(&self, path: &str) -> bool {
        if self.exempt_prefixes.is_empty() && self.exempt_paths.is_empty() {
            return false;
        }
        kxed_core::canonical_path(path).is_some_and(|path| {
            self.exempt_paths.contains(path.as_ref())
                || self
                    .exempt_prefixes
                    .iter()
                    .any(|prefix| kxed_core::matches_path_prefix(&path, prefix))
        })
    }
}

impl Middleware for PreflightLayer {
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        let layer = self.clone();
        BoxHttpService::from_fn(move |request: Request| {
            let layer = layer.clone();
            let next = next.clone();
            async move {
                if layer.is_exempt(request.uri().path()) {
                    return next.call(request).await;
                }
                if request.method() == Method::OPTIONS {
                    if is_preflight(&request) {
                        return layer.cors.build_preflight(&request);
                    }
                    return next.call(request).await;
                }
                let origin = layer.cors.resolve_origin(&request);
                let mut response = next.call(request).await;
                layer.cors.decorate_response(origin, &mut response);
                response
            }
        })
    }
}

fn is_preflight(request: &Request) -> bool {
    let headers = request.headers();
    headers.contains_key(ORIGIN) && headers.contains_key(ACCESS_CONTROL_REQUEST_METHOD)
}
