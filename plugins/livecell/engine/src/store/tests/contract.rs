//! 读后写合同的不变量表：每个 `$field.*` 操作作用在 store 上之后的合并视图，必须等于同一操作
//! 直接作用在操作前合并视图上的结果。覆盖顶层与条目作用域、已有值、缺失下标、解析不了的下标、
//! 带 `$ref` 的 store，以及首屏与重挂两个阶段。

use super::*;
use crate::store::rendered::{RenderedCollection, RenderedCollections};

/// 首屏的组件 state；重挂取回的 state 把条目顺序反过来，引用只能按身份绑定。
fn component(remount: bool) -> Value {
    let mut state = json!({
        "step": 2,
        "items": [
            {"id": "a", "step": 1, "links": [{"id": "l1", "url": "u1"}, {"id": "l2", "url": "u2"}]},
            {"id": "b", "links": [{"id": "l3", "url": "u3"}]},
        ],
    });
    if remount {
        let items = state["items"].as_array_mut().expect("items");
        items.reverse();
        items[1]["links"].as_array_mut().expect("links").reverse();
    }
    state
}

fn rendered() -> RenderedCollections {
    ["items", "items.0.links", "items.1.links"]
        .map(|path| (path.to_string(), RenderedCollection::View))
        .into()
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Case {
    Existing,
    MissingIndex,
    Unparsable,
    Referenced,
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

fn lookup<'a>(value: &'a Value, segments: &[&str]) -> Option<&'a Value> {
    segments
        .iter()
        .try_fold(value, |current, segment| match current {
            Value::Object(fields) => fields.get(*segment),
            Value::Array(items) => items.get(segment.parse::<usize>().ok()?),
            _ => None,
        })
}

fn next_id(items: &[Value]) -> String {
    let ids = items.iter().filter_map(|item| match item.get("id")? {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    });
    (ids.max().unwrap_or(0) + 1).to_string()
}

/// 合同的参照实现：同一操作直接改操作前的合并视图，名字里的下标指向不存在的条目时不生效。
fn model(view: &Value, event: &ComponentEvent) -> Value {
    let ComponentOperation::Call { params, .. } = &event.operation else {
        unreachable!("the table only issues calls")
    };
    let name = params[0].as_str().expect("field name");
    let path = match event.target.as_str() {
        FIELD_LOAD_MORE => format!("{name}:page"),
        _ => name.to_string(),
    };
    let segments: Vec<&str> = path.split('.').collect();
    let (last, parent) = segments.split_last().expect("path segments");
    if (1..=parent.len()).any(|end| lookup(view, &parent[..end]).is_none()) {
        return view.clone();
    }
    let current = lookup(view, &segments);
    let items = current.and_then(Value::as_array).cloned();
    let position = params.get(1).and_then(Value::as_u64).map(|at| at as usize);
    let count = current.and_then(Value::as_i64).unwrap_or(0);
    let value = match (event.target.as_str(), items, position) {
        (FIELD_ADD, items, _) => {
            let mut items = items.unwrap_or_default();
            items.push(json!({"id": next_id(&items)}));
            Value::Array(items)
        }
        (FIELD_APPEND, items, _) => {
            let mut items = items.unwrap_or_default();
            items.extend(
                params[1]
                    .as_array()
                    .expect("appended items")
                    .iter()
                    .cloned(),
            );
            Value::Array(items)
        }
        (FIELD_REMOVE, Some(mut items), Some(at)) => {
            if at < items.len() {
                items.remove(at);
            }
            Value::Array(items)
        }
        (FIELD_REORDER, Some(mut items), Some(at)) => {
            let to = at as i64 + params[2].as_i64().expect("direction");
            if at < items.len() && (0..items.len() as i64).contains(&to) {
                items.swap(at, to as usize);
            }
            Value::Array(items)
        }
        (FIELD_REMOVE | FIELD_REORDER, _, _) => return view.clone(),
        (FIELD_SELECT, _, _) => params[1].clone(),
        (FIELD_PREV, _, _) => json!((count - 1).max(0)),
        _ => json!(count + 1),
    };
    let mut next = view.clone();
    let holder = parent
        .iter()
        .fold(&mut next, |current, segment| match current {
            Value::Array(items) => &mut items[segment.parse::<usize>().expect("index")],
            other => &mut other[*segment],
        });
    holder[*last] = value;
    next
}

/// 计数操作带上页面渲染出的当前值，这是 SDUI 向导的发送方式。
fn operations(collection: &str, counter: &str, index: &Value, view: &Value) -> Vec<ComponentEvent> {
    let segments: Vec<&str> = counter.split('.').collect();
    let shown: Vec<Value> = lookup(view, &segments)
        .filter(|value| value.is_i64())
        .cloned()
        .into_iter()
        .collect();
    let direction = if *index == json!(0) { 1 } else { -1 };
    let counted = |target: &str| call(target, [vec![json!(counter)], shown.clone()].concat());
    vec![
        call(FIELD_ADD, vec![json!(collection)]),
        call(
            FIELD_APPEND,
            vec![
                json!(collection),
                json!([{"url": "new-1"}, {"url": "new-2"}]),
            ],
        ),
        call(FIELD_REMOVE, vec![json!(collection), index.clone()]),
        call(
            FIELD_REORDER,
            vec![json!(collection), index.clone(), json!(direction)],
        ),
        call(FIELD_SELECT, vec![json!(counter), json!("picked")]),
        counted(FIELD_NEXT),
        counted(FIELD_PREV),
        call(FIELD_LOAD_MORE, vec![json!(counter)]),
    ]
}

#[test]
fn every_field_operation_acts_on_the_merged_view_in_every_scope_and_phase() {
    let collections = rendered();
    let first = || component(false);
    let initial = CollectionBase::lazy(&first).with_collections(&collections);
    let referenced = edited(&initial);
    for remount in [false, true] {
        let load = move || component(remount);
        for case in [
            Case::Existing,
            Case::MissingIndex,
            Case::Unparsable,
            Case::Referenced,
        ] {
            for item_scoped in [false, true] {
                let (collection, counter, index) = match (item_scoped, case) {
                    (false, Case::MissingIndex) => ("items", "step", json!(9)),
                    (true, Case::MissingIndex) => ("items.7.links", "items.7.step", json!(0)),
                    (false, _) => ("items", "step", json!(0)),
                    (true, _) => ("items.0.links", "items.0.step", json!(0)),
                };
                let index = match case {
                    Case::Unparsable => json!("x"),
                    Case::Referenced => json!(1),
                    _ => index,
                };
                let base = CollectionBase::lazy(&load).with_collections(&collections);
                let before = match (case, remount) {
                    (Case::Referenced, false) => referenced.clone(),
                    (Case::Referenced, true) => replay(&referenced, &base),
                    _ => json!({}),
                };
                let view = merge_schema(load(), &before);
                for event in operations(collection, counter, &index, &view) {
                    let mut store = before.clone();
                    let base = CollectionBase::lazy(&load).with_collections(&collections);
                    apply_field_operation_with(&mut store, &event, &base);
                    assert_eq!(
                        merge_schema(load(), &store),
                        model(&view, &event),
                        "{} {:?} remount={remount} item_scoped={item_scoped} {:?}",
                        event.target,
                        case,
                        event.operation,
                    );
                }
            }
        }
    }
}
