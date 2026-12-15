use super::*;
use crate::fly::ResourceAction;
use crate::sdui::{Action, Variant};

#[test]
fn demotes_primary_warning_and_info_filled_when_primary_taken() {
    let primary = HeaderControl::Action(Box::new(
        Action::make("publish")
            .color(Color::Primary)
            .variant(Variant::Filled),
    ));
    let warning = HeaderControl::Action(Box::new(
        Action::make("suspend")
            .color(Color::Warning)
            .variant(Variant::Filled),
    ));
    let info = HeaderControl::Action(Box::new(
        Action::make("sync")
            .color(Color::Info)
            .variant(Variant::Filled),
    ));
    let normalized = normalize_header_actions(vec![primary, warning, info], true);
    let ctx = ClosureCtx::empty();

    assert_eq!(normalized[0].chrome().color.get(&ctx), Color::Default);
    assert_eq!(normalized[0].chrome().variant.get(&ctx), Variant::Outlined);
    assert_eq!(normalized[1].chrome().color.get(&ctx), Color::Warning);
    assert_eq!(normalized[1].chrome().variant.get(&ctx), Variant::Outlined);
    assert_eq!(normalized[2].chrome().color.get(&ctx), Color::Info);
    assert_eq!(normalized[2].chrome().variant.get(&ctx), Variant::Outlined);
}

#[test]
fn keeps_first_solid_primary_but_demotes_warning_and_info_filled() {
    let warning = HeaderControl::Action(Box::new(
        Action::make("warn")
            .color(Color::Warning)
            .variant(Variant::Filled),
    ));
    let primary = HeaderControl::Action(Box::new(
        Action::make("publish")
            .color(Color::Primary)
            .variant(Variant::Filled),
    ));
    let second_primary = HeaderControl::Action(Box::new(
        Action::make("promote")
            .color(Color::Primary)
            .variant(Variant::Filled),
    ));
    let normalized = normalize_header_actions(vec![warning, primary, second_primary], false);
    let ctx = ClosureCtx::empty();

    assert_eq!(normalized[0].chrome().color.get(&ctx), Color::Warning);
    assert_eq!(normalized[0].chrome().variant.get(&ctx), Variant::Outlined);
    assert_eq!(normalized[1].chrome().color.get(&ctx), Color::Primary);
    assert_eq!(normalized[1].chrome().variant.get(&ctx), Variant::Filled);
    assert_eq!(normalized[2].chrome().color.get(&ctx), Color::Default);
    assert_eq!(normalized[2].chrome().variant.get(&ctx), Variant::Outlined);
}

#[test]
fn page_moves_danger_actions_into_more_menu_when_overflowing() {
    let mut state = ActionState::new(vec![
        ResourceAction::new("disable", ActionScope::Record)
            .configure(|a| a.label("Disable").color(Color::Danger)),
        ResourceAction::new("reset_password", ActionScope::Record)
            .configure(|a| a.label("Reset password").color(Color::Default)),
        ResourceAction::new("revoke", ActionScope::Record)
            .configure(|a| a.label("Revoke").color(Color::Danger)),
        ResourceAction::new("delete_user", ActionScope::Record)
            .configure(|a| a.label("Delete").color(Color::Danger)),
    ]);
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
    assert!(!inline.contains("Disable"), "{inline}");
    assert!(folded.contains("Disable"), "{folded}");
    assert!(folded.contains("Revoke"), "{folded}");
    assert!(folded.contains("Delete"), "{folded}");
}
