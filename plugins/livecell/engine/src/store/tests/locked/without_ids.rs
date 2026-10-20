//! 没有 `id` 的条目按现算的身份登记锁定：同一条消息里先按位置增删、挪动或改写别的条目，再按新位置写，
//! 仍落在原来锁定的条目上；集合参数不带身份时同样成立。

use super::*;

fn rows() -> Value {
    json!({"lines": [{"price": 1}, {"price": 2}, {"price": 3}]})
}

/// 第 2 行的单价按只读渲染：渲染侧算出的名字是 `lines.@2.price`。
fn second_price_locked() -> RenderedCollections {
    assert_eq!(item_path(&rows(), "lines.1.price"), "lines.@2.price");
    let ((), collections) = rendered::collect(|| {
        rendered::show("lines");
        rendered::locked("lines.@2.price");
        rendered::copyable("lines", "1", vec![String::new()]);
    });
    collections
}

#[test]
fn a_remove_without_identity_does_not_move_the_lock_off_its_item() {
    let load = rows;
    let collections = second_price_locked();
    let base = CollectionBase::lazy(&load).with_collections(&collections);
    let mut store = json!({});
    apply_all(
        &mut store,
        &base,
        &[
            (
                call(FIELD_REMOVE, vec![json!("lines"), json!(0)]),
                FieldApply::Consumed,
            ),
            (update("field:lines.0.price", json!(9)), FieldApply::Dropped),
            (update("field:lines.1.price", json!(8)), FieldApply::Written),
        ],
    );
    assert_eq!(
        merge_schema(load(), &store)["lines"],
        json!([{"id": "2", "price": 2}, {"id": "3", "price": 8}])
    );
}

#[test]
fn a_reorder_without_identity_does_not_move_the_lock_off_its_item() {
    let load = rows;
    let collections = second_price_locked();
    let base = CollectionBase::lazy(&load).with_collections(&collections);
    let mut store = json!({});
    apply_all(
        &mut store,
        &base,
        &[
            (
                call(FIELD_REORDER, vec![json!("lines"), json!(0), json!(1)]),
                FieldApply::Consumed,
            ),
            (update("field:lines.0.price", json!(9)), FieldApply::Dropped),
            (update("field:lines.1.price", json!(8)), FieldApply::Written),
        ],
    );
    let merged = merge_schema(load(), &store);
    assert_eq!(merged["lines"][0], json!({"id": "2", "price": 2}));
    assert_eq!(merged["lines"][1], json!({"id": "1", "price": 8}));
}

#[test]
fn appends_duplicates_and_id_rewrites_do_not_move_the_lock_off_its_item() {
    let load = rows;
    let collections = second_price_locked();
    let base = CollectionBase::lazy(&load).with_collections(&collections);
    let mut store = json!({});
    apply_all(
        &mut store,
        &base,
        &[
            (update("field:lines.1.id", json!("x")), FieldApply::Dropped),
            (
                update("field:lines.1", json!({"price": 9})),
                FieldApply::Dropped,
            ),
            (
                call(FIELD_APPEND, vec![json!("lines"), json!([{"id": 100}])]),
                FieldApply::Consumed,
            ),
            (
                call(FIELD_DUPLICATE, vec![json!("lines"), json!(0)]),
                FieldApply::Consumed,
            ),
            (update("field:lines.1.price", json!(9)), FieldApply::Dropped),
            (update("field:lines.0.id", json!(50)), FieldApply::Written),
            (update("field:lines.1.price", json!(9)), FieldApply::Dropped),
            (update("field:lines.0.id", json!("2")), FieldApply::Written),
            (update("field:lines.0.price", json!(9)), FieldApply::Dropped),
            (update("field:lines.1.price", json!(9)), FieldApply::Dropped),
            (update("field:lines.2.price", json!(7)), FieldApply::Written),
        ],
    );
    let merged = merge_schema(load(), &store);
    assert_eq!(merged["lines"][1], json!({"id": "2", "price": 2}));
    assert_eq!(merged["lines"][2]["price"], json!(7));
    assert_eq!(merged["lines"][4], json!({"id": "101", "price": 1}));
}

#[test]
fn a_path_over_the_segment_limit_is_rejected_before_the_lock_check() {
    let load = rows;
    let collections = second_price_locked();
    let base = CollectionBase::lazy(&load).with_collections(&collections);
    let name = format!("lines{}", ".0".repeat(crate::MAX_FIELD_PATH_SEGMENTS));
    let mut event = call(FIELD_SELECT, vec![json!(name), json!(1)]);
    let mut store = json!({});
    let mut used = EMPTY_STORE_BYTES;
    assert_eq!(
        apply_field_operation_capped(&mut store, &mut used, 1 << 20, &mut event, &base),
        Err(FieldLimit::Path)
    );
    assert_eq!((store, used), (json!({}), EMPTY_STORE_BYTES));
}
