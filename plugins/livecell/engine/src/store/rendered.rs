//! 渲染期登记的集合。runtime 只为页面渲染过的集合在 store 里建立数组、接受客户端引用，
//! 页面没有渲染的组件 state 因此不会经 store 或快照流出。登记走 thread-local，
//! 理由与敏感字段标记相同：字段可能位于渲染树的任意深度。

use serde_json::Value;
use std::cell::RefCell;
use std::collections::BTreeMap;

/// 一个集合这次是怎样渲染的。
#[derive(Clone, Debug, PartialEq)]
pub enum RenderedCollection {
    /// 按合并视图里的数组渲染：条目来自组件 state 或 field store。
    View,
    /// 合并视图里没有数组，按声明值渲染；这组值同时是提交面上的取值。
    Declared(Vec<Value>),
}

pub type RenderedCollections = BTreeMap<String, RenderedCollection>;

thread_local! {
    static RENDERED: RefCell<Option<RenderedCollections>> = const { RefCell::new(None) };
}

/// 嵌套调用保存并还原外层收集器，内层登记同时冒泡到外层。
pub(crate) fn collect<R>(render: impl FnOnce() -> R) -> (R, RenderedCollections) {
    let previous = RENDERED.with(|cell| cell.borrow_mut().replace(BTreeMap::new()));
    let rendered = render();
    let collected = RENDERED
        .with(|cell| std::mem::replace(&mut *cell.borrow_mut(), previous))
        .unwrap_or_default();
    for (path, collection) in &collected {
        register(path, collection.clone());
    }
    (rendered, collected)
}

/// 集合按合并视图里 `path` 上的数组渲染。
pub fn show(path: &str) {
    register(path, RenderedCollection::View);
}

/// 集合按声明值渲染。
pub fn declare(path: &str, items: Vec<Value>) {
    register(path, RenderedCollection::Declared(items));
}

pub fn register(path: &str, collection: RenderedCollection) {
    RENDERED.with(|cell| {
        if let Some(rendered) = cell.borrow_mut().as_mut() {
            rendered.insert(path.to_string(), collection);
        }
    });
}

/// 下标段换成 `*` 的路径形状。嵌套集合按形状比对：重挂回放的数组可能已经重排，
/// 条目下标与上一次渲染登记的不同。
pub(crate) fn shape(path: &str) -> String {
    path.split('.')
        .map(|segment| match super::budget::index(segment) {
            Some(_) => "*",
            None => segment,
        })
        .collect::<Vec<_>>()
        .join(".")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn registrations_bubble_up_and_are_dropped_outside_a_render() {
        let ((), outer) = collect(|| {
            declare("tags", vec![json!("a")]);
            let ((), inner) = collect(|| show("rows"));
            assert_eq!(inner.len(), 1);
        });
        assert_eq!(
            outer.get("tags"),
            Some(&RenderedCollection::Declared(vec![json!("a")]))
        );
        assert_eq!(outer.get("rows"), Some(&RenderedCollection::View));
        show("leaked");
        let ((), empty) = collect(|| ());
        assert!(empty.is_empty());
        assert_eq!(shape("members.12.phones"), "members.*.phones");
    }
}
