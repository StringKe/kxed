use crate::sdui::account::{TenantChoice, TenantSubmit, TenantSwitcher, UserMenu};
use crate::sdui::{Action, Link};

/// 全部开始标签，不含尖括号。
fn tags(html: &str) -> Vec<&str> {
    html.split('<')
        .filter(|part| !part.starts_with('/'))
        .filter_map(|part| part.split_once('>').map(|(tag, _)| tag))
        .collect()
}

fn tags_with_class<'a>(html: &'a str, class_name: &str) -> Vec<&'a str> {
    tags(html)
        .into_iter()
        .filter(|tag| {
            tag.split_once("class=\"")
                .and_then(|(_, rest)| rest.split_once('"'))
                .is_some_and(|(classes, _)| classes.split(' ').any(|class| class == class_name))
        })
        .collect()
}

fn hidden_inputs(html: &str, name: &str, value: &str) -> usize {
    let (name, value) = (format!("name=\"{name}\""), format!("value=\"{value}\""));
    tags(html)
        .into_iter()
        .filter(|tag| tag.starts_with("input") && tag.contains("type=\"hidden\""))
        .filter(|tag| tag.contains(&name) && tag.contains(&value))
        .count()
}

fn switcher() -> TenantSwitcher {
    TenantSwitcher::make([
        TenantChoice::new("acme", "Acme").with_current(true),
        TenantChoice::new("globex", "Globex"),
    ])
}

/// 提交式条目是 POST 表单：CSRF 与租户标识是隐藏字段，按钮才是菜单项，表单外壳不进菜单的子树。
#[test]
fn submitted_tenant_items_post_the_tenant_with_the_csrf_token() {
    let html = switcher()
        .submit_to(TenantSubmit::new("/account/tenant", "token-1"))
        .render()
        .into_string();

    let forms = tags_with_class(&html, "kxed-tenant-switcher-form");
    assert_eq!(forms.len(), 2, "{html}");
    for form in forms {
        assert!(form.starts_with("form"), "{form}");
        assert!(form.contains("method=\"post\""), "{form}");
        assert!(form.contains("action=\"/account/tenant\""), "{form}");
        assert!(form.contains("role=\"none\""), "{form}");
    }
    assert_eq!(hidden_inputs(&html, "csrf", "token-1"), 2, "{html}");
    assert_eq!(hidden_inputs(&html, "tenant", "globex"), 1, "{html}");
    let items = tags_with_class(&html, "kxed-tenant-switcher-item");
    assert_eq!(items.len(), 2, "{html}");
    for item in &items {
        assert!(item.starts_with("button"), "{item}");
        assert!(item.contains("type=\"submit\""), "{item}");
        assert!(item.contains("role=\"menuitem\""), "{item}");
        assert!(item.contains("tabindex=\"-1\""), "{item}");
    }
    assert!(items[0].contains("aria-current=\"true\""), "{}", items[0]);
    assert!(!html.contains("href="), "{html}");
}

/// 指向普通 HTTP 页面的导航条目整页跳转，不交给 Livecell 导航。
#[test]
fn external_tenant_links_leave_livecell_navigation() {
    let html = switcher()
        .url_using(|tenant| format!("/account/tenant?tenant={}", tenant.id()))
        .external()
        .render()
        .into_string();

    assert!(
        html.contains("href=\"/account/tenant?tenant=globex\""),
        "{html}"
    );
    assert!(!html.contains("data-livecell-navigate"), "{html}");
}

#[test]
fn submitted_tenant_items_take_custom_field_names_and_refuse_unsafe_actions() {
    let renamed = switcher()
        .submit_to(
            TenantSubmit::new("/switch", "token-2")
                .csrf_field("_token")
                .tenant_field("team"),
        )
        .render()
        .into_string();
    assert_eq!(hidden_inputs(&renamed, "_token", "token-2"), 2, "{renamed}");
    assert_eq!(hidden_inputs(&renamed, "team", "acme"), 1, "{renamed}");

    let unsafe_action = switcher()
        .submit_to(TenantSubmit::new("javascript:alert(1)", "token-3"))
        .render()
        .into_string();
    assert!(!unsafe_action.contains("<form"), "{unsafe_action}");
    assert!(!unsafe_action.contains("javascript:"), "{unsafe_action}");
    assert_eq!(unsafe_action.matches("aria-disabled=\"true\"").count(), 2);
}

/// 不可进入的租户仍是菜单项，带 `aria-disabled`，读屏读得到它；标题以 SDUI Menu 的分组写法命名条目。
#[test]
fn the_tenant_menu_holds_only_menu_items_inside_a_named_group() {
    let html = TenantSwitcher::make([
        TenantChoice::new("acme", "Acme").with_current(true),
        TenantChoice::new("../admin", "Escape"),
    ])
    .key("workspaces")
    .heading("Tenants")
    .render()
    .into_string();

    let disabled = tags(&html)
        .into_iter()
        .find(|tag| tag.contains("aria-disabled=\"true\""))
        .expect("the invalid tenant is rendered");
    assert!(disabled.contains("role=\"menuitem\""), "{disabled}");
    assert!(disabled.contains("tabindex=\"-1\""), "{disabled}");
    let group = tags_with_class(&html, "kxed-tenant-switcher-group");
    assert_eq!(group.len(), 1, "{html}");
    assert!(group[0].contains("role=\"group\""), "{}", group[0]);
    let labelled = "aria-labelledby=\"kxed-tenant-switcher-workspaces-heading\"";
    assert!(group[0].contains(labelled), "{}", group[0]);
    let heading = tags_with_class(&html, "kxed-tenant-switcher-heading");
    assert!(
        heading[0].contains("role=\"presentation\""),
        "{}",
        heading[0]
    );
    assert!(heading[0].contains("id=\"kxed-tenant-switcher-workspaces-heading\""));

    let empty = TenantSwitcher::make([])
        .heading("Tenants")
        .render()
        .into_string();
    let note = tags_with_class(&empty, "kxed-tenant-switcher-empty");
    assert!(note[0].contains("role=\"none\""), "{empty}");
}

/// 用户菜单的菜单头与条目容器不是菜单项，分隔线是 separator；副标题是展示文字，不是 ARIA role。
#[test]
fn the_user_menu_holds_only_menu_items_and_separators() {
    let html = UserMenu::make("Ada Lovelace")
        .subtitle("Admin")
        .subtitle("")
        .subtitles(["Acme"])
        .link(Link::make("Profile", "/profile"))
        .divider()
        .action(Action::make("logout").label("Sign out"))
        .render()
        .into_string();

    for class_name in ["kxed-user-menu-header", "kxed-user-menu-items"] {
        let tag = tags_with_class(&html, class_name);
        assert!(tag[0].contains("role=\"none\""), "{class_name}: {html}");
    }
    let divider = tags_with_class(&html, "kxed-user-menu-divider");
    assert!(divider[0].contains("role=\"separator\""), "{html}");
    assert!(html.contains(">Admin, Acme</span>"), "{html}");
    assert_eq!(html.matches("role=\"menuitem\"").count(), 2, "{html}");
}
