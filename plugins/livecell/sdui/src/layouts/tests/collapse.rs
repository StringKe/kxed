//! Collapse 合同：面板 DOM、store 往返、手风琴互斥、禁用面板、额外操作区与 live 变化解析。

use super::render_ctx;
use crate::layouts::{Collapse, CollapseChange, CollapsePanel};
use crate::schema::SchemaComponent;
use crate::store::{apply_field_operation, FieldApply};
use crate::{ComponentEvent, ComponentOperation, Html, Viewer};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn faq() -> Collapse {
    Collapse::make("faq").panels([
        CollapsePanel::make("billing", "Billing").content(Html::text("Invoices")),
        CollapsePanel::make("security", "Security").extra(Html::text("Edit")),
        CollapsePanel::make("2024", "Archive"),
    ])
}

fn render(collapse: &Collapse, store: &Value) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    collapse
        .render_schema(&render_ctx(&errors, store, &viewer))
        .into_string()
}

fn open_panels(collapse: &Collapse, store: &Value) -> Vec<String> {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    collapse.open_panels(&render_ctx(&errors, store, &viewer))
}

fn toggle(store: &mut Value, path: &str, open: bool) {
    let event = ComponentEvent {
        target: format!("field:{path}"),
        payload: json!({"value": open}),
        operation: ComponentOperation::Update { value: json!(open) },
    };
    assert_eq!(apply_field_operation(store, &event), FieldApply::Written);
}

#[test]
fn panels_render_as_details_with_their_own_store_path_and_extra_outside_the_summary() {
    let html = faq()
        .open(vec!["billing".to_string()])
        .render()
        .into_string();

    assert!(html.starts_with("<div class=\"kxed-collapse\" data-livecell-key=\"collapse:faq\">"));
    assert_eq!(
        html.matches("<details class=\"kxed-collapse-panel\"")
            .count(),
        3
    );
    assert!(html.contains("x-on:toggle=\"$set(&#39;$collapse.faq.billing&#39;, $el.open)\""));
    assert!(html.contains("$collapse.faq._2024"));
    assert!(html.contains("<summary class=\"kxed-collapse-header\">"));
    assert!(html.contains("<span class=\"kxed-collapse-title\">Billing</span>"));
    assert!(html.contains("</details><div class=\"kxed-collapse-extra\">Edit</div>"));
    assert_eq!(
        html.matches(" open ").count() + html.matches(" open>").count(),
        1
    );
}

/// 档位写在每个标题行与额外操作区上，面板正文不带档位；md 不写属性。
#[test]
fn collapse_size_marks_headers_and_extra_areas_only() {
    let html = faq().size(crate::Size::Sm).render().into_string();
    assert_eq!(html.matches("data-kxed-size=\"sm\"").count(), 4, "{html}");
    assert!(html.contains("<summary class=\"kxed-collapse-header\" data-kxed-size=\"sm\">"));
    assert!(html.contains("<div class=\"kxed-collapse-extra\" data-kxed-size=\"sm\">Edit</div>"));
    assert!(html.contains("<div class=\"kxed-collapse-body\">"));
    let md = faq().size(crate::Size::Md).render().into_string();
    assert!(!md.contains("data-kxed-size"), "{md}");
}

#[test]
fn open_state_round_trips_through_the_field_store() {
    let collapse = faq();
    let mut store = json!({});
    assert!(open_panels(&collapse, &store).is_empty());

    toggle(&mut store, &collapse.state_path("security"), true);
    toggle(&mut store, &collapse.state_path("2024"), true);
    assert_eq!(
        open_panels(&collapse, &store),
        vec!["security".to_string(), "_2024".to_string()]
    );
    assert!(store["$collapse"].is_object());

    let defaulted = faq().open(vec!["billing".to_string()]);
    toggle(&mut store, &defaulted.state_path("billing"), false);
    assert_eq!(
        open_panels(&defaulted, &store),
        vec!["security".to_string(), "_2024".to_string()]
    );
    assert!(
        render(&defaulted, &store).contains("data-livecell-key=\"collapse:faq:security\" open ")
    );
}

#[test]
fn accordion_mode_keeps_at_most_one_panel_open_everywhere() {
    let accordion = faq().accordion();
    let store = json!({"$collapse": {"faq": {"billing": true, "security": true}}});

    assert_eq!(open_panels(&accordion, &store), vec!["billing".to_string()]);
    let html = render(&accordion, &store);
    assert_eq!(html.matches("name=\"kxed-collapse-faq\"").count(), 3);
    assert_eq!(
        html.matches(" open ").count() + html.matches(" open>").count(),
        1
    );
    assert!(html.contains("kxed-collapse-accordion"));
    crate::csp_subset::assert_csp_subset(&html);
    assert!(html.contains("x-on:toggle=\"$set(&#39;$collapse.faq.billing&#39;, $el.open)\""));

    let defaults = faq()
        .accordion()
        .open(vec!["security".to_string(), "billing".to_string()]);
    assert_eq!(
        open_panels(&defaults, &json!({})),
        vec!["billing".to_string()]
    );
}

#[test]
fn disabled_panels_ignore_the_store_and_cannot_be_toggled() {
    let collapse =
        Collapse::make("faq").panels([CollapsePanel::make("locked", "Locked").disabled()]);
    let store = json!({"$collapse": {"faq": {"locked": true}}});

    assert!(open_panels(&collapse, &store).is_empty());
    let html = render(&collapse, &store);
    assert!(html.contains("class=\"kxed-collapse-panel kxed-collapse-disabled\""));
    assert!(html.contains("aria-disabled=\"true\""));
    assert!(html.contains("tabindex=\"-1\""));
    assert!(html.contains("x-on:click=\"$event.preventDefault()\""));
    assert!(!html.contains("x-on:toggle"));
}

#[test]
fn ghost_borderless_and_live_modes_change_only_their_own_markup() {
    assert!(faq()
        .ghost()
        .render()
        .into_string()
        .contains("class=\"kxed-collapse kxed-collapse-ghost\""));
    assert!(faq()
        .borderless()
        .render()
        .into_string()
        .contains("class=\"kxed-collapse kxed-collapse-borderless\""));
    let live = faq().live().render().into_string();
    assert!(live.contains(
        "x-on:toggle=\"$kxed.request.update(&#39;field:$collapse.faq.billing&#39;, $el.open)\""
    ));
    assert!(!live.contains("$set("));
    crate::csp_subset::assert_csp_subset(&live);
}

#[test]
fn live_changes_parse_back_into_the_panel_that_moved() {
    let collapse = faq();
    let event = |target: &str, value: Value| ComponentEvent {
        target: target.to_string(),
        payload: json!({"value": value.clone()}),
        operation: ComponentOperation::Update { value },
    };

    assert_eq!(
        collapse.change(&event("field:$collapse.faq.security", json!(true))),
        Some(CollapseChange {
            group: "faq".to_string(),
            panel: "security".to_string(),
            open: true
        })
    );
    assert_eq!(
        collapse.change(&event("field:$collapse.faq.unknown", json!(true))),
        None
    );
    assert_eq!(
        collapse.change(&event("field:$collapse.other.security", json!(true))),
        None
    );
    assert_eq!(
        collapse.change(&event("field:$collapse.faq.security", json!("yes"))),
        None
    );
}
