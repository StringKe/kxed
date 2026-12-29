use super::{attribute, render_ctx};
use crate::sdui::overlay::{
    DRAWER_FIELD_ROOT, Drawer, DrawerPlacement, DrawerToggle, OverlaySize, drawer_field,
};
use crate::sdui::schema::SchemaComponentExt;
use crate::sdui::store::{FieldApply, apply_field_operation};
use crate::sdui::{Button, ComponentEvent, ComponentOperation, Schema, TextInput, Viewer};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn edit_drawer(key: &str) -> Drawer {
    Drawer::make(key)
        .heading("Edit order")
        .description("Changes apply immediately")
        .schema(Schema::new().component(TextInput::make("note")))
        .footer(Schema::new().component(Button::make("Save").action("save")))
}

fn render_with(store: &Value, drawer: &Drawer) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    drawer.render_schema_to_string(&render_ctx(&errors, store, &viewer))
}

fn update(path: &str, value: Value) -> ComponentEvent {
    ComponentEvent {
        target: format!("field:{path}"),
        payload: json!({"value": value.clone()}),
        operation: ComponentOperation::Update { value },
    }
}

#[test]
fn closed_drawer_is_a_labelled_modal_dialog_bound_to_the_field_store() {
    let html = edit_drawer("edit").render_to_string();
    assert_eq!(DRAWER_FIELD_ROOT, "$drawer");
    assert_eq!(drawer_field("edit"), "$drawer.edit");
    assert!(html.contains("data-livecell-key=\"drawer:edit\""));
    assert!(html.contains("<input type=\"hidden\"") || html.contains("type=\"hidden\""));
    assert_eq!(
        attribute(&html, "data-livecell-restore"),
        Some("field:$drawer.edit")
    );
    assert_eq!(attribute(&html, "value"), Some("false"));
    assert!(html.contains("x-data=\"kxedDrawer({"), "{html}");
    assert!(
        html.contains("&quot;path&quot;:&quot;$drawer.edit&quot;"),
        "{html}"
    );
    assert!(html.contains("&quot;live&quot;:false"), "{html}");
    assert!(html.contains("&quot;open&quot;:false"));
    assert!(html.contains("x-cloak"));
    assert!(html.contains("x-show=\"kxedOpen()\""));
    assert!(html.contains("x-bind:data-kxed-open=\"kxedOpen()\""));
    assert!(!html.contains(" data-kxed-open=\"true\""), "{html}");
    assert!(
        !html.contains("data-kxed-overlay-size"),
        "md is the default width"
    );
    assert!(html.contains("x-transition:enter=\"kxed-drawer-enter\""));
    assert!(html.contains("x-transition:enter-start=\"kxed-drawer-hidden\""));
    assert!(html.contains("x-transition:leave=\"kxed-drawer-leave\""));
    assert!(html.contains("x-transition:leave-end=\"kxed-drawer-hidden\""));
    crate::sdui::csp_subset::assert_csp_subset(&html);
    assert!(html.contains("role=\"dialog\""));
    assert!(html.contains("aria-modal=\"true\""));
    assert_eq!(
        attribute(&html, "aria-labelledby"),
        Some("kxed-drawer-edit-heading")
    );
    assert!(html.contains("<h2 id=\"kxed-drawer-edit-heading\" class=\"kxed-drawer-heading\""));
    assert!(html.contains("><!--kx:t-->Edit order<!--/kx:t--></h2>"));
    assert_eq!(
        attribute(&html, "aria-describedby"),
        Some("kxed-drawer-edit-description")
    );
    assert!(html.contains("tabindex=\"-1\""));
    assert!(html.contains("x-ref=\"kxedDrawerPanel\""));
    assert!(html.contains("x-on:keydown.tab=\"kxedTrap($event)\""));
    assert!(html.contains("x-on:keydown.escape.window=\"kxedEscape($event)\""));
    assert!(html.contains("x-effect=\"kxedSync()\""));
    assert!(html.contains("class=\"kxed-drawer-backdrop\" data-kxed-backdrop-close=\"false\""));
    assert!(
        !html.contains(
            "class=\"kxed-drawer-backdrop\" data-kxed-backdrop-close=\"false\" x-on:click"
        )
    );
    assert!(html.contains("aria-label=\"Close\""));
    assert!(
        html.contains("class=\"kxed-close-button kxed-drawer-close\""),
        "{html}"
    );
    assert!(html.contains("<footer class=\"kxed-drawer-footer\">"));
    assert!(html.contains("data-livecell-click=\"save\""));
    assert!(html.contains("name=\"note\""));
}

/// 浏览器 `$set` 暂存的开合随批次以 `field:` 更新回到服务端，写进 store 后下一次渲染读回；两个 Drawer 与纯数字 key 各占自己的 store 段，互不覆盖。
#[test]
fn open_state_round_trips_through_the_field_store() {
    let mut store = json!({});
    let drawers = [edit_drawer("edit"), edit_drawer("2024")];
    for drawer in &drawers {
        let html = render_with(&store, drawer);
        let path = attribute(&html, "data-livecell-restore")
            .and_then(|marker| marker.strip_prefix("field:"))
            .expect("state path")
            .to_string();
        assert_eq!(
            apply_field_operation(&mut store, &update(&path, json!(true))),
            FieldApply::Written
        );
    }
    assert_eq!(store[DRAWER_FIELD_ROOT]["edit"], json!(true));
    assert_eq!(store[DRAWER_FIELD_ROOT]["_2024"], json!(true));
    for drawer in &drawers {
        let html = render_with(&store, drawer);
        assert_eq!(attribute(&html, "value"), Some("true"), "{html}");
        assert!(html.contains("&quot;open&quot;:true"));
        assert!(!html.contains("x-cloak"), "{html}");
        assert!(html.contains(" data-kxed-open=\"true\""), "{html}");
    }

    // 浏览器回传的是隐藏 input 的文本值。
    assert_eq!(
        apply_field_operation(&mut store, &update("$drawer.edit", json!("false"))),
        FieldApply::Written
    );
    let closed = render_with(&store, &drawers[0]);
    assert_eq!(attribute(&closed, "value"), Some("false"));
    assert!(render_with(&store, &drawers[1]).contains("&quot;open&quot;:true"));
}

