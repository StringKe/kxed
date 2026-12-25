use super::Guard;
use super::client_ip::ForwardedClient;
use axum::extract::Request;
use axum::http::header::{
    AUTHORIZATION, CONTENT_SECURITY_POLICY, COOKIE, PROXY_AUTHORIZATION, SET_COOKIE,
    STRICT_TRANSPORT_SECURITY,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, header::Entry};
use axum::response::Response;
use kxed_core::RequestScheme;
use kxed_web_site::SitePolicy;
use std::sync::Arc;

/// 最外层响应头与敏感凭据标记守卫：对所有响应（含被内层拦截的 308/400/403/429）注入安全响应头并标记凭据头敏感位。
pub(crate) struct Edge {
    pub(crate) overriding: Vec<(HeaderName, HeaderValue)>,
    /// 仅在下游路由未显式设置同名响应头时写入默认值。
    pub(crate) fallback: Vec<(HeaderName, HeaderValue)>,
    pub(crate) hsts: Option<HeaderValue>,
    pub(crate) hsts_on_http: bool,
    pub(crate) scheme_resolver: Option<ForwardedClient>,
}

pub(crate) struct EdgeCtx {
    policy: Option<Arc<SitePolicy>>,
    emit_hsts: bool,
}

impl Guard for Edge {
    type Ctx = EdgeCtx;

    fn enter(&self, request: &mut Request) -> Result<Self::Ctx, Box<Response>> {
        for (name, value) in request.headers_mut().iter_mut() {
            if *name == AUTHORIZATION || *name == COOKIE || *name == PROXY_AUTHORIZATION {
                value.set_sensitive(true);
            }
        }
        let is_https = match &self.scheme_resolver {
            Some(client) => client.scheme(request),
            None => RequestScheme::from_extensions(request.extensions()),
        }
        .is_https();
        Ok(EdgeCtx {
            policy: SitePolicy::from_extensions(request.extensions()).cloned(),
            emit_hsts: self.hsts_on_http || is_https,
        })
    }

    fn leave(&self, ctx: Self::Ctx, response: &mut Response) {
        let policy = response
            .extensions_mut()
            .remove::<Arc<SitePolicy>>()
            .or(ctx.policy);
        let headers = response.headers_mut();
        if ctx.emit_hsts {
            if let Some(hsts) = &self.hsts {
                headers.insert(STRICT_TRANSPORT_SECURITY, hsts.clone());
            }
        }
        for (name, value) in &self.overriding {
            headers.insert(name.clone(), value.clone());
        }
        for (name, value) in &self.fallback {
            if let Entry::Vacant(slot) = headers.entry(name) {
                slot.insert(value.clone());
            }
        }
        if let Some(policy) =
            policy.filter(|policy| !policy.security.extra_frame_ancestors.is_empty())
        {
            apply_extra_frame_ancestors(headers, &policy.security.extra_frame_ancestors);
        }
        if let Entry::Occupied(mut set_cookie) = headers.entry(SET_COOKIE) {
            for value in set_cookie.iter_mut() {
                value.set_sensitive(true);
            }
        }
    }
}

fn apply_extra_frame_ancestors(headers: &mut HeaderMap, extra: &[String]) {
    let mut valid: Vec<&str> = Vec::with_capacity(extra.len());
    for origin in extra {
        if is_valid_frame_ancestor(origin)
            && !valid.iter().any(|existing| same_source(existing, origin))
        {
            valid.push(origin.as_str());
        }
    }
    if valid.is_empty() {
        return;
    }
    match headers.entry(CONTENT_SECURITY_POLICY) {
        Entry::Occupied(mut existing) => {
            for value in existing.iter_mut() {
                if let Ok(csp) = value.to_str() {
                    let merged = merge_frame_ancestors(csp, &valid);
                    if let Ok(header) = HeaderValue::from_str(&merged) {
                        *value = header;
                    }
                }
            }
        }
        Entry::Vacant(slot) => {
            let directive = build_frame_ancestors(&[], &valid);
            if let Ok(header) = HeaderValue::from_str(&directive) {
                slot.insert(header);
            }
        }
    }
}

/// 仅接受可见 ASCII 字符且不含空白、`;`、`,` 与控制字符的来源，防止策略注入。
fn is_valid_frame_ancestor(origin: &str) -> bool {
    !origin.is_empty()
        && origin
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && !matches!(byte, b';' | b','))
}

fn same_source(existing: &str, candidate: &str) -> bool {
    if existing.starts_with('\'') && candidate.starts_with('\'') {
        existing.eq_ignore_ascii_case(candidate)
    } else {
        existing == candidate
    }
}

