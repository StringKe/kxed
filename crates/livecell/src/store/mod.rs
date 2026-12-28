//! 字段值存储：wire 侧 `$field.*` 操作名、store 写入判定与敏感路径登记。
//! runtime 只认识路径与 JSON 值，字段与布局类型属于上层 schema crate。

mod address;
mod budget;
mod collection;
mod cursor;
mod date;
mod duplicate;
mod identity;
mod item_paths;
pub(crate) mod local;
mod locked;
mod long;
mod merge;
mod merged_ids;
mod options;
mod path;
mod reference;
pub mod rendered;
pub mod sensitive;
#[cfg(test)]
mod tests;
mod view;

use crate::{ComponentEvent, ComponentOperation, MAX_FIELD_PATH_SEGMENTS};
pub use address::item_path;
pub(crate) use budget::{EMPTY_STORE_BYTES, FieldLimit, json_len, try_json_len};
use budget::{Meter, index};
use collection::apply_collection;
pub use identity::{ITEM_SEGMENT, item_identities, item_keys};
pub use item_paths::ItemPaths;
pub(crate) use long::{LongFields, PartError};
pub(crate) use merge::CollectionBase;
pub use merge::merge_schema;
pub use path::get_path;
use path::{get_path_mut, path_fits_limits, write_path};
pub(crate) use reference::snapshot;
use serde_json::{Value, json};
use std::borrow::Cow;
pub use view::FieldView;

pub const FIELD_ADD: &str = "$field.add";
pub const FIELD_APPEND: &str = "$field.append";
pub const FIELD_REMOVE: &str = "$field.remove";
pub const FIELD_REORDER: &str = "$field.reorder";
pub const FIELD_SELECT: &str = "$field.select";
pub const FIELD_TOGGLE: &str = "$field.toggle";
pub const FIELD_DUPLICATE: &str = "$field.duplicate";
pub const FIELD_DATE: &str = "$field.date";
pub const FIELD_NEXT: &str = "$field.next";
pub const FIELD_PREV: &str = "$field.prev";
pub const FIELD_LOAD_MORE: &str = "$field.loadMore";

/// 纯界面状态（弹窗开合）的顶层键前缀：写入落进 store 后照常整页重绘，但不作为字段更新交给组件（关闭弹窗写入的 `false` 除外），组件跳过重绘也不会让弹窗面板取不回来。
pub const UI_STATE_PREFIX: &str = "$ui:";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldApply {
    Ignored,
    Written,
    Consumed,
    /// 路径超出结构上限或数组已满，store 未被改写：必须在任何扩容之前判定，否则 `field:a.100000000.b` 这样的短路径会在校验前就耗尽进程内存。
    Rejected,
    /// 写入依赖的组件条目已不匹配、目标是页面没有按视图渲染的组件 state 数组，或调用参数不成立（例如解析不了或带前导零的下标），或浏览器写入落在按禁用、只读渲染的字段上：store 未被改写，页面继续显示原值。
    Dropped,
}

pub fn apply_field_operation(store: &mut Value, event: &ComponentEvent) -> FieldApply {
    apply_field_operation_with(store, event, &CollectionBase::empty())
}

/// 与 `apply_field_operation` 相同，但下标写入与集合操作之前先按 `base` 建立 store 里缺的数组。
pub(crate) fn apply_field_operation_with(
    store: &mut Value,
    event: &ComponentEvent,
    base: &CollectionBase<'_>,
) -> FieldApply {
    let mut event = event.clone();
    addressed_apply(store, &mut event, base, &mut Meter::unbounded(), false)
        .map(|(applied, _)| applied)
        .unwrap_or(FieldApply::Rejected)
}

/// page store 的计账写入：`used` 是当前 store 的账面长度（`budget::charged_len`），写入后仍不超过 `limit` 才落地；数组元素数另受 `MAX_FIELD_INDEX` 约束。
/// 操作被拒时只保留已物化的数组，它不改变渲染视图。名字里的身份段在这里换成应用时的位置，`event` 随之改写，交给组件的是按位置的名字。
pub(crate) fn apply_field_operation_capped(
    store: &mut Value,
    used: &mut usize,
    limit: usize,
    event: &mut ComponentEvent,
    base: &CollectionBase<'_>,
) -> Result<FieldApply, FieldLimit> {
    addressed_apply(store, event, base, &mut Meter::bounded(used, limit), false)
        .map(|(applied, _)| applied)
}

