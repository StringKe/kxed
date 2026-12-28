//! 合同的参照实现：同一操作直接改操作前的合并视图，不经 store、引用与物化。

use super::*;

pub(super) fn lookup<'a>(value: &'a Value, segments: &[&str]) -> Option<&'a Value> {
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

fn identifies(expect: &Value, item: &Value) -> bool {
    let keys = expect.as_object().expect("identity object");
    keys.iter().all(|(key, value)| item.get(key) == Some(value))
}

/// 复制出的条目只带登记的顶层字段与新 `id`。
fn copy_of(item: &Value, fields: &[String], items: &[Value]) -> Value {
    let mut copy = serde_json::Map::new();
    for field in fields {
        if let Some(value) = item.get(field) {
            copy.insert(field.clone(), value.clone());
        }
    }
    copy.insert("id".to_string(), json!(next_id(items)));
    Value::Object(copy)
}

/// 日期部分换成参数，时刻取视图里已有的，没有成形的时刻时取参数里的备用时刻。
fn picked(current: Option<&Value>, params: &[Value]) -> Value {
    let clock = |time: &str| time.len() >= 5 && time.as_bytes()[2] == b':';
    let time = current
        .and_then(Value::as_str)
        .and_then(|value| value.split_once('T'))
        .map(|(_, time)| time)
        .filter(|time| clock(time))
        .or_else(|| {
            params
                .get(2)
                .and_then(Value::as_str)
                .filter(|time| clock(time))
        })
        .unwrap_or("00:00");
    json!(format!("{}T{time}", params[1].as_str().expect("date")))
}

/// 名字里的下标指向不存在的条目时不生效；带身份的 remove、reorder 与 duplicate 作用在身份所指的条目上；
/// 步进从展示值起算，展示值依据的取值变了才从视图起算。
pub(super) fn model(
    view: &Value,
    event: &ComponentEvent,
    collections: &RenderedCollections,
) -> Value {
    let params = match &event.operation {
        ComponentOperation::Call { params, .. } => params,
        ComponentOperation::Update { value } => return written(view, event, value, collections),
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
    let expect = match event.target.as_str() {
        FIELD_REMOVE | FIELD_DUPLICATE => params.get(2),
        _ => params.get(3),
    };
    let position = match (params.get(1).and_then(Value::as_u64), expect, &items) {
        (Some(at), Some(expect), Some(items)) => match items.get(at as usize) {
            Some(item) if identifies(expect, item) => Some(at as usize),
            _ => match items.iter().position(|item| identifies(expect, item)) {
                Some(found) => Some(found),
                None => return view.clone(),
            },
        },
        (at, _, _) => at.map(|at| at as usize),
    };
    let count = match collections.get(&path) {
        Some(RenderedCollection::Cursor { shown, read }) if read.as_ref() == current => *shown,
        _ => current.and_then(Value::as_i64).unwrap_or(0),
    };
    let copies = match collections.get(&format!("{path}:copy")) {
        Some(RenderedCollection::Copies(copies)) => Some(copies),
        _ => None,
    };
    let value = match (event.target.as_str(), items, position) {
        (FIELD_ADD, items, _) => {
            let mut items = items.unwrap_or_default();
            items.push(json!({"id": next_id(&items)}));
            Value::Array(items)
        }
        (FIELD_APPEND, items, _) => {
            let mut items = items.unwrap_or_default();
            items.extend(params[1].as_array().expect("appended").iter().cloned());
            Value::Array(items)
        }
        (FIELD_TOGGLE, items, _) => {
            let mut items = items.unwrap_or_default();
            let before = items.len();
            items.retain(|item| *item != params[1]);
            if items.len() == before {
                items.push(params[1].clone());
            }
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
                let item = items.remove(at);
                items.insert(to as usize, item);
            }
            Value::Array(items)
        }
        (FIELD_DUPLICATE, Some(mut items), Some(at)) => {
            let source = items.get(at).cloned();
            let key = item_keys(&items).into_iter().nth(at);
            let fields = copies.zip(key).and_then(|(copies, key)| copies.get(&key));
            let (Some(source), Some(fields)) = (source, fields) else {
                return view.clone();
            };
            let copy = copy_of(&source, fields, &items);
            items.push(copy);
            Value::Array(items)
        }
        (FIELD_REMOVE | FIELD_REORDER | FIELD_DUPLICATE, _, _) => return view.clone(),
        (FIELD_SELECT, _, _) => params[1].clone(),
        (FIELD_DATE, _, _) => picked(current, params),
        (FIELD_PREV, _, _) => json!((count - 1).max(0)),
        _ => json!(count + 1),
    };
    put(view, parent, last, value)
}

fn put(view: &Value, parent: &[&str], last: &str, value: Value) -> Value {
    let mut next = view.clone();
    let holder = parent
        .iter()
        .fold(&mut next, |current, segment| match current {
            Value::Array(items) => &mut items[segment.parse::<usize>().expect("index")],
            other => &mut other[*segment],
        });
    holder[last] = value;
    next
}

/// `field:` 更新：`@id` 段指视图里身份为 id 的唯一条目，找不到时不生效；按整组选项渲染的字段只替换选项内的取值。
fn written(
    view: &Value,
    event: &ComponentEvent,
    value: &Value,
    collections: &RenderedCollections,
) -> Value {
    let named = event.target.strip_prefix("field:").expect("field path");
    let mut segments: Vec<String> = Vec::new();
    for segment in named.split('.') {
        let Some(id) = segment.strip_prefix('@') else {
            segments.push(segment.to_string());
            continue;
        };
        let parent: Vec<&str> = segments.iter().map(String::as_str).collect();
        let items = lookup(view, &parent).and_then(Value::as_array);
        let text = |item: &Value| match item.get("id") {
            Some(Value::String(text)) => Some(text.clone()),
            Some(Value::Number(number)) => Some(number.to_string()),
            _ => None,
        };
        let found: Vec<usize> = items
            .into_iter()
            .flatten()
            .enumerate()
            .filter(|(_, item)| text(item).as_deref() == Some(id))
            .map(|(at, _)| at)
            .collect();
        let [at] = found.as_slice() else {
            return view.clone();
        };
        segments.push(at.to_string());
    }
    let path = segments.join(".");
    let segments: Vec<&str> = path.split('.').collect();
    let (last, parent) = segments.split_last().expect("path segments");
    let value = match (collections.get(&format!("{path}:options")), value) {
        (Some(RenderedCollection::Options(domain)), Value::Array(checked)) => {
            let current = lookup(view, &segments)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut next: Vec<Value> = current
                .into_iter()
                .filter(|item| !domain.contains(item) || checked.contains(item))
                .collect();
            for value in checked {
                if !next.contains(value) {
                    next.push(value.clone());
                }
            }
            Value::Array(next)
        }
        _ => value.clone(),
    };
    put(view, parent, last, value)
}
