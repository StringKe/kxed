//! 读后写合同的不变量表：每个 `$field.*` 操作作用在 store 上之后的合并视图，必须等于同一操作
//! 直接作用在操作前合并视图上的结果。覆盖顶层与条目作用域、已有值、缺失下标、解析不了的下标、
//! 带 `$ref` 的 store、引用已绑不上的 store、首屏与重挂，以及同一次渲染上先后发出的两个操作（含按身份寻址与整组选项的 `field:` 更新）。

mod model;

use super::*;
use crate::store::rendered::{RenderedCollection, RenderedCollections};
use model::{lookup, model};
use std::collections::BTreeMap;

/// 首屏的组件 state；重挂取回的 state 把条目顺序反过来，引用只能按身份绑定。`stale` 是 store 物化之后
/// 事件重新取数、条目 a 已被删掉的 state：store 里的引用数组绑不上，合并视图让位给它。
fn component(remount: bool, stale: bool) -> Value {
    let mut state = json!({
        "step": 2,
        "at": "2026-02-11T09:30",
        "labels": ["x", "y"],
        "items": [
            {"id": "a", "step": 1, "at": "2026-02-11T08:00", "labels": ["z"], "links": [{"id": "l1", "url": "u1"}, {"id": "l2", "url": "u2"}]},
            {"id": "b", "labels": ["w"], "links": [{"id": "l3", "url": "u3"}]},
        ],
    });
    if remount {
        let items = state["items"].as_array_mut().expect("items");
        items.reverse();
        items[1]["links"].as_array_mut().expect("links").reverse();
    }
    if stale {
        let items = state["items"].as_array_mut().expect("items");
        items.retain(|item| item["id"] != "a");
    }
    state
}

/// 页面按视图渲染集合并登记可复制的字段；计数字段展示的值比合并视图里的落后一步，即被校验拦住的向导。
fn rendered(view: &Value) -> RenderedCollections {
    let mut collections: RenderedCollections = [
        "items",
        "items.0.links",
        "items.1.links",
        "labels",
        "items.0.labels",
        "items.1.labels",
    ]
    .map(|path| (path.to_string(), RenderedCollection::View))
    .into();
    for path in ["step", "items.0.step"] {
        let read = lookup(view, &path.split('.').collect::<Vec<_>>()).cloned();
        let shown = (read.as_ref().and_then(Value::as_i64).unwrap_or(0) - 1).max(0);
        collections.insert(path.to_string(), RenderedCollection::Cursor { shown, read });
    }
    let copies = |keys: &[&str], fields: &[&str]| {
        let fields: Vec<String> = fields.iter().map(|field| field.to_string()).collect();
        let copies: BTreeMap<String, Vec<String>> = keys
            .iter()
            .map(|key| (key.to_string(), fields.clone()))
            .collect();
        RenderedCollection::Copies(copies)
    };
    let item_fields = ["step", "note", "labels"];
    collections.insert("items:copy".into(), copies(&["a", "b"], &item_fields));
    for path in ["items.0.links:copy", "items.1.links:copy"] {
        collections.insert(path.into(), copies(&["l1", "l2", "l3"], &["url"]));
    }
    // 标量集合同时按整组选项渲染，选项只覆盖视图里的一部分取值。
    for path in ["labels", "items.0.labels", "items.1.labels"] {
        let options = RenderedCollection::Options(vec![json!("x"), json!("new")]);
        collections.insert(format!("{path}:options"), options);
    }
    collections
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Case {
    Existing,
    MissingIndex,
    Unparsable,
    Referenced,
    /// 带引用的 store 物化之后组件 state 变了，store 数组已绑不上。
    Stale,
}

/// 客户端在首屏上改过的 store：数组里只有引用与覆写。
fn edited(base: &CollectionBase<'_>) -> Value {
    let mut store = json!({});
    for (path, value) in [
        ("step", json!(3)),
        ("items.0.step", json!(4)),
        ("items.0.links.0.url", json!("edited")),
        ("items.1.note", json!("n")),
    ] {
        let event = update(&format!("field:{path}"), value);
        assert_eq!(
            apply_field_operation_with(&mut store, &event, base),
            FieldApply::Written,
            "{path}"
        );
    }
    store
}

/// 浏览器把快照按根键整值回放，服务端按重挂后首屏的集合登记重新绑定引用。
fn replay(store: &Value, base: &CollectionBase<'_>) -> Value {
    let snapshot = crate::store::snapshot(store).unwrap_or_else(|| store.clone());
    let mut replayed = json!({});
    for (key, value) in snapshot.as_object().expect("store object") {
        let event = update(&format!("field:{key}"), value.clone());
        assert_eq!(
            apply_field_operation_with(&mut replayed, &event, base),
            FieldApply::Written,
            "{key}"
        );
    }
    replayed
}

/// 一个作用域里的字段：集合、标量集合、计数、日期时间，以及集合第一个条目里的一个字段。
struct Paths<'a> {
    collection: &'a str,
    labels: &'a str,
    counter: &'a str,
    at: &'a str,
    edit: &'a str,
}

