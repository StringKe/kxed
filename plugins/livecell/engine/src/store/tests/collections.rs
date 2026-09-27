use super::*;
use crate::store::merge::merged_array;

fn record() -> Value {
    json!({
        "profile": {"name": "Ada", "team": "core"},
        "members": [
            {"id": "a", "email": "x", "cost": 10, "phones": ["p1", "p2"]},
            {"id": "b", "email": "y", "cost": 20},
        ],
    })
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
fn referenced_items_resolve_against_the_component_state_at_the_same_level() {
    let store = json!({"members": [
        {"$ref": 1, "email": "z"},
        {"$ref": 0, "phones": [{"$ref": 1}, "p3"]},
        {"id": "1"},
    ]});
    let view = merge_schema(record(), &store);
    assert_eq!(
        view["members"],
        json!([
            {"id": "b", "email": "z", "cost": 20},
            {"id": "a", "email": "x", "cost": 10, "phones": ["p2", "p3"]},
            {"id": "1"},
        ])
    );
    assert_eq!(
        merged_array(&record(), &store, "members.1.phones"),
        Some(vec![json!("p2"), json!("p3")])
    );
    assert_eq!(
        merged_array(&record(), &json!({}), "members.0.phones"),
        Some(vec![json!("p1"), json!("p2")])
    );
    assert!(merged_array(&record(), &json!({"members": [{"id": "a"}]}), "members.1").is_none());
}

#[test]
fn indexed_writes_reference_component_items_instead_of_copying_them() {
    let load = record;
    let base = CollectionBase::lazy(&load);
    let mut store = json!({});
    assert_eq!(
        apply_field_operation_with(
            &mut store,
            &update("field:members.0.email", json!("z")),
            &base
        ),
        FieldApply::Written
    );
    // store 与它的快照只带下标：页面没有渲染的 cost 不能经快照下发。
    assert_eq!(
        store,
        json!({"members": [{"$ref": 0, "email": "z"}, {"$ref": 1}]})
    );
    let view = merge_schema(record(), &store);
    assert_eq!(view["members"][0]["email"], json!("z"));
    assert_eq!(view["members"][0]["cost"], json!(10));
    assert_eq!(view["members"][1], record()["members"][1]);

    assert_eq!(
        apply_field_operation_with(
            &mut store,
            &update("field:members.0.phones.1", json!("q")),
            &base
        ),
        FieldApply::Written
    );
    assert_eq!(store["members"][0]["phones"], json!([{"$ref": 0}, "q"]));
    assert_eq!(
        merge_schema(record(), &store)["members"][0]["phones"],
        json!(["p1", "q"])
    );
}

#[test]
fn collection_calls_start_from_the_referenced_array() {
    let load = record;
    let base = CollectionBase::lazy(&load);
    let mut store = json!({});
    assert_eq!(
        apply_field_operation_with(&mut store, &call(FIELD_ADD, vec![json!("members")]), &base),
        FieldApply::Consumed
    );
    assert_eq!(
        store["members"],
        json!([{"$ref": 0}, {"$ref": 1}, {"id": "1"}])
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

    let declared: declared::DeclaredCollections =
        [("labels".to_string(), vec![json!("a"), json!("b")])].into();
    let base = CollectionBase::lazy(&load).with_declared(&declared);
    let mut store = json!({});
    apply_field_operation_with(
        &mut store,
        &call(FIELD_REMOVE, vec![json!("labels"), json!(0)]),
        &base,
    );
    assert_eq!(store["labels"], json!(["b"]));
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