fn merge_frame_ancestors(csp: &str, extra: &[&str]) -> String {
    let mut directives = Vec::new();
    let mut found = false;
    for raw in csp.split(';') {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut tokens = trimmed.split_ascii_whitespace();
        let Some(name) = tokens.next() else {
            continue;
        };
        if name.eq_ignore_ascii_case("frame-ancestors") {
            found = true;
            let existing: Vec<&str> = tokens.collect();
            directives.push(build_frame_ancestors(&existing, extra));
        } else {
            directives.push(trimmed.to_owned());
        }
    }
    if !found {
        directives.push(build_frame_ancestors(&[], extra));
    }
    directives.join("; ")
}

fn build_frame_ancestors(existing: &[&str], extra: &[&str]) -> String {
    let replace_none =
        existing.is_empty() || (existing.len() == 1 && existing[0].eq_ignore_ascii_case("'none'"));
    let mut sources: Vec<&str> = if replace_none {
        vec!["'self'"]
    } else {
        existing.to_vec()
    };
    for candidate in extra {
        if !sources.iter().any(|source| same_source(source, candidate)) {
            sources.push(candidate);
        }
    }
    let mut directive = String::from("frame-ancestors");
    for source in sources {
        directive.push(' ');
        directive.push_str(source);
    }
    directive
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;

    const DEFAULT_CSP: &str = "default-src 'none'; frame-ancestors 'none'; base-uri 'none'";
    const LIVECELL_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";

    fn edge_with_default_csp() -> Edge {
        Edge {
            overriding: Vec::new(),
            fallback: vec![(
                CONTENT_SECURITY_POLICY,
                HeaderValue::from_static(DEFAULT_CSP),
            )],
            hsts: None,
            hsts_on_http: false,
            scheme_resolver: None,
        }
    }

    fn run_edge(
        edge: &Edge,
        policy: Option<SitePolicy>,
        response_csp: Option<&'static str>,
    ) -> String {
        let mut request = Request::builder().uri("/").body(Body::empty()).unwrap();
        if let Some(policy) = policy {
            request.extensions_mut().insert(Arc::new(policy));
        }
        let ctx = edge.enter(&mut request).unwrap();
        let mut response = Response::new(Body::empty());
        if let Some(csp) = response_csp {
            response
                .headers_mut()
                .insert(CONTENT_SECURITY_POLICY, HeaderValue::from_static(csp));
        }
        edge.leave(ctx, &mut response);
        response.headers()[CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .to_owned()
    }

    #[test]
    fn replaces_none_in_default_and_livecell_csp() {
        let edge = edge_with_default_csp();
        let policy = SitePolicy::new().with_frame_ancestors(["https://a.test"]);
        assert_eq!(
            run_edge(&edge, Some(policy.clone()), None),
            "default-src 'none'; frame-ancestors 'self' https://a.test; base-uri 'none'"
        );
        assert_eq!(
            run_edge(&edge, Some(policy), Some(LIVECELL_CSP)),
            "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'self' https://a.test"
        );
        assert_eq!(run_edge(&edge, None, None), DEFAULT_CSP);
    }

    #[test]
    fn appends_deduplicated_sources_to_existing_frame_ancestors() {
        let edge = edge_with_default_csp();
        let policy =
            SitePolicy::new().with_frame_ancestors(["'self'", "https://a.test", "https://b.test"]);
        assert_eq!(
            run_edge(
                &edge,
                Some(policy),
                Some("default-src 'self'; frame-ancestors 'self' https://a.test"),
            ),
            "default-src 'self'; frame-ancestors 'self' https://a.test https://b.test"
        );
    }

    #[test]
    fn appends_frame_ancestors_directive_to_custom_csp_without_it() {
        let edge = edge_with_default_csp();
        let policy = SitePolicy::new().with_frame_ancestors(["https://a.test", "https://b.test"]);
        assert_eq!(
            run_edge(
                &edge,
                Some(policy),
                Some("default-src 'self'; img-src https:")
            ),
            "default-src 'self'; img-src https:; frame-ancestors 'self' https://a.test https://b.test"
        );
    }

    #[test]
    fn ignores_invalid_frame_ancestor_values() {
        let edge = edge_with_default_csp();
        let mixed = SitePolicy::new().with_frame_ancestors([
            "https://bad.test; script-src 'unsafe-inline'",
            "https://crlf.test\r\nx: 1",
            "https://lf.test\nx: 1",
            "https://comma.test,https://other.test",
            "https://space.test https://other.test",
            "https://ok.test",
        ]);
        assert_eq!(
            run_edge(&edge, Some(mixed), None),
            "default-src 'none'; frame-ancestors 'self' https://ok.test; base-uri 'none'"
        );
        let all_invalid = SitePolicy::new()
            .with_frame_ancestors(["https://bad.test; evil", "https://bad.test\n"]);
        assert_eq!(run_edge(&edge, Some(all_invalid), None), DEFAULT_CSP);
    }
}