/// 页面在一次渲染上发出的意图：先改第一个条目与时刻，按身份删、移与复制的是渲染出的前两个条目。
fn intents(paths: &Paths<'_>, view: &Value) -> Vec<ComponentEvent> {
    let segments: Vec<&str> = paths.collection.split('.').collect();
    let shown = lookup(view, &segments).and_then(Value::as_array);
    let mut events = vec![
        call(FIELD_TOGGLE, vec![json!(paths.labels), json!("x")]),
        call(FIELD_TOGGLE, vec![json!(paths.labels), json!("new")]),
        call(FIELD_TOGGLE, vec![json!(paths.labels), json!("y")]),
        call(FIELD_NEXT, vec![json!(paths.counter)]),
        call(FIELD_PREV, vec![json!(paths.counter)]),
        call(FIELD_SELECT, vec![json!(paths.edit), json!("typed")]),
        call(
            FIELD_SELECT,
            vec![json!(paths.at), json!("2026-02-11T14:45")],
        ),
        call(
            FIELD_DATE,
            vec![json!(paths.at), json!("2026-03-05"), json!("09:30")],
        ),
    ];
    // 整组选项控件只勾了 `new`：选项内的 `x` 去掉，选项外的取值保留。
    if lookup(view, &paths.labels.split('.').collect::<Vec<_>>()).is_some() {
        events.push(update(&format!("field:{}", paths.labels), json!(["new"])));
    }
    let identities = shown
        .map(|items| item_identities(items))
        .unwrap_or_default();
    for (at, identity) in identities.into_iter().enumerate().take(2) {
        let identity = identity.expect("rendered items carry an id");
        let id = identity["id"].as_str().expect("string id");
        // 条目内控件按身份寻址：同一次渲染上先删了前面的条目，输入仍落在这一条上。
        let note = format!("field:{}.@{id}.note", paths.collection);
        events.push(update(&note, json!("typed")));
        let collection = json!(paths.collection);
        events.push(call(
            FIELD_REMOVE,
            vec![collection.clone(), json!(at), identity.clone()],
        ));
        events.push(call(
            FIELD_REORDER,
            vec![collection.clone(), json!(at), json!(1), identity.clone()],
        ));
        events.push(call(FIELD_DUPLICATE, vec![collection, json!(at), identity]));
    }
    events
}

fn operations(paths: &Paths<'_>, index: &Value, view: &Value) -> Vec<ComponentEvent> {
    let direction = if *index == json!(0) { 1 } else { -1 };
    let collection = json!(paths.collection);
    let mut events = vec![
        call(FIELD_ADD, vec![collection.clone()]),
        call(
            FIELD_APPEND,
            vec![
                collection.clone(),
                json!([{"url": "new-1"}, {"url": "new-2"}]),
            ],
        ),
        call(FIELD_REMOVE, vec![collection.clone(), index.clone()]),
        call(
            FIELD_REORDER,
            vec![collection.clone(), index.clone(), json!(direction)],
        ),
        call(FIELD_DUPLICATE, vec![collection, index.clone()]),
        call(FIELD_SELECT, vec![json!(paths.counter), json!("picked")]),
        call(FIELD_LOAD_MORE, vec![json!(paths.counter)]),
    ];
    events.extend(intents(paths, view));
    events
}

