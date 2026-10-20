//! 一次渲染内复用的条目身份段。Repeater、Builder 与 KeyValue 的每个子字段都要把途经数组的下标换成身份段，
//! 逐字段现算要扫整个数组；集合渲染条目前按数组建一次索引，换算结果与 `item_path` 逐字节相同。

use super::address::item_path_with;
use super::{get_path, identity, rendered};
use serde_json::Value;

/// SDUI 内部的渲染助手，跨 crate 公开只为 `kxed-livecell-sdui` 使用，应用与自定义字段改用
/// `ClosureCtx::item_path`。页面合并视图里一个数组的条目身份段；`parent` 是外层集合的索引，嵌套集合沿链复用。
#[doc(hidden)]
pub struct ItemPaths<'v> {
    view: &'v Value,
    prefix: String,
    segments: Vec<Option<String>>,
    parent: Option<&'v ItemPaths<'v>>,
}

impl<'v> ItemPaths<'v> {
    /// 为 `view` 里 `prefix`（按位置的路径）上的数组建索引。那里还没有数组时按本次渲染已登记的声明值算，
    /// 所以在集合登记渲染方式之后调用。
    pub fn new(view: &'v Value, prefix: &str, parent: Option<&'v ItemPaths<'v>>) -> Self {
        let segments = match get_path(view, prefix) {
            Some(Value::Array(items)) => identity::item_segments(items),
            None | Some(Value::Null) if !prefix.is_empty() => rendered::declared(prefix)
                .map(|items| identity::item_segments(&items))
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        Self {
            view,
            prefix: prefix.to_string(),
            segments,
            parent,
        }
    }

    /// 同 `store::item_path(view, path)`；途经索引链上的数组时直接取建好的身份段。
    pub fn item_path(&self, path: &str) -> String {
        item_path_with(self.view, path, |prefix, offset| {
            self.indexed(prefix, offset)
        })
    }

    fn indexed(&self, prefix: &str, offset: usize) -> Option<Option<String>> {
        let mut paths = Some(self);
        while let Some(current) = paths {
            if current.prefix == prefix {
                return Some(current.segments.get(offset).cloned().flatten());
            }
            paths = current.parent;
        }
        None
    }
}
