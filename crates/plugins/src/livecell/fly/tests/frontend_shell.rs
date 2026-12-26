//! 前端页面与后台外壳的合同：整屏页去掉页头、拒权时保留外壳，主题文件跟随后台主题并按页面准入裁决。

use super::frontend_page::{INDEX, send, signed_in};
use kxed_core::http::{StatusCode, header};
use kxed_livecell::fly::{FrontendAssets, FrontendPage, ResourceError};
use kxed_livecell::sdui::{PageLanguage, Viewer};

pub(super) struct Board;

impl FrontendPage for Board {
    fn route() -> &'static str {
        "board"
    }

    fn localized_label(_: &impl PageLanguage) -> String {
        "Board".to_string()
    }

    fn is_full_screen() -> bool {
        true
    }

    fn assets(&self) -> FrontendAssets {
        FrontendAssets::embedded([("index.html", INDEX)])
    }
}

pub(super) struct LockedBoard;

impl FrontendPage for LockedBoard {
    fn route() -> &'static str {
        "locked-board"
    }

    fn localized_label(_: &impl PageLanguage) -> String {
        "Locked board".to_string()
    }

    fn is_full_screen() -> bool {
        true
    }

    async fn allows(&self, _: &Viewer) -> Result<bool, ResourceError> {
        Ok(false)
    }

    fn assets(&self) -> FrontendAssets {
        FrontendAssets::embedded([("index.html", INDEX)])
    }
}

#[tokio::test]
async fn a_full_screen_page_drops_the_page_header_and_keeps_the_shell_when_refused() {
    let (mut running, router, cookie) = signed_in().await;
    let cookie = Some(cookie.as_str());
    let html = [("accept", "text/html,application/xhtml+xml")];
    let full_screen = "data-kxed-full-screen=\"true\"";

    let board = send(&router, "GET", "/t/acme/board", cookie, &html, "").await;
    assert_eq!(board.status, StatusCode::OK, "{}", board.body);
    assert!(board.body.contains(full_screen), "{}", board.body);
    assert!(
        board.body.contains("src=\"/t/acme/board/__frontend/\""),
        "{}",
        board.body
    );
    assert!(!board.body.contains("<h1"), "{}", board.body);

    let editor = send(&router, "GET", "/t/acme/editor/42", cookie, &html, "").await;
    assert!(!editor.body.contains(full_screen), "{}", editor.body);
    assert!(editor.body.contains("<h1"), "{}", editor.body);

    let refused = send(&router, "GET", "/t/acme/locked-board", cookie, &html, "").await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert!(!refused.body.contains(full_screen), "{}", refused.body);
    assert!(
        refused.body.contains("href=\"/t/acme/board\""),
        "the refusal keeps the navigation: {}",
        refused.body
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn frontend_pages_load_the_panel_theme_under_the_same_access() {
    let (mut running, router, cookie) = signed_in().await;
    let cookie = Some(cookie.as_str());

    let css = "/t/acme/editor/42/__frontend/__theme.css";
    let theme = send(&router, "GET", css, cookie, &[], "").await;
    assert_eq!(theme.status, StatusCode::OK, "{}", theme.body);
    assert_eq!(
        theme.headers[header::CONTENT_TYPE],
        "text/css; charset=utf-8"
    );
    let default = theme.body.find("--kxed-surface:").expect("base token");
    let panel = theme
        .body
        .find("--kxed-surface:#123456;")
        .expect("Panel::theme token");
    assert!(default < panel, "the panel override must come last");

    let script = "/t/acme/editor/42/__frontend/__theme.js";
    let reply = send(&router, "GET", script, cookie, &[], "").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.headers[header::CONTENT_TYPE],
        "text/javascript; charset=utf-8"
    );

    for path in [css, script] {
        let anonymous = send(&router, "GET", path, None, &[], "").await;
        assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED, "{path}");
    }
    let denied = "/t/acme/locked/__frontend/__theme.css";
    let denied = send(&router, "GET", denied, cookie, &[], "").await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    running.shutdown().await.unwrap();
}
