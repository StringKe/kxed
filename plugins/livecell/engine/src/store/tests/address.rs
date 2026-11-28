//! 按身份寻址的条目路径与整组选项写入：渲染侧生成的名字、应用时的解析、交给组件的名字与快照里不出现未渲染的取值。

use super::*;
use crate::store::rendered::{RenderedCollection, RenderedCollections};
use crate::store::ItemPaths;

fn view() -> Value {
    json!({
        "items": [{"id": "a"}, {"id": 7}, {"note": "x"}],
        "twins": [{"id": "t"}, {"id": "t"}],
        "tags": ["p", "q"],
    })
}

#[test]
fn rendered_item_paths_carry_the_identity_and_keep_positions_without_one() {
    let view = view();
    assert_eq!(item_path(&view, "items.0.note"), "items.@a.note");
    assert_eq!(item_path(&view, "items.1.note"), "items.@7.note");
    // 没有 id 的对象取应用前会补给它的 id：数字 id 最大值 7 之后的 8。
    assert_eq!(item_path(&view, "items.2.note"), "items.@8.note");
    assert_eq!(item_path(&view, "twins.1.note"), "twins.1.note");
    assert_eq!(item_path(&view, "tags.1"), "tags.1");
    assert_eq!(item_path(&view, "title"), "title");
    let ((), _) = rendered::collect(|| {
        rendered::declare("rows", vec![json!({"id": "r1"}), json!({"id": "r2"})]);
        assert_eq!(item_path(&view, "rows.1.note"), "rows.@r2.note");
    });
}

/// 200 行、每行 10 个字段与一个内层数组；身份覆盖字符串、数字、缺 id、重复与含 `.` 五种。
fn wide_view() -> Value {
    let rows: Vec<Value> = (0..200)
        .map(|row| {
            let parts = json!([{"id": format!("p{row}")}, {}, {"id": "same"}, {"id": "same"}]);
            match row % 5 {
                0 => json!({"parts": parts}),
                1 => json!({"id": format!("s{row}"), "parts": parts}),
                2 => json!({"id": row, "parts": parts}),
                3 => json!({"id": "twin", "parts": parts}),
                _ => json!({"id": format!("a.{row}"), "parts": parts}),
            }
        })
        .collect();
    json!({"rows": rows})
}

#[test]
fn an_item_index_names_every_field_exactly_like_item_path() {
    let view = wide_view();
    let outer = ItemPaths::new(&view, "rows", None);
    for row in 0..200 {
        for field in 0..10 {
            let path = format!("rows.{row}.f{field}");
            assert_eq!(outer.item_path(&path), item_path(&view, &path));
        }
        let parts = format!("rows.{row}.parts");
        let inner = ItemPaths::new(&view, &parts, Some(&outer));
        for part in 0..5 {
            let path = format!("{parts}.{part}.name");
            assert_eq!(inner.item_path(&path), item_path(&view, &path));
        }
    }
    assert_eq!(outer.item_path("rows.1.f0"), "rows.@s1.f0");
    assert_eq!(outer.item_path("rows.3.f0"), "rows.3.f0");
    assert_eq!(outer.item_path("title"), "title");
}

/// 索引在建立时扫一次数组，之后的换算只查表：声明值登记随渲染结束清掉以后，索引给出的身份段不变。
#[test]
fn an_item_index_reads_the_array_once_when_it_is_built() {
    let view = json!({});
    let (paths, _) = rendered::collect(|| {
        rendered::declare("rows", vec![json!({"id": "r1"}), json!({"id": "r2"})]);
        ItemPaths::new(&view, "rows", None)
    });
    assert_eq!(paths.item_path("rows.1.note"), "rows.@r2.note");
    assert_eq!(item_path(&view, "rows.1.note"), "rows.1.note");
}

