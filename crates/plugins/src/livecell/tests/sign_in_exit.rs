//! 首屏结果页的登录出口按被拒页面所属 guard 选登录页：那个 guard 登记了登录页（不论是不是 Fly）时链到它并带回本页，没有登录页时不给登录出口，不会把访客送到别的 guard 的登录页。

use crate::auth::{
    AuthError, AuthGuard, AuthPlugin, AuthSessionValidator, MemoryAuthStore, StoredAuthSession,
};
use crate::livecell::LivecellPlugin;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use kxed_core::testing::PluginHarness;
use kxed_livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveError, LiveResult, MountCtx, RenderCtx,
    RenderSink,
};
use serde_json::json;
use tower::ServiceExt;

struct Anyone;

impl AuthSessionValidator for Anyone {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

/// 路径策略放行、mount 对匿名访客拒绝的页面。
struct MembersOnly;

impl LiveComponent for MembersOnly {
    async fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> LiveResult {
        Err(LiveError::forbidden("members only"))
    }

    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("unreachable");
    }
}

#[tokio::test]
async fn the_sign_in_exit_follows_the_login_page_of_the_denied_pages_guard() {
    let livecell = LivecellPlugin::new();
    for path in ["/shop/orders", "/admin/reports"] {
        livecell.runtime().page(path, || MembersOnly).unwrap();
    }
    let store = || MemoryAuthStore::new(16).unwrap();
    let admin = AuthGuard::new("admin").unwrap().with_store(store(), Anyone);
    let auth = AuthPlugin::new()
        .with_store(store(), Anyone)
        .with_login_page("/login")
        .guard(admin);
    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "anonymous")
        .config_override(
            "auth.guard_paths",
            json!([{"prefix": "/admin", "guard": "admin"}]),
        )
        .config_override("livecell.forward.enabled", json!("false"))
        .plugin(auth)
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let open = |path: &'static str| {
        let router = router.clone();
        async move {
            let request = Request::get(path)
                .header(header::ACCEPT, "text/html,application/xhtml+xml")
                .body(Body::empty())
                .unwrap();
            let response = router.oneshot(request).await.unwrap();
            let status = response.status();
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            (status, String::from_utf8(body.to_vec()).unwrap())
        }
    };
    let (status, shop) = open("/shop/orders").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{shop}");
    assert!(
        shop.contains("href=\"/login?return_to=%2Fshop%2Forders\""),
        "{shop}"
    );
    assert!(shop.contains("Sign in to continue"), "{shop}");
    let (status, admin) = open("/admin/reports").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{admin}");
    assert!(!admin.contains("/login?return_to"), "{admin}");
    assert!(!admin.contains("Sign in to continue"), "{admin}");
    running.shutdown().await.unwrap();
}