/// 与 `apply_field_operation_capped` 相同，并在改写 store 前采样目标路径的旧展示值供服务端字段变化回调比对。
pub(crate) fn apply_field_operation_tracked(
    store: &mut Value,
    used: &mut usize,
    limit: usize,
    event: &mut ComponentEvent,
    base: &CollectionBase<'_>,
) -> Result<(FieldApply, Option<Value>), FieldLimit> {
    addressed_apply(store, event, base, &mut Meter::bounded(used, limit), true)
}

fn addressed_apply(
    store: &mut Value,
    event: &mut ComponentEvent,
    base: &CollectionBase<'_>,
    meter: &mut Meter<'_>,
    track_previous: bool,
) -> Result<(FieldApply, Option<Value>), FieldLimit> {
    // 先于身份解析判定：解析途中会物化数组、补 id，非规范下标不能借它改动 store。
    if write_target(event).is_some_and(|(path, _)| path.split('.').any(budget::noncanonical_index))
    {
        return Ok((FieldApply::Dropped, None));
    }
    if !address::resolve_event(store, event, base, meter)? {
        return Ok((FieldApply::Dropped, None));
    }
    let previous = track_previous
        .then(|| {
            write_target(event)
                .filter(|(path, _)| !path.starts_with(UI_STATE_PREFIX))
                .and_then(|(path, _)| {
                    merge::merged_value(base.state(), store, &path).or_else(|| {
                        base.declared(&path)
                            .map(|items| Value::Array(items.to_vec()))
                    })
                })
        })
        .flatten();
    let applied = apply(store, event, base, meter)?;
    if applied == FieldApply::Consumed && forwards_as_field_update(event, base) {
        let promoted = promote_to_field_update(store, event);
        return Ok((
            promoted,
            (promoted == FieldApply::Written)
                .then_some(previous)
                .flatten(),
        ));
    }
    Ok((
        applied,
        (applied == FieldApply::Written)
            .then_some(previous)
            .flatten(),
    ))
}

/// 改值的操作与 `loadMore` 页码都要让组件看到新值，表单才能按值判定未保存、远程选项才能翻页。
/// 步进与游标路径上的整值写入（向导步骤签、月历翻页）只移动视图位置，不是字段取值。
fn forwards_as_field_update(event: &ComponentEvent, base: &CollectionBase<'_>) -> bool {
    match event.target.as_str() {
        FIELD_LOAD_MORE => true,
        FIELD_NEXT | FIELD_PREV => false,
        _ => write_target(event).is_some_and(|(path, _)| {
            !path.starts_with(UI_STATE_PREFIX) && base.cursor(&path).is_none()
        }),
    }
}

/// 写入落地后改写为 `field:<name>` 更新送达组件，值取 store 里这条路径的新值。
fn promote_to_field_update(store: &Value, event: &mut ComponentEvent) -> FieldApply {
    let Some((path, _)) = write_target(event) else {
        return FieldApply::Consumed;
    };
    let path = path.into_owned();
    // 目标数组不存在时 remove 与 reorder 什么也没改，没有新值可交给组件。
    let Some(value) = get_path(store, &path).cloned() else {
        return FieldApply::Consumed;
    };
    event.target = format!("field:{path}");
    event.payload = json!({ "value": value });
    event.operation = ComponentOperation::Update { value };
    FieldApply::Written
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Write {
    /// `field:` 路径：沿用浏览器 setPath 合同，下标越界时补齐。
    Value,
    Collection,
    /// 条目内控件的写入：名字里的下标都来自渲染过的条目，不允许补出新条目。
    Scoped,
}

/// 每种字段操作实际写入的 store 路径，集合物化与下标判定都以它为准。
fn write_target(event: &ComponentEvent) -> Option<(Cow<'_, str>, Write)> {
    let params = match &event.operation {
        ComponentOperation::Update { .. } => {
            return field_path(&event.target).map(|path| (Cow::Borrowed(path), Write::Value));
        }
        ComponentOperation::Call { params, .. } => params,
    };
    let name = params
        .first()
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())?;
    match event.target.as_str() {
        FIELD_ADD | FIELD_APPEND | FIELD_REMOVE | FIELD_REORDER | FIELD_TOGGLE
        | FIELD_DUPLICATE => Some((Cow::Borrowed(name), Write::Collection)),
        FIELD_SELECT | FIELD_NEXT | FIELD_PREV | FIELD_DATE => {
            Some((Cow::Borrowed(name), Write::Scoped))
        }
        FIELD_LOAD_MORE => Some((Cow::Owned(format!("{name}:page")), Write::Scoped)),
        _ => None,
    }
}

