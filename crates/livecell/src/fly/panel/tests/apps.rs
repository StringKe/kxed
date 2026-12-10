//! 侧栏多应用切换器：未配置时零 DOM 变化；支持分类分组、二级默认折叠目录、多模式自适应、外部原生跳转与非法 URL 禁用。

use super::{Access, Counter};
use crate::fly::panel::{AppLink, AppSwitcherMode, Layout as PanelNavLayout, Panel};
use crate::sdui::{Brand, Html, LivecellRuntime, Viewer};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

fn counter() -> Counter {
    Counter {
        calls: Arc::default(),
        drops: Arc::default(),
    }
}

async fn render_panel_with_mode(apps: Vec<AppLink>, mode: Option<AppSwitcherMode>) -> String {
    let runtime = LivecellRuntime::default();
    let mut panel = Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true)))).page(
        "work",
        "Workbench",
        counter,
    );
    if !apps.is_empty() {
        panel = panel.with_apps(apps);
    }
    if let Some(mode) = mode {
        panel = panel.app_switcher_mode(mode);
    }
    panel.register(&runtime).unwrap();
    let page = runtime
        .mount("/admin/work", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    page.html.__rendered().to_string()
}

async fn render_panel(apps: Vec<AppLink>) -> String {
    render_panel_with_mode(apps, None).await
}

fn aside(html: &str) -> &str {
    let start = html.find("<aside").expect("sidebar");
    &html[start..start + html[start..].find("</aside>").expect("sidebar end")]
}

fn topbar(html: &str) -> &str {
    let start = html.find("<header").expect("topbar");
    &html[start..start + html[start..].find("</header>").expect("topbar end")]
}

#[tokio::test]
async fn panel_degrades_to_static_brand_when_zero_or_one_app() {
    for apps in [
        Vec::new(),
        vec![AppLink::new("OnlyApp", "https://only.example/admin")
            .parent("MiniApp 裂变站")
            .active()],
    ] {
        let html = render_panel(apps).await;
        let sidebar = aside(&html);
        assert!(sidebar.contains("kxed-brand"), "{sidebar}");
        assert!(!sidebar.contains("kxed-fly-app-switcher"), "{sidebar}");
        assert!(
            !sidebar.contains("kxed-fly-app-switcher-trigger"),
            "{sidebar}"
        );
        assert!(
            !sidebar.contains("kxed-fly-app-switcher-panel"),
            "{sidebar}"
        );
    }
}

#[tokio::test]
async fn app_switcher_renders_in_sidebar_with_external_links_and_active_state() {
    let html = render_panel(vec![
        AppLink::new("Orders", "https://orders.example.com/admin")
            .description("Order fulfillment")
            .icon(Html::text("O"))
            .active(),
        AppLink::new("Billing", "https://billing.example.com/admin")
            .description("Invoices and payouts"),
    ])
    .await;
    let sidebar = aside(&html);
    assert!(sidebar.contains("kxed-fly-app-switcher"), "{sidebar}");
    assert!(
        sidebar.contains("data-kxed-switcher-mode=\"menu\""),
        "{sidebar}"
    );
    assert!(sidebar.contains("role=\"menu\""), "{sidebar}");
    assert!(
        !sidebar.contains("data-livecell-menu"),
        "app switcher must not attach data-livecell-menu: {sidebar}"
    );
    assert!(sidebar.contains("Order fulfillment"), "{sidebar}");
    assert!(sidebar.contains("Invoices and payouts"), "{sidebar}");
    assert!(sidebar.contains("kxed-fly-app-current"), "{sidebar}");
    assert!(sidebar.contains("aria-current=\"true\""), "{sidebar}");
    let billing_href = "href=\"https://billing.example.com/admin\"";
    let at = sidebar.find(billing_href).expect("billing link");
    let tag_start = sidebar[..at].rfind("<a ").unwrap();
    let tag = &sidebar[tag_start..tag_start + sidebar[tag_start..].find('>').unwrap()];
    assert!(
        !tag.contains("data-livecell-navigate"),
        "cross-app link must not use Livecell navigation: {tag}"
    );
}

#[tokio::test]
async fn app_switcher_disables_unsafe_urls() {
    let html = render_panel(vec![
        AppLink::new("Orders", "/admin").active(),
        AppLink::new("Evil", "javascript:alert(1)"),
    ])
    .await;
    let sidebar = aside(&html);
    assert!(!sidebar.contains("javascript:"), "{sidebar}");
    assert!(sidebar.contains("aria-disabled=\"true\""), "{sidebar}");
}

