use super::{Access, Panel};
use crate::fly::panel::Cluster;
use crate::sdui::panel::SubNavigationPosition;
use crate::sdui::{
    LiveComponent, LiveErrorKind, LivecellRuntime, MountError, RenderCtx, RenderSink, Viewer,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

struct StaticPage(&'static str);

impl LiveComponent for StaticPage {
    fn heading(&self) -> Option<String> {
        Some(self.0.to_owned())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped(self.0);
    }
}

#[tokio::test]
async fn cluster_groups_routes_under_prefix_renders_shared_subnav_and_enforces_gate() {
    let runtime = LivecellRuntime::default();
    let cluster_open = Arc::new(AtomicBool::new(true));
    let gate = cluster_open.clone();

    Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true))))
        .page("/home", "Home", || StaticPage("Home"))
        .cluster(
            Cluster::new("settings", "Settings")
                .sub_navigation_position(SubNavigationPosition::Sidebar)
                .authorize(move |_viewer| {
                    let allowed = gate.load(Ordering::SeqCst);
                    async move { Ok(allowed) }
                })
                .page("/general", "General", || StaticPage("General Settings"))
                .page("/billing", "Billing", || StaticPage("Billing Settings"))
                .authorized_page(
                    "/secrets",
                    "Secrets",
                    || StaticPage("Secrets"),
                    |viewer| async move { Ok(viewer.subject() == Some("root")) },
                ),
        )
        .register(&runtime)
        .expect("register panel with cluster");

    let alice = Viewer::authenticated("alice");

    // 1. 进入 Cluster 下的任意子页：统一前缀可达、侧栏只放一个 Settings 入口且高亮、内容区渲染共享 SubNavigation。
    let billing = runtime
        .test("/admin/settings/billing", alice.clone())
        .await
        .expect("mount billing inside cluster");
    let html = billing.html();
    assert!(html.contains("Billing Settings"), "{html}");
    assert!(
        html.contains("data-kxed-subnav-position=\"sidebar\""),
        "{html}"
    );
    assert!(html.contains("/admin/settings/general"), "{html}");
    assert!(html.contains("/admin/settings/billing"), "{html}");
    // alice 无权查看 Secrets 子项，SubNavigation 自动裁剪。
    assert!(!html.contains("/admin/settings/secrets"), "{html}");

    // 2. 侧栏中 Cluster 聚合为单一入口（General / Billing 不平铺进主侧栏）。
    let home = runtime
        .test("/admin/home", alice.clone())
        .await
        .expect("mount home");
    assert!(home.html().contains("Settings"), "{}", home.html());
    assert!(!home.html().contains("Billing Settings"), "{}", home.html());

    // 3. 关闭 Cluster 统一权限门禁：直接访问子路由返回 Forbidden，且主侧栏隐藏 Cluster 入口。
    cluster_open.store(false, Ordering::SeqCst);
    let Err(err) = runtime.test("/admin/settings/billing", alice.clone()).await else {
        panic!("cluster gate must reject direct route access");
    };
    assert!(
        matches!(err, MountError::Component(ref e) if e.kind() == LiveErrorKind::Forbidden),
        "unexpected mount error: {err:?}"
    );

    let home_after = runtime
        .test("/admin/home", alice)
        .await
        .expect("mount home after cluster gate closed");
    assert!(
        !home_after.html().contains("/admin/settings/general"),
        "{}",
        home_after.html()
    );
}

#[tokio::test]
async fn cluster_subnav_authorizes_items_concurrently_and_preserves_order() {
    use std::sync::atomic::AtomicUsize;
    use tokio::sync::Barrier;

    let runtime = LivecellRuntime::default();
    let barrier = Arc::new(Barrier::new(3));
    let in_flight = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));

    let make_gate = |allow: bool| {
        let barrier = barrier.clone();
        let in_flight = in_flight.clone();
        let peak = peak.clone();
        move |_viewer: Viewer| {
            let barrier = barrier.clone();
            let in_flight = in_flight.clone();
            let peak = peak.clone();
            async move {
                let current = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(current, Ordering::SeqCst);
                barrier.wait().await;
                in_flight.fetch_sub(1, Ordering::SeqCst);
                Ok(allow)
            }
        }
    };

    Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true))))
        .cluster(
            Cluster::new("settings", "Settings")
                .authorized_page("/first", "First", || StaticPage("First"), make_gate(true))
                .authorized_page(
                    "/hidden",
                    "Hidden",
                    || StaticPage("Hidden"),
                    make_gate(false),
                )
                .authorized_page("/third", "Third", || StaticPage("Third"), make_gate(true)),
        )
        .register(&runtime)
        .expect("register panel with concurrent cluster subnav");

    let page = runtime
        .test("/admin/settings/first", Viewer::authenticated("alice"))
        .await
        .expect("cluster subnav must resolve concurrently without deadlock");
    assert!(
        peak.load(Ordering::SeqCst) >= 3,
        "expected all 3 subnav visibility checks in flight concurrently, peak={}",
        peak.load(Ordering::SeqCst)
    );
    let html = page.html();
    let first_pos = html
        .find("/admin/settings/first")
        .expect("first item present");
    let third_pos = html
        .find("/admin/settings/third")
        .expect("third item present");
    assert!(
        first_pos < third_pos,
        "subnav order must remain First before Third: {html}"
    );
    assert!(!html.contains("/admin/settings/hidden"), "{html}");
}
