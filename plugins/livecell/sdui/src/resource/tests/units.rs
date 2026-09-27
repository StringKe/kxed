//! 重挂后的输入与已取回的数据都由基础组件持有，页面迁移不改变这些状态。

use crate::resource::{Dashboard, FormState};
use crate::schema::ClosureCtx;
use crate::widget::{Stat, StatWidget};
use crate::{ComponentEvent, ComponentOperation, RenderContext, RenderOperation, Viewer};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn update_event(target: &str, value: Value) -> ComponentEvent {
    ComponentEvent {
        target: target.to_string(),
        payload: json!({ "value": value.clone() }),
        operation: ComponentOperation::Update { value },
    }
}

fn call_event(target: &str) -> ComponentEvent {
    ComponentEvent {
        target: target.to_string(),
        payload: json!({}),
        operation: ComponentOperation::Call {
            params: Vec::new(),
            metadata: json!({}),
        },
    }
}

#[test]
fn form_state_prefers_edits_over_the_render_snapshot() {
    let mut form = FormState::new();
    form.fill(json!({"title": "initial"}));
    assert_eq!(form.state(), json!({"title": "initial"}));
    assert!(!form.is_dirty());

    // 重挂后浏览器把捕获的表单态回放进 field store，服务端只在渲染时看到它。
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let restored = json!({"title": "restored", "body": "kept"});
    let base = RenderContext::with_validation("page", 0, &errors);
    form.capture(&base.with_schema(&restored, &viewer, RenderOperation::Mount));
    assert_eq!(form.current(), restored);

    assert!(form.apply(&update_event("field:title", json!("typed"))));
    assert_eq!(form.current(), json!({"title": "typed", "body": "kept"}));
    assert!(form.is_dirty());
}

#[test]
fn form_state_ignores_framework_namespaces_and_calls() {
    let mut form = FormState::new();
    form.fill(json!({}));
    assert!(!form.apply(&update_event("field:$table.notes.page", json!(2))));
    assert!(!form.apply(&call_event("save")));
    assert!(!form.apply(&update_event("save", json!("x"))));
    assert_eq!(form.current(), json!({}));
}

#[test]
fn scoped_form_restores_only_its_own_fields_and_accepts_same_batch_edits() {
    let state = json!({"title": "page", "$modal:rename": {"title": "restored"}, "$modal:other": {"title": "private"}, "$table": {"notes": {"page": 2}}});
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let context = RenderContext::with_validation("page", 1, &errors);
    let context = context.with_schema(&state, &viewer, RenderOperation::Event);
    let page = FormState::new();
    page.capture(&context);
    assert_eq!(page.current(), json!({"title": "page"}));
    let mut modal = FormState::scoped("$modal:rename");
    modal.capture(&context);
    assert_eq!(modal.current(), json!({"title": "restored"}));
    assert!(!modal.apply(&update_event("field:title", json!("page edit"))));
    assert!(!modal.apply(&update_event(
        "field:$modal:other.title",
        json!("other edit")
    )));
    assert!(modal.apply(&update_event("field:$modal:rename.title", json!("changed"))));
    assert_eq!(modal.current(), json!({"title": "changed"}));
}

#[test]
fn form_state_merges_nested_objects_without_dropping_siblings() {
    let mut form = FormState::new();
    form.fill(json!({"profile": {"name": "Ada", "team": "core"}}));
    assert!(form.apply(&update_event("field:profile.name", json!("Grace"))));
    assert_eq!(
        form.current(),
        json!({"profile": {"name": "Grace", "team": "core"}})
    );
}

#[test]
fn indexed_edits_keep_the_other_items_of_the_rendered_array() {
    let mut form = FormState::new();
    form.fill(json!({"members": [{"id": "a", "email": "x"}, {"id": "b", "email": "y"}]}));
    assert!(form.apply(&update_event("field:members.0.email", json!("z"))));
    let edited = json!({"members": [{"id": "a", "email": "z"}, {"id": "b", "email": "y"}]});
    assert_eq!(form.current(), edited);
    assert_eq!(form.state(), edited);

    // runtime 消费的 `$field.add` 不经过组件，新条目只出现在下一次渲染的合并态里。
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let rendered =
        json!({"members": [{"id": "a", "email": "z"}, {"id": "b", "email": "y"}, {"id": "1"}]});
    let base = RenderContext::with_validation("page", 1, &errors);
    form.capture(&base.with_schema(&rendered, &viewer, RenderOperation::Event));
    assert!(form.apply(&update_event("field:members.2.email", json!("w"))));
    assert_eq!(
        form.current()["members"][2],
        json!({"id": "1", "email": "w"})
    );
    assert_eq!(form.current()["members"][0]["email"], json!("z"));
}

#[test]
fn dashboard_sorts_widgets_and_writes_column_variables() {
    let dashboard = Dashboard::new("Overview")
        .columns(2)
        .columns_md(3)
        .widget_sorted(2, StatWidget::make().stat(Stat::make("Later", "2")))
        .widget_sorted(1, StatWidget::make().stat(Stat::make("Earlier", "1")))
        .header_widget(StatWidget::make().stat(Stat::make("Header", "0")));
    let html = dashboard.render_widgets(&ClosureCtx::empty()).into_string();
    assert!(html.contains("--kxed-cols:2;--kxed-cols-md:3"));
    assert!(html.contains("kxed-resource-dashboard-header"));
    assert!(html.contains("kxed-resource-dashboard-body"));
    let earlier = html.find("Earlier").expect("earlier widget");
    let later = html.find("Later").expect("later widget");
    assert!(earlier < later);
}

#[test]
fn empty_dashboard_sections_render_nothing() {
    let dashboard = Dashboard::new("Overview");
    let html = dashboard.render_widgets(&ClosureCtx::empty()).into_string();
    assert!(!html.contains("kxed-resource-dashboard-body"));
}
