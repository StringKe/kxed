//! `PanelAccess::account_links` 给出地址时，Panel 在顶栏渲染账户菜单，`topbar_item` 追加在它之前，`without_account_menu` 关掉它，关掉后 `TopbarCtx::account_menu` 仍能组合出同一份菜单。菜单链接带回本页地址，租户超过上限时切换器只列一部分并链到账户页。

use crate::fly::panel::{AccountLinks, Panel, PanelAccess};
use crate::sdui::{
    LiveComponent, LivecellRuntime, RenderCtx, RenderSink, Text, Viewer, ViewerProfile,
    ViewerTenant,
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
            .map(|(id, name)| ViewerTenant::new(id, name).with_current(Some(id) == current))
            .collect();
        Ok(ViewerProfile {
            display_name: Some("Ada Lovelace".to_string()),
            roles: vec!["admin".to_string(), "legacy".to_string()],
            menu_tenants: tenants,
            ..ViewerProfile::default()
        })
    }

    fn account_links(&self) -> Option<AccountLinks> {
        Some(AccountLinks {
            profile: "/account/profile".to_string(),
            sessions: "/account/sessions".to_string(),
            logout: "/account/logout".to_string(),
            tenant: "/account/tenant".to_string(),
            stop_impersonating: "/account/stop-impersonating".to_string(),
        })
    }

    fn role_label(&self, role: &str) -> Option<Text> {
        (role == "admin").then(|| Text::literal("Administrator"))
    }
}

struct Work;

impl LiveComponent for Work {
    fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("Workbench");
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
    page.html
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
        format!("/account/profile?{BACK}"),
        format!("/account/logout?{BACK}"),
        format!("/account/tenant?tenant=acme&{BACK}"),
    ] {
        let tag = link_tag(&html, &href);
        assert!(!tag.contains("data-livecell-navigate"), "{href}: {tag}");
    }
    assert!(!html.contains("View all tenants"), "{html}");
}

/// 菜单头的角色写 `role_label` 给的称呼，没给称呼的角色写存下的名字。
#[tokio::test]
async fn a_single_tenant_shows_its_name_instead_of_a_switcher() {
    let html = open(1, |panel| panel, Viewer::authenticated("ada")).await;
    assert!(!html.contains("kxed-tenant-switcher"), "{html}");
    assert!(html.contains("Administrator, legacy, Acme Inc"), "{html}");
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
async fn the_account_menu_can_be_turned_off() {
    let off = open(2, Panel::without_account_menu, Viewer::authenticated("ada")).await;
    assert!(!off.contains("kxed-user-menu"), "{off}");
    assert!(!off.contains("kxed-tenant-switcher"), "{off}");
}

/// 追加的条目排在缺省菜单之前，读得到本页地址；关掉缺省菜单后自己组合它，链接仍带回本页。
#[tokio::test]
async fn topbar_items_sit_before_the_account_menu_and_can_rebuild_it_with_the_return_address() {
    let added = open(
        2,
        |panel| {
            panel.topbar_item(|_, topbar, sink| {
                sink.buf.push_static("Help ");
                sink.buf.push_escaped(topbar.return_to());
            })
        },
        Viewer::authenticated("ada"),
    )
    .await;
    let item = added.find("Help /admin/work?page=2").expect("topbar item");
    let menu = added.find("user-menu:fly-account").expect("account menu");
    assert!(item < menu, "{added}");

    let composed = open(
        2,
        |panel| {
            panel
                .without_account_menu()
                .topbar_item(|ctx, topbar, sink| {
                    sink.buf.push_static("Inbox");
                    topbar.render_account_menu(ctx, sink);
                })
        },
        Viewer::authenticated("ada"),
    )
    .await;
    assert!(composed.contains("Inbox"), "{composed}");
    link_tag(&composed, &format!("/account/logout?{BACK}"));
    link_tag(&composed, &format!("/account/tenant?tenant=acme&{BACK}"));
}

#[tokio::test]
async fn an_anonymous_viewer_gets_no_account_menu() {
    let html = open(2, |panel| panel, Viewer::anonymous()).await;
    assert!(!html.contains("kxed-user-menu"), "{html}");
}

/// 模拟登录期间内容区最上方有横幅，写出被模拟的账户并带「退出模拟」链到确认页；平常没有。
#[tokio::test]
async fn an_impersonated_viewer_sees_the_banner_with_the_way_back() {
    let acting = Viewer::authenticated("ada").with_impersonator("root");
    let html = open(2, |panel| panel, acting).await;
    assert!(html.contains("You are acting as Ada Lovelace"), "{html}");
    link_tag(&html, &format!("/account/stop-impersonating?{BACK}"));
    let plain = open(2, |panel| panel, Viewer::authenticated("ada")).await;
    assert!(!plain.contains("You are acting as"), "{plain}");
}

/// 持有会话 CSRF 令牌时，顶栏「退出登录」渲染为一键提交的 POST 表单，不再跳 GET 确认页。
#[tokio::test]
async fn viewer_with_csrf_token_renders_one_click_post_logout_form() {
    let viewer = Viewer::authenticated("ada").with_csrf_token("tok-123");
    let html = open(2, |panel| panel, viewer).await;
    assert!(
        html.contains("method=\"post\"") && html.contains("action=\"/account/logout\""),
        "{html}"
    );
    assert!(
        html.contains("name=\"csrf\"") && html.contains("value=\"tok-123\""),
        "{html}"
    );
    assert!(
        html.contains("type=\"submit\"") && html.contains("role=\"menuitem\""),
        "{html}"
    );
    assert!(
        !html.contains(&format!("href=\"/account/logout?{BACK}\"")),
        "{html}"
    );
}
