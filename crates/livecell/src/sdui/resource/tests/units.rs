//! 重挂后的输入与已取回的数据都由基础组件持有，页面迁移不改变这些状态。

use crate::sdui::resource::{Dashboard, FormState};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::store::rendered::{RenderedCollection, RenderedCollections};
use crate::sdui::store::FieldView;
use crate::sdui::widgets::{Stat, StatWidget};
use crate::sdui::{render_to_string, ComponentEvent, ComponentOperation, EmptyState, ViewState};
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
    assert_eq!(
        form.current(FieldView::from_store(&Value::Null)),
        form.state()
    );
    assert!(!form.is_dirty());

    // 重挂回放与本批次写入都只在 runtime 的 field store 里，提交面据此取值。
    let store = json!({"title": "restored"});
    assert_eq!(
        form.current(FieldView::from_store(&store)),
        json!({"title": "restored", "body": "kept"})
    );
    let typed = json!({"title": "typed"});
    assert!(form.apply(
        &update_event("field:title", json!("typed")),
        FieldView::from_store(&typed)
    ));
    assert!(form.is_dirty());
}

/// 未保存按值判定：改回装载时的取值即撤销，清空原本没有值的字段不算改动。
#[test]
fn form_state_is_dirty_only_while_a_touched_value_differs_from_the_loaded_one() {
    let mut form = FormState::new();
    form.fill(json!({"title": "initial", "tags": ["a"], "lines": [{"sku": "A"}]}));
    let mut apply = |target: &str, store: Value| {
        let value = crate::store::get_path(&store, target)
            .cloned()
            .unwrap_or(Value::Null);
        assert!(form.apply(
            &update_event(&format!("field:{target}"), value),
            FieldView::from_store(&store)
        ));
        form.is_dirty()
    };
    assert!(apply("title", json!({"title": "typed"})));
    assert!(!apply("title", json!({"title": "initial"})));
    assert!(apply("tags", json!({"tags": ["a", "b"]})));
    assert!(!apply("tags", json!({"tags": ["a"]})));
    assert!(apply(
        "lines",
        json!({"lines": [{"sku": "A"}, {"sku": "B"}]})
    ));
    assert!(!apply("lines", json!({"lines": [{"sku": "A"}]})));
    // 集合操作补给条目的 id 不算改动。
    assert!(!apply("lines", json!({"lines": [{"id": "1", "sku": "A"}]})));
    assert!(apply("note", json!({"note": "x"})));
    assert!(!apply("note", json!({"note": ""})));
    // 控件状态键不是取值：只多出 `<name>:search` 的条目与装载时相同。
    assert!(!apply(
        "lines",
        json!({"lines": [{"sku": "A", "country:search": "fr"}]})
    ));
}

#[test]
fn form_state_ignores_framework_namespaces_and_calls() {
    let mut form = FormState::new();
    form.fill(json!({}));
    let store = json!({"$table": {"notes": {"page": 2}}});
    let fields = FieldView::from_store(&store);
    assert!(!form.apply(&update_event("field:$table.notes.page", json!(2)), fields));
    assert!(!form.apply(&call_event("save"), fields));
    assert!(!form.apply(&update_event("save", json!("x")), fields));
    assert!(!form.is_dirty());
    assert_eq!(
        form.current(FieldView::from_store(
            &json!({"$table": {"notes": {"page": 2}}})
        )),
        json!({})
    );
}

#[test]
fn scoped_form_submits_only_its_own_fields() {
    let store = json!({"title": "page", "$modal:rename": {"title": "restored"}, "$modal:other": {"title": "private"}, "$table": {"notes": {"page": 2}}});
    let page = FormState::new();
    let fields = FieldView::from_store(&store);
    assert_eq!(page.current(fields), json!({"title": "page"}));
    let mut modal = FormState::scoped("$modal:rename");
    assert_eq!(modal.current(fields), json!({"title": "restored"}));
    assert!(!modal.apply(&update_event("field:title", json!("page edit")), fields));
    assert!(!modal.apply(
        &update_event("field:$modal:other.title", json!("other edit")),
        fields
    ));
    assert!(!modal.apply(
        &update_event("field:$modal:renamed.title", json!("x")),
        fields
    ));
    assert!(modal.apply(
        &update_event("field:$modal:rename.title", json!("restored")),
        fields
    ));
    assert!(modal.is_dirty());
}

#[test]
fn form_state_merges_nested_objects_without_dropping_siblings() {
    let mut form = FormState::new();
    form.fill(json!({"profile": {"name": "Ada", "team": "core"}}));
    assert_eq!(
        form.current(FieldView::from_store(
            &json!({"profile": {"name": "Grace"}})
        )),
        json!({"profile": {"name": "Grace", "team": "core"}})
    );
}

#[test]
fn referenced_items_in_the_store_resolve_against_the_loaded_record() {
    let mut form = FormState::new();
    form.fill(json!({"members": [{"id": "a", "email": "x"}, {"id": "b", "email": "y"}]}));
    let store = json!({"members": [{"$ref": {"key": "b"}, "email": "z"}, {"id": "1"}]});
    assert_eq!(
        form.current(FieldView::from_store(&store)),
        json!({"members": [{"id": "b", "email": "z"}, {"id": "1"}]})
    );
}

