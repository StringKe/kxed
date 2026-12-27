mod address;
mod collection_calls;
mod collections;
mod contract;
mod locked;
mod vectors;

use super::*;
use crate::ComponentEvent;

fn update(path: &str, value: Value) -> ComponentEvent {
    ComponentEvent {
        target: path.to_string(),
        payload: json!({"value": value}),
        operation: ComponentOperation::Update { value },
    }
}

fn call(method: &str, params: Vec<Value>) -> ComponentEvent {
    ComponentEvent {
        target: method.to_string(),
        payload: json!({"params": params}),
        operation: ComponentOperation::Call {
            params,
            metadata: json!({}),
        },
    }
}

#[test]
fn collection_calls_own_array_state_without_page_handlers() {
    let mut store = json!({});
    assert_eq!(
        apply_field_operation(&mut store, &call(FIELD_ADD, vec![json!("members")])),
        FieldApply::Written
    );
    assert_eq!(
        apply_field_operation(&mut store, &call(FIELD_ADD, vec![json!("members")])),
        FieldApply::Written
    );
    assert_eq!(store["members"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        apply_field_operation(
            &mut store,
            &call(FIELD_REMOVE, vec![json!("members"), json!(0)])
        ),
        FieldApply::Written
    );
    assert_eq!(store["members"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        apply_field_operation(&mut store, &update("field:members.0.email", json!("a@b.c"))),
        FieldApply::Written
    );
    assert_eq!(store["members"][0]["email"], json!("a@b.c"));
    assert_eq!(store["members"][0]["id"], json!("2"));
    assert_eq!(
        apply_field_operation(&mut store, &call(FIELD_ADD, vec![json!("members")])),
        FieldApply::Written
    );
    assert_eq!(store["members"][1]["id"], json!("3"));
    assert_eq!(
        apply_field_operation(
            &mut store,
            &call(FIELD_REORDER, vec![json!("members"), json!(1), json!(-1)])
        ),
        FieldApply::Written
    );
    assert_eq!(store["members"][0]["id"], json!("3"));
    assert_eq!(store["members"][1]["email"], json!("a@b.c"));
}

#[test]
fn collection_calls_resolve_dotted_names_as_store_paths() {
    let mut store = json!({"members": [{"id": "1", "tags": ["rust", "alpine"]}]});
    for step in [
        call(FIELD_ADD, vec![json!("members.0.phones")]),
        call(FIELD_ADD, vec![json!("members.0.phones")]),
        call(
            FIELD_REORDER,
            vec![json!("members.0.phones"), json!(1), json!(-1)],
        ),
        call(FIELD_REMOVE, vec![json!("members.0.tags"), json!(0)]),
        call(FIELD_ADD, vec![json!("profile.links"), Value::Null]),
    ] {
        assert_eq!(
            apply_field_operation(&mut store, &step),
            FieldApply::Written
        );
    }
    assert_eq!(
        store,
        json!({
            "members": [{"id": "1", "tags": ["alpine"], "phones": [{"id": "2"}, {"id": "1"}]}],
            "profile": {"links": [null]},
        })
    );
    assert_eq!(
        apply_field_operation(&mut store, &call(FIELD_ADD, vec![json!("a.100000000.b")])),
        FieldApply::Rejected
    );
    assert!(store.get("a").is_none());
}

#[test]
fn wizard_and_select_calls_persist_in_the_store() {
    let mut store = json!({});
    assert_eq!(
        apply_field_operation(&mut store, &call(FIELD_NEXT, vec![json!("onboarding")])),
        FieldApply::Consumed
    );
    assert_eq!(store["onboarding"], json!(1));
    assert_eq!(
        apply_field_operation(
            &mut store,
            &call(FIELD_SELECT, vec![json!("status"), json!("open")])
        ),
        FieldApply::Written
    );
    assert_eq!(store["status"], json!("open"));
    assert_eq!(
        apply_field_operation(&mut store, &call(FIELD_LOAD_MORE, vec![json!("status")])),
        FieldApply::Written
    );
    assert_eq!(store["status:page"], json!(1));
}

#[test]
fn oversized_array_indexes_are_rejected_before_any_allocation() {
    let mut store = json!({});
    let started = std::time::Instant::now();
    assert_eq!(
        apply_field_operation(&mut store, &update("field:a.100000000.b", json!("x"))),
        FieldApply::Rejected
    );
    assert_eq!(store, json!({}));
    assert_eq!(
        apply_field_operation(&mut store, &update("field:a.4096.b", json!("x"))),
        FieldApply::Rejected
    );
    assert_eq!(store, json!({}));
    // 拒绝必须发生在扩容之前：判定只看路径是微秒级，按下标扩容 1 亿个元素要数 GB 与数秒。
    const NO_ALLOCATION_BOUND: std::time::Duration = std::time::Duration::from_secs(1);
    assert!(started.elapsed() < NO_ALLOCATION_BOUND);
    assert_eq!(
        apply_field_operation(&mut store, &update("field:a.4095.b", json!("x"))),
        FieldApply::Written
    );
    assert_eq!(store["a"].as_array().map(Vec::len), Some(4096));
    assert_eq!(store["a"][4095]["b"], json!("x"));
}

#[test]
fn path_growth_budget_and_segment_count_bound_a_single_write() {
    let mut store = json!({});
    assert_eq!(
        apply_field_operation(&mut store, &update("field:a.4000.b.4000.c", json!("x"))),
        FieldApply::Rejected
    );
    assert_eq!(store, json!({}));
    let deep = (0..33)
        .map(|n| format!("s{n}"))
        .collect::<Vec<_>>()
        .join(".");
    assert_eq!(
        apply_field_operation(&mut store, &update(&format!("field:{deep}"), json!("x"))),
        FieldApply::Rejected
    );
    assert_eq!(store, json!({}));
}

#[test]
fn field_calls_reject_oversized_paths_in_their_first_param() {
    let mut store = json!({});
    assert_eq!(
        apply_field_operation(
            &mut store,
            &call(FIELD_SELECT, vec![json!("a.100000000.b"), json!(1)])
        ),
        FieldApply::Rejected
    );
    assert_eq!(store, json!({}));
    assert_eq!(
        apply_field_operation(&mut store, &call(FIELD_NEXT, vec![json!("a.99999999.b")])),
        FieldApply::Rejected
    );
    assert_eq!(
        apply_field_operation(
            &mut store,
            &call(FIELD_LOAD_MORE, vec![json!("a.99999999.b")])
        ),
        FieldApply::Rejected
    );
    assert_eq!(store, json!({}));
}

fn bounded_steps() -> Vec<ComponentEvent> {
    let mut steps = vec![
        update("field:name", json!("a\"<b>")),
        update("field:name", json!({"nested": [1, 2]})),
        update("field:grid.2.1", json!("x")),
        update("field:grid.5.0.label", json!("y")),
        update("field:grid.1", json!(null)),
        update("field:grid.9", json!("out of range")),
        update("field:name.inner.0", json!(true)),
        update("field:grid.label", json!("object over array")),
        update("field:0.a", json!("root array")),
        update("field:solo", json!("root object again")),
        call(FIELD_ADD, vec![json!("rows")]),
        call(FIELD_ADD, vec![json!("rows"), json!("kind")]),
        call(FIELD_ADD, vec![json!("rows"), json!({"title": "t"})]),
        call(FIELD_ADD, vec![json!("solo"), json!(7)]),
        call(FIELD_REORDER, vec![json!("rows"), json!(0), json!(1)]),
        call(FIELD_REMOVE, vec![json!("rows"), json!(1)]),
        call(FIELD_TOGGLE, vec![json!("tags"), json!("a")]),
        call(FIELD_TOGGLE, vec![json!("tags"), json!("a")]),
        call(FIELD_APPEND, vec![json!("rows"), json!([{"a": 1}, "b"])]),
        call(FIELD_APPEND, vec![json!("files"), json!(["x", "y"])]),
        call(FIELD_REMOVE, vec![json!("fresh"), json!(0)]),
        call(FIELD_REORDER, vec![json!("other"), json!(0), json!(1)]),
        call(FIELD_ADD, vec![json!("nest.0.rows"), json!("kind")]),
        call(FIELD_ADD, vec![json!("nest.0.rows")]),
        call(
            FIELD_REORDER,
            vec![json!("nest.0.rows"), json!(0), json!(1)],
        ),
        call(FIELD_REMOVE, vec![json!("nest.0.rows"), json!(0)]),
        call(FIELD_ADD, vec![json!("grid.0"), json!(1)]),
        call(FIELD_ADD, vec![json!("solo.7")]),
        call(FIELD_REMOVE, vec![json!("status.value"), json!(0)]),
        call(FIELD_SELECT, vec![json!("status.value"), json!("open")]),
        call(FIELD_NEXT, vec![json!("wizard")]),
        call(FIELD_PREV, vec![json!("wizard")]),
        call(FIELD_LOAD_MORE, vec![json!("list")]),
    ];
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/field-store-paths.json"
    ))
    .expect("shared path fixture is valid JSON");
    for case in fixture["cases"].as_array().expect("fixture cases") {
        for step in case["steps"].as_array().expect("fixture steps") {
            let path = step["path"].as_str().expect("step path");
            steps.push(update(&format!("field:{path}"), step["value"].clone()));
        }
    }
    steps
}