#[test]
fn stored_state_wins_over_the_declared_default() {
    let opened = edit_drawer("edit").open(true);
    assert!(render_with(&json!({}), &opened).contains("&quot;open&quot;:true"));
    assert!(
        render_with(&json!({"$drawer": {"edit": false}}), &opened)
            .contains("&quot;open&quot;:false")
    );
    assert!(
        render_with(&json!({"$drawer": {"edit": "true"}}), &edit_drawer("edit"))
            .contains("&quot;open&quot;:true")
    );
}

#[test]
fn toggle_events_are_parsed_only_for_drawer_state_updates() {
    let opened =
        DrawerToggle::from_event(&update("$drawer._2024", json!("true"))).expect("drawer toggle");
    assert_eq!(
        opened,
        DrawerToggle {
            key: "_2024".to_string(),
            open: true
        }
    );
    assert!(opened.is("2024"));
    assert!(!opened.is("edit"));
    let closed =
        DrawerToggle::from_event(&update("$drawer.edit", json!(false))).expect("drawer toggle");
    assert!(!closed.open && closed.is("edit"));
    assert!(DrawerToggle::from_event(&update("note", json!(true))).is_none());
    assert!(DrawerToggle::from_event(&update("$drawer.edit.extra", json!(true))).is_none());
    assert!(DrawerToggle::from_event(&update("$drawer.edit", json!("maybe"))).is_none());
    let call = ComponentEvent {
        target: "field:$drawer.edit".to_string(),
        payload: json!({}),
        operation: ComponentOperation::Call {
            params: Vec::new(),
            metadata: json!({}),
        },
    };
    assert!(DrawerToggle::from_event(&call).is_none());
}

#[test]
fn live_drawer_sends_each_toggle_and_trigger_is_wired_to_the_panel() {
    let html = edit_drawer("edit")
        .live()
        .trigger("Edit")
        .placement(DrawerPlacement::Start)
        .size(OverlaySize::Lg)
        .close_after("save")
        .render_to_string();
    assert_eq!(
        attribute(&html, "data-livecell-model"),
        Some("field:$drawer.edit")
    );
    assert_eq!(attribute(&html, "data-livecell-debounce"), Some("0"));
    assert!(!html.contains("data-livecell-restore"));
    assert!(html.contains("&quot;live&quot;:true"), "{html}");
    assert!(html.contains("x-ref=\"kxedDrawerState\""), "{html}");
    crate::sdui::csp_subset::assert_csp_subset(&html);
    assert!(html.contains("aria-haspopup=\"dialog\""));
    assert!(html.contains("aria-controls=\"kxed-drawer-edit\""));
    assert!(html.contains("id=\"kxed-drawer-edit\""));
    assert!(html.contains("x-ref=\"kxedDrawerTrigger\""));
    assert!(html.contains("x-on:click=\"kxedSet(true)\""));
    assert!(html.contains("x-bind:aria-expanded="));
    assert!(html.contains("data-placement=\"start\""));
    assert!(html.contains("data-kxed-overlay-size=\"lg\""));
    assert!(!html.contains("data-size="));
    assert!(
        html.contains(
            "x-on:kxed:message-completed.dot.window=\"kxedCompleted($event, &quot;save&quot;)\""
        ),
        "{html}"
    );
}

#[test]
fn non_modal_drawer_drops_backdrop_trap_and_aria_modal() {
    let html = edit_drawer("side")
        .non_modal()
        .without_close_on_escape()
        .without_close_button()
        .render_to_string();
    assert!(html.contains("role=\"dialog\""));
    assert!(!html.contains("aria-modal"));
    assert!(!html.contains("kxed-drawer-backdrop"));
    assert!(!html.contains("x-on:keydown.tab="));
    assert!(!html.contains("x-on:keydown.escape"));
    assert!(html.contains("data-kxed-escape-close=\"false\""));
    assert!(!html.contains("kxed-drawer-close"));
    let fixed = edit_drawer("pinned")
        .without_close_on_backdrop()
        .render_to_string();
    assert!(
        fixed
            .split("<div class=\"kxed-drawer-backdrop\" data-kxed-backdrop-close=\"false\"")
            .skip(1)
            .any(
                |rest| rest
                    .split_once('>')
                    .is_some_and(|(attrs, after)| !attrs.contains("x-on:click")
                        && after.starts_with("</div>"))
            ),
        "{fixed}"
    );

    let allowed = edit_drawer("allow").close_on_backdrop().render_to_string();
    assert!(allowed.contains(
        "class=\"kxed-drawer-backdrop\" data-kxed-backdrop-close=\"true\" x-on:click=\"kxedSet(false)\""
    ));

    let readonly = Drawer::make("preview")
        .heading("Preview")
        .schema(Schema::new().component(Button::make("ok").label("OK")))
        .render_to_string();
    assert!(readonly.contains(
        "class=\"kxed-drawer-backdrop\" data-kxed-backdrop-close=\"true\" x-on:click=\"kxedSet(false)\""
    ));
}
