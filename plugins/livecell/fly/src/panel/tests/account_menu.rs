//! `PanelAccess::account_links` 给出地址时，Panel 不设 `tools` 也在顶栏渲染账户菜单；`tools` 替换它，`without_account_menu` 关掉它，
//! `topbar_item` 追加在它之前。确认页链接带回本页地址，租户超过上限时切换器只列一部分并链到账户页。

use crate::panel::{AccountLinks, Panel, PanelAccess};
use kxed_livecell_sdui::{
    Html, LiveComponent, LivecellRuntime, RenderCtx, Viewer, ViewerProfile, ViewerTenant,
};
use std::sync::Arc;

const TENANTS: [(&str, &str); 7] = [
    ("acme", "Acme Inc"),
    ("globex", "Globex"),
    ("initech", "Initech"),
    ("umbrella", "Umbrella"),
    ("hooli", "Hooli"),
    ("stark", "Stark"),
    ("wayne", "Wayne"),
];

struct Accounts {
    tenants: usize,
}

impl PanelAccess for Accounts {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }

    /// 当前租户排在资料的最后，切换器仍要把它放进列出的那一部分。
    async fn profile(&self, _: &Viewer) -> Result<ViewerProfile, String> {
        let current = TENANTS[..self.tenants].last().map(|(id, _)| *id);
        let tenants = TENANTS
            .into_iter()
            .take(self.tenants)
            .map(|(id, name)| ViewerTenant::new(id, name).current(Some(id) == current))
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
            logout: "/account/logout".to_string(),
            tenant: "/account/tenant".to_string(),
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
    let page = runtime
        .mount("/admin/work", Some("page=2"), viewer)
        .await
        .unwrap();
    page.html.__rendered().to_string()
}

/// 带这个 `href` 的开始标签；属性值里的 `&` 按 HTML 转义写出。
fn link_tag<'a>(html: &'a str, href: &str) -> &'a str {
    let attribute = format!("href=\"{}\"", href.replace('&', "&amp;"));
    html.split('<')
        .filter_map(|part| part.split_once('>').map(|(tag, _)| tag))
        .find(|tag| tag.contains(&attribute))
        .unwrap_or_else(|| panic!("{href}: {html}"))
}

const BACK: &str = "return_to=%2Fadmin%2Fwork%3Fpage%3D2";

#[tokio::test]
async fn a_panel_with_account_links_renders_the_account_menu_and_tenant_switcher() {
    let html = open(2, |panel| panel, Viewer::authenticated("ada")).await;
    assert!(html.contains("kxed-user-menu-trigger"), "{html}");
    assert!(html.contains("Ada Lovelace"), "{html}");
    assert!(html.contains("kxed-tenant-switcher-trigger"), "{html}");
    // 账户页、退出确认页与切换确认页是普通 HTTP 页面，链接整页跳转；确认页带回本页地址。
    for href in [
        "/account/profile".to_string(),
        format!("/account/logout?{BACK}"),
        format!("/account/tenant?tenant=acme&{BACK}"),
    ] {
        let tag = link_tag(&html, &href);
        assert!(!tag.contains("data-livecell-navigate"), "{href}: {tag}");
    }
    assert!(!html.contains("View all tenants"), "{html}");
}

#[tokio::test]
async fn a_single_tenant_shows_its_name_instead_of_a_switcher() {
    let html = open(1, |panel| panel, Viewer::authenticated("ada")).await;
    assert!(!html.contains("kxed-tenant-switcher"), "{html}");
    assert!(html.contains("admin, Acme Inc"), "{html}");
}

/// 7 个租户只列 5 个：当前租户（资料里排最后的 wayne）在列，末尾的 stark 与 hooli 之后的不在，「查看全部」链到账户页。
#[tokio::test]
async fn many_tenants_list_the_current_one_and_link_to_the_account_page() {
    let html = open(TENANTS.len(), |panel| panel, Viewer::authenticated("ada")).await;
    for listed in ["acme", "globex", "initech", "umbrella", "wayne"] {
        link_tag(&html, &format!("/account/tenant?tenant={listed}&{BACK}"));
    }
    for hidden in ["hooli", "stark"] {
        assert!(!html.contains(&format!("tenant={hidden}")), "{html}");
    }
    assert!(html.contains("View all tenants"), "{html}");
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

/// 追加的条目与缺省菜单同在，排在它之前；`tools` 里组合缺省菜单用 `AccountLinks::menu`。
#[tokio::test]
async fn topbar_items_sit_before_the_account_menu_and_tools_can_reuse_it() {
    let added = open(
        2,
        |panel| panel.topbar_item(|_, _, _| Html::text("Help center")),
        Viewer::authenticated("ada"),
    )
    .await;
    let item = added.find("Help center").expect("topbar item");
    let menu = added.find("user-menu:fly-account").expect("account menu");
    assert!(item < menu, "{added}");

    let links = Accounts { tenants: 2 }.account_links().unwrap();
    let composed = open(
        2,
        move |panel| {
            panel.tools(move |ctx, _, profile| {
                let mut slots = vec![Html::text("Inbox")];
                slots.extend(links.menu(ctx, profile, None));
                Html::fragment(slots)
            })
        },
        Viewer::authenticated("ada"),
    )
    .await;
    assert!(composed.contains("Inbox"), "{composed}");
    link_tag(&composed, "/account/logout");
    link_tag(&composed, "/account/tenant?tenant=acme");
}

#[tokio::test]
async fn an_anonymous_viewer_gets_no_account_menu() {
    let html = open(2, |panel| panel, Viewer::anonymous()).await;
    assert!(!html.contains("kxed-user-menu"), "{html}");
}
