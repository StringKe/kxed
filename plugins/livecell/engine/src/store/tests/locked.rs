//! 按禁用或只读渲染的组合字段：页面上没有集合按钮，绕过页面直接发来的写入同样不落地。

use super::*;
use crate::store::rendered::{self, RenderedCollection, RenderedCollections};

fn view() -> Value {
    json!({
        "lines": [{"id": "a", "qty": 1}, {"id": "b", "qty": 2}],
        "linesNote": "free",
    })
}

fn locked() -> RenderedCollections {
    let ((), collections) = rendered::collect(|| {
        rendered::show("lines");
        rendered::lock("lines");
    });
    collections
}

#[test]
fn writes_into_a_locked_collection_are_dropped_and_the_store_is_untouched() {
    let load = view;
    let collections = locked();
    assert_eq!(
        collections.get("lines:locked"),
        Some(&RenderedCollection::Locked)
    );
    let base = CollectionBase::lazy(&load).with_collections(&collections);
    let mut store = json!({});
    for event in [
        call(FIELD_ADD, vec![json!("lines")]),
        call(
            FIELD_REMOVE,
            vec![json!("lines"), json!(0), json!({"id": "a"})],
        ),
        call(
            FIELD_REORDER,
            vec![json!("lines"), json!(0), json!(1), json!({"id": "a"})],
        ),
        call(
            FIELD_DUPLICATE,
            vec![json!("lines"), json!(0), json!({"id": "a"})],
        ),
        call(FIELD_SELECT, vec![json!("lines.0.qty"), json!(9)]),
        update("field:lines.1.qty", json!(9)),
        update("field:lines", json!([])),
    ] {
        assert_eq!(
            apply_field_operation_with(&mut store, &event, &base),
            FieldApply::Dropped,
            "{}",
            event.target
        );
    }
    assert_eq!(store, json!({}));
}

#[test]
fn a_lock_covers_only_its_own_path_and_lifts_when_the_next_render_drops_it() {
    let load = view;
    let collections = locked();
    let base = CollectionBase::lazy(&load).with_collections(&collections);
    let mut store = json!({});
    assert_eq!(
        apply_field_operation_with(&mut store, &update("field:linesNote", json!("x")), &base),
        FieldApply::Written,
        "同名前缀的兄弟字段不受锁定影响"
    );
    let open: RenderedCollections = [("lines".to_string(), RenderedCollection::View)].into();
    let base = CollectionBase::lazy(&load).with_collections(&open);
    assert_eq!(
        apply_field_operation_with(&mut store, &call(FIELD_ADD, vec![json!("lines")]), &base),
        FieldApply::Consumed
    );
    assert_eq!(
        merge_schema(load(), &store)["lines"]
            .as_array()
            .map(Vec::len),
        Some(3)
    );
}
