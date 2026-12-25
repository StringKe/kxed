use super::Guard;
use super::client_ip::ForwardedClient;
use crate::security::{SecurityMetrics, SecurityRejectReason, trace};
use axum::extract::Request;
use axum::http::StatusCode;
use axum::http::header::ORIGIN;
use axum::response::{IntoResponse, Response};
use kxed_core::debug_trace::TraceSeverity;
use kxed_core::{AppErr, RequestScheme, TrustedForwardedHost};
use kxed_web_site::{SiteCsrfPolicy, SitePolicy};
use std::collections::BTreeSet;
use std::sync::Arc;

/// 无状态跨站写请求拦截守卫，复用 `kxed_core` 的 `Sec-Fetch-Site` 与 `Origin` 判定逻辑并消费 [`SiteCsrfPolicy`] 与路径级豁免。
pub(crate) struct Csrf {
    pub(crate) allowed: Arc<Vec<String>>,
    pub(crate) exempt_prefixes: Arc<[String]>,
    pub(crate) exempt_paths: Arc<BTreeSet<Box<str>>>,
    pub(crate) scheme_resolver: Option<ForwardedClient>,
    pub(crate) metrics: SecurityMetrics,
    pub(crate) has_session: bool,
}

impl Csrf {
    fn request_scheme(&self, request: &Request) -> RequestScheme {
        match &self.scheme_resolver {
            Some(resolver) => resolver.scheme(request),
            None => RequestScheme::from_extensions(request.extensions()),
        }
    }

    fn is_exempt_path(&self, raw_path: &str) -> bool {
        if self.exempt_prefixes.is_empty() && self.exempt_paths.is_empty() {
            return false;
        }
        let Some(canonical) = kxed_core::canonical_path(raw_path) else {
            return false;
        };
        let Some(wire_path) = kxed_core::decode_non_ascii_path(raw_path) else {
            return false;
        };
        if self.exempt_paths.contains(canonical.as_ref())
            && self.exempt_paths.contains(wire_path.as_ref())
        {
            return true;
        }
        self.exempt_prefixes.iter().any(|prefix| {
            kxed_core::matches_path_prefix(canonical.as_ref(), prefix)
                && kxed_core::matches_path_prefix(wire_path.as_ref(), prefix)
        })
    }

    fn reject(&self, path: &str, detail: &'static str) -> Result<(), Box<Response>> {
        self.metrics.record(SecurityRejectReason::Csrf);
        trace::record_decision(
            "csrf",
            "Reject",
            "csrf",
            || format!("{path} ({detail})"),
            TraceSeverity::Warn,
        );
        Err(Box::new(
            AppErr::new(
                StatusCode::FORBIDDEN,
                "cross-site request blocked by CSRF protection",
            )
            .with_code("http_csrf_rejected")
            .into_response(),
        ))
    }

    /// 第三方 iframe CHIPS 场景下允许 `Sec-Fetch-Site: cross-site` 交由内层 `SessionPlugin` 核验同步器令牌，但仍强制防重复/跨源 `Origin` 与未装会话插件时 fail-closed。
    fn accepts_synchronizer_token(&self, request: &Request) -> bool {
        if !self.has_session {
            return false;
        }
        let mut origins = request.headers().get_all(ORIGIN).iter();
        let Some(origin) = origins.next() else {
            return true;
        };
        if origins.next().is_some() {
            return false;
        }
        let scheme = self.request_scheme(request);
        let trusted_host = TrustedForwardedHost::from_extensions(request.extensions());
        kxed_core::is_listed(origin, &self.allowed)
            || kxed_core::is_same_origin_with_trusted_host(
                origin,
                request.headers(),
                request.uri(),
                Some(scheme),
                trusted_host,
            )
    }
}

impl Guard for Csrf {
    type Ctx = ();

