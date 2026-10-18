use super::*;
use crate::store::budget::charged_len;
use crate::store::merge::merged_array;
use crate::store::rendered::{RenderedCollection, RenderedCollections};

fn record() -> Value {
    json!({
        "profile": {"name": "Ada", "team": "core"},
        "members": [
            {"id": "a", "email": "x", "cost": 10, "phones": ["p1", "p2"]},
            {"id": "b", "email": "y", "cost": 20},
        ],
    })
}

/// 页面按视图渲染了 members 与每个成员的 phones。
fn rendered() -> RenderedCollections {
    [
        ("members".to_string(), RenderedCollection::View),
        ("members.0.phones".to_string(), RenderedCollection::View),
    ]
    .into()
}

fn key(id: &str) -> Value {
    json!({"$ref": {"key": id}})
}

#[test]
fn the_merged_view_keeps_sibling_fields_under_a_partially_written_object() {
    let store = json!({"profile": {"name": "Grace"}, "members": [{"id": "a"}]});
    assert_eq!(
        merge_schema(record(), &store),
        json!({
            "profile": {"name": "Grace", "team": "core"},
            "members": [{"id": "a"}],
        })
    );
    assert_eq!(merge_schema(record(), &Value::Null), record());
}

#[test]
fn references_bind_by_item_key_not_by_position() {
    let store = json!({"members": [
        {"$ref": {"key": "b"}, "email": "z"},
        {"$ref": {"key": "a"}, "phones": [{"$ref": {"key": "missing"}}]},
        {"id": "1"},
    ]});
    let view = merge_schema(record(), &store);
    // 嵌套数组的引用绑不上时只有这份数组让位给组件 state。
    assert_eq!(
        view["members"],
        json!([
            {"id": "b", "email": "z", "cost": 20},
            {"id": "a", "email": "x", "cost": 10, "phones": ["p1", "p2"]},
            {"id": "1"},
        ])
    );
    assert_eq!(
        merged_array(&record(), &store, "members.1.phones"),
        Some(vec![json!("p1"), json!("p2")])
    );
}

#[test]
fn an_overlay_whose_item_is_gone_or_referenced_twice_is_dropped_whole() {
    for store in [
        json!({"members": [key("a"), {"$ref": {"key": "c"}, "email": "z"}]}),
        json!({"members": [key("a"), key("a")]}),
        json!({"members": [key("a"), {"$ref": 1}]}),
    ] {
        assert_eq!(merge_schema(record(), &store), record(), "{store}");
    }
}

#[test]
fn indexed_writes_reference_rendered_items_without_copying_them() {
    let load = record;
    let collections = rendered();
    let base = CollectionBase::lazy(&load).with_collections(&collections);
    let mut store = json!({});
    assert_eq!(
        apply_field_operation_with(
            &mut store,
            &update("field:members.0.email", json!("z")),
            &base
        ),
        FieldApply::Written
    );
    let snapshot = crate::store::snapshot(&store).expect("references carry a size");
    assert_eq!(
        snapshot,
        json!({"members": [{"$ref": {"key": "a"}, "email": "z"}, key("b")]})
    );
    let view = merge_schema(record(), &store);
    assert_eq!(view["members"][0]["email"], json!("z"));
    assert_eq!(view["members"][0]["cost"], json!(10));
    assert_eq!(view["members"][1], record()["members"][1]);

    // 标量条目就是集合字段渲染出来的取值，按值拷入。
    assert_eq!(
        apply_field_operation_with(
            &mut store,
            &update("field:members.0.phones.1", json!("q")),
            &base
        ),
        FieldApply::Written
    );
    assert_eq!(store["members"][0]["phones"], json!(["p1", "q"]));
}

#[test]
fn arrays_the_page_did_not_render_are_neither_referenced_nor_truncated() {
    let load = || json!({"audit": [{"id": "hidden", "note": "n"}], "members": []});
    let collections = rendered();
    let base = CollectionBase::lazy(&load).with_collections(&collections);
    let mut store = json!({});
    for event in [
        update("field:audit.0.note", json!("x")),
        call(FIELD_REMOVE, vec![json!("audit"), json!(0)]),
        update("field:audit", json!([{"$ref": {"key": "hidden"}}])),
    ] {
        assert_eq!(
            apply_field_operation_with(&mut store, &event, &base),
            FieldApply::Dropped
        );
        assert_eq!(store, json!({}));
    }
}

