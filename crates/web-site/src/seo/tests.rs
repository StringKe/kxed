use super::*;
use axum::body::{to_bytes, Body};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, ETAG, IF_NONE_MATCH};
use axum::http::{HeaderMap, Request, StatusCode};
use axum::routing::get;
use axum::Router as AxumRouter;
use tower_service::Service;

#[test]
fn robots_txt_renders_groups_ai_presets_and_strips_crlf_injection() {
    let robots = RobotsTxt::new()
        .user_agent("*")
        .allow("/")
        .disallow("/admin\r\nAllow: /secret")
        .crawl_delay(5)
        .disallow_ai_training()
        .allow_ai_search()
        .sitemap("https://example.test/sitemap.xml");

    let text = robots.render();
    assert!(
        text.contains("User-agent: *\nAllow: /\nDisallow: /adminAllow: /secret\nCrawl-delay: 5\n")
    );
    assert!(!text.contains("\r"));
    for bot in AI_TRAINING_BOTS {
        assert!(text.contains(&format!("User-agent: {bot}\n")));
    }
    for bot in AI_SEARCH_BOTS {
        assert!(text.contains(&format!("User-agent: {bot}\n")));
    }
    assert!(text.contains("Sitemap: https://example.test/sitemap.xml\n"));

    let response = robots.into_response();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[CONTENT_TYPE],
        "text/plain; charset=utf-8"
    );
    assert_eq!(response.headers()[CACHE_CONTROL], "public, max-age=3600");
}

#[test]
fn llms_txt_renders_index_full_corpus_and_strips_html_comments() {
    let llms = LlmsTxt::new("kxed")
        .summary("Rust full-stack framework")
        .meta("Version", "0.1.0")
        .add_link(
            "Docs",
            LlmsLink::new("Quickstart", "https://example.test/docs/start.md")
                .description("Get started in 5 minutes"),
        )
        .add_link(
            "Docs",
            LlmsLink::new("HTTP", "https://example.test/docs/http.md"),
        )
        .document(
            "Quickstart",
            "Intro <!-- internal: secret -->\n\nBody\n<!-- multi\nline -->End",
        )
        .document("Unclosed", "Keep <!-- trailing unclosed");

    let index = llms.render();
    assert!(index.starts_with("# kxed\n\n> Rust full-stack framework\n\n- Version: 0.1.0\n\n"));
    assert!(index.contains("## Docs\n\n- [Quickstart](https://example.test/docs/start.md): Get started in 5 minutes\n- [HTTP](https://example.test/docs/http.md)\n"));

    let full = llms.llms_full_txt();
    assert!(full.contains("## Quickstart\n\nIntro \n\nBody\nEnd"));
    assert!(!full.contains("internal: secret"));
    assert!(!full.contains("multi\nline"));
    assert!(full.contains("## Unclosed\n\nKeep"));
    assert!(!full.contains("trailing unclosed"));
}

#[tokio::test]
async fn llms_response_emits_markdown_etag_and_returns_304_on_match() {
    let body = "# kxed\n\n> Summary\n";
    let empty = HeaderMap::new();
    let res = llms_response(&empty, body);
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()[CONTENT_TYPE], "text/markdown; charset=utf-8");
    assert_eq!(res.headers()[CACHE_CONTROL], "public, max-age=300");
    let etag = res.headers()[ETAG].to_str().unwrap().to_owned();
    assert!(etag.starts_with("W/\""));

    let mut cond = HeaderMap::new();
    cond.insert(IF_NONE_MATCH, etag.parse().unwrap());
    let not_mod = llms_response(&cond, body);
    assert_eq!(not_mod.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(not_mod.headers()[ETAG], etag.as_str());
    assert!(not_mod.headers().get(CONTENT_TYPE).is_none());
    let empty_body = to_bytes(not_mod.into_body(), 1024).await.unwrap();
    assert!(empty_body.is_empty());

    // 反例：不匹配的 ETag 必须返回 200 及完整正文。
    let mut mismatch = HeaderMap::new();
    mismatch.insert(IF_NONE_MATCH, "W/\"different\"".parse().unwrap());
    let full = llms_response(&mismatch, body);
    assert_eq!(full.status(), StatusCode::OK);
    let bytes = to_bytes(full.into_body(), 1024).await.unwrap();
    assert_eq!(bytes.as_ref(), body.as_bytes());
}

#[tokio::test]
async fn x_robots_tag_layer_attaches_header_to_responses() {
    assert_eq!(XRobotsTag::noindex().as_header_value(), "noindex");
    assert_eq!(
        XRobotsTag::noindex_nofollow().as_header_value(),
        "noindex, nofollow"
    );
    assert_eq!(XRobotsTag::none().as_header_value(), "none");
    assert!(XRobotsTag::new("bad\r\nheader").is_err());

    let mut router = AxumRouter::new()
        .route("/internal", get(|| async { "ok" }))
        .layer(XRobotsTag::noindex_nofollow().layer());
    let req = Request::builder()
        .uri("/internal")
        .body(Body::empty())
        .unwrap();
    let res = router.call(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()["x-robots-tag"], "noindex, nofollow");
}
