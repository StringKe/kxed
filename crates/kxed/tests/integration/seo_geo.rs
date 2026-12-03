//! SEO / GEO HTTP 原语（`robots.txt`、`llms.txt`、`X-Robots-Tag`、`accepts_markdown`）与 CSR SPA 注入端到端集成测试。

use crate::transport_limits::{http_get, transport_config};
use kxed::axum::http::HeaderMap;
use kxed::axum::response::IntoResponse;
use kxed::http::seo::{
    llms_response, LlmsLink, LlmsTxt, RobotsTxt, XRobotsTag, AI_SEARCH_BOTS, AI_TRAINING_BOTS,
};
use kxed::http::{accepts_markdown, get};
use kxed::prelude::*;

fn status(response: &str) -> u16 {
    response.split_whitespace().nth(1).unwrap().parse().unwrap()
}

fn header<'a>(response: &'a str, name: &str) -> Option<&'a str> {
    response.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.eq_ignore_ascii_case(name).then(|| value.trim())
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn seo_endpoints_negotiation_etag_and_x_robots_tag_work_end_to_end() {
    let running = App::new()
        .config(transport_config(&[]))
        .routes(|r| {
            r.route(
                "/robots.txt",
                get(|| async {
                    RobotsTxt::new()
                        .user_agent("*")
                        .allow("/")
                        .disallow_ai_training()
                        .allow_ai_search()
                        .sitemap("https://example.test/sitemap.xml")
                }),
            )
            .route(
                "/llms.txt",
                get(|headers: HeaderMap| async move {
                    let llms = LlmsTxt::new("kxed")
                        .summary("Rust full-stack framework")
                        .add_link(
                            "Docs",
                            LlmsLink::new("Intro", "https://example.test/docs/intro.md")
                                .description("Overview"),
                        );
                    llms_response(&headers, llms.render())
                }),
            )
            .route(
                "/llms-full.txt",
                get(|headers: HeaderMap| async move {
                    let llms =
                        LlmsTxt::new("kxed").document("Intro", "Hello <!-- hidden --> world");
                    llms_response(&headers, llms.llms_full_txt())
                }),
            )
            .route(
                "/docs/intro",
                get(|headers: HeaderMap| async move {
                    if accepts_markdown(&headers) {
                        llms_response(&headers, "# Intro\n\nMarkdown body\n")
                    } else {
                        "<h1>Intro</h1>".into_response()
                    }
                }),
            )
            .group("/admin", |admin| {
                admin
                    .layer(XRobotsTag::noindex_nofollow().layer())
                    .route("/panel", get(|| async { "secret" }));
            });
        })
        .start()
        .await
        .expect("start");
    let addr = running.http_addr();

    let robots = http_get(addr, "/robots.txt", "").await;
    let llms = http_get(addr, "/llms.txt", "").await;
    let llms_etag = header(&llms, "etag").expect("llms etag").to_owned();
    let llms_304 = http_get(
        addr,
        "/llms.txt",
        &format!("If-None-Match: {llms_etag}\r\n"),
    )
    .await;
    let llms_full = http_get(addr, "/llms-full.txt", "").await;
    let doc_md = http_get(addr, "/docs/intro", "Accept: text/markdown\r\n").await;
    let doc_q0 = http_get(addr, "/docs/intro", "Accept: text/markdown; q=0\r\n").await;
    let admin = http_get(addr, "/admin/panel", "").await;
    running.shutdown().await.expect("shutdown");

    assert_eq!(status(&robots), 200);
    assert_eq!(
        header(&robots, "content-type"),
        Some("text/plain; charset=utf-8")
    );
    assert!(robots.contains(AI_TRAINING_BOTS[0]));
    assert!(robots.contains(AI_SEARCH_BOTS[0]));
    assert!(robots.contains("Sitemap: https://example.test/sitemap.xml"));

    assert_eq!(status(&llms), 200);
    assert_eq!(
        header(&llms, "content-type"),
        Some("text/markdown; charset=utf-8")
    );
    assert!(llms.contains("# kxed"));
    assert_eq!(status(&llms_304), 304);
    assert_eq!(header(&llms_304, "etag"), Some(llms_etag.as_str()));

    assert_eq!(status(&llms_full), 200);
    assert!(llms_full.contains("Hello  world"));
    assert!(!llms_full.contains("hidden"));

    assert_eq!(status(&doc_md), 200);
    assert_eq!(
        header(&doc_md, "content-type"),
        Some("text/markdown; charset=utf-8")
    );
    assert!(doc_md.contains("# Intro"));

    assert_eq!(status(&doc_q0), 200);
    assert!(doc_q0.contains("<h1>Intro</h1>"));

    assert_eq!(status(&admin), 200);
    assert_eq!(header(&admin, "x-robots-tag"), Some("noindex, nofollow"));
}

