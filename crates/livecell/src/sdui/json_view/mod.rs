//! 只读 JSON 查看器：把任意 `Value` 渲染成可折叠的嵌套列表，每个节点可复制自己的路径。
//! 截断发生在服务端，大对象只写出预算内的节点，页面体积与 morph 成本因此有上限。
//! 折叠用原生 `<details>`，是纯浏览器状态，不回传服务端。

mod column;
mod entry;
mod path;
mod render;
#[cfg(test)]
mod tests;

pub use column::JsonColumn;
pub use entry::JsonEntry;
pub use path::{JsonSegment, json_path_child};
pub use render::render_json;

use crate::sdui::schema::{ClosureCtx, ElementKind};

/// 查看器的样式表，JSON entry、JSON 列与直接调用 `render_json` 共用。
pub(crate) fn json_style() -> crate::sdui::Style {
    crate::sdui::style!(file: "assets/json-view.css")
}

pub const JSON_VIEW: ElementKind = ElementKind::new("kxed-json");
pub const JSON_TREE: ElementKind = ElementKind::new("kxed-json-tree");
pub const JSON_NODE: ElementKind = ElementKind::new("kxed-json-node");
pub const JSON_KEY: ElementKind = ElementKind::new("kxed-json-key");
pub const JSON_META: ElementKind = ElementKind::new("kxed-json-meta");
pub const JSON_NOTE: ElementKind = ElementKind::new("kxed-json-note");
pub const JSON_COPY: ElementKind = ElementKind::new("kxed-json-copy");

/// 查看器的截断预算与文案。四个上限同时生效，任一触发都在原位写出截断说明，而不是静默丢弃：用户能看出这里还有被省略的内容。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsonView {
    /// 超过这一层的容器只写摘要，不展开子节点。
    pub max_depth: usize,
    /// 每个对象或数组最多写出多少个子节点，余下的合成一条「还有 N 项」。
    pub max_items: usize,
    /// 字符串与键按 char 截断的长度。
    pub max_string: usize,
    /// 整棵树最多写出的节点数，防止宽而浅的大对象绕过单层上限。
    pub max_nodes: usize,
    /// 首屏展开到第几层，更深的容器默认收起。
    pub expand_depth: usize,
    /// 是否给每个节点渲染复制路径按钮。
    pub copy_paths: bool,
    /// 以下文案为 `None` 时按 page 的语言取内置文案。带数量的截断说明只取目录里的 `sdui-json-more` 与 `sdui-json-chars`，数量是 `$count` 参数，语序由各语言的条目决定。
    pub label: Option<String>,
    pub copy_label: Option<String>,
    pub truncated_label: Option<String>,
}

impl JsonView {
    pub fn make() -> Self {
        Self {
            max_depth: 8,
            max_items: 50,
            max_string: 200,
            max_nodes: 500,
            expand_depth: 1,
            copy_paths: true,
            label: None,
            copy_label: None,
            truncated_label: None,
        }
    }

    /// 补齐未设置的文案，渲染只读已解析的字符串。
    pub(crate) fn resolve_labels(&self, ctx: &ClosureCtx<'_>) -> Self {
        let pick =
            |text: &Option<String>, key: &str| Some(text.clone().unwrap_or_else(|| ctx.sdui(key)));
        Self {
            label: pick(&self.label, "sdui-json-label"),
            copy_label: pick(&self.copy_label, "sdui-json-copy-path"),
            truncated_label: pick(&self.truncated_label, "sdui-json-truncated"),
            ..self.clone()
        }
    }

    pub fn max_depth(mut self, depth: usize) -> Self {
        self.max_depth = depth;
        self
    }

    pub fn max_items(mut self, items: usize) -> Self {
        self.max_items = items.max(1);
        self
    }

    pub fn max_string(mut self, chars: usize) -> Self {
        self.max_string = chars.max(1);
        self
    }

    pub fn max_nodes(mut self, nodes: usize) -> Self {
        self.max_nodes = nodes.max(1);
        self
    }

    value_builders! {
        expand_depth(depth: usize) => expand_depth = depth;
        without_copy_paths() => copy_paths = false;
        /// 整棵树的可访问名称，同页有多个查看器时用它区分。
        label(label: impl Into<String>) => label = Some(label.into());
        copy_label(label: impl Into<String>) => copy_label = Some(label.into());
        truncated_label(label: impl Into<String>) => truncated_label = Some(label.into());
    }
}

impl Default for JsonView {
    fn default() -> Self {
        Self::make()
    }
}
