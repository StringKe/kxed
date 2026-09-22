use crate::actions::{Action, Button, IconPosition, Link};
use crate::{ClosureCtx, Color, Html, RenderOperation, Viewer};
use serde_json::json;
use std::collections::BTreeMap;

fn render_for(viewer: &Viewer, action: &Action) -> String {
    let errors = BTreeMap::new();
    let state = json!({"role": "admin"});
    let context = ClosureCtx::for_render(&errors, &state, viewer, RenderOperation::Direct, false);
    action.render_with_context(&context).into_string()
}

#[test]
fn unauthorized_and_hidden_actions_render_nothing_at_all() {
    let guarded = Action::make("delete")
        .label("Delete")
        .authorize_viewer(|viewer| viewer.is_some_and(Viewer::is_authenticated));
    assert_eq!(render_for(&Viewer::anonymous(), &guarded), "");
    assert!(render_for(&Viewer::authenticated("alice"), &guarded)
        .contains("data-livecell-click=\"delete\""));

    assert_eq!(
        Action::make("archive")
            .visible(false)
            .render()
            .into_string(),
        ""
    );
    assert_eq!(
        Action::make("archive").hidden(true).render().into_string(),
        ""
    );
    assert_eq!(
        Button::make("Save").visible(false).render().into_string(),
        ""
    );
    assert_eq!(
        Link::make("Docs", "/docs")
            .hidden(true)
            .render()
            .into_string(),
        ""
    );
}

#[test]
fn chrome_decorations_reach_button_and_link_alike() {
    let button = Button::make("Delete")
        .icon(Html::trusted("<svg></svg>"))
        .badge("3")
        .badge_color(Color::Danger)
        .tooltip("Remove the record")
        .extra_attribute("data-analytics", "delete")
        .render()
        .into_string();
    assert!(button.contains("title=\"Remove the record\""));
    assert!(
        button.contains("<span class=\"kxed-action-icon\" aria-hidden=\"true\"><svg></svg></span>")
    );
    assert!(button.contains("<span class=\"kxed-action-badge kxed-color-danger\">3</span>"));
    assert!(button.contains("data-analytics=\"delete\""));

    let link = Link::make("Docs", "/docs")
        .icon(Html::trusted("<svg></svg>"))
        .icon_position(IconPosition::After)
        .render()
        .into_string();
    let icon_at = link.find("kxed-action-icon").expect("link renders an icon");
    let label_at = link.find("Docs").expect("link renders its label");
    assert!(label_at < icon_at, "icon_after must place the icon last");
    // 链接不叠按钮的尺寸与 variant class，否则正文里的链接会拿到按钮排版。
    assert!(!link.contains("kxed-button-md"));
}

#[test]
fn hidden_label_keeps_an_accessible_name_without_visible_text() {
    let html = Button::make("Delete")
        .hidden_label()
        .icon(Html::trusted("<svg></svg>"))
        .render()
        .into_string();
    assert!(html.contains("aria-label=\"Delete\""));
    assert!(!html.contains(">Delete<"));
    assert!(html.contains("kxed-action-icon"));
}

#[test]
fn keybindings_compile_into_one_alpine_scope_on_the_action_wrapper() {
    let html = Action::make("save")
        .label("Save")
        .keybindings(["mod+s", "shift+enter"])
        .render()
        .into_string();
    assert!(html.contains("data-livecell-keybinding=\"mod+s shift+enter\""));
    assert!(html.contains("x-data=\"{}\""));
    assert!(html.contains("x-on:keydown.window="));
    assert!(html.contains("$event.metaKey||$event.ctrlKey"));
    assert!(html.contains("$refs.kxedActionTrigger?.click()"));
    assert!(html.contains("x-ref=\"kxedActionTrigger\""));

    let without = Action::make("save").label("Save").render().into_string();
    assert!(!without.contains("x-on:keydown.window="));
    assert!(!without.contains("data-livecell-keybinding"));
}
