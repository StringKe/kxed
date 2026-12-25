//! 长字段：取值装不进一条客户端消息、由浏览器分片送达的字段。分片在这里拼接与限长；
//! 它们的字节在 field store 预算之外另计：单个字段不超过声明的长度，整页合计不超过 `max_long_field_bytes`，其他字段的预算不变。

use super::ITEM_SEGMENT;
use super::budget::{charged_len, index};
use super::rendered::{LONG_VALUES_KEY, RenderedCollection, RenderedCollections};
use crate::UpdatePart;
use serde_json::Value;
use std::collections::BTreeMap;

pub(crate) struct LongFields {
    /// 本页长字段额外预算的总上限。
    budget: usize,
    /// 路径形状（条目下标记作 `*`）到长度上限。渲染过的声明一直保留：值还在 store 里时，向导的其他步骤不能因它超出预算。
    declared: BTreeMap<String, usize>,
    partial: Option<Partial>,
}

struct Partial {
    path: String,
    count: u32,
    next: u32,
    value: String,
}

/// 一片被拒的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PartError {
    /// 路径不是长字段，或没有按顺序送达。
    OutOfOrder,
    /// 累计超过字段声明的长度。
    TooLong(usize),
}

impl LongFields {
    pub(crate) fn new(budget: usize) -> Self {
        Self {
            budget,
            declared: BTreeMap::new(),
            partial: None,
        }
    }

    /// 并入最近一次渲染的声明。
    pub(crate) fn adopt(&mut self, collections: &RenderedCollections) {
        if let Some(RenderedCollection::LongValues(fields)) = collections.get(LONG_VALUES_KEY) {
            self.declared
                .extend(fields.iter().map(|(path, limit)| (path.clone(), *limit)));
        }
    }

    /// 收下 `path` 的一片，收齐时交回完整取值。任何一次被拒都丢掉已收的部分。
    pub(crate) fn collect(
        &mut self,
        path: &str,
        part: UpdatePart,
        chunk: &str,
    ) -> Result<Option<String>, PartError> {
        let previous = self.partial.take();
        let limit = self.limit_of(path).ok_or(PartError::OutOfOrder)?;
        let mut partial = match previous {
            _ if part.index == 0 => Partial {
                path: path.to_string(),
                count: part.count,
                next: 0,
                value: String::new(),
            },
            Some(partial)
                if partial.path == path
                    && partial.count == part.count
                    && partial.next == part.index =>
            {
                partial
            }
            _ => return Err(PartError::OutOfOrder),
        };
        if partial.value.len().saturating_add(chunk.len()) > limit {
            return Err(PartError::TooLong(limit));
        }
        partial.value.push_str(chunk);
        partial.next += 1;
        if partial.next == partial.count {
            return Ok(Some(partial.value));
        }
        self.partial = Some(partial);
        Ok(None)
    }

    /// 本次写入可用的 store 预算：`base` 加上长字段现有与即将写入的账面长度，后者不超过页级总上限。
    pub(crate) fn store_limit(
        &self,
        store: &Value,
        incoming: Option<(&str, &Value)>,
        base: usize,
    ) -> usize {
        if self.declared.is_empty() {
            return base;
        }
        let mut extra = 0usize;
        for (shape, max) in &self.declared {
            let segments: Vec<&str> = shape.split('.').collect();
            extra = extra.saturating_add(held(store, &segments, *max));
        }
        if let Some((path, value)) = incoming {
            if let Some(max) = self.limit_of(path) {
                extra = extra.saturating_add(counted(value, max));
            }
        }
        base.saturating_add(extra.min(self.budget))
    }

    /// 去掉全部长字段取值后的副本；store 里一个都没有时为 `None`。
    pub(crate) fn strip(&self, store: &Value) -> Option<Value> {
        let mut stripped = store.clone();
        let mut changed = false;
        for shape in self.declared.keys() {
            let segments: Vec<&str> = shape.split('.').collect();
            changed |= remove(&mut stripped, &segments);
        }
        changed.then_some(stripped)
    }