#[cfg(feature = "static-files")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn spa_head_injector_plugin_injects_per_route_head_state_and_revalidates_304() {
    use kxed::http::seo::{
        SpaHeadInjector, SpaInjection, SPA_HEAD_PLACEHOLDER, SPA_STATE_PLACEHOLDER,
    };
    use kxed::http::PageHead;
    use kxed::serde_json::json;

    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("spa");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("index.html"),
        format!(
            "<!doctype html><html><head>{SPA_HEAD_PLACEHOLDER}{SPA_STATE_PLACEHOLDER}</head><body>spa</body></html>"
        ),
    )
    .unwrap();

    let injector = SpaHeadInjector::with_state(|req| match req.uri().path() {
        "/guide" => Some(
            SpaInjection::head(
                PageHead::new()
                    .title("Guide")
                    .canonical("https://example.test/guide"),
            )
            .with_state(json!({ "slug": "guide", "xss": "</script><script>alert(1)</script>" })),
        ),
        "/about" => Some(SpaInjection::head(PageHead::new().title("About"))),
        _ => None,
    });

    let running = App::new()
        .config(transport_config(&[(
            "static_files.spas",
            json!([{ "route": "/", "dir": root.display().to_string() }]),
        )]))
        .plugin(injector)
        .start()
        .await
        .expect("start");
    let addr = running.http_addr();

    let guide = http_get(addr, "/guide", "Accept: text/html\r\n").await;
    let guide_etag = header(&guide, "etag").expect("guide etag").to_owned();
    let about = http_get(addr, "/about", "Accept: text/html\r\n").await;
    let about_etag = header(&about, "etag").expect("about etag").to_owned();
    let guide_304 = http_get(
        addr,
        "/guide",
        &format!("Accept: text/html\r\nIf-None-Match: {guide_etag}\r\n"),
    )
    .await;
    let fallback = http_get(addr, "/unmatched", "Accept: text/html\r\n").await;
    running.shutdown().await.expect("shutdown");

    assert_eq!(status(&guide), 200, "{guide}");
    assert!(guide.contains("<title>Guide</title>"), "{guide}");
    assert!(guide.contains("__KXED_STATE__"), "{guide}");
    assert!(
        !guide.contains("</script><script>alert(1)</script>"),
        "{guide}"
    );
    assert!(guide.contains("\\u003c/script\\u003e"), "{guide}");

    assert_eq!(status(&about), 200, "{about}");
    assert!(about.contains("<title>About</title>"), "{about}");
    assert_ne!(guide_etag, about_etag);

    assert_eq!(status(&guide_304), 304, "{guide_304}");
    assert_eq!(header(&guide_304, "etag"), Some(guide_etag.as_str()));

    // 未命中注入钩子时零开销走原静态文件逻辑。
    assert_eq!(status(&fallback), 200, "{fallback}");
    assert!(fallback.contains(SPA_HEAD_PLACEHOLDER), "{fallback}");
}
