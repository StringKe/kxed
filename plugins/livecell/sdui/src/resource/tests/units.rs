//! 重挂后的输入与已取回的数据都由基础组件持有，页面迁移不改变这些状态。

use crate::resource::{Dashboard, FormState};
use crate::schema::ClosureCtx;
use crate::widget::{Stat, StatWidget};
use crate::{ComponentEvent, ComponentOperation};
use serde_json::{json, Value};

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
fn form_state_submits_the_field_store_over_the_loaded_record() {
    let mut form = FormState::new();
    form.fill(json!({"title": "initial", "body": "kept"}));
    assert_eq!(form.state(), json!({"title": "initial", "body": "kept"}));
    assert_eq!(form.current(&Value::Null), form.state());
    assert!(!form.is_dirty());

    // 重挂回放与本批次写入都只在 runtime 的 field store 里，提交面据此取值。
    let store = json!({"title": "restored"});
    assert_eq!(
        form.current(&store),
        json!({"title": "restored", "body": "kept"})
    );
    assert!(form.apply(&update_event("field:title", json!("typed"))));
    assert!(form.is_dirty());
}

#[test]
fn form_state_ignores_framework_namespaces_and_calls() {
    let mut form = FormState::new();
    form.fill(json!({}));
    assert!(!form.apply(&update_event("field:$table.notes.page", json!(2))));
    assert!(!form.apply(&call_event("save")));
    assert!(!form.apply(&update_event("save", json!("x"))));
    assert!(!form.is_dirty());
    assert_eq!(
        form.current(&json!({"$table": {"notes": {"page": 2}}})),
        json!({})
    );
}

#[test]
fn scoped_form_submits_only_its_own_fields() {
    let store = json!({"title": "page", "$modal:rename": {"title": "restored"}, "$modal:other": {"title": "private"}, "$table": {"notes": {"page": 2}}});
    let page = FormState::new();
    assert_eq!(page.current(&store), json!({"title": "page"}));
    let mut modal = FormState::scoped("$modal:rename");
    assert_eq!(modal.current(&store), json!({"title": "restored"}));
    assert!(!modal.apply(&update_event("field:title", json!("page edit"))));
    assert!(!modal.apply(&update_event(
        "field:$modal:other.title",
        json!("other edit")
    )));
    assert!(!modal.apply(&update_event("field:$modal:renamed.title", json!("x"))));
    assert!(modal.apply(&update_event("field:$modal:rename.title", json!("changed"))));
}

#[test]
fn form_state_merges_nested_objects_without_dropping_siblings() {
    let mut form = FormState::new();
    form.fill(json!({"profile": {"name": "Ada", "team": "core"}}));
    assert_eq!(
        form.current(&json!({"profile": {"name": "Grace"}})),
        json!({"profile": {"name": "Grace", "team": "core"}})
    );
}

#[test]
fn referenced_items_in_the_store_resolve_against_the_loaded_record() {
    let mut form = FormState::new();
    form.fill(json!({"members": [{"id": "a", "email": "x"}, {"id": "b", "email": "y"}]}));
    let store = json!({"members": [{"$ref": 1, "email": "z"}, {"id": "1"}]});
    assert_eq!(
        form.current(&store),
        json!({"members": [{"id": "b", "email": "z"}, {"id": "1"}]})
    );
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
