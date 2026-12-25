use crate::sdui::Menu;
use crate::sdui::actions::{Action, ActionIcon, Button, IconPosition, Link};
use crate::sdui::{ClosureCtx, Color, PreEscaped, RenderOperation, Size, Viewer, render_to_string};
use serde_json::json;
use std::collections::BTreeMap;

fn render_for(viewer: &Viewer, action: &Action) -> String {
    let errors = BTreeMap::new();
    let state = json!({"role": "admin"});
    let context = ClosureCtx::for_render(&errors, &state, viewer, RenderOperation::Direct, false);
    render_to_string(|sink| action.render_with_context(&context, sink))
}

#[test]
fn unauthorized_and_hidden_actions_render_nothing_at_all() {
    let guarded = Action::make("delete")
        .label("Delete")
        .authorize_viewer(|viewer| viewer.is_some_and(Viewer::is_authenticated));
    assert_eq!(render_for(&Viewer::anonymous(), &guarded), "");
    assert!(
        render_for(&Viewer::authenticated("alice"), &guarded)
            .contains("data-livecell-click=\"delete\"")
    );

    assert_eq!(
        Action::make("archive").visible(false).render_to_string(),
        ""
    );
    assert_eq!(Action::make("archive").hidden().render_to_string(), "");
    assert_eq!(Button::make("Save").visible(false).render_to_string(), "");
    assert_eq!(
        Link::make("Docs", "/docs")
            .hidden_if(|_: &crate::sdui::ClosureCtx<'_>| true)
            .render_to_string(),
        ""
    );
}

#[test]
fn chrome_decorations_reach_button_and_link_alike() {
    let button = crate::sdui::strip_kx_anchors(
        &Button::make("Delete")
            .icon(PreEscaped("<svg></svg>".to_string()))
            .badge("3")
            .badge_color(Color::Danger)
            .tooltip("Remove the record")
            .extra_attribute("data-analytics", "delete")
            .render_to_string(),
    );
    assert!(!button.contains(" title="), "{button}");
    assert!(button.contains("role=\"tooltip\""), "{button}");
    assert!(button.contains("Remove the record"), "{button}");
    assert!(button.contains("kxed-action-tooltip"), "{button}");
    assert!(button.contains(
        "<span class=\"kxed-button-section\" data-position=\"start\" aria-hidden=\"true\"><svg></svg></span>"
    ));
    assert!(button.contains("<span class=\"kxed-action-badge kxed-color-danger\">3</span>"));
    assert!(button.contains("data-analytics=\"delete\""));

    let link = Link::make("Docs", "/docs")
        .icon(PreEscaped("<svg></svg>".to_string()))
        .icon_position(IconPosition::After)
        .render_to_string();
    let icon_at = link
        .find("kxed-button-section")
        .expect("link renders an icon");
    let label_at = link.find("Docs").expect("link renders its label");
    assert!(label_at < icon_at, "icon_after must place the icon last");
    // 链接不叠按钮的尺寸与 variant，否则正文里的链接会拿到按钮排版。
    assert!(!link.contains("data-kxed-size"));
}

#[test]
fn button_size_is_a_data_attribute_and_sm_writes_none() {
    let sized = |size: Size| Button::make("Save").size(size).render_to_string();
    for (size, value) in [
        (Size::Xs, "xs"),
        (Size::Md, "md"),
        (Size::Lg, "lg"),
        (Size::Xl, "xl"),
        (Size::CompactXs, "compact-xs"),
    ] {
        assert!(sized(size).contains(&format!(" data-kxed-size=\"{value}\"")));
    }
    let md = sized(Size::Sm);
    assert!(!md.contains("data-kxed-size"), "{md}");
    assert!(!md.contains("kxed-button-sm"), "{md}");
    assert_eq!(Button::make("Save").render_to_string(), md);
}

/// 按钮外观的链接与 `Button` 同一套 class，导航属性不变；设尺寸或 variant 即换成按钮外观。
#[test]
fn a_link_drawn_as_a_button_shares_the_button_geometry() {
    let primary = Link::make("New order", "/orders/create")
        .color(Color::Primary)
        .button()
        .size(Size::Xs)
        .render_to_string();
    assert!(
        primary.starts_with("<a class=\"kxed-button kxed-color-primary kxed-button-filled\""),
        "{primary}"
    );
    assert!(primary.contains("data-kxed-size=\"xs\""), "{primary}");
    assert!(primary.contains("href=\"/orders/create\""), "{primary}");
    assert!(primary.contains("data-livecell-navigate"), "{primary}");
    assert!(!primary.contains("kxed-link"), "{primary}");
    assert!(!primary.contains("disabled"), "{primary}");
    let outlined = Link::make("Back", "/orders")
        .button()
        .outline()
        .render_to_string();
    assert!(outlined.contains("kxed-button-outline"), "{outlined}");
    let implied = Link::make("Docs", "/docs")
        .size(Size::Xs)
        .outline()
        .render_to_string();
    assert!(implied.starts_with("<a class=\"kxed-button"), "{implied}");
    assert!(implied.contains("kxed-button-outline"), "{implied}");
    assert!(implied.contains("data-kxed-size=\"xs\""), "{implied}");
    assert!(!implied.contains("kxed-link"), "{implied}");
    let text = Link::make("Docs", "/docs").render_to_string();
    assert!(text.starts_with("<a class=\"kxed-link"), "{text}");
    assert!(!text.contains("kxed-button"), "{text}");
}

#[test]
fn buttons_default_to_filled_primary_and_variant_and_color_are_independent() {
    let plain = Button::make("Save").render_to_string();
    assert!(plain.contains("kxed-color-primary"), "{plain}");
    assert!(plain.contains("kxed-button-filled"), "{plain}");
    let action = Action::make("export").label("Export").render_to_string();
    assert!(
        action.contains("kxed-color-primary kxed-button-filled"),
        "{action}"
    );
    let danger = Button::make("Delete").danger().render_to_string();
    assert!(
        danger.contains("kxed-color-danger kxed-button-filled"),
        "{danger}"
    );
    let neutral = Button::make("Cancel").variant_default().render_to_string();
    assert!(neutral.contains("kxed-button-default"), "{neutral}");
    assert!(!neutral.contains("kxed-button-filled"), "{neutral}");
    let outline = Button::make("Archive").outline().render_to_string();
    assert!(
        outline.contains("kxed-color-primary kxed-button-outline"),
        "{outline}"
    );
}

#[test]
fn action_icon_is_a_filled_md_square_named_only_by_its_label() {
    let html = ActionIcon::make("Delete", PreEscaped("<svg></svg>".to_string())).render_to_string();
    assert!(html.contains("aria-label=\"Delete\""), "{html}");
    assert!(!html.contains(">Delete<"), "{html}");
    assert!(
        html.starts_with("<button class=\"kxed-action-icon "),
        "{html}"
    );
    assert!(html.contains("kxed-button-filled"), "{html}");
    assert!(html.contains("data-kxed-size=\"md\""), "{html}");
    assert!(
        crate::sdui::strip_kx_anchors(&html).contains(
            "<span class=\"kxed-button-section\" data-position=\"start\" aria-hidden=\"true\"><svg></svg></span>"
        ),
        "{html}"
    );
    // 紧凑档落到同名常规档，input 档原样写出。
    let compact = ActionIcon::make("Delete", PreEscaped(String::new()))
        .size(Size::CompactXs)
        .render_to_string();
    assert!(compact.contains("data-kxed-size=\"xs\""), "{compact}");
    let input = ActionIcon::make("Delete", PreEscaped(String::new()))
        .size(Size::InputSm)
        .render_to_string();
    assert!(input.contains("data-kxed-size=\"input-sm\""), "{input}");
}

#[test]
fn a_hidden_label_trigger_is_drawn_as_an_action_icon() {
    let html = Menu::make("More")
        .hidden_label()
        .icon(PreEscaped("<svg></svg>".to_string()))
        .action(Action::make("copy").label("Copy"))
        .render_to_string();
    let trigger_at = html.find("aria-label=\"More\"").expect("trigger is named");
    let start = html[..trigger_at].rfind("<button").expect("trigger tag");
    let trigger = &html[start..trigger_at];
    assert!(trigger.contains("kxed-action-icon"), "{trigger}");
    assert!(!trigger.contains("kxed-button "), "{trigger}");
}

#[test]
fn keybindings_land_on_the_trigger_button_as_runtime_shortcuts() {
    let html = Action::make("save")
        .label("Save")
        .keybindings(["mod+s", "shift+enter"])
        .render_to_string();
    assert!(html.contains("data-livecell-keybinding=\"mod+s shift+enter\""));
    assert!(
        html.contains("data-livecell-shortcut=\"[&quot;mod+s&quot;,&quot;shift+enter&quot;]\"")
    );
    assert!(!html.contains("x-data"), "{html}");
    assert!(!html.contains("x-on:keydown"), "{html}");

    let without = Action::make("save").label("Save").render_to_string();
    assert!(!without.contains("data-livecell-shortcut"));
    assert!(!without.contains("data-livecell-keybinding"));
}

#[test]
fn action_tooltips_keep_registered_sibling_clicks_after_a_page_snapshot() {
    use crate::sdui::{ActionChrome, AssetCollector, Closure, HtmlBuffer, RenderSink};
    use kxed_view::render::{DispatchOutcome, Event, EventRegistry, View};
    use std::sync::{Arc, Mutex};

    for count in 1usize..=4 {
        for mask in 1usize..(1 << count) {
            let visible: Vec<_> = (0..count).filter(|i| mask & (1 << i) != 0).collect();
            for tooltip in [None, Some("Inspect"), Some("查看")] {
                let clicks = Arc::new(Mutex::new(Vec::new()));
                let children: Vec<_> = (0..count)
                    .map(|index| {
                        (mask & (1 << index) != 0).then(|| {
                            let clicks = Arc::clone(&clicks);
                            crate::view! {
                                <button on:click={
                                    let clicks = Arc::clone(&clicks);
                                    move || clicks.lock().unwrap().push(index)
                                }>{index}</button>
                            }
                        })
                    })
                    .collect();
                let control = crate::view! { <span>{&children}</span> };
                let mut chrome = ActionChrome::new("Details");
                chrome.tooltip = tooltip.map(|text| Closure::value(text.to_owned()));
                let mut buf = HtmlBuffer::new();
                let mut assets = AssetCollector::new();
                let mut registry = EventRegistry::new();
                let mut sink =
                    RenderSink::new(&mut buf, &mut assets).with_event_registry(&mut registry);
                chrome.wrap_tooltip(&ClosureCtx::empty(), &control, &mut sink);
                let html = buf.into_string();
                assert_eq!(html.contains("role=\"tooltip\""), tooltip.is_some());
                let ids: Vec<u32> = html
                    .split("data-kx-on-click=\"")
                    .skip(1)
                    .map(|tag| tag.split('"').next().unwrap().parse().unwrap())
                    .collect();
                assert_eq!(ids.len(), visible.len());
                let bytes = registry.snapshot_for_page("details").unwrap();
                let restored = EventRegistry::restore_for_page(&bytes, "details").unwrap();
                for id in ids.iter().rev() {
                    assert_eq!(
                        control.dispatch_registered_event(*id, &Event::click(), &restored),
                        DispatchOutcome::Handled,
                        "count={count}, mask={mask}, tooltip={tooltip:?}, entries={}",
                        restored.len(),
                    );
                }
                assert_eq!(restored.len(), visible.len());
                assert_eq!(
                    *clicks.lock().unwrap(),
                    visible.iter().rev().copied().collect::<Vec<_>>()
                );
            }
        }
    }
}
