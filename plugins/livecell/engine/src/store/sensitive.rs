//! 敏感字段既不产出 `data-livecell-restore`，其 store 路径也从 page root 快照里剔除。
//! 登记走 thread-local 而不是 RenderContext 的额外参数：渲染是同步调用树，字段在树的
//! 任意深度都能标记，而快照序列化紧跟在同一次渲染之后。

use std::cell::RefCell;

thread_local! {
    static SENSITIVE: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

/// 在一次页面渲染期间收集敏感字段路径。嵌套调用保存并还原外层收集器，
/// 内层标记同时冒泡到外层，slot 与子组件因此不会漏掉。
pub(crate) fn collect<R>(render: impl FnOnce() -> R) -> (R, Vec<String>) {
    let mut restore = Restore(Some(
        SENSITIVE.with(|cell| cell.borrow_mut().replace(Vec::new())),
    ));
    let rendered = render();
    let previous = restore.0.take().flatten();
    let collected = SENSITIVE
        .with(|cell| std::mem::replace(&mut *cell.borrow_mut(), previous))
        .unwrap_or_default();
    for path in &collected {
        mark(path);
    }
    (rendered, collected)
}

/// 渲染 panic 时还原外层收集器，否则本线程后续渲染会一直往残留的收集器里追加。
struct Restore(Option<Option<Vec<String>>>);

impl Drop for Restore {
    fn drop(&mut self) {
        if let Some(previous) = self.0.take() {
            SENSITIVE.with(|cell| *cell.borrow_mut() = previous);
        }
    }
}

pub fn mark(path: &str) {
    SENSITIVE.with(|cell| {
        if let Some(paths) = cell.borrow_mut().as_mut() {
            if !paths.iter().any(|known| known == path) {
                paths.push(path.to_string());
            }
        }
    });
}

/// 从 store 快照里剔除敏感路径。返回 None 表示无需改写，调用方直接用原值。
pub(crate) fn redact(store: &serde_json::Value, paths: &[String]) -> Option<serde_json::Value> {
    if paths.is_empty() {
        return None;
    }
    let mut redacted = store.clone();
    let mut changed = false;
    for path in paths {
        changed |= remove_path(&mut redacted, path);
    }
    changed.then_some(redacted)
}

fn remove_path(value: &mut serde_json::Value, path: &str) -> bool {
    let Some((head, rest)) = path.split_once('.') else {
        return remove_leaf(value, path);
    };
    child_mut(value, head).is_some_and(|nested| remove_path(nested, rest))
}

/// Repeater 与 Builder 的 item 作用域把敏感字段限定成 `members.0.password`，
/// 只走对象的剔除会在数组这一层停下并把明文留在快照里。
fn child_mut<'a>(
    value: &'a mut serde_json::Value,
    segment: &str,
) -> Option<&'a mut serde_json::Value> {
    match value {
        serde_json::Value::Object(map) => map.get_mut(segment),
        serde_json::Value::Array(items) => {
            let index = super::budget::index(segment)?;
            items.get_mut(index)
        }
        _ => None,
    }
}

/// 数组元素用 Null 占位而不是 remove：整体前移会让后续下标与客户端 DOM 的 index 语义脱节。
fn remove_leaf(value: &mut serde_json::Value, segment: &str) -> bool {
    match value {
        serde_json::Value::Object(map) => map.remove(segment).is_some(),
        serde_json::Value::Array(items) => match super::budget::index(segment) {
            Some(index) if index < items.len() && !items[index].is_null() => {
                items[index] = serde_json::Value::Null;
                true
            }
            _ => false,
        },
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_marks_bubble_up_and_the_outer_collector_is_restored() {
        let ((), outer) = collect(|| {
            mark("token");
            let ((), inner) = collect(|| mark("profile.password"));
            assert_eq!(inner, vec!["profile.password".to_string()]);
        });
        assert_eq!(outer, vec!["token", "profile.password"]);
        // 收集器退出后标记不再累积。
        mark("leaked");
        let ((), empty) = collect(|| ());
        assert!(empty.is_empty());
    }

    #[test]
    fn a_panicking_render_restores_the_outer_collector() {
        let ((), outer) = collect(|| {
            let unwound = std::panic::catch_unwind(|| {
                collect(|| {
                    mark("inner");
                    panic!("render failed");
                })
            });
            assert!(unwound.is_err());
            mark("after");
        });
        assert_eq!(outer, vec!["after"]);
    }

    #[test]
    fn redaction_drops_only_the_marked_paths() {
        let store = serde_json::json!({"name": "alice", "password": "secret", "profile": {"pin": "1234", "city": "hz"}});
        let redacted = redact(&store, &["password".to_string(), "profile.pin".to_string()])
            .expect("marked paths are present");
        assert_eq!(
            redacted,
            serde_json::json!({"name": "alice", "profile": {"city": "hz"}})
        );
        assert!(redact(&store, &[]).is_none());
        assert!(redact(&store, &["absent".to_string()]).is_none());
    }
}