#[tokio::test]
async fn app_switcher_groups_categories_collapses_folders_and_auto_selects_launcher() {
    let apps = vec![
        AppLink::new("Hub", "https://hub.example/admin")
            .slug("gw_hub")
            .category("身份与底座")
            .order(1)
            .active(),
        AppLink::new("Binedge", "https://binedge.example/admin")
            .slug("gw_binedge")
            .category("身份与底座")
            .order(2),
        AppLink::new("Analytics", "https://analytics.example/admin")
            .slug("gw_analytics")
            .category("身份与底座")
            .order(3),
        AppLink::new("iGaming", "https://igaming.example/admin")
            .slug("gw_igaming")
            .category("增长核心")
            .order(10),
        AppLink::new("Attribution", "https://attr.example/admin")
            .slug("gw_attr")
            .category("增长核心")
            .order(11),
        AppLink::new("SCRM", "https://scrm.example/admin")
            .slug("gw_scrm")
            .category("增长核心")
            .order(12),
        AppLink::new("Telegram", "https://tg.example/admin")
            .slug("gw_tg")
            .category("增长核心")
            .order(13),
        AppLink::new("Call", "https://call.example/admin")
            .slug("gw_call")
            .category("外呼通道")
            .order(20),
        AppLink::new("Isobay", "https://isobay.example/admin")
            .slug("gw_isobay")
            .category("工作台")
            .order(30),
        AppLink::new("Shubh Oracle", "https://oracle.example/admin")
            .slug("gw_miniapp_shubh_oracle")
            .category("增长核心")
            .parent("MiniApp 裂变站")
            .description("印度占卜裂变站")
            .order(90),
        AppLink::new("Lucky Wheel", "https://wheel.example/admin")
            .slug("gw_miniapp_wheel")
            .category("增长核心")
            .parent("MiniApp 裂变站")
            .order(91),
    ];
    let html = render_panel(apps).await;
    let sidebar = aside(&html);
    assert!(
        sidebar.contains("data-kxed-switcher-mode=\"launcher\""),
        "{sidebar}"
    );
    assert!(sidebar.contains("role=\"dialog\""), "{sidebar}");
    assert!(
        sidebar.contains("kxed-fly-app-switcher-search"),
        "{sidebar}"
    );
    assert!(sidebar.contains("MiniApp 裂变站"), "{sidebar}");
    assert!(
        sidebar.contains("data-kxed-folder-open=\"false\""),
        "MiniApp folder must default to collapsed: {sidebar}"
    );
    assert!(sidebar.contains("aria-expanded=\"false\""), "{sidebar}");
    assert!(sidebar.contains("inert"), "{sidebar}");
    assert!(
        sidebar.contains("gw_miniapp_shubh_oracle"),
        "search haystack should include slug: {sidebar}"
    );
    let hub_pos = sidebar.find("身份与底座").unwrap();
    let growth_pos = sidebar.find("增长核心").unwrap();
    let call_pos = sidebar.find("外呼通道").unwrap();
    let desk_pos = sidebar.find("工作台").unwrap();
    assert!(hub_pos < growth_pos && growth_pos < call_pos && call_pos < desk_pos);
}

#[tokio::test]
async fn app_switcher_expands_folder_when_child_is_active_and_respects_explicit_mode() {
    let apps = vec![
        AppLink::new("Hub", "https://hub.example/admin").category("Core"),
        AppLink::new("Shubh Oracle", "https://oracle.example/admin")
            .category("Core")
            .parent("MiniApps")
            .active(),
    ];
    // Auto with folder -> panel mode, active child auto-expands folder.
    let html = render_panel(apps.clone()).await;
    let sidebar = aside(&html);
    assert!(
        sidebar.contains("data-kxed-switcher-mode=\"panel\""),
        "{sidebar}"
    );
    assert!(
        sidebar.contains("data-kxed-folder-open=\"true\""),
        "folder with active child must expand: {sidebar}"
    );
    assert!(sidebar.contains("role=\"dialog\""), "{sidebar}");

    // Explicit override to Menu disables search bar while keeping dialog role for folder.
    let html_menu = render_panel_with_mode(apps, Some(AppSwitcherMode::Menu)).await;
    let sidebar_menu = aside(&html_menu);
    assert!(
        sidebar_menu.contains("data-kxed-switcher-mode=\"menu\""),
        "{sidebar_menu}"
    );
    assert!(
        !sidebar_menu.contains("kxed-fly-app-switcher-search"),
        "{sidebar_menu}"
    );
}