fn apply(
    store: &mut Value,
    event: &ComponentEvent,
    base: &CollectionBase<'_>,
    meter: &mut Meter<'_>,
) -> Result<FieldApply, FieldLimit> {
    let Some((path, write)) = write_target(event) else {
        return Ok(FieldApply::Ignored);
    };
    // 段数先于一切按路径逐段的计算：`call` 的名字只受整条消息的字节上限约束。
    if path.split('.').count() > MAX_FIELD_PATH_SEGMENTS {
        return Err(FieldLimit::Path);
    }
    // 禁用与只读的字段没有可编辑控件，绕过页面直接发来的写入同样不落地，判定见 `locked::check`。
    let unpinned = match base.locked() {
        Some(paths) => {
            let collection = write == Write::Collection;
            match locked::check(paths, store, &path, base, !collection, collection) {
                Some(unpinned) => unpinned,
                None => return Ok(FieldApply::Dropped),
            }
        }
        None => Vec::new(),
    };
    if let ComponentOperation::Call { params, .. } = &event.operation
        && !collection::params_valid(&event.target, params)
    {
        return Ok(FieldApply::Dropped);
    }
    if !merge::materialize(store, &path, write == Write::Collection, base, meter)? {
        return Ok(FieldApply::Dropped);
    }
    if write == Write::Scoped {
        let segments: Vec<&str> = path.split('.').collect();
        if segments.len() > 1 && !path_fits_limits(&segments) {
            return Err(FieldLimit::Path);
        }
        if !merge::indices_exist(store, &segments) {
            return Ok(FieldApply::Dropped);
        }
    }
    for prefix in &unpinned {
        collection::pin(store, prefix, base, meter)?;
    }
    match &event.operation {
        ComponentOperation::Update { value } => {
            let value =
                options::replace(store, &path, value, base).unwrap_or_else(|| value.clone());
            let Some(value) = rebind(store, &path, value, base) else {
                return Ok(FieldApply::Dropped);
            };
            let closing_modal = path.starts_with("$ui:modal:")
                && (value == Value::Bool(false) || value.as_str() == Some("false"));
            write_path(store, &path, value, meter)?;
            Ok(if path.starts_with(UI_STATE_PREFIX) && !closing_modal {
                FieldApply::Consumed
            } else {
                FieldApply::Written
            })
        }
        ComponentOperation::Call { params, .. } => {
            apply_call(store, &event.target, &path, params, base, meter)
        }
    }
}

fn apply_call(
    store: &mut Value,
    target: &str,
    path: &str,
    params: &[Value],
    base: &CollectionBase<'_>,
    meter: &mut Meter<'_>,
) -> Result<FieldApply, FieldLimit> {
    match target {
        FIELD_ADD | FIELD_APPEND | FIELD_REMOVE | FIELD_REORDER => {
            return apply_collection(store, target, path, params, base, meter);
        }
        FIELD_TOGGLE => return collection::toggle(store, path, params, base, meter),
        FIELD_DUPLICATE => return duplicate::apply(store, path, params, base, meter),
        FIELD_DATE => date::pick(store, path, params, base, meter)?,
        FIELD_SELECT => {
            let value = params.get(1).cloned().unwrap_or(Value::Null);
            let Some(value) = rebind(store, path, value, base) else {
                return Ok(FieldApply::Dropped);
            };
            write_path(store, path, value, meter)?
        }
        FIELD_NEXT => cursor::step(store, path, 1, base, meter)?,
        FIELD_PREV => cursor::step(store, path, -1, base, meter)?,
        FIELD_LOAD_MORE => {
            let page = get_path(store, path).and_then(Value::as_u64).unwrap_or(0);
            write_path(store, path, json!(page.saturating_add(1)), meter)?;
        }
        _ => return Ok(FieldApply::Ignored),
    }
    Ok(FieldApply::Consumed)
}

fn field_path(target: &str) -> Option<&str> {
    target.strip_prefix("field:")
}

/// 客户端值里的引用按写入位置重新绑定。整元素写入会换掉数组里的一项，旁边的引用是否重复只有整份数组能判定，因此那里的引用一律不成立。
fn rebind(store: &Value, path: &str, value: Value, base: &CollectionBase<'_>) -> Option<Value> {
    if !reference::contains_marker(&value) {
        return Some(value);
    }
    let segments: Vec<&str> = path.split('.').collect();
    let element = segments.last().and_then(|last| index(last)).is_some();
    let state = (!element)
        .then(|| merge::base_at(base.state(), store, &segments))
        .flatten();
    let allows = |path: &str| base.allows_references(path);
    reference::Rebind { allows: &allows }.value(value, state, path)
}
