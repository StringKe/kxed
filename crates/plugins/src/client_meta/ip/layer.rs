//! 按国家保护路由的 tower layer：国家取当前请求 [`ClientIp`](kxed_core::ClientIp) 在 MMDB 里的 `country`。

use crate::client_meta::ip::{IpError, IpInfo};
use axum::extract::{FromRequestParts, Request};
use axum::response::{IntoResponse, Response};
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower::{Layer, Service};

/// 按 ISO 3166-1 alpha-2 国家代码白名单保护路由；国家不在名单内或未查到记录时返回 403 `ip_country_denied`，代码非两位 ASCII 字母时 panic。
#[track_caller]
#[must_use = "a route layer does nothing until passed to `.layer(..)`"]
pub fn require_country(countries: &[&str]) -> RequireCountry {
    let allowed = countries
        .iter()
        .map(|code| {
            assert!(
                code.len() == 2 && code.bytes().all(|byte| byte.is_ascii_alphabetic()),
                "require_country takes ISO 3166-1 alpha-2 codes, got {code:?}"
            );
            code.to_ascii_uppercase()
        })
        .collect();
    RequireCountry(Arc::new(allowed))
}

/// [`require_country`] 返回的 layer。
#[must_use = "a route layer does nothing until passed to `.layer(..)`"]
#[derive(Clone, Debug)]
pub struct RequireCountry(Arc<Vec<String>>);

impl<S> Layer<S> for RequireCountry {
    type Service = RequireCountryService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        RequireCountryService {
            inner,
            allowed: self.0.clone(),
        }
    }
}

/// [`RequireCountry`] 包住的 service：国家在名单里时调用内层，否则直接回错误响应。
#[derive(Clone, Debug)]
pub struct RequireCountryService<S> {
    inner: S,
    allowed: Arc<Vec<String>>,
}

impl<S> Service<Request> for RequireCountryService<S>
where
    S: Service<Request, Response = Response, Error = Infallible> + Clone + Send + 'static,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, request: Request) -> Self::Future {
        let clone = self.inner.clone();
        let mut ready = std::mem::replace(&mut self.inner, clone);
        let allowed = self.allowed.clone();
        // 请求体不是 Sync，借用请求跨 await 会让 future 失去 Send，先拆出 parts 再拼回。
        let (mut parts, body) = request.into_parts();
        Box::pin(async move {
            let info =
                match <IpInfo as FromRequestParts<()>>::from_request_parts(&mut parts, &()).await {
                    Ok(info) => info,
                    Err(error) => return Ok(error.into_response()),
                };
            if info
                .country
                .is_some_and(|country| allowed.contains(&country))
            {
                ready.call(Request::from_parts(parts, body)).await
            } else {
                Ok(kxed_core::AppErr::from(IpError::CountryDenied).into_response())
            }
        })
    }
}