#[tokio::test]
async fn single_root_folder_flattens_and_keeps_search_for_six_or_more() {
    let three: Vec<AppLink> = (1..=3)
        .map(|i| {
            let link = AppLink::new(format!("Mini {i}"), format!("https://m{i}.example/admin"))
                .parent("MiniApp 裂变站")
                .order(i);
            if i == 1 {
                link.active()
            } else {
                link
            }
        })
        .collect();
    let html_three = render_panel(three).await;
    let s3 = aside(&html_three);
    assert!(s3.contains("data-kxed-switcher-mode=\"menu\""), "{s3}");
    assert!(!s3.contains("kxed-fly-app-switcher-search"), "{s3}");
    assert!(!s3.contains("kxed-fly-app-folder"), "{s3}");
    assert!(!s3.contains("inert"), "{s3}");
    assert!(s3.contains("MiniApp 裂变站"), "{s3}");
    for i in 1..=3 {
        assert!(s3.contains(&format!("Mini {i}")), "{s3}");
    }

    let eight: Vec<AppLink> = (1..=8)
        .map(|i| {
            let link = AppLink::new(format!("Mini {i}"), format!("https://m{i}.example/admin"))
                .category("增长核心")
                .parent("MiniApp 裂变站")
                .order(i);
            if i == 2 {
                link.active()
            } else {
                link
            }
        })
        .collect();
    let html_eight = render_panel(eight).await;
    let s8 = aside(&html_eight);
    assert!(s8.contains("data-kxed-switcher-mode=\"panel\""), "{s8}");
    assert!(s8.contains("kxed-fly-app-switcher-search"), "{s8}");
    assert!(!s8.contains("kxed-fly-app-folder"), "{s8}");
    assert!(!s8.contains("inert"), "{s8}");
    assert!(s8.contains("增长核心"), "{s8}");
    for i in 1..=8 {
        assert!(s8.contains(&format!("Mini {i}")), "{s8}");
    }
}

#[tokio::test]
async fn core_and_miniapps_toggle_folder_expansion_by_active_location() {
    let build = |active_mini: bool| {
        let mut hub = AppLink::new("Hub", "https://hub.example/admin")
            .category("核心")
            .order(1);
        let orders = AppLink::new("Orders", "https://orders.example/admin")
            .category("核心")
            .order(2);
        let mut oracle = AppLink::new("Shubh Oracle", "https://oracle.example/admin")
            .category("增长")
            .parent("MiniApp 裂变站")
            .order(10);
        let wheel = AppLink::new("Lucky Wheel", "https://wheel.example/admin")
            .category("增长")
            .parent("MiniApp 裂变站")
            .order(11);
        let tool = AppLink::new("Export", "https://export.example/admin")
            .category("增长")
            .parent("辅助工具")
            .order(20);
        if active_mini {
            oracle = oracle.active();
        } else {
            hub = hub.active();
        }
        vec![hub, orders, oracle, wheel, tool]
    };

    // active 在核心应用时，二级目录默认全部折叠
    let core_html = render_panel(build(false)).await;
    let s_core = aside(&core_html);
    assert!(s_core.contains("kxed-fly-app-current"), "{s_core}");
    assert!(
        !s_core.contains("data-kxed-folder-open=\"true\""),
        "{s_core}"
    );
    assert_eq!(s_core.matches("data-kxed-folder-open=\"false\"").count(), 2);
    assert_eq!(s_core.matches("inert").count(), 2);

    // active 在 MiniApp 时，所属目录默认展开并高亮当前应用，另一目录保持折叠
    let mini_html = render_panel(build(true)).await;
    let s_mini = aside(&mini_html);
    assert_eq!(s_mini.matches("data-kxed-folder-open=\"true\"").count(), 1);
    assert_eq!(s_mini.matches("data-kxed-folder-open=\"false\"").count(), 1);
    assert_eq!(s_mini.matches("inert").count(), 1);
    let mini_pos = s_mini.find("MiniApp 裂变站").unwrap();
    let folder_start = s_mini[..mini_pos].rfind("data-kxed-folder-open=").unwrap();
    assert!(
        s_mini[folder_start..mini_pos].contains("data-kxed-folder-open=\"true\""),
        "{s_mini}"
    );
    assert!(s_mini.contains("aria-current=\"true\""), "{s_mini}");
}

struct LauncherAccess {
    launcher_url: Option<String>,
}

impl crate::fly::panel::PanelAccess for LauncherAccess {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }

    fn app_launcher_url(&self) -> Option<String> {
        self.launcher_url.clone()
    }
}

