//! 容器字段的子字段展开。Repeater 与 Builder 的子字段按条目限定成 `lines.0.qty` 这类名字，
//! `Schema` 不暴露子节点，因此服务端用一次收集渲染取回它们，校验与提交面据此逐条执行子字段声明。

use super::{ClosureCtx, Field};
use std::collections::BTreeSet;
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
