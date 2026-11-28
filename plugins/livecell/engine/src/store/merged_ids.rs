//! 沿合并视图逐层下降、借用读取途经数组的条目 `id`，规则与 `merge::merged_array` 相同。
//! 锁定比对每次浏览器写入都要按位置找身份，物化整份数组会深拷贝全部条目。

use super::budget::index;
use super::identity::{raw_id, RawId};
use super::merge::{child, overlay};
use super::reference::bind;
use serde_json::{Map, Value};
use std::borrow::Cow;

pub(super) struct MergedWalk<'v> {
    base: Option<&'v Value>,
    store: Option<&'v Value>,
    /// 合并视图在这里已没有值，`merged_array` 对此处及更深的路径都给 None。
    gone: bool,
}

impl<'v> MergedWalk<'v> {
    pub(super) fn new(base: &'v Value, store: &'v Value) -> Self {
        Self {
            base: Some(base),
            store: Some(store),
            gone: false,
        }
    }

    /// 此处合并视图数组的条目原始 id（`want` 为假或此处不是数组时为 None），再下降 `segment` 一段。
    /// 两件事共用一次 `reference::bind`。
    pub(super) fn visit(&mut self, want: bool, segment: Option<&str>) -> Option<Vec<RawId<'v>>> {
        if self.gone {
            return None;
        }
        let (base, store) = (self.base, self.store);
        let base_items = || {
            base.and_then(Value::as_array)
                .map(|items| items.iter().map(raw_id).collect())
        };
        let siblings = base
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        match store {
            None => {
                let ids = want.then(base_items).flatten();
                if let Some(segment) = segment {
                    self.base = base.and_then(|value| child(value, segment));
                }
                ids
            }
            Some(Value::Object(fields)) => {
                if let Some(segment) = segment {
                    self.base = base
                        .filter(|value| value.is_object())
                        .and_then(|value| child(value, segment));
                    self.store = fields.get(segment);
                }
                None
            }
            Some(Value::Array(items)) => {
                let bound = bind(siblings, items);
                let ids = match (&bound, want) {
                    (_, false) => None,
                    (Some(bound), true) => Some(
                        items
                            .iter()
                            .zip(bound)
                            .map(|(item, target)| overlaid(*target, item))
                            .collect(),
                    ),
                    (None, true) => base_items(),
                };
                if let Some(segment) = segment {
                    match (index(segment), bound) {
                        (None, _) => self.gone = true,
                        (Some(offset), Some(bound)) => {
                            self.base = bound.get(offset).copied().flatten();
                            self.store = items.get(offset);
                            self.gone = self.store.is_none();
                        }
                        (Some(offset), None) => {
                            self.base = siblings.get(offset);
                            self.store = None;
                        }
                    }
                }
                ids
            }
            Some(_) => {
                self.gone = segment.is_some();
                None
            }
        }
    }
}

/// 合并视图里 `path` 上数组的条目原始 id；那里不是数组时为 None。
pub(super) fn merged_ids<'v>(
    base: &'v Value,
    store: &'v Value,
    path: &str,
) -> Option<Vec<RawId<'v>>> {
    let mut walk = MergedWalk::new(base, store);
    for segment in path.split('.') {
        walk.visit(false, Some(segment));
    }
    walk.visit(true, None)
}

/// store 条目叠在它绑定的组件 state 条目上之后的 `id`，与 `merge` 的 `overlay_items` 一致。
fn overlaid<'v>(target: Option<&'v Value>, item: &'v Value) -> RawId<'v> {
    match (target, item) {
        (Some(target), Value::Object(fields)) if target.is_object() => {
            field_id(target.as_object(), fields)
        }
        (Some(target), _) => raw_id(target),
        (None, Value::Object(fields)) => field_id(None, fields),
        (None, _) => None,
    }
}

fn field_id<'v>(
    target: Option<&'v Map<String, Value>>,
    fields: &'v Map<String, Value>,
) -> RawId<'v> {
    let left = target.and_then(|target| target.get("id"));
    let id = match fields.get("id") {
        Some(id @ (Value::Object(_) | Value::Array(_))) => {
            overlay(left.cloned(), id).map(Cow::Owned)
        }
        Some(id) => Some(Cow::Borrowed(id)),
        None => left.map(Cow::Borrowed),
    };
    Some(id.filter(|id| !id.is_null()))
}
