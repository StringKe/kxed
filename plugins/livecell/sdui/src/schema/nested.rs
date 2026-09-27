//! 容器字段的子字段展开。Repeater 与 Builder 的子字段按条目限定成 `lines.0.qty` 这类名字，
//! `Schema` 不暴露子节点，因此服务端用一次收集渲染取回它们，校验与提交面据此逐条执行子字段声明。

use super::{ClosureCtx, Field};
use crate::store::rendered::RenderedCollection;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

/// 在给定上下文里渲染容器自身，结果 HTML 丢弃，只为让子字段经过 `PreparedField::new`。
pub(crate) type NestedRender = Arc<dyn Fn(&ClosureCtx<'_>) + Send + Sync>;

pub(crate) type Collector = Mutex<Vec<NestedField>>;

/// 一次收集渲染里出现的子字段：限定后的名字、求值作用域与字段声明本身。
pub(crate) struct NestedField {
    pub name: String,
    pub scope: String,
    pub field: Field,
}

pub(crate) fn record(context: &ClosureCtx<'_>, name: &str, field: &Field) {
    if let Some(collector) = context.collector() {
        collector
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(NestedField {
                name: name.to_string(),
                scope: context.scope().to_string(),
                field: field.clone(),
            });
    }
}

/// 按渲染顺序返回容器下的全部子字段，外层容器排在自己的子字段之前，同名只保留第一次。
pub(crate) fn expand(field: &Field, context: &ClosureCtx<'_>) -> Vec<NestedField> {
    let Some(render) = &field.nested else {
        return Vec::new();
    };
    let collector = Collector::default();
    render(&context.collecting_into(&collector));
    let mut seen = BTreeSet::from([field.prepare(context).name]);
    collector
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
        .into_iter()
        .filter(|nested| seen.insert(nested.name.clone()))
        .collect()
}

/// 收集渲染时一律出表单：预览只改变展示，store 里的块值仍按子字段声明校验与排除。
pub(crate) fn collecting(context: &ClosureCtx<'_>) -> bool {
    context.collector().is_some()
}

/// 向 runtime 登记集合的渲染方式。收集渲染的 HTML 会被丢弃，其中的集合（例如预览块里的）
/// 并没有出现在页面上，登记了就等于为未渲染的 state 开放客户端引用。
pub(crate) fn register_rendered(
    context: &ClosureCtx<'_>,
    name: &str,
    collection: RenderedCollection,
) {
    if !collecting(context) {
        crate::store::rendered::register(name, collection);
    }
}

/// 容器每个条目里页面可见渲染过的子字段路径，按条目下标分组。复制按钮的 payload 只取这些路径，
/// 装载记录里未渲染的键因此不会经 HTML 属性出现在页面上，也不会被复制进新条目。
#[derive(Default)]
pub(crate) struct RenderedPaths(PathTree);

#[derive(Default)]
struct PathTree(BTreeMap<String, PathTree>);

impl RenderedPaths {
    /// 收集渲染里再次收集会无限递归，且那次 HTML 会被丢弃，因此直接返回空集。
    pub(crate) fn of(field: &Field, context: &ClosureCtx<'_>) -> Self {
        if collecting(context) {
            return Self::default();
        }
        let prefix = format!("{}.", field.prepare(context).name);
        let mut tree = PathTree::default();
        for nested in expand(field, context) {
            let Some(relative) = nested.name.strip_prefix(&prefix) else {
                continue;
            };
            let scope = context.for_scope(&nested.scope);
            let prepared = nested.field.prepare(&scope);
            if nested.field.visible.get(&prepared.ctx()) {
                tree.insert(relative.split('.'));
            }
        }
        Self(tree)
    }

    /// 第 `index` 个条目只保留渲染过的路径；该条目没有任何渲染字段时为 None。
    pub(crate) fn project(&self, index: usize, item: Option<&Value>) -> Option<Value> {
        self.0 .0.get(&index.to_string())?.prune(item?)
    }
}

impl PathTree {
    fn insert<'s>(&mut self, segments: impl Iterator<Item = &'s str>) {
        let mut node = self;
        for segment in segments {
            node = node.0.entry(segment.to_string()).or_default();
        }
    }

    /// 叶子保留整值；中间节点只保留渲染过的子路径，数组按下标对应。
    fn prune(&self, value: &Value) -> Option<Value> {
        if self.0.is_empty() {
            return Some(value.clone());
        }
        match value {
            Value::Object(entries) => Some(Value::Object(
                self.0
                    .iter()
                    .filter_map(|(key, child)| Some((key.clone(), child.prune(entries.get(key)?)?)))
                    .collect(),
            )),
            Value::Array(items) => Some(Value::Array(
                items
                    .iter()
                    .enumerate()
                    .filter_map(|(index, item)| self.0.get(&index.to_string())?.prune(item))
                    .collect(),
            )),
            _ => None,
        }
    }
}
