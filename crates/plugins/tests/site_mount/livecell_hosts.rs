use super::support::*;
use axum::Router;
use axum::http::{Method, StatusCode};
use axum::routing::get;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_livecell::{ComponentEvent, EventCtx, LiveComponent, LiveResult, RenderCtx, RenderSsr};
use kxed_plugins::livecell::LivecellPlugin;
use kxed_plugins::object_store::ObjectStorePlugin;
use kxed_plugins::site_mount::{SiteMountArtifact, SiteMountRegistry};

const SITE_INDEX: &[u8] = b"<!doctype html><html><body>public-site</body></html>";
const ADMIN_HOST: &str = "admin.example";

struct AdminHome;

impl LiveComponent for AdminHome {
    async fn event(&mut self, _: ComponentEvent, _: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>) -> impl RenderSsr {
        "admin-root"
    }
}

fn livecell() -> LivecellPlugin {
    LivecellPlugin::new()
        .with_hosts([ADMIN_HOST])
        .page("/", || AdminHome)
        .expect("mount admin page")
}

fn app_routes() -> Router {
    Router::new().route("/health", get(|| async { "ok" }))
}

async fn boot_combined(
    site_first: bool,
) -> (RunningPluginHarness, tempfile::TempDir, tempfile::TempDir) {
    let (stores, store_dir) = local_stores();
    put_site(&stores, "sites/demo", "v1", &[("index.html", SITE_INDEX)]).await;
    let registry = SiteMountRegistry::new();
    registry
        .set(
            "site.example",
            SiteMountArtifact::new("sites/demo", "v1").unwrap(),
        )
        .unwrap();
    let cache = tempfile::tempdir().unwrap();
    let harness = PluginHarness::new().plugin(ObjectStorePlugin::with_stores(stores));
    let harness = if site_first {
        harness
            .plugin(site_plugin(&registry, &cache))
            .plugin(livecell())
    } else {
        harness
            .plugin(livecell())
            .plugin(site_plugin(&registry, &cache))
    };
    let running = harness
        .boot_http(app_routes(), None)
        .await
        .expect("livecell hosts and site mount boot together");
    (running, store_dir, cache)
}

#[tokio::test]
async fn livecell_hosts_and_site_mount_share_one_app_in_both_registration_orders() {
    for site_first in [true, false] {
        let (mut running, _store_dir, _cache) = boot_combined(site_first).await;
        let http = running.http().unwrap();

        let (status, _, body) = send(
            &http,
            Method::GET,
            "/",
            Some(ADMIN_HOST),
            &[("accept", "text/html")],
        )
        .await;
        assert_eq!(status, StatusCode::OK, "site_first={site_first}");
        assert!(String::from_utf8_lossy(&body).contains("admin-root"));

        let (status, _, body) = send(&http, Method::GET, "/", Some("site.example"), &[]).await;
        assert_eq!(status, StatusCode::OK, "site_first={site_first}");
        assert_eq!(body, SITE_INDEX);

        for host in [ADMIN_HOST, "site.example"] {
            let (status, _, body) = send(&http, Method::GET, "/health", Some(host), &[]).await;
            assert_eq!(status, StatusCode::OK, "{host} site_first={site_first}");
            assert_eq!(body, b"ok");
        }

        let (status, _, _) = send(
            &http,
            Method::GET,
            "/account/login",
            Some("site.example"),
            &[],
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "site_first={site_first}");

        let (status, _, _) = send(&http, Method::GET, "/", Some("unknown.example"), &[]).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "site_first={site_first}");
        running.shutdown().await.expect("shutdown");
    }
}
