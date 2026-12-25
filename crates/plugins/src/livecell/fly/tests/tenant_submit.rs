//! 不经 Fly 的宿主页面用 `TenantSwitcher::submit_to`：令牌在渲染页面的同一个请求里取得，条目表单直接 POST 给宿主端点，端点按 session 校验 CSRF；轮换前的令牌与伪造令牌被拒。

use super::support::Browser;
use crate::session::{CsrfToken, Session, SessionPlugin, verify_csrf};
use kxed_core::AppErr;
use kxed_core::http::Router;
use kxed_core::http::StatusCode;
use kxed_core::http::extract::Form;
use kxed_core::http::response::Html as Page;
use kxed_core::http::router::{get, post};
use kxed_core::testing::PluginHarness;
use kxed_livecell::sdui::{TenantChoice, TenantSubmit, TenantSwitcher};
use serde::Deserialize;

async fn switcher(CsrfToken(token): CsrfToken) -> Page<String> {
    let html = TenantSwitcher::make([
        TenantChoice::new("acme", "Acme").with_current(true),
        TenantChoice::new("globex", "Globex"),
    ])
    .submit_to(TenantSubmit::new("/switch", token))
    .render_to_string();
    Page(html)
}

#[derive(Deserialize)]
struct Switch {
    csrf: String,
    tenant: String,
}

async fn switch(session: Session, Form(form): Form<Switch>) -> Result<String, AppErr> {
    verify_csrf(&session, &form.csrf).await?;
    Ok(form.tenant)
}

#[tokio::test]
async fn submit_items_post_the_session_token_to_the_host_endpoint() {
    let routes = Router::new()
        .route("/switcher", get(switcher))
        .route("/switch", post(switch));
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::new())
        .boot_http(routes, None)
        .await
        .unwrap();
    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    let page = browser.get("/switcher").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.html);
    for expected in [
        "action=\"/switch\"",
        "type=\"hidden\" name=\"tenant\" value=\"globex\"",
    ] {
        assert!(page.html.contains(expected), "{}", page.html);
    }
    let accepted = browser
        .post("/switch", &page.csrf(), &[("tenant", "globex")])
        .await;
    assert_eq!(accepted.status, StatusCode::OK, "{}", accepted.html);
    assert_eq!(accepted.html, "globex");

    let forged = browser
        .post("/switch", "forged", &[("tenant", "globex")])
        .await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN, "{}", forged.html);
    running.shutdown().await.unwrap();
}
