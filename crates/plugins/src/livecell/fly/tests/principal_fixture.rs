use super::support::Browser;
use crate::proptest_support::Rng;
use axum::http::StatusCode;
use kxed_core::auth::PrincipalUid;
use kxed_livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveResult, RenderCtx, RenderSsr, Viewer,
};
use serde_json::{json, Value};

pub(super) fn principal_types() -> impl Iterator<Item = String> {
    let mut rng = Rng::new(0x3728_6d47);
    std::iter::once("Employee".to_owned()).chain((0..8).map(move |index| {
        let name = rng.ident(1, 24).replace('-', "_");
        if index % 2 == 0 {
            format!("Staff_{name}")
        } else {
            format!("Org::Team{index}::{name}")
        }
    }))
}

pub(super) struct PrincipalPage;

impl LiveComponent for PrincipalPage {
    async fn event(&mut self, _: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        let viewer = ctx.viewer();
        ctx.return_value(json!([viewer.principal().unwrap(), viewer.impersonator()]));
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        ctx.viewer()
            .and_then(Viewer::principal)
            .map(|uid| format!("[{}#{}]", uid.entity_type(), uid.id()))
            .unwrap_or_default()
    }
}

pub(super) async fn assert_admin_event(
    browser: &mut Browser,
    expected: &PrincipalUid,
    operator: Option<&str>,
) {
    let body = assert_admin_command(
        browser,
        expected,
        json!({
            "event_id": "evt-1",
            "kind": "event",
            "target": "ping",
            "calls": [{"method": "ping", "params": []}],
        }),
    )
    .await;
    assert_eq!(body["returns"], json!([[expected, operator]]));
}

pub(super) async fn assert_admin_command(
    browser: &mut Browser,
    expected: &PrincipalUid,
    mut command: Value,
) -> Value {
    let admin_page = browser.get("/admin").await;
    assert_eq!(admin_page.status, StatusCode::OK, "GET /admin: {expected}");
    let marker = format!("[{}#{}]", expected.entity_type(), expected.id());
    assert!(admin_page.html.contains(&marker), "{marker}");
    let attr = |name| {
        let prefix = format!("data-livecell-{name}=\"");
        admin_page
            .html
            .split_once(&prefix)
            .unwrap_or_else(|| panic!("缺少 data-livecell-{name}"))
            .1
            .split('"')
            .next()
            .unwrap()
    };
    command["version"] = json!(kxed_livecell::PROTOCOL_VERSION);
    command["connection"] = json!(attr("connection"));
    command["page"] = json!(attr("page"));
    command["guard"] = json!(attr("guard"));
    command["csrf"] = json!(attr("csrf"));
    command["revision"] = json!(attr("revision").parse::<u64>().unwrap());
    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/_livecell")
        .header("content-type", "application/json")
        .header("host", "localhost")
        .header("origin", "http://localhost")
        .header("cookie", browser.cookie.as_deref().unwrap())
        .body(axum::body::Body::from(command.to_string()))
        .unwrap();
    let response = tower::ServiceExt::oneshot(browser.router.clone(), request)
        .await
        .unwrap();
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "POST /_livecell: {expected}"
    );
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["event_id"], command["event_id"]);
    assert!(body["error"].is_null(), "{}", body["error"]);
    body
}