#[test]
fn a_lock_segment_counts_the_missing_ids_before_the_item() {
    use crate::store::identity::{lock_segment, raw_id};
    let items = [
        json!({}),
        json!({"id": 5}),
        json!({}),
        json!({}),
        json!("x"),
    ];
    let raw: Vec<_> = items.iter().map(raw_id).collect();
    let segments: Vec<Option<String>> = (0..items.len()).map(|at| lock_segment(&raw, at)).collect();
    let expected = [Some("@6"), Some("@5"), Some("@7"), Some("@8"), None];
    assert_eq!(segments, expected.map(|segment| segment.map(String::from)));
}

#[test]
fn identity_paths_resolve_at_apply_time_and_components_see_positions() {
    let load = view;
    let collections: RenderedCollections = [("items".to_string(), RenderedCollection::View)].into();
    let base = CollectionBase::lazy(&load).with_collections(&collections);
    let mut store = json!({});
    let mut used = EMPTY_STORE_BYTES;
    let remove = call(
        FIELD_REMOVE,
        vec![json!("items"), json!(0), json!({"id": "a"})],
    );
    assert_eq!(
        apply_field_operation_with(&mut store, &remove, &base),
        FieldApply::Consumed
    );

    let mut typed = update("field:items.@7.note", json!("typed"));
    let applied = apply_field_operation_capped(&mut store, &mut used, 1 << 20, &mut typed, &base);
    assert_eq!(applied, Ok(FieldApply::Written));
    assert_eq!(typed.target, "field:items.0.note");
    let merged = merge_schema(load(), &store);
    assert_eq!(merged["items"][0], json!({"id": 7, "note": "typed"}));

    let before = store.clone();
    let mut gone = update("field:items.@a.note", json!("lost"));
    let applied = apply_field_operation_capped(&mut store, &mut used, 1 << 20, &mut gone, &base);
    assert_eq!(applied, Ok(FieldApply::Dropped));
    assert_eq!(store, before);
}

#[test]
fn a_predicted_identity_is_written_down_before_the_item_is_addressed() {
    let load = || json!({"items": [{"note": "first"}, {"note": "second"}]});
    let collections: RenderedCollections = [("items".to_string(), RenderedCollection::View)].into();
    let base = CollectionBase::lazy(&load).with_collections(&collections);
    let mut store = json!({});
    let typed = update("field:items.@2.note", json!("typed"));
    assert_eq!(
        apply_field_operation_with(&mut store, &typed, &base),
        FieldApply::Written
    );
    let remove = call(
        FIELD_REMOVE,
        vec![json!("items"), json!(0), json!({"id": "1"})],
    );
    assert_eq!(
        apply_field_operation_with(&mut store, &remove, &base),
        FieldApply::Consumed
    );
    assert_eq!(
        merge_schema(load(), &store)["items"],
        json!([{"id": "2", "note": "typed"}])
    );
}

#[test]
fn option_writes_keep_unoffered_values_without_copying_them_into_the_snapshot() {
    let load = || json!({"roles": ["admin", "secret-role"]});
    let options = RenderedCollection::Options(vec![json!("admin"), json!("editor")]);
    let collections: RenderedCollections = [("roles:options".to_string(), options)].into();
    let base = CollectionBase::lazy(&load).with_collections(&collections);
    let mut store = json!({});
    let checked = update("field:roles", json!(["editor"]));
    assert_eq!(
        apply_field_operation_with(&mut store, &checked, &base),
        FieldApply::Written
    );
    assert_eq!(
        merge_schema(load(), &store)["roles"],
        json!(["secret-role", "editor"])
    );
    let snapshot = crate::store::snapshot(&store).expect("the kept value is a reference");
    assert!(!snapshot.to_string().contains("secret-role"), "{snapshot}");

    let replayed = update("field:roles", snapshot["roles"].clone());
    let mut remounted = json!({});
    assert_eq!(
        apply_field_operation_with(&mut remounted, &replayed, &base),
        FieldApply::Written
    );
    assert_eq!(
        merge_schema(load(), &remounted)["roles"],
        json!(["secret-role", "editor"])
    );
}
