mod launcher;
mod stateless_sso;
mod unified;

use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, FilterPlan, FilterRequest,
};
use kxed_livecell::{LiveComponent, RenderCtx, RenderSink};

struct Work;

impl LiveComponent for Work {
    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("work");
    }
}

struct AllowAllAuthorizer;

impl Authorizer for AllowAllAuthorizer {
    fn authorize<'a>(
        &'a self,
        _req: &'a AuthzRequest,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<AuthzDecision, AuthzError>> + Send + 'a>,
    > {
        Box::pin(async { Ok(AuthzDecision::allow(vec![], 0)) })
    }

    fn inspect<'a>(
        &'a self,
        _req: &'a AuthzRequest,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<AuthzDecision, AuthzError>> + Send + 'a>,
    > {
        Box::pin(async { Ok(AuthzDecision::allow(vec![], 0)) })
    }

    fn plan_filter<'a>(
        &'a self,
        _req: &'a FilterRequest,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<FilterPlan, AuthzError>> + Send + 'a>,
    > {
        Box::pin(async { Ok(FilterPlan::AllowAll) })
    }
}

fn body_html(html: &str) -> &str {
    html.split_once("<body").map_or(html, |(_, rest)| rest)
}

fn assert_unified_head(html: &str, expected_title: &str, expect_runtime: bool) {
    assert!(
        html.contains(&format!("<title>{expected_title}</title>")),
        "missing title {expected_title}: {html}"
    );
    assert!(
        html.contains("href=\"/assets/acme.svg\"") && html.contains("rel=\"icon\""),
        "missing host favicon: {html}"
    );
    assert!(
        html.contains("name=\"x-console\"") && html.contains("content=\"unified\""),
        "missing Layout::with_head meta: {html}"
    );
    assert_eq!(
        html.matches("/theme.js\"").count(),
        1,
        "theme.js must be loaded exactly once: {html}"
    );
    assert_eq!(
        html.matches("/style.css\"").count(),
        1,
        "style.css must be loaded exactly once: {html}"
    );
    if expect_runtime {
        assert_eq!(
            html.matches("/runtime.js\"").count(),
            1,
            "runtime.js must be loaded once for PanelFrame pages: {html}"
        );
    } else {
        assert_eq!(
            html.matches("/runtime.js\"").count(),
            0,
            "single-task auth pages should not load runtime.js: {html}"
        );
    }
}