#[test]
fn client_references_are_rebound_once_per_item_and_charged_their_resolved_size() {
    let big = "n".repeat(4096);
    let load = || json!({"members": [{"id": "a", "note": big.clone()}, {"id": "b"}]});
    let collections = rendered();
    let base = CollectionBase::lazy(&load).with_collections(&collections);

    let mut store = json!({});
    let mut used = EMPTY_STORE_BYTES;
    let mut forged = update("field:members", json!([key("a"), key("a"), key("a")]));
    assert_eq!(
        apply_field_operation_capped(&mut store, &mut used, 1 << 20, &mut forged, &base),
        Ok(FieldApply::Dropped)
    );
    assert_eq!((store.clone(), used), (json!({}), EMPTY_STORE_BYTES));

    let reference = update("field:members", json!([{"$ref": {"key": "a", "bytes": 1}}]));
    assert_eq!(
        apply_field_operation_capped(&mut store, &mut used, 1024, &mut reference.clone(), &base),
        Err(FieldLimit::Bytes(1024))
    );
    assert_eq!(store, json!({}));
    assert_eq!(
        apply_field_operation_capped(
            &mut store,
            &mut used,
            1 << 20,
            &mut reference.clone(),
            &base
        ),
        Ok(FieldApply::Written)
    );
    assert!(
        used > big.len(),
        "the reference is charged the item it expands to"
    );
    assert_eq!(used, charged_len(&store));
    assert_eq!(
        merge_schema(load(), &store)["members"],
        json!([load()["members"][0]])
    );

    for mut step in [
        call(
            FIELD_ADD,
            vec![json!("members"), json!({"$ref": {"key": "b"}})],
        ),
        update("field:members.1.$ref.bytes", json!(0)),
        call(FIELD_REMOVE, vec![json!("members"), json!(0)]),
    ] {
        let _ = apply_field_operation_capped(&mut store, &mut used, 1 << 20, &mut step, &base);
        assert_eq!(
            used,
            charged_len(&store),
            "{} drifted the account",
            step.target
        );
    }
    assert_eq!(store, json!({"members": [{"id": "1"}]}));
}

#[test]
fn collection_calls_start_from_the_referenced_array() {
    let load = record;
    let collections = rendered();
    let base = CollectionBase::lazy(&load).with_collections(&collections);
    let mut store = json!({});
    assert_eq!(
        apply_field_operation_with(&mut store, &call(FIELD_ADD, vec![json!("members")]), &base),
        FieldApply::Consumed
    );
    assert_eq!(
        crate::store::snapshot(&store).expect("references")["members"],
        json!([key("a"), key("b"), {"id": "1"}])
    );

    let mut store = json!({});
    apply_field_operation_with(
        &mut store,
        &call(FIELD_REMOVE, vec![json!("members"), json!(0)]),
        &base,
    );
    assert_eq!(
        merge_schema(record(), &store)["members"],
        json!([record()["members"][1]])
    );

    let mut collections = rendered();
    collections.insert(
        "labels".to_string(),
        RenderedCollection::Declared(vec![json!("a"), json!("b")]),
    );
    let base = CollectionBase::lazy(&load).with_collections(&collections);
    let mut store = json!({});
    apply_field_operation_with(
        &mut store,
        &call(FIELD_REMOVE, vec![json!("labels"), json!(0)]),
        &base,
    );
    assert_eq!(store["labels"], json!(["b"]));
}

