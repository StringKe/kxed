//! 渲染期算出哪些选择类字段可以只在浏览器里改值：表单宿主提名字段，schema 求值读到的路径同时记下，两边相减就是没有联动的字段。
//! 每次渲染重算一遍，条件分支换了读取的字段也跟着变。登记走 thread-local，理由与敏感字段标记相同。

use std::cell::RefCell;
use std::collections::BTreeSet;

#[derive(Default)]
struct Scan {
    offered: BTreeSet<String>,
    read: BTreeSet<String>,
}

thread_local! {
    static SCAN: RefCell<Option<Scan>> = const { RefCell::new(None) };
}

/// 嵌套调用保存并还原外层收集器，内层登记同时冒泡到外层。
pub(crate) fn collect<R>(render: impl FnOnce() -> R) -> (R, Vec<String>) {
    let mut restore = Restore(Some(
        SCAN.with(|cell| cell.borrow_mut().replace(Scan::default())),
    ));
    let rendered = render();
    let previous = restore.0.take().flatten();
    let scan = SCAN
        .with(|cell| std::mem::replace(&mut *cell.borrow_mut(), previous))
        .unwrap_or_default();
    let fields = scan
        .offered
        .iter()
        .filter(|field| !scan.read.iter().any(|path| overlaps(path, field)))
        .cloned()
        .collect();
    SCAN.with(|cell| {
        if let Some(outer) = cell.borrow_mut().as_mut() {
            outer.offered.extend(scan.offered);
            outer.read.extend(scan.read);
        }
    });
    (rendered, fields)
}

/// 渲染 panic 时还原外层收集器，否则本线程后续渲染会一直往残留的收集器里登记。
struct Restore(Option<Option<Scan>>);

impl Drop for Restore {
    fn drop(&mut self) {
        if let Some(previous) = self.0.take() {
            SCAN.with(|cell| *cell.borrow_mut() = previous);
        }
    }
}

/// 提名 `path`：它的表单没有服务端变化回调，没有别处读它时改值不必通知服务端。
pub(crate) fn offer(path: &str) {
    SCAN.with(|cell| {
        if let Some(scan) = cell.borrow_mut().as_mut() {
            scan.offered.insert(path.to_string());
        }
    });
}

/// 记下 schema 读过的路径，空串表示读了整份 state。页面渲染之外不求 `path`。
pub(crate) fn read(path: impl FnOnce() -> String) {
    if SCAN.with(|cell| cell.borrow().is_none()) {
        return;
    }
    let path = path();
    SCAN.with(|cell| {
        if let Some(scan) = cell.borrow_mut().as_mut() {
            scan.read.insert(path);
        }
    });
}

fn overlaps(read: &str, field: &str) -> bool {
    let under = |path: &str, root: &str| {
        path.strip_prefix(root)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    };
    read.is_empty() || under(read, field) || under(field, read)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_read_directly_through_a_parent_or_through_a_child_is_not_local() {
        for path in ["", "form", "form.kind", "form.kind.0"] {
            let ((), fields) = collect(|| {
                offer("form.kind");
                read(|| path.to_string());
            });
            assert!(fields.is_empty(), "{path}");
        }
        let ((), fields) = collect(|| {
            offer("form.kind");
            read(|| "form.kinds".to_string());
            read(|| "other".to_string());
        });
        assert_eq!(fields, ["form.kind"]);
    }

    #[test]
    fn inner_registrations_bubble_up_and_nothing_is_kept_outside_a_render() {
        let ((), outer) = collect(|| {
            offer("a");
            let ((), inner) = collect(|| {
                offer("b");
                read(|| "a".to_string());
            });
            assert_eq!(inner, ["b"]);
        });
        assert_eq!(outer, ["b"]);
        offer("leaked");
        read(|| unreachable!("no render is collecting"));
        let ((), empty) = collect(|| ());
        assert!(empty.is_empty());
    }

    #[test]
    fn a_panicking_render_restores_the_outer_collector() {
        let ((), outer) = collect(|| {
            let unwound = std::panic::catch_unwind(|| {
                collect(|| {
                    offer("inner");
                    panic!("render failed");
                })
            });
            assert!(unwound.is_err());
            offer("after");
        });
        assert_eq!(outer, ["after"]);
    }
}
