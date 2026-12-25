use super::support::Render;
use crate::sdui::account::{SimplePage, TenantChoice, TenantSwitcher, UserMenu};
use crate::sdui::{
    Action, Link, Schema, SchemaComponentExt, SchemaNode, TextInput, Viewer, ViewerProfile,
    ViewerTenant,
};

fn menu() -> UserMenu {
    UserMenu::make("Ada Lovelace")
        .avatar("https://cdn.example/ada.png")
        .subtitle("Admin")
        .subtitle("Owner")
        .link(Link::make("Profile", "/profile"))
        .divider()
        .action(Action::make("logout").label("Sign out"))
}

#[test]
fn user_menu_shows_identity_and_marks_every_entry_as_a_menu_item() {
    let html = crate::sdui::strip_kx_anchors(&menu().render_to_string());

    assert!(html.contains("src=\"https://cdn.example/ada.png\""));
    assert!(html.contains(
        "<span class=\"kxed-avatar kxed-user-menu-avatar\" aria-hidden=\"true\" data-kxed-size=\"xs\">"
    ), "{html}");
    assert!(html.contains("class=\"kxed-avatar-image\""), "{html}");
    assert!(html.contains("data-livecell-hide-broken"), "{html}");
    assert!(html.contains("Ada Lovelace"));
    assert!(html.contains("Admin, Owner"));
    assert!(html.contains("role=\"menu\""));
    assert_eq!(html.matches("role=\"menuitem\"").count(), 2);
    assert!(html.contains("kxed-user-menu-divider"));
    assert!(html.contains("aria-haspopup=\"menu\""));
    let trigger = html
        .split("kxed-user-menu-trigger")
        .nth(1)
        .expect("trigger");
    assert!(
        !trigger[..trigger.find('>').unwrap()].contains("aria-label"),
        "{html}"
    );
}

#[test]
fn an_unsafe_avatar_url_falls_back_to_initials() {
    let html = UserMenu::make("Ada Lovelace")
        .avatar("javascript:alert(1)")
        .render_to_string();

    assert!(!html.contains("<img"));
    assert!(!html.contains("javascript:"));
    assert!(html.contains("<!--kx:t-->AL<!--/kx:t--></span>"), "{html}");
}

#[test]
fn user_menu_is_gated_by_authorization() {
    let gated = || {
        UserMenu::make("Ada")
            .authorize_viewer(|viewer| viewer.is_some_and(Viewer::is_authenticated))
    };

    let anonymous = Render::empty();
    assert!(gated().render_schema_to_string(&anonymous.ctx()).is_empty());

    let signed_in = Render::as_viewer(Viewer::authenticated("ada"));
    assert!(
        gated()
            .render_schema_to_string(&signed_in.ctx())
            .contains("Ada")
    );
}

#[test]
fn tenant_switcher_marks_the_current_tenant_and_builds_path_urls() {
    let html = TenantSwitcher::make([
        TenantChoice::new("acme", "Acme").with_current(true),
        TenantChoice::new("globex", "Globex"),
    ])
    .path_template("/t/{tenant}/orders")
    .heading("Tenants")
    .render_to_string();

    assert!(html.contains("href=\"/t/acme/orders\""));
    assert!(html.contains("href=\"/t/globex/orders\""));
    assert!(html.contains("kxed-tenant-switcher-current"));
    assert!(html.contains("aria-current=\"true\""));
    assert!(html.contains("Tenants"));
    assert_eq!(html.matches("role=\"menuitem\"").count(), 2);
}

#[test]
fn account_dropdowns_open_and_close_with_the_menu_slide() {
    let switcher = TenantSwitcher::make([TenantChoice::new("acme", "Acme")]).render_to_string();
    for html in [menu().render_to_string(), switcher] {
        let panel = &html[html.find("role=\"menu\"").unwrap()..];
        assert!(
            panel.contains("x-transition:enter=\"kxed-motion-slide-enter\""),
            "{html}"
        );
        assert!(
            panel.contains("x-transition:leave=\"kxed-motion-slide-leave\""),
            "{html}"
        );
    }
}

/// 两个下拉与 SDUI Menu 共用 `kxedMenu` 与方向键漫游：触发器指向面板，面板以触发器命名，条目只经方向键获得焦点。
#[test]
fn account_dropdowns_share_the_menu_keyboard_wiring() {
    let switcher = TenantSwitcher::make([
        TenantChoice::new("acme", "Acme").with_current(true),
        TenantChoice::new("globex", "Globex"),
    ])
    .key("workspaces")
    .render_to_string();
    for (html, panel) in [
        (menu().render_to_string(), "kxed-user-menu-Ada_Lovelace"),
        (switcher, "kxed-tenant-switcher-workspaces"),
    ] {
        assert!(html.contains("data-livecell-menu"), "{html}");
        assert!(html.contains("x-data=\"kxedMenu("), "{html}");
        assert!(
            html.contains("x-on:keydown.escape=\"escape($event)\""),
            "{html}"
        );
        assert!(
            html.contains(&format!("aria-controls=\"{panel}\"")),
            "{html}"
        );
        assert!(html.contains(&format!("id=\"{panel}\"")), "{html}");
        assert!(
            html.contains(&format!("aria-labelledby=\"{panel}-trigger\"")),
            "{html}"
        );
        assert!(html.contains("x-ref=\"kxedMenuTrigger\""), "{html}");
        assert!(html.contains("x-ref=\"kxedMenuPanel\""), "{html}");
        assert_eq!(
            html.matches("tabindex=\"-1\"").count(),
            html.matches("role=\"menuitem\"").count() + 1,
            "{html}"
        );
    }
}

