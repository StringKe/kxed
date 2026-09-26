use super::support::{users, Render};
use crate::table::records::Record;
use crate::{ComponentEvent, ComponentOperation};
use serde_json::{json, Value};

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