#[test]
fn every_field_call_scoped_to_an_item_keeps_the_rendered_collection() {
    let load = || {
        json!({"items": [
            {"id": "a", "date": "2026-01-01", "note": "A"},
            {"id": "b", "date": "2026-02-02", "note": "B"},
            {"id": "c", "note": "C"},
        ]})
    };
    let collections: RenderedCollections = [("items".to_string(), RenderedCollection::View)].into();
    let base = CollectionBase::lazy(&load).with_collections(&collections);
    let item = |extra: Value| {
        let mut item = json!({"id": "b", "date": "2026-02-02", "note": "B"});
        item.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        item
    };
    let table = [
        (FIELD_ADD, vec![], item(json!({"date": [{"id": "1"}]}))),
        (FIELD_REMOVE, vec![json!(0)], item(json!({}))),
        (FIELD_REORDER, vec![json!(0), json!(1)], item(json!({}))),
        (
            FIELD_SELECT,
            vec![json!("2026-10")],
            item(json!({"date": "2026-10"})),
        ),
        (FIELD_NEXT, vec![], item(json!({"date": 1}))),
        (FIELD_PREV, vec![], item(json!({"date": 0}))),
        (FIELD_LOAD_MORE, vec![], item(json!({"date:page": 1}))),
    ];
    for (target, rest, expected) in table {
        let event = |name: &str| {
            let mut params = vec![json!(name)];
            params.extend(rest.clone());
            call(target, params)
        };
        let mut store = json!({});
        let applied = apply_field_operation_with(&mut store, &event("items.1.date"), &base);
        assert_eq!(applied, FieldApply::Consumed, "{target}");
        let view = merge_schema(load(), &store);
        assert_eq!(
            view["items"],
            json!([load()["items"][0], expected, load()["items"][2]]),
            "{target} rewrote the collection"
        );

        // 过期按钮指向已不存在的条目：不补出空条目。
        let mut store = json!({});
        apply_field_operation_with(&mut store, &event("items.5.date"), &base);
        assert_eq!(
            merge_schema(load(), &store),
            load(),
            "{target} padded a stale item"
        );
    }
}

/// 客户端能写入 `u64::MAX` 的 `id`，之后的新增没有可用的整数 id：整条丢弃，store 不变。
#[test]
fn an_add_after_the_largest_possible_id_is_dropped_instead_of_overflowing() {
    for max in [json!(u64::MAX), json!(u64::MAX.to_string())] {
        let written = json!({"rows": [{"id": max}]});
        let mut store = written.clone();
        for param in [None, Some(json!("kind")), Some(json!({"title": "t"}))] {
            let mut params = vec![json!("rows")];
            params.extend(param);
            let event = call(FIELD_ADD, params);
            assert_eq!(
                apply_field_operation(&mut store, &event),
                FieldApply::Dropped
            );
            assert_eq!(store, written);
        }
        let own = call(FIELD_ADD, vec![json!("rows"), json!({"id": "x"})]);
        assert_eq!(
            apply_field_operation(&mut store, &own),
            FieldApply::Consumed
        );
        assert_eq!(store["rows"][1], json!({"id": "x"}));
    }
}

#[test]
fn stale_collection_calls_do_not_pad_a_shorter_parent_array() {
    let mut store =
        json!({"members": [{"id": "1", "phones": ["p"]}, {"id": "2", "phones": ["q"]}]});
    apply_field_operation(
        &mut store,
        &call(FIELD_REMOVE, vec![json!("members"), json!(1)]),
    );
    let expected = json!({"members": [{"id": "1", "phones": ["p"]}]});
    for stale in [
        call(FIELD_REMOVE, vec![json!("members.1.phones"), json!(0)]),
        call(
            FIELD_REORDER,
            vec![json!("members.1.phones"), json!(0), json!(1)],
        ),
        call(FIELD_ADD, vec![json!("members.1.phones")]),
        call(FIELD_REMOVE, vec![json!("missing"), json!(0)]),
    ] {
        assert_eq!(
            apply_field_operation(&mut store, &stale),
            FieldApply::Consumed
        );
        assert_eq!(store, expected, "{:?} changed the store", stale.operation);
    }
    assert_eq!(
        apply_field_operation(&mut store, &call(FIELD_ADD, vec![json!("members.0.links")])),
        FieldApply::Consumed
    );
    assert_eq!(store["members"][0]["links"], json!([{"id": "1"}]));
}