/// 页面按声明值展示、用户没有动过的集合同样是提交面的一部分。
#[test]
fn untouched_declared_collections_are_submitted_as_shown() {
    let mut form = FormState::new();
    form.fill(json!({"title": "t", "settings": {}}));
    let collections: RenderedCollections = [
        (
            "tags".to_string(),
            RenderedCollection::Declared(vec![json!("a"), json!("b")]),
        ),
        (
            "settings.headers".to_string(),
            RenderedCollection::Declared(vec![json!({"key": "k", "value": "v"})]),
        ),
        (
            "$modal:edit.labels".to_string(),
            RenderedCollection::Declared(vec![json!("m")]),
        ),
        ("members".to_string(), RenderedCollection::View),
    ]
    .into();
    let store = json!({"tags": ["typed"]});
    assert_eq!(
        form.current(FieldView::new(&store, &collections)),
        json!({"title": "t", "tags": ["typed"], "settings": {"headers": [{"key": "k", "value": "v"}]}})
    );
    let mut modal = FormState::scoped("$modal:edit");
    modal.fill(json!({"name": "n"}));
    assert_eq!(
        modal.current(FieldView::new(&store, &collections)),
        json!({"name": "n", "labels": ["m"]})
    );
}

#[test]
fn dashboard_sorts_widgets_and_writes_column_variables() {
    let dashboard = Dashboard::make("Overview")
        .columns(2)
        .columns_md(3)
        .widget_sorted(2, StatWidget::make().stat(Stat::make("Later", "2")))
        .widget_sorted(1, StatWidget::make().stat(Stat::make("Earlier", "1")))
        .header_widget(StatWidget::make().stat(Stat::make("Header", "0")));
    let html = render_to_string(|sink| dashboard.render_widgets(&ClosureCtx::empty(), sink));
    assert!(html.contains("--kxed-cols:2;--kxed-cols-md:3"));
    assert!(html.contains("kxed-resource-dashboard-header"));
    assert!(html.contains("kxed-resource-dashboard-body"));
    let earlier = html.find("Earlier").expect("earlier widget");
    let later = html.find("Later").expect("later widget");
    assert!(earlier < later);
}

#[test]
fn dashboard_status_replaces_the_widgets_with_loading_empty_or_error() {
    let dashboard =
        || Dashboard::make("Overview").widget(StatWidget::make().stat(Stat::make("Orders", "0")));
    let render = |dashboard: &Dashboard| {
        render_to_string(|sink| dashboard.render_widgets(&ClosureCtx::empty(), sink))
    };
    let ready = render(&dashboard());
    assert!(ready.contains("Orders"));

    let loading = render(&dashboard().state(ViewState::Loading));
    assert!(loading.contains("kxed-skeleton"), "{loading}");
    assert!(!loading.contains("kxed-stat"));

    let empty = dashboard()
        .state(ViewState::Empty)
        .status_view(|view| view.empty(EmptyState::make().title("No orders yet")));
    let empty = render(&empty);
    assert!(
        empty.contains("kxed-empty") && empty.contains("No orders yet"),
        "{empty}"
    );
    assert!(!empty.contains("kxed-stat"));

    let mut failed = dashboard().status_view(|view| view.retry("reloadOverview"));
    failed.set_state(ViewState::Error("Order totals are unavailable".to_string()));
    assert_eq!(
        failed.view_state(),
        &ViewState::Error("Order totals are unavailable".to_string())
    );
    let failed = render(&failed);
    assert!(failed.contains("kxed-result") && failed.contains("Order totals are unavailable"));
    assert!(
        failed.contains(r#"data-livecell-click="reloadOverview""#),
        "{failed}"
    );
    assert!(!failed.contains("kxed-stat"));

    let denied = render(&dashboard().state(ViewState::Forbidden));
    assert!(denied.contains("kxed-result") && !denied.contains("kxed-stat"));

    let custom = dashboard()
        .state(ViewState::Forbidden)
        .status_view(|view| view.forbidden(EmptyState::make().title("Ask an admin for access")));
    let custom = render(&custom);
    assert!(custom.contains("Ask an admin for access") && !custom.contains("kxed-result"));
}

#[test]
fn the_form_shell_scopes_validation_and_the_submit_button_asks_for_it() {
    let ctx = crate::sdui::RenderCtx::new("page", 1);
    let html = crate::RenderSsrExt::render_to_string(&crate::sdui::render_form(
        ctx,
        crate::sdui::Schema::new().component(crate::sdui::TextInput::make("title")),
        crate::sdui::Button::make("Save").action("save"),
        None,
    ));
    let shell = html.split('>').next().expect("shell tag");
    assert!(shell.contains("data-livecell-validate-scope"), "{html}");
    let button = html
        .split("<button")
        .nth(1)
        .and_then(|rest| rest.split('>').next())
        .expect("submit button");
    assert!(button.contains("data-livecell-validate"), "{button}");
    assert!(button.contains(r#"data-livecell-click="save""#), "{button}");
}

#[test]
fn empty_dashboard_sections_render_nothing() {
    let dashboard = Dashboard::make("Overview");
    let html = render_to_string(|sink| dashboard.render_widgets(&ClosureCtx::empty(), sink));
    assert!(!html.contains("kxed-resource-dashboard-body"));
}