#[test]
fn the_bounded_store_account_tracks_the_exact_serialized_length() {
    let mut store = json!({});
    let mut used = EMPTY_STORE_BYTES;
    for mut step in bounded_steps() {
        apply_field_operation_capped(
            &mut store,
            &mut used,
            usize::MAX,
            &mut step,
            &CollectionBase::empty(),
        )
        .expect("unbounded budget accepts every in-limit write");
        assert_eq!(
            used,
            serde_json::to_vec(&store).unwrap().len(),
            "{} drifted the account",
            step.target
        );
    }
}

#[test]
fn a_write_over_the_budget_leaves_the_store_and_account_untouched() {
    let mut store = json!({"name": "a"});
    let mut used = serde_json::to_vec(&store).unwrap().len();
    let limit = used + 8;
    assert_eq!(
        apply_field_operation_capped(
            &mut store,
            &mut used,
            limit,
            &mut update("field:name", json!("123456789")),
            &CollectionBase::empty()
        ),
        Ok(FieldApply::Written)
    );
    let before = store.clone();
    for mut step in [
        update("field:name", json!("1234567890")),
        update("field:other", json!(1)),
        call(FIELD_ADD, vec![json!("rows")]),
    ] {
        assert_eq!(
            apply_field_operation_capped(
                &mut store,
                &mut used,
                limit,
                &mut step,
                &CollectionBase::empty()
            ),
            Err(FieldLimit::Bytes(limit))
        );
        assert_eq!(store, before);
        assert_eq!(used, limit);
    }
}

