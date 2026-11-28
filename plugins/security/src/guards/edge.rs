use super::Guard;
use axum::extract::Request;
use axum::http::header::{AUTHORIZATION, COOKIE, PROXY_AUTHORIZATION, SET_COOKIE};
use axum::http::{header::Entry, HeaderName, HeaderValue};
use axum::response::Response;

/// 最外层响应头与敏感凭据标记守卫：对所有响应（含被内层拦截的 308/400/403/429）注入安全响应头并标记凭据头敏感位。
pub(crate) struct Edge {
    pub(crate) overriding: Vec<(HeaderName, HeaderValue)>,
    /// 仅在下游路由未显式设置同名响应头时写入默认值。
    pub(crate) fallback: Vec<(HeaderName, HeaderValue)>,
}

impl Guard for Edge {
    type Ctx = ();

    fn enter(&self, request: &mut Request) -> Result<(), Box<Response>> {
        for (name, value) in request.headers_mut().iter_mut() {
            if *name == AUTHORIZATION || *name == COOKIE || *name == PROXY_AUTHORIZATION {
                value.set_sensitive(true);
            }
        }
        Ok(())
    }

    fn leave(&self, _ctx: (), response: &mut Response) {
        let headers = response.headers_mut();
        for (name, value) in &self.overriding {
            headers.insert(name.clone(), value.clone());
        }
        for (name, value) in &self.fallback {
            if let Entry::Vacant(slot) = headers.entry(name) {
                slot.insert(value.clone());
            }
        }
        if let Entry::Occupied(mut set_cookie) = headers.entry(SET_COOKIE) {
            for value in set_cookie.iter_mut() {
                value.set_sensitive(true);
            }
        }
    }
}