async fn render_panel_with_launcher(
    apps: Vec<AppLink>,
    access_url: Option<&str>,
    panel_url: Option<&str>,
) -> String {
    let runtime = LivecellRuntime::default();
    let access = Arc::new(LauncherAccess {
        launcher_url: access_url.map(str::to_owned),
    });
    let mut panel = Panel::new("admin", "/admin", access).page("work", "Workbench", counter);
    if !apps.is_empty() {
        panel = panel.with_apps(apps);
    }
    if let Some(url) = panel_url {
        panel = panel.with_app_launcher(url);
    }
    panel.register(&runtime).unwrap();
    let page = runtime
        .mount("/admin/work", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    page.html.__rendered().to_string()
}

#[tokio::test]
async fn app_switcher_omits_launcher_footer_when_unconfigured_or_unsafe() {
    let apps = vec![
        AppLink::new("Orders", "https://orders.example.com/admin").active(),
        AppLink::new("Billing", "https://billing.example.com/admin"),
    ];
    for (access_url, panel_url) in [
        (None, None),
        (Some("   "), None),
        (None, Some("")),
        (None, Some("javascript:alert(1)")),
        (Some("data:text/html,boom"), None),
    ] {
        let html = render_panel_with_launcher(apps.clone(), access_url, panel_url).await;
        let sidebar = aside(&html);
        assert!(sidebar.contains("kxed-fly-app-switcher-panel"), "{sidebar}");
        assert!(
            !sidebar.contains("kxed-fly-app-switcher-footer"),
            "footer must not render for ({access_url:?}, {panel_url:?}): {sidebar}"
        );
        assert!(
            !sidebar.contains("kxed-fly-app-switcher-launcher"),
            "{sidebar}"
        );
    }
}

#[tokio::test]
async fn app_switcher_renders_launcher_footer_and_prefers_panel_override() {
    let apps = vec![
        AppLink::new("Orders", "https://orders.example.com/admin").active(),
        AppLink::new("Billing", "https://billing.example.com/admin"),
    ];

    // Falls back to PanelAccess::app_launcher_url when Panel::with_app_launcher is unset.
    let from_access =
        render_panel_with_launcher(apps.clone(), Some("https://hub.example.com/apps"), None).await;
    let s_access = aside(&from_access);
    assert!(
        s_access.contains("kxed-fly-app-switcher-footer"),
        "{s_access}"
    );
    assert!(
        s_access.contains("kxed-fly-app-switcher-launcher"),
        "{s_access}"
    );
    assert!(
        s_access.contains("href=\"https://hub.example.com/apps\""),
        "{s_access}"
    );
    assert!(
        s_access.contains("data-livecell-external=\"true\""),
        "{s_access}"
    );
    assert!(s_access.contains("→"), "{s_access}");
    let footer_pos = s_access.find("kxed-fly-app-switcher-footer").unwrap();
    let footer_end = footer_pos + s_access[footer_pos..].find("</div>").unwrap();
    let footer_slice = &s_access[footer_pos..footer_end];
    assert!(
        footer_slice.contains("<svg ") && footer_slice.matches("<circle ").count() == 9,
        "footer must include 9-dot svg icon: {footer_slice}"
    );

    // Panel::with_app_launcher takes precedence over PanelAccess::app_launcher_url.
    let overridden = render_panel_with_launcher(
        apps,
        Some("https://hub.example.com/apps"),
        Some("https://override.example.com/launcher"),
    )
    .await;
    let s_override = aside(&overridden);
    assert!(
        s_override.contains("href=\"https://override.example.com/launcher\""),
        "{s_override}"
    );
    assert!(
        !s_override.contains("https://hub.example.com/apps"),
        "{s_override}"
    );
}

#[tokio::test]
async fn mix_layout_renders_topbar_launcher_and_switcher_without_sidebar_duplication() {
    let runtime = LivecellRuntime::default();
    let access = Arc::new(LauncherAccess { launcher_url: None });
    let apps = vec![
        AppLink::new("Orders", "https://orders.example.com/admin").active(),
        AppLink::new("Billing", "https://billing.example.com/admin"),
    ];
    Panel::new("admin", "/admin", access)
        .brand(Brand::make("Acme Admin").url("/admin"))
        .layout(PanelNavLayout::mix())
        .with_app_launcher("https://hub.example.com/")
        .with_apps(apps)
        .group("Operations", |g| g.page("work", "Workbench", counter))
        .register(&runtime)
        .unwrap();

    let page = runtime
        .mount("/admin/work", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    let html = page.html.__rendered();
    let bar = topbar(html);
    let sidebar = aside(html);

    assert!(
        bar.contains("kxed-launcher-trigger")
            && bar.contains("href=\"https://hub.example.com/\""),
        "Mix topbar must render 9-dot launcher trigger: {bar}"
    );
    assert!(
        bar.contains("kxed-fly-app-switcher")
            && bar.contains("kxed-fly-app-switcher-footer"),
        "Mix topbar must render AppSwitcher with launcher footer: {bar}"
    );
    assert!(
        !bar.contains("kxed-brand"),
        "Mix topbar must not duplicate bare Brand alongside AppSwitcher: {bar}"
    );
    assert!(
        !sidebar.contains("kxed-brand") && !sidebar.contains("kxed-fly-app-switcher"),
        "Mix secondary sidebar must not duplicate Brand or AppSwitcher: {sidebar}"
    );
    assert!(
        sidebar.contains("kxed-sidebar-launcher-link")
            && sidebar.contains("href=\"https://hub.example.com/\""),
        "Mix sidebar drawer must render bottom launcher link: {sidebar}"
    );
}

#[tokio::test]
async fn top_and_side_layouts_render_launcher_and_place_app_switcher_correctly() {
    let apps = vec![
        AppLink::new("Orders", "https://orders.example.com/admin").active(),
        AppLink::new("Billing", "https://billing.example.com/admin"),
    ];
    let viewer = Viewer::authenticated("alice")
        .with_request_scheme("https")
        .with_request_host("console.example.com");

    // Layout::top() places launcher + AppSwitcher in topbar and omits switcher from drawer.
    let top_runtime = LivecellRuntime::default();
    Panel::new(
        "admin-top",
        "/admin",
        Arc::new(LauncherAccess { launcher_url: None }),
    )
    .brand(Brand::make("Acme Admin").url("/admin"))
    .layout(PanelNavLayout::top())
    .with_app_launcher("{scheme}://{host}/apps")
    .with_apps(apps.clone())
    .page("work", "Workbench", counter)
    .register(&top_runtime)
    .unwrap();
    let top_page = top_runtime
        .mount("/admin/work", None, viewer.clone())
        .await
        .unwrap();
    let top_html = top_page.html.__rendered();
    let top_bar = topbar(top_html);
    let top_drawer = aside(top_html);

    assert!(
        top_bar.contains("kxed-launcher-trigger")
            && top_bar.contains("href=\"https://console.example.com/apps\""),
        "Top layout topbar must expand host placeholder and render launcher trigger: {top_bar}"
    );
    assert!(
        top_bar.contains("kxed-fly-app-switcher")
            && top_bar.contains("kxed-fly-app-switcher-footer")
            && !top_bar.contains("kxed-brand"),
        "Top layout topbar must render AppSwitcher instead of bare Brand: {top_bar}"
    );
    assert!(
        !top_drawer.contains("kxed-fly-app-switcher")
            && top_drawer.contains("kxed-sidebar-launcher-link"),
        "Top layout drawer must omit AppSwitcher and keep bottom launcher link: {top_drawer}"
    );

    // Layout::side() keeps AppSwitcher in sidebar header and launcher in topbar + sidebar footer.
    let side_runtime = LivecellRuntime::default();
    Panel::new(
        "admin-side",
        "/admin",
        Arc::new(LauncherAccess { launcher_url: None }),
    )
    .brand(Brand::make("Acme Admin").url("/admin"))
    .layout(PanelNavLayout::side())
    .with_app_launcher("https://hub.example.com/")
    .with_apps(apps)
    .page("work", "Workbench", counter)
    .register(&side_runtime)
    .unwrap();
    let side_page = side_runtime
        .mount("/admin/work", None, viewer)
        .await
        .unwrap();
    let side_html = side_page.html.__rendered();
    let side_bar = topbar(side_html);
    let side_aside = aside(side_html);

    assert!(
        side_bar.contains("kxed-launcher-trigger")
            && side_bar.contains("href=\"https://hub.example.com/\""),
        "Side layout topbar must render 9-dot launcher trigger: {side_bar}"
    );
    assert!(
        !side_bar.contains("kxed-fly-app-switcher"),
        "Side layout topbar must not duplicate AppSwitcher: {side_bar}"
    );
    assert!(
        side_aside.contains("kxed-fly-app-switcher")
            && side_aside.contains("kxed-fly-app-switcher-footer")
            && side_aside.contains("kxed-sidebar-launcher-link"),
        "Side layout sidebar must host AppSwitcher and drawer launcher link: {side_aside}"
    );
}
