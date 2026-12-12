//! 单个 `role="treeitem"` 的渲染。展开钮、勾选框与文案是不可聚焦的 span，点击走 livecell call；键盘焦点只落在 treeitem 上，roving tabindex 由服务端给出初始落点。

use super::TreeMarkup;
use crate::sdui::tree::index::TreeIndex;
use crate::sdui::tree::node::TreeNode;
use crate::sdui::tree::search::TreeFilter;
use crate::sdui::{ElementKind, RenderSink, RenderSsr};

pub(super) struct Walk<'a> {
    pub markup: &'a TreeMarkup<'a>,
    pub filter: Option<&'a TreeFilter>,
    pub focus: Option<&'a str>,
}

impl Walk<'_> {
    pub fn nodes(
        &self,
        nodes: &[TreeNode],
        level: usize,
        under_match: bool,
        sink: &mut RenderSink<'_>,
    ) {
        let shown: Vec<&TreeNode> = nodes
            .iter()
            .filter(|node| {
                self.filter
                    .is_none_or(|filter| filter.shows(&node.id, under_match))
            })
            .collect();
        let size = shown.len();
        for (position, node) in shown.into_iter().enumerate() {
            self.item(node, level, position + 1, size, under_match, sink);
        }
    }

    fn item(
        &self,
        node: &TreeNode,
        level: usize,
        position: usize,
        size: usize,
        under_match: bool,
        sink: &mut RenderSink<'_>,
    ) {
        let markup = self.markup;
        let view = &markup.view;
        let state = markup.state;
        let matched = self.filter.is_some_and(|filter| filter.is_match(&node.id));
        let open = is_open(node, markup, self.filter);
        sink.buf.push_static("<li class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::TREE_ITEM.default_classes());
        sink.buf
            .push_static("\" role=\"treeitem\" data-livecell-key=\"tree:");
        sink.buf.push_attr_escaped(&state.field_root());
        sink.buf.push_static(":");
        sink.buf.push_attr_escaped(&node.id);
        sink.buf.push_static("\" data-kxed-tree-id=\"");
        sink.buf.push_attr_escaped(&node.id);
        sink.buf.push_static("\" aria-level=\"");
        sink.buf.push_usize(level);
        sink.buf.push_static("\" aria-setsize=\"");
        sink.buf.push_usize(size);
        sink.buf.push_static("\" aria-posinset=\"");
        sink.buf.push_usize(position);
        sink.buf.push_static("\" tabindex=\"");
        sink.buf.push_static(if self.focus == Some(node.id.as_str()) {
            "0"
        } else {
            "-1"
        });
        sink.buf.push_static("\"");
        if node.is_expandable() {
            sink.buf.push_static(" aria-expanded=\"");
            sink.buf.push_static(if open { "true" } else { "false" });
            sink.buf.push_static("\"");
        }
        if state.is_selectable() {
            sink.buf.push_static(" aria-selected=\"");
            sink.buf.push_static(if view.selected.contains(&node.id) {
                "true"
            } else {
                "false"
            });
            sink.buf.push_static("\"");
        }
        if state.is_checkable() {
            sink.buf.push_static(" aria-checked=\"");
            sink.buf.push_static(check_value(markup, &node.id));
            sink.buf.push_static("\"");
        }
        if node.disabled {
            sink.buf.push_static(" aria-disabled=\"true\"");
        } else if markup.interactive && state.is_draggable() {
            sink.buf.push_static(" draggable=\"true\"");
        }
        if matched {
            sink.buf.push_static(" data-kxed-tree-match=\"true\"");
        }
        sink.buf.push_static(">");
        self.row(node, open, sink);
        if let Some(error) = state.error(&node.id) {
            sink.buf.push_static("<p class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::TREE_ERROR.default_classes());
            sink.buf.push_static("\" role=\"alert\">");
            sink.buf.push_escaped(error);
            sink.buf.push_static("</p>");
        }
        if open {
            let children = node.children.as_deref().unwrap_or_default();
            sink.buf.push_static("<ul class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::TREE_GROUP.default_classes());
            sink.buf.push_static("\" role=\"group\">");
            self.nodes(children, level + 1, under_match || matched, sink);
            sink.buf.push_static("</ul>");
        }
        sink.buf.push_static("</li>");
    }

    fn row(&self, node: &TreeNode, open: bool, sink: &mut RenderSink<'_>) {
        let markup = self.markup;
        let state = markup.state;
        let enabled = markup.interactive && !node.disabled;
        let params = serde_json::to_string(&[node.id.as_str()]).expect("tree node id serializes");
        sink.buf.push_static("<div class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::TREE_ROW.default_classes());
        sink.buf.push_static("\"><span class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::TREE_TOGGLE.default_classes());
        sink.buf.push_static("\" data-state=\"");
        if node.is_expandable() {
            sink.buf.push_static(if open { "open" } else { "closed" });
            sink.buf.push_static("\"");
            if markup.interactive {
                sink.buf.push_static(" data-livecell-click=\"");
                sink.buf.push_attr_escaped(&state.action("toggle"));
                sink.buf.push_static("\" data-livecell-params=\"");
                sink.buf.push_attr_escaped(&params);
                sink.buf.push_static("\"");
            }
        } else {
            sink.buf.push_static("leaf\"");
        }
        sink.buf.push_static("></span>");
        if state.is_checkable() {
            sink.buf.push_static("<span class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::TREE_CHECKBOX.default_classes());
            sink.buf.push_static("\" data-state=\"");
            sink.buf.push_static(check_value(markup, &node.id));
            sink.buf.push_static("\"");
            if enabled {
                sink.buf.push_static(" data-livecell-click=\"");
                sink.buf.push_attr_escaped(&state.action("check"));
                sink.buf.push_static("\" data-livecell-params=\"");
                sink.buf.push_attr_escaped(&params);
                sink.buf.push_static("\"");
            }
            sink.buf.push_static("></span>");
        }
        if markup.show_icon {
            if let Some(icon) = &node.icon {
                sink.buf.push_static("<span class=\"");
                sink.buf
                    .push_attr_escaped(ElementKind::TREE_ICON.default_classes());
                sink.buf.push_static("\">");
                icon.render_to(sink);
                sink.buf.push_static("</span>");
            }
        }
        let selects = enabled && (state.is_selectable() || state.is_checkable());
        let operation = if state.is_selectable() {
            "select"
        } else {
            "check"
        };
        sink.buf.push_static("<span class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::TREE_LABEL.default_classes());
        sink.buf.push_static("\"");
        if selects {
            sink.buf.push_static(" data-livecell-click=\"");
            sink.buf.push_attr_escaped(&state.action(operation));
            sink.buf.push_static("\" data-livecell-params=\"");
            sink.buf.push_attr_escaped(&params);
            sink.buf.push_static("\"");
            if markup.close_on_select {
                sink.buf.push_static(" x-on:click=\"open = false\"");
            }
        }
        sink.buf.push_static(">");
        match self.filter {
            Some(filter) => filter.highlight(&node.label, sink.buf),
            None => sink.buf.push_escaped(&node.label),
        }
        sink.buf.push_static("</span></div>");
    }
}

fn check_value(markup: &TreeMarkup<'_>, id: &str) -> &'static str {
    let check = &markup.view.check;
    if check.checked.contains(id) {
        "true"
    } else if check.half.contains(id) {
        "mixed"
    } else {
        "false"
    }
}

/// 展开态：用户展开过或搜索命中需要打开，且子节点已经取回并非空。
fn is_open(node: &TreeNode, markup: &TreeMarkup<'_>, filter: Option<&TreeFilter>) -> bool {
    let has_children = node
        .children
        .as_ref()
        .is_some_and(|children| !children.is_empty());
    has_children
        && (markup.view.expanded.contains(&node.id)
            || filter.is_some_and(|filter| filter.opens(&node.id)))
}

/// 初始焦点：最近操作过的节点，其次第一个已选或已勾选节点，都不在页面上时取第一个显示的根节点。
pub(super) fn focus_id(
    markup: &TreeMarkup<'_>,
    index: &TreeIndex,
    filter: Option<&TreeFilter>,
) -> Option<String> {
    let view = &markup.view;
    let preferred = markup
        .state
        .active()
        .map(str::to_string)
        .into_iter()
        .chain(index.known(view.selected.iter().cloned()))
        .chain(index.known(view.check.checked.iter().cloned()));
    for id in preferred {
        if is_rendered(&id, markup, index, filter) {
            return Some(id);
        }
    }
    markup
        .state
        .nodes()
        .iter()
        .find(|node| filter.is_none_or(|filter| filter.shows(&node.id, false)))
        .map(|node| node.id.clone())
}

fn is_rendered(
    id: &str,
    markup: &TreeMarkup<'_>,
    index: &TreeIndex,
    filter: Option<&TreeFilter>,
) -> bool {
    if !index.contains(id) {
        return false;
    }
    let ancestors = index.ancestors(id);
    let under_match =
        filter.is_some_and(|filter| ancestors.iter().any(|ancestor| filter.is_match(ancestor)));
    if filter.is_some_and(|filter| !filter.shows(id, under_match)) {
        return false;
    }
    ancestors.iter().all(|ancestor| {
        markup.view.expanded.contains(ancestor)
            || filter.is_some_and(|filter| filter.opens(ancestor))
    })
}
