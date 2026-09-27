//! 集合字段在 store 与组件 state 都没有取值时渲染的是声明值。渲染期把这份声明值按路径登记，
//! runtime 在第一次 `$field.*` 或下标写入前据此物化，增删才落在用户看到的那组条目上。
//! 登记走 thread-local，理由与敏感字段标记相同：字段可能位于渲染树的任意深度。

use serde_json::Value;
use std::cell::RefCell;
use std::collections::BTreeMap;

pub type DeclaredCollections = BTreeMap<String, Vec<Value>>;

thread_local! {
    static DECLARED: RefCell<Option<DeclaredCollections>> = const { RefCell::new(None) };
}

/// 嵌套调用保存并还原外层收集器，内层登记同时冒泡到外层。
pub(crate) fn collect<R>(render: impl FnOnce() -> R) -> (R, DeclaredCollections) {
    let previous = DECLARED.with(|cell| cell.borrow_mut().replace(BTreeMap::new()));
    let rendered = render();
    let collected = DECLARED
        .with(|cell| std::mem::replace(&mut *cell.borrow_mut(), previous))
        .unwrap_or_default();
    for (path, items) in &collected {
        declare(path, items.clone());
    }
    (rendered, collected)
}

pub fn declare(path: &str, items: Vec<Value>) {
    DECLARED.with(|cell| {
        if let Some(declared) = cell.borrow_mut().as_mut() {
            declared.insert(path.to_string(), items);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn declarations_bubble_up_and_are_dropped_outside_a_render() {
        let ((), outer) = collect(|| {
            declare("tags", vec![json!("a")]);
            let ((), inner) = collect(|| declare("rows", vec![json!({"id": "1"})]));
            assert_eq!(inner.len(), 1);
        });
        assert_eq!(outer.get("tags"), Some(&vec![json!("a")]));
        assert_eq!(outer.get("rows"), Some(&vec![json!({"id": "1"})]));
        declare("leaked", Vec::new());
        let ((), empty) = collect(|| ());
        assert!(empty.is_empty());
    }
}
