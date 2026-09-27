//! `$field.next` 与 `$field.prev`：步进从页面最近一次渲染展示的当前值起算。
//! store 里的值可能领先于展示值，例如被校验拦住的向导，从它起算会越过中间步骤；
//! 按钮参数来自发出点击的那次渲染，同一次渲染上的两次点击会算出同一个目标。

use super::budget::{FieldLimit, Meter};
use super::merge::{base_at, CollectionBase};
use super::{get_path, write_path};
use serde_json::{json, Value};

pub(super) fn step(
    store: &mut Value,
    name: &str,
    delta: i64,
    base: &CollectionBase<'_>,
    meter: &mut Meter<'_>,
) -> Result<(), FieldLimit> {
    let segments: Vec<&str> = name.split('.').collect();
    let now = get_path(store, name)
        .or_else(|| base_at(base.state(), store, &segments))
        .cloned();
    let current = match base.cursor(name) {
        // 展示值依据的取值在渲染之后被改过（例如同一批里先写了这条路径）时，改过的值才是当前值。
        Some((shown, read)) if read == now.as_ref() => shown,
        _ => now.as_ref().and_then(Value::as_i64).unwrap_or(0),
    };
    write_path(
        store,
        name,
        json!(current.saturating_add(delta).max(0)),
        meter,
    )
}
