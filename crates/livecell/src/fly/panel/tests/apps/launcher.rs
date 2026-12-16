use super::{aside, counter, topbar};
use crate::fly::panel::{AppLink, Layout as PanelNavLayout, Panel};
use crate::sdui::{Brand, LivecellRuntime, Viewer};
use std::sync::Arc;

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
    page.html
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
    assert!(
        s_access.contains(crate::sdui::icons::arrow_right().as_str()),
        "{s_access}"
    );
    let footer_pos = s_access.find("kxed-fly-app-switcher-footer").unwrap();
    let footer_end = footer_pos + s_access[footer_pos..].find("</div>").unwrap();
    let footer_slice = &s_access[footer_pos..footer_end];
    assert!(
        footer_slice.contains("<svg ") && footer_slice.matches("<circle ").count() == 9,
        "footer must include 9-dot svg icon: {footer_slice}"
    );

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
    let html = page.html.as_str();
    let bar = topbar(html);
    let sidebar = aside(html);

    assert!(
        bar.contains("kxed-launcher-trigger") && bar.contains("href=\"https://hub.example.com/\""),
        "Mix topbar must render 9-dot launcher trigger: {bar}"
    );
    assert!(
        bar.contains("kxed-fly-app-switcher") && bar.contains("kxed-fly-app-switcher-footer"),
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
    let top_html = top_page.html.as_str();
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
    let side_html = side_page.html.as_str();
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
