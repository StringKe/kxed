//! `PanelAccess::account_links` 给出地址时，Panel 不设 `tools` 也在顶栏渲染账户菜单；`tools` 替换它，`without_account_menu` 关掉它。

use crate::panel::{AccountLinks, Panel, PanelAccess};
use kxed_livecell_sdui::{
    Html, LiveComponent, LivecellRuntime, RenderCtx, Viewer, ViewerProfile, ViewerTenant,
};
use std::sync::Arc;

struct Accounts {
    tenants: usize,
}

impl PanelAccess for Accounts {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }

    async fn profile(&self, _: &Viewer) -> Result<ViewerProfile, String> {
        let tenants = [("acme", "Acme Inc"), ("globex", "Globex")]
            .into_iter()
            .take(self.tenants)
            .map(|(id, name)| ViewerTenant::new(id, name).current(id == "acme"))
            .collect();
        Ok(ViewerProfile {
            display_name: Some("Ada Lovelace".to_string()),
            roles: vec!["admin".to_string()],
            tenants,
            ..ViewerProfile::default()
        })
    }

    fn account_links(&self) -> Option<AccountLinks> {
        Some(AccountLinks {
            profile: "/account/profile".to_string(),
            sign_out: "/account/logout".to_string(),
            switch_tenant: "/account/tenant".to_string(),
        })
    }
}

struct Work;

impl LiveComponent for Work {
    fn render(&self, _: RenderCtx<'_>) -> Html {
        Html::text("Workbench")
    }
}

async fn open(tenants: usize, panel: impl FnOnce(Panel) -> Panel, viewer: Viewer) -> String {
    let runtime = LivecellRuntime::default();
    panel(Panel::new(
        "admin",
        "/admin",
        Arc::new(Accounts { tenants }),
    ))
    .page("work", "Workbench", || Work)
    .register(&runtime)
    .unwrap();
    let page = runtime.mount("/admin/work", None, viewer).await.unwrap();
    page.html.__rendered().to_string()
}

/// 带这个 `href` 的开始标签。
fn link_tag<'a>(html: &'a str, href: &str) -> &'a str {
    let attribute = format!("href=\"{href}\"");
    html.split('<')
        .filter_map(|part| part.split_once('>').map(|(tag, _)| tag))
        .find(|tag| tag.contains(&attribute))
        .unwrap_or_else(|| panic!("{href}: {html}"))
}

#[tokio::test]
async fn a_panel_with_account_links_renders_the_account_menu_and_tenant_switcher() {
    let html = open(2, |panel| panel, Viewer::authenticated("ada")).await;
    assert!(html.contains("kxed-user-menu-trigger"), "{html}");
    assert!(html.contains("Ada Lovelace"), "{html}");
    assert!(html.contains("kxed-tenant-switcher-trigger"), "{html}");
    // 账户页、退出确认页与切换确认页是普通 HTTP 页面，链接整页跳转。
    for href in [
        "/account/profile",
        "/account/logout",
        "/account/tenant?tenant=globex",
    ] {
        let tag = link_tag(&html, href);
        assert!(!tag.contains("data-livecell-navigate"), "{href}: {tag}");
    }
}

#[tokio::test]
async fn a_single_tenant_shows_its_name_instead_of_a_switcher() {
    let html = open(1, |panel| panel, Viewer::authenticated("ada")).await;
    assert!(!html.contains("kxed-tenant-switcher"), "{html}");
    assert!(html.contains("admin, Acme Inc"), "{html}");
}

#[tokio::test]
async fn tools_replace_the_account_menu_and_it_can_be_turned_off() {
    let replaced = open(
        2,
        |panel| panel.tools(|_, _, _| Html::text("custom tools")),
        Viewer::authenticated("ada"),
    )
    .await;
    assert!(replaced.contains("custom tools"), "{replaced}");
    assert!(!replaced.contains("kxed-user-menu"), "{replaced}");

    let off = open(2, Panel::without_account_menu, Viewer::authenticated("ada")).await;
    assert!(!off.contains("kxed-user-menu"), "{off}");
    assert!(!off.contains("kxed-tenant-switcher"), "{off}");
}

#[tokio::test]
async fn an_anonymous_viewer_gets_no_account_menu() {
    let html = open(2, |panel| panel, Viewer::anonymous()).await;
    assert!(!html.contains("kxed-user-menu"), "{html}");
}
