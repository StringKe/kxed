use crate::sdui::actions::{Action, Button, IconPosition, Link};
use crate::sdui::{ClosureCtx, Color, Html, RenderOperation, Size, Viewer};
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
    assert_eq!(Action::make("archive").hidden().render().into_string(), "");
    assert_eq!(
        Button::make("Save").visible(false).render().into_string(),
        ""
    );
    assert_eq!(
        Link::make("Docs", "/docs")
            .hidden_if(|_: &crate::sdui::ClosureCtx<'_>| true)
            .render()
            .into_string(),
        ""
    );
}

#[test]
fn chrome_decorations_reach_button_and_link_alike() {
    let button = Button::make("Delete")
        .icon(Html::dangerously_from_raw("<svg></svg>"))
        .badge("3")
        .badge_color(Color::Danger)
        .tooltip("Remove the record")
        .extra_attribute("data-analytics", "delete")
        .render()
        .into_string();
    assert!(!button.contains(" title="), "{button}");
    assert!(button.contains("role=\"tooltip\""), "{button}");
    assert!(button.contains(">Remove the record</span>"), "{button}");
    assert!(button.contains("kxed-action-tooltip"), "{button}");
    assert!(
        button.contains("<span class=\"kxed-action-icon\" aria-hidden=\"true\"><svg></svg></span>")
    );
    assert!(button.contains("<span class=\"kxed-action-badge kxed-color-danger\">3</span>"));
    assert!(button.contains("data-analytics=\"delete\""));

    let link = Link::make("Docs", "/docs")
        .icon(Html::dangerously_from_raw("<svg></svg>"))
        .icon_position(IconPosition::After)
        .render()
        .into_string();
    let icon_at = link.find("kxed-action-icon").expect("link renders an icon");
    let label_at = link.find("Docs").expect("link renders its label");
    assert!(label_at < icon_at, "icon_after must place the icon last");
    // 链接不叠按钮的尺寸与 variant，否则正文里的链接会拿到按钮排版。
    assert!(!link.contains("data-kxed-size"));
}

#[test]
fn button_size_is_a_data_attribute_and_md_writes_none() {
    let sized = |size: Size| Button::make("Save").size(size).render().into_string();
    assert!(sized(Size::Xs).contains(" data-kxed-size=\"xs\""));
    assert!(sized(Size::Sm).contains(" data-kxed-size=\"sm\""));
    assert!(sized(Size::Lg).contains(" data-kxed-size=\"lg\""));
    let md = sized(Size::Md);
    assert!(!md.contains("data-kxed-size"), "{md}");
    assert!(!md.contains("kxed-button-md"), "{md}");
    assert_eq!(Button::make("Save").render().into_string(), md);
}

/// 按钮外观的链接与 `Button` 同一套 class，导航属性不变；设尺寸或 variant 即换成按钮外观。
#[test]
fn a_link_drawn_as_a_button_shares_the_button_geometry() {
    let primary = Link::make("New order", "/orders/create")
        .color(Color::Primary)
        .button()
        .size(Size::Sm)
        .render()
        .into_string();
    assert!(
        primary.starts_with("<a class=\"kxed-button kxed-color-primary\""),
        "{primary}"
    );
    assert!(primary.contains("data-kxed-size=\"sm\""), "{primary}");
    assert!(primary.contains("href=\"/orders/create\""), "{primary}");
    assert!(primary.contains("data-livecell-navigate"), "{primary}");
    assert!(!primary.contains("kxed-link"), "{primary}");
    assert!(!primary.contains("disabled"), "{primary}");
    let outlined = Link::make("Back", "/orders")
        .button()
        .outlined()
        .render()
        .into_string();
    assert!(outlined.contains("kxed-button-outlined"), "{outlined}");
    let implied = Link::make("Docs", "/docs")
        .size(Size::Sm)
        .outlined()
        .render()
        .into_string();
    assert!(implied.starts_with("<a class=\"kxed-button"), "{implied}");
    assert!(implied.contains("kxed-button-outlined"), "{implied}");
    assert!(implied.contains("data-kxed-size=\"sm\""), "{implied}");
    assert!(!implied.contains("kxed-link"), "{implied}");
    let text = Link::make("Docs", "/docs").render().into_string();
    assert!(text.starts_with("<a class=\"kxed-link"), "{text}");
    assert!(!text.contains("kxed-button"), "{text}");
}

#[test]
fn buttons_are_neutral_unless_primary_is_explicit() {
    let plain = Button::make("Cancel").render().into_string();
    assert!(plain.contains("kxed-color-default"), "{plain}");
    assert!(!plain.contains("kxed-color-primary"), "{plain}");
    let action = Action::make("export")
        .label("Export")
        .render()
        .into_string();
    assert!(action.contains("kxed-color-default"), "{action}");
    let primary = Button::make("Save").primary().render().into_string();
    assert!(primary.contains("kxed-color-primary"), "{primary}");
    assert!(!primary.contains("kxed-color-default"), "{primary}");
}

#[test]
fn hidden_label_keeps_an_accessible_name_without_visible_text() {
    let html = Button::make("Delete")
        .hidden_label()
        .icon(Html::dangerously_from_raw("<svg></svg>"))
        .render()
        .into_string();
    assert!(html.contains("aria-label=\"Delete\""));
    assert!(!html.contains(">Delete<"));
    assert!(html.contains("kxed-action-icon"));
}

#[test]
fn keybindings_land_on_the_trigger_button_as_runtime_shortcuts() {
    let html = Action::make("save")
        .label("Save")
        .keybindings(["mod+s", "shift+enter"])
        .render()
        .into_string();
    assert!(html.contains("data-livecell-keybinding=\"mod+s shift+enter\""));
    assert!(html.contains("data-livecell-shortcut=\"[&quot;mod+s&quot;,&quot;shift+enter&quot;]\""));
    assert!(!html.contains("x-data"), "{html}");
    assert!(!html.contains("x-on:keydown"), "{html}");

    let without = Action::make("save").label("Save").render().into_string();
    assert!(!without.contains("data-livecell-shortcut"));
    assert!(!without.contains("data-livecell-keybinding"));
}
