//! 嵌套子路由自定义兜底表、路径参数累加合并与 HEAD 响应体统一剥离。

use super::super::body::{Body, MatchedPath, OriginalUri, Request, Response};
use super::super::extract::PathParams;
use super::super::middleware::{BoxHttpService, Middleware};
use super::method::{Endpoint, MethodRoute};
use super::prefix::count_prefix_segments;
use super::{Fallback, default_not_found_response};
use http::Method;
use http::header::{CONTENT_LENGTH, HeaderValue};
use std::collections::BTreeMap;
use std::sync::Arc;

const NEST_REST_PARAM: &str = "__kxed_nest_rest";

type NestedMatch = (BoxHttpService, Vec<(Box<str>, Box<str>)>);

pub(super) struct NestedFallback<S> {
    pub(super) prefix: String,
    pub(super) endpoint: Endpoint<S>,
}

impl<S> Clone for NestedFallback<S> {
    fn clone(&self) -> Self {
        Self {
            prefix: self.prefix.clone(),
            endpoint: Arc::clone(&self.endpoint),
        }
    }
}

impl<S: 'static> NestedFallback<S> {
    pub(super) fn wrap(&mut self, middleware: &Arc<dyn Middleware>) {
        let ep = Arc::clone(&self.endpoint);
        let mw = Arc::clone(middleware);
        self.endpoint = Arc::new(move |state: S| mw.wrap(ep(state)));
    }

    pub(super) fn with_state(self, state: S) -> NestedFallback<()>
    where
        S: Clone + Send + Sync + 'static,
    {
        let svc = (self.endpoint)(state);
        NestedFallback {
            prefix: self.prefix,
            endpoint: Arc::new(move |()| svc.clone()),
        }
    }
}

struct CompiledNestedEntry {
    segment_count: usize,
    matcher: matchit::Router<()>,
    service: BoxHttpService,
}

pub(super) struct CompiledNestedFallbacks {
    entries: Vec<CompiledNestedEntry>,
}

impl CompiledNestedFallbacks {
    pub(super) fn compile(fallbacks: Vec<NestedFallback<()>>) -> Self {
        let mut entries = Vec::with_capacity(fallbacks.len());
        for fb in fallbacks {
            let prefix = fb.prefix.trim_end_matches('/');
            let mut matcher = matchit::Router::new();
            let _ = matcher.insert(prefix, ());
            let _ = matcher.insert(format!("{prefix}/"), ());
            let _ = matcher.insert(format!("{prefix}/{{*{NEST_REST_PARAM}}}"), ());
            entries.push(CompiledNestedEntry {
                segment_count: count_prefix_segments(prefix),
                matcher,
                service: (fb.endpoint)(()),
            });
        }
        // 更长前缀优先匹配，保证深层嵌套兜底优先于浅层嵌套兜底。
        entries.sort_by_key(|a| std::cmp::Reverse(a.segment_count));
        Self { entries }
    }

    pub(super) fn match_path(&self, path: &str) -> Option<NestedMatch> {
        for entry in &self.entries {
            if let Ok(matched) = entry.matcher.at(path) {
                let params: Vec<(Box<str>, Box<str>)> = matched
                    .params
                    .iter()
                    .filter(|(k, _)| *k != NEST_REST_PARAM)
                    .map(|(k, v)| (Box::from(k), Box::from(v)))
                    .collect();
                return Some((entry.service.clone(), params));
            }
        }
        None
    }
}

/// 将新匹配到的路径参数累加到请求扩展中，保留外层已有参数。
pub(super) fn merge_path_params(req: &mut Request, extra: Vec<(Box<str>, Box<str>)>) {
    if let Some(existing) = req.extensions().get::<PathParams>()
        && !existing.0.is_empty()
    {
        if extra.is_empty() {
            return;
        }
        let mut merged: Vec<(Box<str>, Box<str>)> = existing.0.to_vec();
        for (k, v) in extra {
            if let Some(slot) = merged.iter_mut().find(|(ek, _)| *ek == k) {
                slot.1 = v;
            } else {
                merged.push((k, v));
            }
        }
        req.extensions_mut().insert(PathParams(Arc::from(merged)));
        return;
    }
    req.extensions_mut().insert(PathParams(Arc::from(extra)));
}

/// 统一剥离 `HEAD` 请求的响应体（保留或补全 `Content-Length`），覆盖 GET 派生、显式 `head`、`any` 与所有兜底响应。
pub(super) fn strip_head_response_body(res: Response) -> Response {
    let (mut parts, body) = res.into_parts();
    if !parts.headers.contains_key(CONTENT_LENGTH)
        && let Some(len) = http_body::Body::size_hint(&body).exact()
    {
        parts.headers.insert(CONTENT_LENGTH, HeaderValue::from(len));
    }
    Response::from_parts(parts, Body::empty())
}

struct MatchedRouteEntry {
    template: Arc<str>,
    service: BoxHttpService,
}

pub(super) fn compile_router_service(
    routes: BTreeMap<String, MethodRoute<()>>,
    nested_fallbacks: Vec<NestedFallback<()>>,
    fallback: Fallback<()>,
) -> BoxHttpService {
    let mut matcher = matchit::Router::new();
    for (path, route) in routes {
        let template: Arc<str> = Arc::from(path.as_str());
        let service = route.into_service(());
        if let Err(err) = matcher.insert(path.clone(), MatchedRouteEntry { template, service }) {
            panic!("invalid or conflicting route `{path}`: {err}");
        }
    }
    let matcher = Arc::new(matcher);
    let nested_fallbacks = Arc::new(CompiledNestedFallbacks::compile(nested_fallbacks));
    let fallback = match fallback {
        Fallback::Default => None,
        Fallback::DefaultLayered(fb) | Fallback::Custom(fb) => Some(fb(())),
    };
    BoxHttpService::from_fn(move |mut req: Request| {
        let matcher = Arc::clone(&matcher);
        let nested_fallbacks = Arc::clone(&nested_fallbacks);
        let fallback = fallback.clone();
        async move {
            let is_head = *req.method() == Method::HEAD;
            if req.extensions().get::<OriginalUri>().is_none() {
                let uri = req.uri().clone();
                req.extensions_mut().insert(OriginalUri(uri));
            }
            let path = req.uri().path().to_owned();
            let res = if let Ok(matched) = matcher.at(&path) {
                let params: Vec<(Box<str>, Box<str>)> = matched
                    .params
                    .iter()
                    .map(|(k, v)| (Box::from(k), Box::from(v)))
                    .collect();
                req.extensions_mut()
                    .insert(MatchedPath(Arc::clone(&matched.value.template)));
                merge_path_params(&mut req, params);
                let endpoint = matched.value.service.clone();
                endpoint.call(req).await
            } else if let Some((nested_fb, params)) = nested_fallbacks.match_path(&path) {
                merge_path_params(&mut req, params);
                nested_fb.call(req).await
            } else if let Some(fb) = fallback {
                fb.call(req).await
            } else {
                default_not_found_response()
            };
            if is_head {
                strip_head_response_body(res)
            } else {
                res
            }
        }
    })
}
