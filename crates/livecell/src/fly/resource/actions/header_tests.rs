use super::*;
use crate::fly::ResourceAction;
use crate::sdui::{Color, Variant};

#[test]
fn page_moves_danger_actions_into_more_menu_when_overflowing() {
    for shift in 0..4 {
        let mut actions = [
            ResourceAction::new("disable", ActionScope::Record)
                .configure(|a| a.label("Disable").color(Color::Danger)),
            ResourceAction::new("reset_password", ActionScope::Record)
                .configure(|a| a.label("Reset password")),
            ResourceAction::new("revoke", ActionScope::Record)
                .configure(|a| a.label("Revoke").color(Color::Danger)),
            ResourceAction::new("delete_user", ActionScope::Record)
                .configure(|a| a.label("Delete").color(Color::Danger)),
        ];
        actions.rotate_left(shift);
        let mut state = ActionState::new(actions.into());
        for name in ["disable", "reset_password", "revoke", "delete_user"] {
            state
                .allowed
                .entry(name.to_owned())
                .or_default()
                .insert(Some("1".to_owned()));
        }
        let record = Value::Null;
        let page = state.page(
            ResourcePage::make("User"),
            Some(("1", &record)),
            PageHeader::default(),
        );
        use kxed_view::RenderSsrExt;
        let html = page
            .render(crate::sdui::RenderCtx::new("test", 0), "")
            .render_to_string();
        let panel_idx = html
            .find("id=\"kxed-menu-resource-page-header\"")
            .expect("overflow menu");
        let (inline, folded) = html.split_at(panel_idx);
        assert!(inline.contains("Reset password"), "{inline}");
        for label in ["Disable", "Revoke", "Delete"] {
            assert!(!inline.contains(label), "{inline}");
            assert!(folded.contains(label), "{folded}");
        }
    }
}

/// 写了 `in_more_menu` 的动作只有一项也收着；没写的照常平铺，不为它出菜单。
#[test]
fn a_lone_pinned_action_stays_in_the_more_menu() {
    use kxed_view::RenderSsrExt;
    for pinned in [true, false] {
        let action = ResourceAction::new("disable", ActionScope::Record)
            .configure(|action| action.label("Disable"));
        let action = if pinned {
            action.in_more_menu()
        } else {
            action
        };
        let mut state = ActionState::new(vec![action]);
        let grants = state.allowed.entry("disable".to_owned()).or_default();
        grants.insert(Some("1".to_owned()));
        let page = state.page(
            ResourcePage::make("User"),
            Some(("1", &Value::Null)),
            PageHeader::default(),
        );
        let html = page
            .render(crate::sdui::RenderCtx::new("test", 0), "")
            .render_to_string();
        let label = html.find("Disable").expect("label");
        let panel = html.find("id=\"kxed-menu-resource-page-header\"");
        assert_eq!(panel.is_some_and(|panel| panel < label), pinned, "{html}");
        assert_eq!(panel.is_some(), pinned, "{html}");
    }
}

/// 页头资源动作没写变体时取页头位置默认 default，只写了危险色的改取 outline 留住红色，显式写的变体照画。
#[test]
fn header_actions_default_to_default_variant_and_explicit_variant_wins() {
    let mut state = ActionState::new(vec![
        ResourceAction::new("suspend", ActionScope::Record)
            .configure(|a| a.label("Suspend").color(Color::Danger)),
        ResourceAction::new("publish", ActionScope::Record)
            .configure(|a| a.label("Publish").variant(Variant::Filled)),
    ]);
    for name in ["suspend", "publish"] {
        state
            .allowed
            .entry(name.to_owned())
            .or_default()
            .insert(Some("1".to_owned()));
    }
    let record = Value::Null;
    let page = state.page(
        ResourcePage::make("User"),
        Some(("1", &record)),
        PageHeader::default(),
    );
    use kxed_view::RenderSsrExt;
    let html = page
        .render(crate::sdui::RenderCtx::new("test", 0), "")
        .render_to_string();
    let tag_of = |label: &str| {
        let end = html.find(&format!(">{label}")).expect(label);
        let start = html[..end].rfind("<button").expect("button tag");
        html[start..end].to_owned()
    };
    let suspend = tag_of("Suspend");
    assert!(suspend.contains("kxed-button-outline"), "{suspend}");
    assert!(!suspend.contains("data-kxed-size"), "{suspend}");
    let publish = tag_of("Publish");
    assert!(publish.contains("kxed-button-filled"), "{publish}");
}
