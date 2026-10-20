//! 按禁用或只读渲染的字段：页面上没有可编辑控件，绕过页面直接发来的写入同样不落地；服务端写入不受约束。

mod without_ids;

use super::*;
use crate::store::rendered::{self, RenderedCollection, RenderedCollections};
use std::collections::BTreeSet;

fn view() -> Value {
    json!({
        "lines": [{"id": "a", "qty": 1, "parts": ["x"]}, {"id": "b", "qty": 2}],
        "linesNote": "free",
    })
}

fn locked(paths: &[&str]) -> RenderedCollections {
    let ((), collections) = rendered::collect(|| {
        rendered::show("lines");
        let ((), inner) = rendered::collect(|| {
            for path in paths {
                rendered::locked(path);
            }
        });
        assert_eq!(inner.len(), 1, "锁定路径整组登记在一个键下");
    });
    collections
}

#[test]
fn locked_paths_from_nested_renders_merge_under_one_key() {
    let ((), collections) = rendered::collect(|| {
        rendered::locked("code");
        let ((), _) = rendered::collect(|| rendered::locked("lines"));
    });
    assert_eq!(
        collections.get(":locked"),
        Some(&RenderedCollection::Locked(BTreeSet::from([
            "code".to_string(),
            "lines".to_string()
        ])))
    );
}

#[test]
fn writes_into_a_locked_collection_are_dropped_and_the_store_is_untouched() {
    let load = view;
    let collections = locked(&["lines"]);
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
fn whole_value_writes_to_an_ancestor_of_a_locked_path_are_dropped() {
    let load = view;
    let collections = locked(&["lines.@a.parts"]);
    let base = CollectionBase::lazy(&load).with_collections(&collections);
    let mut store = json!({});
    for event in [
        update("field:lines.0", json!({"id": "a", "qty": 1, "parts": []})),
        update("field:lines", json!([])),
        call(FIELD_SELECT, vec![json!("lines.0"), json!({"parts": []})]),
        update("field:lines.0.parts.0", json!("y")),
    ] {
        assert_eq!(
            apply_field_operation_with(&mut store, &event, &base),
            FieldApply::Dropped,
            "{}",
            event.target
        );
    }
    assert_eq!(store, json!({}));
    assert_eq!(
        apply_field_operation_with(&mut store, &update("field:lines.0.qty", json!(5)), &base),
        FieldApply::Written,
        "锁定路径的兄弟字段照常写入"
    );
    assert_eq!(
        apply_field_operation_with(&mut store, &call(FIELD_ADD, vec![json!("lines")]), &base),
        FieldApply::Consumed,
        "外层集合的新增只加条目，不覆盖锁定的子路径"
    );
    let merged = merge_schema(load(), &store);
    assert_eq!(merged["lines"][0]["qty"], json!(5));
    assert_eq!(merged["lines"][0]["parts"], json!(["x"]));
}

fn apply_all(
    store: &mut Value,
    base: &CollectionBase<'_>,
    events: &[(ComponentEvent, FieldApply)],
) {
    for (event, expected) in events {
        let path = match &event.operation {
            ComponentOperation::Update { .. } => event.target.clone(),
            ComponentOperation::Call { params, .. } => format!("{} {}", event.target, params[0]),
        };
        assert_eq!(
            apply_field_operation_with(store, event, base),
            *expected,
            "{path}"
        );
    }
}

#[test]
fn leading_zero_indices_are_dropped_for_browser_and_server_writes() {
    let load = view;
    let collections = locked(&["lines.@a.qty"]);
    let mut store = json!({});
    let browser = CollectionBase::lazy(&load).with_collections(&collections);
    let dropped = [
        update("field:lines.00.qty", json!(0)),
        update("field:lines.00", json!({"id": "a", "qty": 0})),
        update("field:lines.01.qty", json!(0)),
        call(FIELD_SELECT, vec![json!("lines.00.qty"), json!(0)]),
        call(FIELD_NEXT, vec![json!("lines.00.step")]),
        call(FIELD_ADD, vec![json!("lines.00.parts")]),
    ];
    apply_all(
        &mut store,
        &browser,
        &dropped.map(|event| (event, FieldApply::Dropped)),
    );
    let server = CollectionBase::lazy(&load)
        .with_collections(&collections)
        .trusted();
    apply_all(
        &mut store,
        &server,
        &[(update("field:lines.01.qty", json!(0)), FieldApply::Dropped)],
    );
    assert_eq!(store, json!({}));
    apply_all(
        &mut store,
        &browser,
        &[(update("field:lines.1.qty", json!(0)), FieldApply::Written)],
    );
}

#[test]
fn a_reorder_in_the_same_message_does_not_move_the_lock_off_its_item() {
    let load = view;
    let collections = locked(&["lines.@a.qty", "lines.@a.parts"]);
    let base = CollectionBase::lazy(&load).with_collections(&collections);
    let mut store = json!({});
    apply_all(
        &mut store,
        &base,
        &[
            (update("field:lines.0.qty", json!(9)), FieldApply::Dropped),
            (update("field:lines.1.qty", json!(5)), FieldApply::Written),
            (
                call(
                    FIELD_REORDER,
                    vec![json!("lines"), json!(0), json!(1), json!({"id": "a"})],
                ),
                FieldApply::Consumed,
            ),
            (update("field:lines.1.qty", json!(9)), FieldApply::Dropped),
            (update("field:lines.@a.qty", json!(9)), FieldApply::Dropped),
            (
                update("field:lines.1", json!({"id": "a", "qty": 9, "parts": []})),
                FieldApply::Dropped,
            ),
            (
                call(FIELD_SELECT, vec![json!("lines.1.parts"), json!([])]),
                FieldApply::Dropped,
            ),
            (update("field:lines.0.qty", json!(6)), FieldApply::Written),
        ],
    );
    let merged = merge_schema(load(), &store);
    assert_eq!(merged["lines"][0]["id"], json!("b"));
    assert_eq!(merged["lines"][0]["qty"], json!(6));
    assert_eq!(merged["lines"][1]["id"], json!("a"));
    assert_eq!(merged["lines"][1]["qty"], json!(1));
    assert_eq!(merged["lines"][1]["parts"], json!(["x"]));
}

#[test]
fn a_lock_registered_by_position_still_matches_the_position() {
    let load = view;
    let collections = locked(&["lines.1.qty"]);
    let base = CollectionBase::lazy(&load).with_collections(&collections);
    let mut store = json!({});
    apply_all(
        &mut store,
        &base,
        &[
            (update("field:lines.1.qty", json!(9)), FieldApply::Dropped),
            (update("field:lines.@b.qty", json!(9)), FieldApply::Dropped),
            (update("field:lines.0.qty", json!(9)), FieldApply::Written),
        ],
    );
}

#[test]
fn a_lock_covers_only_its_own_path_and_lifts_when_the_next_render_drops_it() {
    let load = view;
    let collections = locked(&["lines"]);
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

#[test]
fn server_writes_reach_locked_fields() {
    let load = view;
    let collections = locked(&["code", "lines"]);
    let base = CollectionBase::lazy(&load)
        .with_collections(&collections)
        .trusted();
    let mut store = json!({});
    for (path, value) in [
        ("field:code", json!("A-1")),
        ("field:lines.1.qty", json!(7)),
    ] {
        assert_eq!(
            apply_field_operation_with(&mut store, &update(path, value), &base),
            FieldApply::Written,
            "{path}"
        );
    }
    let merged = merge_schema(load(), &store);
    assert_eq!(merged["code"], json!("A-1"));
    assert_eq!(merged["lines"][1]["qty"], json!(7));
}