/// 顶层作用域用顶层字段与集合 `items`，条目作用域用条目 `items.0` 里的字段与集合 `links`；
/// 缺失下标的作用域指向不存在的条目。
fn scope_paths(item_scoped: bool, case: Case) -> (Paths<'static>, Value) {
    let top = |edit| Paths {
        collection: "items",
        labels: "labels",
        counter: "step",
        at: "at",
        edit,
    };
    match (item_scoped, case) {
        (false, Case::MissingIndex) => (top("items.9.note"), json!(9)),
        (false, _) => (top("items.0.note"), json!(0)),
        (true, Case::MissingIndex) => (
            Paths {
                collection: "items.7.links",
                labels: "items.7.labels",
                counter: "items.7.step",
                at: "items.7.at",
                edit: "items.7.links.0.url",
            },
            json!(0),
        ),
        (true, _) => (
            Paths {
                collection: "items.0.links",
                labels: "items.0.labels",
                counter: "items.0.step",
                at: "items.0.at",
                edit: "items.0.links.0.url",
            },
            json!(0),
        ),
    }
}

#[test]
fn every_field_operation_acts_on_the_merged_view_in_every_scope_and_phase() {
    let first = || component(false, false);
    let initial_view = merge_schema(first(), &json!({}));
    let initial = rendered(&initial_view);
    let referenced = edited(&CollectionBase::lazy(&first).with_collections(&initial));
    for remount in [false, true] {
        for case in [
            Case::Existing,
            Case::MissingIndex,
            Case::Unparsable,
            Case::Referenced,
            Case::Stale,
        ] {
            let load = move || component(remount, case == Case::Stale);
            for item_scoped in [false, true] {
                let (paths, index) = scope_paths(item_scoped, case);
                let index = match case {
                    Case::Unparsable => json!("x"),
                    Case::Referenced => json!(1),
                    _ => index,
                };
                let loaded = merge_schema(load(), &json!({}));
                let collections = rendered(&loaded);
                let before = match (case, remount) {
                    (Case::Referenced, false) | (Case::Stale, _) => referenced.clone(),
                    (Case::Referenced, true) => replay(
                        &referenced,
                        &CollectionBase::lazy(&load).with_collections(&collections),
                    ),
                    _ => json!({}),
                };
                let view = merge_schema(load(), &before);
                let collections = rendered(&view);
                let base = || CollectionBase::lazy(&load).with_collections(&collections);
                let scope = format!("{case:?} remount={remount} item_scoped={item_scoped}");
                for event in operations(&paths, &index, &view) {
                    let mut store = before.clone();
                    apply_field_operation_with(&mut store, &event, &base());
                    assert_eq!(
                        merge_schema(load(), &store),
                        model(&view, &event, &collections),
                        "{} {scope} {:?}",
                        event.target,
                        event.operation,
                    );
                }
                // 同一次渲染上先后发出的两个意图：第二个落在第一个的结果上，不重放渲染时的快照。
                let sent = intents(&paths, &view);
                for earlier in &sent {
                    for later in &sent {
                        let mut store = before.clone();
                        apply_field_operation_with(&mut store, earlier, &base());
                        apply_field_operation_with(&mut store, later, &base());
                        let expected =
                            model(&model(&view, earlier, &collections), later, &collections);
                        assert_eq!(
                            merge_schema(load(), &store),
                            expected,
                            "{:?} then {:?} {scope}",
                            earlier.operation,
                            later.operation,
                        );
                    }
                }
            }
        }
    }
}