/// 改值的调用落地后都以 `field:<name>` 更新交给组件，带着 store 里的新值；步进与游标路径上的整值写入只移动视图位置，留在 runtime。
#[test]
fn value_calls_promote_to_field_updates_while_cursor_moves_stay_consumed() {
    let mut store = json!({});
    let mut used = EMPTY_STORE_BYTES;
    let collections: rendered::RenderedCollections = [(
        "flow".to_string(),
        rendered::RenderedCollection::Cursor {
            shown: 0,
            read: None,
        },
    )]
    .into();
    let state = || json!({});
    let base = CollectionBase::lazy(&state).with_collections(&collections);
    let mut apply = |event: &mut ComponentEvent| {
        apply_field_operation_capped(&mut store, &mut used, usize::MAX, event, &base)
    };
    let mut regular = call(FIELD_SELECT, vec![json!("category_id"), json!("14")]);
    assert_eq!(apply(&mut regular), Ok(FieldApply::Written));
    assert_eq!(regular.target, "field:category_id");
    assert_eq!(
        regular.operation,
        ComponentOperation::Update { value: json!("14") }
    );
    let mut added = call(FIELD_ADD, vec![json!("lines")]);
    assert_eq!(apply(&mut added), Ok(FieldApply::Written));
    assert_eq!(added.target, "field:lines");
    assert_eq!(
        added.operation,
        ComponentOperation::Update {
            value: json!([{"id": "1"}])
        }
    );
    for mut step in [
        call(FIELD_SELECT, vec![json!("flow"), json!(1)]),
        call(FIELD_NEXT, vec![json!("flow")]),
        call(FIELD_PREV, vec![json!("pager")]),
    ] {
        assert_eq!(
            apply(&mut step),
            Ok(FieldApply::Consumed),
            "{}",
            step.target
        );
        assert!(step.target.starts_with("$field."));
    }
}