    fn limit_of(&self, path: &str) -> Option<usize> {
        let path = path.strip_prefix("field:")?;
        self.declared
            .iter()
            .find(|(shape, _)| matches(shape, path))
            .map(|(_, limit)| *limit)
    }
}

/// 浏览器送来的路径用下标或条目身份段指向数组元素，形状里的 `*` 两种都认。
fn matches(shape: &str, path: &str) -> bool {
    let mut segments = path.split('.');
    shape.split('.').all(|expected| {
        segments.next().is_some_and(|segment| {
            segment == expected
                || (expected == "*"
                    && (index(segment).is_some() || segment.starts_with(ITEM_SEGMENT)))
        })
    }) && segments.next().is_none()
}

fn counted(value: &Value, max: usize) -> usize {
    match value {
        Value::String(text) if text.len() <= max => charged_len(value),
        _ => 0,
    }
}

fn held(value: &Value, segments: &[&str], max: usize) -> usize {
    let Some((segment, rest)) = segments.split_first() else {
        return counted(value, max);
    };
    match value {
        Value::Array(items) if *segment == "*" => {
            items.iter().map(|item| held(item, rest, max)).sum()
        }
        Value::Object(map) => map.get(*segment).map_or(0, |child| held(child, rest, max)),
        _ => 0,
    }
}

/// 数组元素本身是长字段时用 Null 占位：整体前移会让下标错位。
fn remove(value: &mut Value, segments: &[&str]) -> bool {
    let Some((segment, rest)) = segments.split_first() else {
        return !std::mem::take(value).is_null();
    };
    match value {
        Value::Array(items) if *segment == "*" => items
            .iter_mut()
            .fold(false, |changed, item| remove(item, rest) | changed),
        Value::Object(map) if rest.is_empty() => map.remove(*segment).is_some(),
        Value::Object(map) => map
            .get_mut(*segment)
            .is_some_and(|child| remove(child, rest)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn declared(path: &str, limit: usize) -> LongFields {
        let mut fields = LongFields::new(1024);
        fields.adopt(&BTreeMap::from([(
            LONG_VALUES_KEY.to_string(),
            RenderedCollection::LongValues(BTreeMap::from([(path.to_string(), limit)])),
        )]));
        fields
    }

    fn part(index: u32, count: u32) -> UpdatePart {
        UpdatePart { index, count }
    }

    #[test]
    fn parts_join_in_order_and_anything_else_drops_what_was_received() {
        let mut fields = declared("body", 8);
        assert_eq!(fields.collect("field:body", part(0, 2), "abcd"), Ok(None));
        assert_eq!(
            fields.collect("field:body", part(1, 2), "efgh"),
            Ok(Some("abcdefgh".to_string()))
        );
        assert_eq!(fields.collect("field:body", part(0, 3), "a"), Ok(None));
        assert_eq!(
            fields.collect("field:body", part(2, 3), "c"),
            Err(PartError::OutOfOrder)
        );
        assert_eq!(
            fields.collect("field:body", part(1, 3), "b"),
            Err(PartError::OutOfOrder)
        );
        assert_eq!(fields.collect("field:body", part(0, 2), "abcd"), Ok(None));
        assert_eq!(
            fields.collect("field:body", part(1, 2), "efghi"),
            Err(PartError::TooLong(8))
        );
        assert_eq!(
            fields.collect("field:title", part(0, 1), "a"),
            Err(PartError::OutOfOrder)
        );
    }

    #[test]
    fn only_declared_paths_get_budget_beyond_the_base() {
        let fields = declared("rows.*.body", 16);
        let store = json!({"rows": [{"body": "abc"}], "title": "xyz"});
        assert_eq!(fields.store_limit(&store, None, 100), 105);
        let value = json!("abcdef");
        assert_eq!(
            fields.store_limit(&store, Some(("field:rows.0.body", &value)), 100),
            113
        );
        assert_eq!(
            fields.store_limit(&store, Some(("field:title", &value)), 100),
            105
        );
        let long = json!("a".repeat(17));
        assert_eq!(
            fields.store_limit(&store, Some(("field:rows.0.body", &long)), 100),
            105
        );
    }
}
