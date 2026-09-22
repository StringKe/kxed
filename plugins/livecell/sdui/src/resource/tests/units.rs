//! 地址表、表单状态与仪表盘骨架的单元行为。

use super::support::Notes;
use crate::resource::{
    CreatePage, Dashboard, EditPage, FormState, ListPage, ResourceRoutes, ViewPage,
};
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
fn routes_derive_the_four_addresses() {
    let routes = ResourceRoutes::new("admin/notes/");
    assert_eq!(routes.index(), "/admin/notes");
    assert_eq!(routes.create(), "/admin/notes/create");
    assert_eq!(routes.view("7"), "/admin/notes/7");
    assert_eq!(routes.edit("7"), "/admin/notes/7/edit");
    assert_eq!(routes.view_pattern(), "/admin/notes/{id}");
    assert_eq!(routes.edit_pattern(), "/admin/notes/{id}/edit");
    assert_eq!(routes.key(), "admin-notes");
    assert_eq!(routes.patterns().len(), 4);
}

#[test]
fn record_ids_are_escaped_into_one_path_segment() {
    let routes = ResourceRoutes::new("/notes");
    assert_eq!(routes.view("a/b"), "/notes/a%2Fb");
    assert_eq!(routes.edit("a b"), "/notes/a%20b/edit");
}

#[test]
fn custom_id_parameter_shows_up_in_the_patterns() {
    let routes = ResourceRoutes::new("/notes").with_id_param("note");
    assert_eq!(routes.id_param(), "note");
    assert_eq!(routes.view_pattern(), "/notes/{note}");
    assert_eq!(routes.edit_pattern(), "/notes/{note}/edit");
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

/// 宿主把 `document_title()` 交给 `Layout::document` 写 `<title>`，因此四页与仪表盘
/// 都必须在没有 mount 的情况下就答得出自己的标题。
#[test]
fn every_page_answers_its_document_title_before_mounting() {
    let notes = Notes::seed();
    assert_eq!(ListPage::new(notes.clone()).document_title(), Some("Notes"));
    assert_eq!(
        CreatePage::new(notes.clone()).document_title(),
        Some("New Note")
    );
    assert_eq!(
        EditPage::new(notes.clone()).document_title(),
        Some("Edit Note")
    );
    assert_eq!(ViewPage::new(notes).document_title(), Some("Note"));
    assert_eq!(
        Dashboard::new("Overview").document_title(),
        Some("Overview")
    );
}

/// 页头标题可以被覆盖，文档标题不跟着变：`<title>` 与 `<h1>` 是两件事。
#[test]
fn overriding_the_heading_leaves_the_document_title_alone() {
    let page = ListPage::new(Notes::seed()).heading("All notes");
    assert_eq!(page.document_title(), Some("Notes"));
}
