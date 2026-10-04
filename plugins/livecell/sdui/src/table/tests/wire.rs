use super::support::{rows, update, users, Render};
use crate::table::records::{MemoryRecords, Record};
use crate::table::{Table, TextColumn};
use crate::{ComponentEvent, ComponentOperation, SchemaComponent};
use serde_json::{json, Value};
use std::sync::Arc;

fn call(target: &str, params: Vec<Value>) -> ComponentEvent {
    ComponentEvent {
        target: target.to_string(),
        payload: json!({"params": params.clone()}),
        operation: ComponentOperation::Call {
            params,
            metadata: Value::Null,
        },
    }
}

#[tokio::test]
async fn a_reorder_call_reports_the_moved_key_and_the_new_page_order() {
    let table = users(4).await;
    let target = table.reorder_action();
    assert_eq!(target, "$table.users.$reorder");
    assert_eq!(
        table.records().iter().map(Record::key).collect::<Vec<_>>(),
        vec!["1", "2", "3", "4"]
    );

    let moved = table
        .reorder(&call(&target, vec![json!(0), json!(2)]))
        .expect("a reorder inside the page is accepted");
    assert_eq!((moved.from(), moved.to()), (0, 2));
    assert_eq!(moved.key(), "1");
    assert_eq!(moved.keys(), ["2", "3", "1", "4"]);
}

#[tokio::test]
async fn reorder_targets_outside_the_page_are_refused() {
    let table = users(4).await;
    let target = table.reorder_action();
    for params in [
        vec![json!(0), json!(9)],
        vec![json!(9), json!(0)],
        vec![json!(1), json!(1)],
        vec![json!("x"), json!(0)],
        vec![json!(0)],
    ] {
        assert!(table.reorder(&call(&target, params)).is_none());
    }
    assert!(table
        .reorder(&call("$table.orders.$reorder", vec![json!(0), json!(1)]))
        .is_none());
}

/// 同一次渲染上先后点两个重排按钮：第一次重排落地后这一页的顺序变了，第二个按钮按它渲染时的
/// key 找回自己的行，而不是挪动现在占着那个下标的行；key 已不在这一页时整条拒绝。
#[tokio::test]
async fn a_second_reorder_on_one_render_moves_the_row_it_was_rendered_for() {
    let mut rendered = users(4).await;
    let context = Render::empty();
    let html = Table::make(&rendered)
        .reorderable()
        .column(TextColumn::make("name"))
        .render_schema(&context.ctx())
        .into_string();
    let second_down = "data-livecell-params=\"[1,2,&quot;2&quot;]\"";
    assert!(html.contains(second_down), "{html}");

    // 第一个按钮把 `1` 下移之后，数据源按新顺序 2,1,3,4 返回这一页。
    let mut moved = rows();
    moved.swap(0, 1);
    rendered.set_source(Arc::new(MemoryRecords::new(moved)));
    rendered.load().await;
    let target = rendered.reorder_action();
    let second = rendered
        .reorder(&call(&target, vec![json!(1), json!(2), json!("2")]))
        .expect("the rendered row is still on the page");
    assert_eq!((second.from(), second.to(), second.key()), (0, 1, "2"));
    assert_eq!(second.keys(), ["1", "2", "3", "4"]);
    assert!(rendered
        .reorder(&call(&target, vec![json!(1), json!(2), json!("99")]))
        .is_none());
}

/// 全选在应用时取这一页：同一次渲染上先翻页再点全选，选中的是翻到的那一页。
#[tokio::test]
async fn select_all_resolves_the_page_when_it_is_applied() {
    let mut table = users(4).await;
    let context = Render::empty();
    let html = Table::make(&table)
        .selectable()
        .column(TextColumn::make("name"))
        .render_schema(&context.ctx())
        .into_string();
    let attribute = |name: &str| {
        let marker = format!("{name}=\"");
        let start = html.find(&marker).expect("select all") + marker.len();
        let end = start + html[start..].find('"').expect("attribute end");
        html[start..end].replace("&quot;", "\"")
    };
    let path = attribute("data-livecell-update");
    let sent: Value = serde_json::from_str(&attribute("data-livecell-update-value")).unwrap();

    table
        .handle_event(&update(&table.field_target("page"), json!(2)))
        .await;
    table.apply_event(&update(&path, sent.clone()));
    let store = json!({"$table": {"users": {"selected": sent.clone()}}});
    let applied = Render::new(store.clone());
    assert_eq!(table.selected(&applied.ctx()), vec!["5", "6", "7"]);
    assert_eq!(table.selection(&store), vec!["5", "6", "7"]);

    table.apply_event(&update(&path, json!(["6"])));
    let unchecked = json!({"$table": {"users": {"selected": ["6"]}}});
    assert_eq!(table.selection(&unchecked), vec!["6"]);
}

/// 选中集合由浏览器写进 store，批量动作的求值根只能拿到当前页记录的 key：
/// 别页的 key、重复 key 与超量数组都不能穿过去。
#[tokio::test]
async fn the_selection_is_confined_to_the_keys_on_the_current_page() {
    let table = users(4).await;
    let mut forged = vec![json!("2"), json!("7"), json!("2"), json!(4), json!("999")];
    forged.extend((0..100_000).map(|index| json!(format!("x{index}"))));
    let render = Render::new(json!({"$table": {"users": {"selected": forged}}}));
    assert_eq!(table.selected(&render.ctx()), vec!["2", "4"]);
}

#[tokio::test]
async fn a_stale_selection_reads_back_as_empty_until_the_user_selects_again() {
    let mut table = users(4).await;
    let render = Render::new(json!({"$table": {"users": {"selected": ["1", "2"]}}}));
    assert_eq!(table.selected(&render.ctx()), vec!["1", "2"]);

    table.clear_selection();
    assert!(table.selection_is_stale());
    assert!(table.selected(&render.ctx()).is_empty());
}