#[test]
fn tenant_ids_outside_the_path_segment_alphabet_never_become_links() {
    let html = TenantSwitcher::make([TenantChoice::new("../admin", "Escape")])
        .path_template("/t/{tenant}")
        .render_to_string();

    assert!(!html.contains("href"));
    assert!(html.contains("aria-disabled=\"true\""));
    assert!(html.contains("Escape"));
}

#[test]
fn a_custom_url_builder_replaces_the_path_template() {
    let html = TenantSwitcher::make([TenantChoice::new("acme", "Acme")])
        .url_using(|tenant| format!("/switch?to={}", tenant.id()))
        .render_to_string();

    assert!(html.contains("href=\"/switch?to=acme\""));
}

#[test]
fn an_empty_tenant_list_says_so() {
    let html = TenantSwitcher::make([])
        .empty_label("No workspaces")
        .render_to_string();

    assert!(html.contains("kxed-tenant-switcher-empty"));
    assert!(html.contains("No workspaces"));
}

#[test]
fn simple_page_stacks_brand_heading_body_and_footer() {
    let html = SimplePage::make()
        .brand(SchemaNode::view("kxed"))
        .heading("Sign in")
        .subheading("Use your account")
        .schema(Schema::new().component(TextInput::make("username")))
        .footer(Schema::new().component(Link::make("Back", "/")))
        .render_to_string();

    let order = |needle: &str| html.find(needle).expect("fragment is rendered");
    assert!(order("kxed-simple-page-brand") < order("kxed-simple-page-heading"));
    assert!(order("kxed-simple-page-heading") < order("kxed-simple-page-body"));
    assert!(order("kxed-simple-page-body") < order("kxed-simple-page-footer"));
    assert!(html.contains("<main class=\"kxed-simple-page\""));
    assert!(html.contains("Sign in"));
    assert!(html.contains("Use your account"));
}

/// 没有宿主资料时 chrome 退到兜底文案；有资料时同一份 chrome 渲染出显示名、头像与租户列表。
#[test]
fn viewer_profile_feeds_the_account_chrome() {
    let blank = ViewerProfile::default();
    let anonymous_menu = UserMenu::from_profile(&blank).render_to_string();
    assert!(anonymous_menu.contains("Account"));
    assert!(!anonymous_menu.contains("<img"));
    assert!(TenantSwitcher::from_profile(&blank).tenants().is_empty());

    let profile = ViewerProfile {
        display_name: Some("Ada Lovelace".to_string()),
        avatar_url: Some("https://cdn.example/ada.png".to_string()),
        roles: vec!["Admin".to_string()],
        menu_tenants: vec![
            ViewerTenant::new("acme", "Acme").with_current(true),
            ViewerTenant::new("globex", "Globex"),
        ],
    };
    let menu = UserMenu::from_profile(&profile).render_to_string();
    assert!(menu.contains("Ada Lovelace"));
    assert!(menu.contains("src=\"https://cdn.example/ada.png\""));
    assert!(menu.contains("Admin"));

    let switcher = TenantSwitcher::from_profile(&profile)
        .path_template("/t/{tenant}/orders")
        .render_to_string();
    assert!(switcher.contains("href=\"/t/acme/orders\""));
    assert!(switcher.contains("href=\"/t/globex/orders\""));
    assert!(switcher.contains("kxed-tenant-switcher-current"));
}

#[test]
fn user_menu_and_menu_support_post_form_items_and_reject_unsafe_actions() {
    use crate::sdui::{Menu, PostForm};

    let html = UserMenu::make("Ada")
        .post_form(
            PostForm::make("Sign out", "/account/logout")
                .csrf("csrf-abc")
                .field("return_to", "/"),
        )
        .render_to_string();
    assert!(html.contains("class=\"kxed-user-menu-form\""), "{html}");
    assert!(html.contains("method=\"post\""), "{html}");
    assert!(html.contains("data-kxed-submit-guard=\"true\""), "{html}");
    assert!(html.contains("action=\"/account/logout\""), "{html}");
    assert!(html.contains("name=\"csrf\""), "{html}");
    assert!(html.contains("value=\"csrf-abc\""), "{html}");
    assert!(html.contains("name=\"return_to\""), "{html}");
    assert!(html.contains("value=\"/\""), "{html}");
    assert!(html.contains("type=\"submit\""), "{html}");
    assert!(html.contains("role=\"menuitem\""), "{html}");

    let menu_html = Menu::make("More")
        .post_form(PostForm::make("Logout", "javascript:alert(1)").csrf("x"))
        .render_to_string();
    assert!(!menu_html.contains("javascript:"), "{menu_html}");
    assert!(menu_html.contains("disabled"), "{menu_html}");
}

/// 导航式条目只产出带租户段的地址，服务端没有任何状态被改。
#[test]
fn switching_tenants_navigates_by_url_instead_of_mutating_server_state() {
    let html = TenantSwitcher::make([
        TenantChoice::new("acme", "Acme").with_current(true),
        TenantChoice::new("globex", "Globex"),
    ])
    .path_template("/t/{tenant}/orders")
    .render_to_string();

    assert!(html.contains("href=\"/t/globex/orders\""));
    assert!(html.contains("data-livecell-navigate"));
    // 切换不回传：没有 wire 目标，也没有绑定到 field store 的控件。
    assert!(!html.contains("data-livecell-click"));
    assert!(!html.contains("data-livecell-model"));
    assert!(!html.contains("<input"));
    assert!(!html.contains("<form"));
}
