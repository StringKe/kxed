//! 渲染期登记的集合。runtime 只为页面渲染过的集合在 store 里建立数组、接受客户端引用，
//! 页面没有渲染的组件 state 因此不会经 store 或快照流出。登记走 thread-local，
//! 理由与敏感字段标记相同：字段可能位于渲染树的任意深度。

use serde_json::Value;
use std::cell::RefCell;
use std::collections::BTreeMap;

/// 一个集合或计数字段这次是怎样渲染的。
#[derive(Clone, Debug, PartialEq)]
pub enum RenderedCollection {
    /// 按合并视图里的数组渲染：条目来自组件 state 或 field store。
    View,
    /// 合并视图里没有数组，按声明值渲染；这组值同时是提交面上的取值。
    Declared(Vec<Value>),
    /// 计数字段展示的当前值（向导的当前步、月历的当前月序号）与它依据的合并视图取值 `read`。
    /// `$field.next` 与 `$field.prev` 在 `read` 未变时从 `shown` 起算。
    Cursor { shown: i64, read: Option<Value> },
    /// 集合里每个可复制条目（键取 `item_keys`）在页面上渲染过的相对字段路径，
    /// 登记在 `{集合路径}:copy` 下；`$field.duplicate` 只复制这些路径，`""` 表示整条。
    Copies(BTreeMap<String, Vec<String>>),
    /// 整组选项控件这次渲染出的全部选项取值，登记在 `{字段路径}:options` 下；该字段的整值写入只替换这些取值。
    Options(Vec<Value>),
    /// 组合字段这次按禁用或只读渲染，登记在 `{字段路径}:locked` 下；落在这条路径上或其下的写入都不落地。
    Locked,
}

/// `Copies` 登记所在的路径后缀。
pub(crate) const COPIES_SUFFIX: &str = ":copy";
/// `Options` 登记所在的路径后缀。
pub(crate) const OPTIONS_SUFFIX: &str = ":options";
/// `Locked` 登记所在的路径后缀。
pub(crate) const LOCKED_SUFFIX: &str = ":locked";

pub type RenderedCollections = BTreeMap<String, RenderedCollection>;

thread_local! {
    static RENDERED: RefCell<Option<RenderedCollections>> = const { RefCell::new(None) };
}

/// 嵌套调用保存并还原外层收集器，内层登记同时冒泡到外层。
pub(crate) fn collect<R>(render: impl FnOnce() -> R) -> (R, RenderedCollections) {
    let mut restore = Restore(Some(
        RENDERED.with(|cell| cell.borrow_mut().replace(BTreeMap::new())),
    ));
    let rendered = render();
    let previous = restore.0.take().flatten();
    let collected = RENDERED
        .with(|cell| std::mem::replace(&mut *cell.borrow_mut(), previous))
        .unwrap_or_default();
    for (path, collection) in &collected {
        register(path, collection.clone());
    }
    (rendered, collected)
}

/// 渲染 panic 时还原外层收集器，否则本线程后续渲染会一直往残留的收集器里登记。
struct Restore(Option<Option<RenderedCollections>>);

impl Drop for Restore {
    fn drop(&mut self) {
        if let Some(previous) = self.0.take() {
            RENDERED.with(|cell| *cell.borrow_mut() = previous);
        }
    }
}

/// 集合按合并视图里 `path` 上的数组渲染。
pub fn show(path: &str) {
    register(path, RenderedCollection::View);
}

/// 集合按声明值渲染。
pub fn declare(path: &str, items: Vec<Value>) {
    register(path, RenderedCollection::Declared(items));
}

/// 计数字段按 `shown` 展示，`read` 是渲染时从合并视图读到的取值。
pub fn cursor(path: &str, shown: i64, read: Option<Value>) {
    register(path, RenderedCollection::Cursor { shown, read });
}

/// 集合 `path` 里身份为 `key` 的条目可以复制，`fields` 是它这次渲染过的相对字段路径。
pub fn copyable(path: &str, key: &str, fields: Vec<String>) {
    RENDERED.with(|cell| {
        if let Some(rendered) = cell.borrow_mut().as_mut() {
            let entry = rendered
                .entry(format!("{path}{COPIES_SUFFIX}"))
                .or_insert_with(|| RenderedCollection::Copies(BTreeMap::new()));
            if let RenderedCollection::Copies(items) = entry {
                items.insert(key.to_string(), fields);
            }
        }
    });
}

/// 字段 `path` 按整组选项渲染，`values` 是页面上渲染出的全部选项取值。
pub fn options(path: &str, values: Vec<Value>) {
    register(
        &format!("{path}{OPTIONS_SUFFIX}"),
        RenderedCollection::Options(values),
    );
}

/// 组合字段 `path` 按禁用或只读渲染，页面上没有它的集合按钮与可编辑子控件。
pub fn lock(path: &str) {
    register(
        &format!("{path}{LOCKED_SUFFIX}"),
        RenderedCollection::Locked,
    );
}

/// 本次渲染里已按声明值登记在 `path` 的集合。
pub(super) fn declared(path: &str) -> Option<Vec<Value>> {
    RENDERED.with(|cell| match cell.borrow().as_ref()?.get(path)? {
        RenderedCollection::Declared(items) => Some(items.clone()),
        _ => None,
    })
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

    #[test]
    fn a_panicking_render_restores_the_outer_collector() {
        let ((), outer) = collect(|| {
            let unwound = std::panic::catch_unwind(|| {
                collect(|| {
                    show("inner");
                    panic!("render failed");
                })
            });
            assert!(unwound.is_err());
            show("after");
        });
        assert_eq!(outer.keys().collect::<Vec<_>>(), ["after"]);
    }
}
