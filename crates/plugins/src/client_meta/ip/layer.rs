//! 按国家保护路由的中间件：国家取当前请求 [`ClientIp`](kxed_core::ClientIp) 在 MMDB 里的 `country`。

use crate::client_meta::ip::{IpError, IpInfo};
use kxed_core::http::extract::{FromRequestParts, Request};
use kxed_core::http::middleware::{BoxHttpService, HttpService, Middleware};
use kxed_core::http::response::{IntoResponse, Response};
use std::sync::Arc;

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

/// [`require_country`] 返回的中间件。
#[must_use = "a route layer does nothing until passed to `.layer(..)`"]
#[derive(Clone, Debug)]
pub struct RequireCountry(Arc<Vec<String>>);

impl Middleware for RequireCountry {
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        BoxHttpService::new(RequireCountryService {
            inner: next,
            allowed: self.0.clone(),
        })
    }
}

/// [`RequireCountry`] 包住的服务：国家在名单里时调用内层，否则直接回错误响应。
#[derive(Clone, Debug)]
pub struct RequireCountryService<S = BoxHttpService> {
    inner: S,
    allowed: Arc<Vec<String>>,
}

impl<S: HttpService> HttpService for RequireCountryService<S> {
    async fn call(&self, request: Request) -> Response {
        let (mut parts, body) = request.into_parts();
        let info = match <IpInfo as FromRequestParts<()>>::from_request_parts(&mut parts, &()).await
        {
            Ok(info) => info,
            Err(error) => return error.into_response(),
        };
        if info
            .country
            .is_some_and(|country| self.allowed.contains(&country))
        {
            self.inner.call(Request::from_parts(parts, body)).await
        } else {
            kxed_core::AppErr::from(IpError::CountryDenied).into_response()
        }
    }
}