    fn enter(&self, request: &mut Request) -> Result<(), Box<Response>> {
        if kxed_core::is_safe(request.method()) {
            return Ok(());
        }
        let path = request.uri().path();
        if self.is_exempt_path(path) {
            trace::record_decision(
                "csrf",
                "Exempt",
                "exempt_path",
                || path.to_owned(),
                TraceSeverity::Normal,
            );
            return Ok(());
        }
        let policy = SitePolicy::from_extensions(request.extensions())
            .map_or(SiteCsrfPolicy::Default, |policy| policy.security.csrf);
        match policy {
            SiteCsrfPolicy::Disabled => {
                trace::record_decision(
                    "csrf",
                    "Allow",
                    "site_policy_disabled",
                    || path.to_owned(),
                    TraceSeverity::Normal,
                );
                Ok(())
            }
            SiteCsrfPolicy::SynchronizerToken => {
                if self.accepts_synchronizer_token(request) {
                    trace::record_decision(
                        "csrf",
                        "Allow",
                        "synchronizer_token",
                        || path.to_owned(),
                        TraceSeverity::Normal,
                    );
                    Ok(())
                } else {
                    self.reject(path, "synchronizer_token")
                }
            }
            SiteCsrfPolicy::Default => {
                let scheme = self.request_scheme(request);
                let trusted_host = TrustedForwardedHost::from_extensions(request.extensions());
                if kxed_core::accepts_with_trusted_host(
                    request.headers(),
                    request.uri(),
                    &self.allowed,
                    Some(scheme),
                    trusted_host,
                ) {
                    trace::record_decision(
                        "csrf",
                        "Allow",
                        "stateless_origin",
                        || path.to_owned(),
                        TraceSeverity::Normal,
                    );
                    Ok(())
                } else {
                    self.reject(path, "stateless_origin")
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Method;
    use axum::http::header::{COOKIE, HOST};

    const TARGET_HOST: &str = "app.example:8443";

    fn guard(has_session: bool, allowed: &[&str]) -> Csrf {
        Csrf {
            allowed: Arc::new(allowed.iter().map(|origin| (*origin).to_owned()).collect()),
            exempt_prefixes: Arc::from([]),
            exempt_paths: Arc::new(BTreeSet::new()),
            scheme_resolver: None,
            metrics: SecurityMetrics::default(),
            has_session,
        }
    }

    fn build_request(
        method: Method,
        headers: &[(&str, &str)],
        policy: Option<SiteCsrfPolicy>,
        scheme: Option<RequestScheme>,
    ) -> Request {
        let mut builder = Request::builder()
            .method(method)
            .uri("/submit")
            .header(HOST, TARGET_HOST);
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        let mut request = builder.body(Body::empty()).unwrap();
        if let Some(csrf) = policy {
            request
                .extensions_mut()
                .insert(Arc::new(SitePolicy::new().with_csrf(csrf)));
        }
        if let Some(scheme) = scheme {
            request.extensions_mut().insert(scheme);
        }
        request
    }

    #[test]
    fn disabled_policy_bypasses_stateless_csrf_checks() {
        let csrf = guard(false, &[]);
        let mut request = build_request(
            Method::POST,
            &[
                ("origin", "https://evil.example"),
                ("sec-fetch-site", "cross-site"),
                (COOKIE.as_str(), "sid=1"),
            ],
            Some(SiteCsrfPolicy::Disabled),
            None,
        );
        assert!(csrf.enter(&mut request).is_ok());
        assert_eq!(csrf.metrics.reject_total(SecurityRejectReason::Csrf), 0);
    }

    #[test]
    fn synchronizer_token_allows_same_origin_and_listed_cross_site_when_session_is_present() {
        let csrf = guard(true, &["https://partner.example"]);
        for headers in [
            vec![
                ("origin", "https://app.example:8443"),
                ("sec-fetch-site", "cross-site"),
            ],
            vec![
                ("origin", "https://partner.example"),
                ("sec-fetch-site", "cross-site"),
            ],
            vec![("sec-fetch-site", "cross-site")],
        ] {
            let mut request = build_request(
                Method::POST,
                &headers,
                Some(SiteCsrfPolicy::SynchronizerToken),
                Some(RequestScheme::Https),
            );
            assert!(csrf.enter(&mut request).is_ok(), "{headers:?}");
        }
        assert_eq!(csrf.metrics.reject_total(SecurityRejectReason::Csrf), 0);
    }

    #[test]
    fn synchronizer_token_fails_closed_without_session_plugin() {
        let csrf = guard(false, &[]);
        let mut post = build_request(
            Method::POST,
            &[
                ("origin", "https://app.example:8443"),
                ("sec-fetch-site", "cross-site"),
            ],
            Some(SiteCsrfPolicy::SynchronizerToken),
            None,
        );
        let response = csrf.enter(&mut post).unwrap_err();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_eq!(csrf.metrics.reject_total(SecurityRejectReason::Csrf), 1);

        let mut get = build_request(
            Method::GET,
            &[("sec-fetch-site", "cross-site")],
            Some(SiteCsrfPolicy::SynchronizerToken),
            None,
        );
        assert!(csrf.enter(&mut get).is_ok());
    }

    #[test]
    fn synchronizer_token_rejects_cross_origin_duplicate_origin_and_https_downgrade() {
        let csrf = guard(true, &[]);
        let cases = [
            (
                vec![
                    ("origin", "https://evil.example"),
                    ("sec-fetch-site", "cross-site"),
                ],
                Some(RequestScheme::Https),
            ),
            (
                vec![
                    ("origin", "https://app.example:8443"),
                    ("origin", "https://app.example:8443"),
                    ("sec-fetch-site", "cross-site"),
                ],
                Some(RequestScheme::Https),
            ),
            (
                vec![
                    ("origin", "http://app.example:8443"),
                    ("sec-fetch-site", "cross-site"),
                ],
                Some(RequestScheme::Https),
            ),
        ];
        for (headers, scheme) in cases {
            let mut request = build_request(
                Method::POST,
                &headers,
                Some(SiteCsrfPolicy::SynchronizerToken),
                scheme,
            );
            let response = csrf.enter(&mut request).unwrap_err();
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{headers:?}");
        }
        assert_eq!(csrf.metrics.reject_total(SecurityRejectReason::Csrf), 3);
    }

    #[test]
    fn default_policy_keeps_existing_cross_site_rejection() {
        let csrf = guard(true, &[]);
        for policy in [None, Some(SiteCsrfPolicy::Default)] {
            let mut request = build_request(
                Method::POST,
                &[
                    ("origin", "https://app.example:8443"),
                    ("sec-fetch-site", "cross-site"),
                ],
                policy,
                None,
            );
            let response = csrf.enter(&mut request).unwrap_err();
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
        }
        assert_eq!(csrf.metrics.reject_total(SecurityRejectReason::Csrf), 2);
    }
}
