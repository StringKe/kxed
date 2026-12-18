use super::*;
use crate::store::rendered::{RenderedCollection, RenderedCollections};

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
        // 步进只移动游标；remove 与 reorder 落在标量上什么也没改，都没有新值交给组件。
        let handed = if matches!(
            target,
            FIELD_NEXT | FIELD_PREV | FIELD_REMOVE | FIELD_REORDER
        ) {
            FieldApply::Consumed
        } else {
            FieldApply::Written
        };
        assert_eq!(applied, handed, "{target}");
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
        assert_eq!(apply_field_operation(&mut store, &own), FieldApply::Written);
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
        FieldApply::Written
    );
    assert_eq!(store["members"][0]["links"], json!([{"id": "1"}]));
}

#[test]
fn add_assigns_ids_above_every_rendered_id_even_after_reference_reordering() {
    let collections: RenderedCollections = [("rows".to_string(), RenderedCollection::View)].into();
    for value in [
        json!(7),
        json!("15"),
        json!("not-a-number"),
        json!(u64::MAX - 1),
    ] {
        let load = || json!({"rows": [{"id": value, "payload": [1, 2]}, {"id":"2"}]});
        let base = CollectionBase::lazy(&load).with_collections(&collections);
        let key = value
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| value.to_string());
        let max = key.parse::<u64>().unwrap_or(2);
        for count in 0..=3 {
            for reverse in [false, true] {
                let mut rows = vec![json!({"$ref":{"key": value}}), json!({"$ref":{"key":"2"}})];
                rows.extend((0..count).map(|i| json!({"name":i})));
                if reverse {
                    rows.reverse();
                }
                let mut store = json!({"rows": rows});
                let before = merge_schema(load(), &store);
                assert_eq!(
                    before["rows"].as_array().unwrap().len(),
                    count + 2,
                    "{store}"
                );
                let event = call(FIELD_ADD, vec![json!("rows")]);
                let applied = apply_field_operation_with(&mut store, &event, &base);
                if let Some(next) = max.checked_add(count as u64 + 1) {
                    assert_eq!(applied, FieldApply::Written);
                    let view = merge_schema(load(), &store);
                    let actual = view["rows"].as_array().unwrap();
                    assert_eq!(actual.len(), count + 3);
                    assert_eq!(actual[count + 2], json!({"id": next.to_string()}));
                    let mut id = max;
                    for (row, previous) in actual.iter().zip(before["rows"].as_array().unwrap()) {
                        if previous.get("id").is_none() {
                            id += 1;
                            assert_eq!(row["id"], id.to_string());
                        } else {
                            assert_eq!(row, previous);
                        }
                    }
                } else {
                    assert_eq!(applied, FieldApply::Dropped);
                    assert_eq!(store["rows"].as_array().unwrap().len(), count + 2);
                }
            }
        }
    }
}

#[test]
fn id_lookup_matches_the_rendered_view_for_duplicate_missing_and_overlaid_keys() {
    let load = || json!({"rows":[{"id":"8","name":"left"},{"id":"9","name":"right"}]});
    let base = CollectionBase::lazy(&load);
    let samples = [
        json!({"$ref":{"key":"8"}}),
        json!({"$ref":{"key":"9"},"id":8}),
        json!({"id":"8"}),
        json!({"id":8}),
        json!({}),
        json!({"id":null}),
        json!({"$ref":{"key":"gone"}}),
        json!("8"),
        json!({"id":{"x":1}}),
    ];
    for first in &samples {
        for second in &samples {
            let store = json!({"rows":[first,second]});
            let view = merge_schema(load(), &store);
            let rows = view["rows"].as_array().unwrap();
            for id in [
                json!("8"),
                json!(8),
                json!("9"),
                json!(null),
                json!({"x":1}),
            ] {
                let same = |row: &Value| row.get("id") == Some(&id);
                for hint in 0..=3 {
                    let expected = rows
                        .get(hint)
                        .filter(|row| same(row))
                        .map(|_| hint)
                        .or_else(|| rows.iter().position(same));
                    let actual =
                        collection::locate(&store, "rows", hint, &json!({"id": id}), &base);
                    assert_eq!(actual, expected, "{store} {id} {hint}");
                }
            }
        }
    }
}
