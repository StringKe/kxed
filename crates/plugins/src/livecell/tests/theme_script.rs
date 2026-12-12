//! 首屏结果页没有 runtime，靠 Layout 的同步配色脚本跟随访客选过的明暗方案；脚本地址必须能取到。

use crate::livecell::LivecellPlugin;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use kxed_core::testing::PluginHarness;
use kxed_livecell::{LiveComponent, LiveError, LiveResult, MountCtx, RenderCtx, RenderSink};
use serde_json::json;
use tower::ServiceExt;

struct Missing;

impl LiveComponent for Missing {
    async fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> LiveResult {
        Err(LiveError::not_found("no such record"))
    }

    fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("unreachable");
    }
}

/// `<script ... src="X">` 里第一个指向 theme.js 的 src。
pub(crate) fn theme_src(html: &str) -> Option<String> {
    html.split("<script").skip(1).find_map(|tag| {
        let tag = &tag[..tag.find('>')?];
        let src = tag.split("src=\"").nth(1)?;
        let src = &src[..src.find('"')?];
        src.ends_with("/theme.js").then(|| src.to_owned())
    })
}

#[tokio::test]
async fn the_first_screen_result_page_loads_the_theme_script() {
    let livecell = LivecellPlugin::new();
    livecell.runtime().page("/records/9", || Missing).unwrap();
    let mut running = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let get = |path: String, accept: &'static str| {
        let router = router.clone();
        async move {
            let request = Request::get(path)
                .header(header::ACCEPT, accept)
                .body(Body::empty())
                .unwrap();
            let response = router.oneshot(request).await.unwrap();
            let status = response.status();
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            (status, String::from_utf8_lossy(&body).into_owned())
        }
    };
    let (status, page) = get("/records/9".to_owned(), "text/html").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let src = theme_src(&page).unwrap_or_else(|| panic!("no theme script in {page}"));
    let (status, script) = get(src, "*/*").await;
    assert_eq!(status, StatusCode::OK);
    assert!(script.contains("data-kxed-theme"), "{script}");
    running.shutdown().await.unwrap();
}
