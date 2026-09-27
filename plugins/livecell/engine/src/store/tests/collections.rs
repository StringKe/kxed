use super::*;

fn record() -> Value {
    json!({
        "profile": {"name": "Ada", "team": "core"},
        "members": [{"id": "a", "email": "x"}, {"id": "b", "email": "y"}],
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
fn merged_arrays_follow_the_same_overlay_rule_as_the_merged_view() {
    let base = record();
    let store = json!({"profile": {"name": "Grace"}});
    assert_eq!(
        merged_array(&base, &store, "members").map(Vec::len),
        Some(2)
    );
    let shadowed = json!({"members": [{"id": "a"}]});
    assert!(merged_array(&base, &shadowed, "members.1.phones").is_none());
    assert_eq!(
        merged_array(&base, &shadowed, "members").map(Vec::len),
        Some(1)
    );
}

#[test]
fn indexed_writes_and_collection_calls_start_from_the_materialized_array() {
    let base = record();
    let source = |store: &Value, path: &str| merged_array(&base, store, path).cloned();
    let mut store = json!({});
    assert_eq!(
        apply_field_operation_with(
            &mut store,
            &update("field:members.0.email", json!("z")),
            &source
        ),
        FieldApply::Written
    );
    assert_eq!(
        store["members"],
        json!([{"id": "a", "email": "z"}, {"id": "b", "email": "y"}])
    );

    let mut store = json!({});
    assert_eq!(
        apply_field_operation_with(
            &mut store,
            &call(FIELD_ADD, vec![json!("members")]),
            &source
        ),
        FieldApply::Consumed
    );
    assert_eq!(store["members"].as_array().map(Vec::len), Some(3));
    assert_eq!(store["members"][2], json!({"id": "1"}));

    let mut store = json!({});
    apply_field_operation_with(
        &mut store,
        &call(FIELD_REMOVE, vec![json!("members"), json!(0)]),
        &source,
    );
    assert_eq!(store["members"], json!([{"id": "b", "email": "y"}]));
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