#[test]
fn table_picker_calls_promote_to_field_updates() {
    let mut store = json!({});
    let mut used = EMPTY_STORE_BYTES;
    let mut table_select = call(
        FIELD_SELECT,
        vec![json!("$table.products.draft_category_id"), json!("14")],
    );
    assert_eq!(
        apply_field_operation_capped(
            &mut store,
            &mut used,
            usize::MAX,
            &mut table_select,
            &CollectionBase::empty(),
        ),
        Ok(FieldApply::Written)
    );
    assert_eq!(
        table_select.target,
        "field:$table.products.draft_category_id"
    );
    assert_eq!(
        table_select.operation,
        ComponentOperation::Update { value: json!("14") }
    );

    let mut table_toggle = call(
        FIELD_TOGGLE,
        vec![json!("$table.products.f_tags"), json!("hot")],
    );
    assert_eq!(
        apply_field_operation_capped(
            &mut store,
            &mut used,
            usize::MAX,
            &mut table_toggle,
            &CollectionBase::empty(),
        ),
        Ok(FieldApply::Written)
    );
    assert_eq!(table_toggle.target, "field:$table.products.f_tags");
    assert_eq!(
        table_toggle.operation,
        ComponentOperation::Update {
            value: json!(["hot"])
        }
    );
}

#[test]
fn tracked_field_operation_captures_previous_value_from_state_store_and_declared_collections() {
    let mut store = json!({});
    let mut used = EMPTY_STORE_BYTES;
    let collections: rendered::RenderedCollections = [(
        "tags".to_string(),
        rendered::RenderedCollection::Declared(vec![json!("alpha")]),
    )]
    .into();
    let state = || json!({"game": "teen_patti"});
    let base = CollectionBase::lazy(&state).with_collections(&collections);

    let mut first = call(FIELD_SELECT, vec![json!("game"), json!("ak47")]);
    assert_eq!(
        apply_field_operation_tracked(&mut store, &mut used, usize::MAX, &mut first, &base),
        Ok((FieldApply::Written, Some(json!("teen_patti"))))
    );
    assert_eq!(first.target, "field:game");

    let mut second = call(FIELD_SELECT, vec![json!("game"), json!("rummy")]);
    assert_eq!(
        apply_field_operation_tracked(&mut store, &mut used, usize::MAX, &mut second, &base),
        Ok((FieldApply::Written, Some(json!("ak47"))))
    );

    let mut toggled = call(FIELD_TOGGLE, vec![json!("tags"), json!("beta")]);
    assert_eq!(
        apply_field_operation_tracked(&mut store, &mut used, usize::MAX, &mut toggled, &base),
        Ok((FieldApply::Written, Some(json!(["alpha"]))))
    );
    assert_eq!(
        toggled.operation,
        ComponentOperation::Update {
            value: json!(["alpha", "beta"])
        }
    );
}

/// 偏移可以跨多条，中间的条目整体让位；越出两端的偏移不改动。
#[test]
fn reorder_moves_an_item_by_any_offset_within_bounds() {
    for (at, by, expected) in [
        (0, 3, ["b", "c", "d", "a"]),
        (3, -3, ["d", "a", "b", "c"]),
        (1, 3, ["a", "b", "c", "d"]),
        (1, -2, ["a", "b", "c", "d"]),
        (1, i64::MAX, ["a", "b", "c", "d"]),
        (4, -1, ["a", "b", "c", "d"]),
    ] {
        let mut store = json!({"rows": ["a", "b", "c", "d"]});
        let event = call(FIELD_REORDER, vec![json!("rows"), json!(at), json!(by)]);
        assert_eq!(
            apply_field_operation(&mut store, &event),
            FieldApply::Written
        );
        assert_eq!(store["rows"], json!(expected), "{at} by {by}");
    }
}

/// 选中独占取值清掉其余，选中其余任一项清掉独占取值；取消选中只去掉自己。
#[test]
fn an_exclusive_value_and_the_others_replace_each_other() {
    let mut store = json!({"sites": ["a"]});
    for (picked, expected) in [
        ("b", json!(["a", "b"])),
        ("all", json!(["all"])),
        ("a", json!(["a"])),
        ("all", json!(["all"])),
        ("all", json!([])),
    ] {
        let event = call(
            FIELD_TOGGLE,
            vec![json!("sites"), json!(picked), json!(["all"])],
        );
        assert_eq!(
            apply_field_operation(&mut store, &event),
            FieldApply::Written
        );
        assert_eq!(store["sites"], expected, "after {picked}");
    }
}
