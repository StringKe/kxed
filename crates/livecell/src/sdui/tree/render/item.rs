//! 单个 `role="treeitem"` 的渲染。展开钮、勾选框与文案是不可聚焦的 span，点击走 livecell call；键盘焦点只落在 treeitem 上，roving tabindex 由服务端给出初始落点。

use super::TreeMarkup;
use crate::sdui::tree::index::TreeIndex;
use crate::sdui::tree::node::TreeNode;
use crate::sdui::tree::search::TreeFilter;
use crate::sdui::{ElementKind, Html, HtmlDiv, HtmlLi, HtmlP, HtmlSpan, HtmlUl, ToHtml};

pub(super) struct Walk<'a> {
    pub markup: &'a TreeMarkup<'a>,
    pub filter: Option<&'a TreeFilter>,
    pub focus: Option<&'a str>,
}

impl Walk<'_> {
    pub fn nodes(&self, nodes: &[TreeNode], level: usize, under_match: bool) -> Vec<Html> {
        let shown: Vec<&TreeNode> = nodes
            .iter()
            .filter(|node| {
                self.filter
                    .is_none_or(|filter| filter.shows(&node.id, under_match))
            })
            .collect();
        let size = shown.len();
        shown
            .into_iter()
            .enumerate()
            .map(|(position, node)| self.item(node, level, position + 1, size, under_match))
            .collect()
    }

    fn item(
        &self,
        node: &TreeNode,
        level: usize,
        position: usize,
        size: usize,
        under_match: bool,
    ) -> Html {
        let markup = self.markup;
        let view = &markup.view;
        let state = markup.state;
        let matched = self.filter.is_some_and(|filter| filter.is_match(&node.id));
        let open = is_open(node, markup, self.filter);
        let mut item = HtmlLi::new()
            .class(ElementKind::TREE_ITEM.default_classes())
            .role("treeitem")
            .data(
                "livecell-key",
                format!("tree:{}:{}", state.field_root(), node.id),
            )
            .data("kxed-tree-id", node.id.as_str())
            .aria("level", level.to_string())
            .aria("setsize", size.to_string())
            .aria("posinset", position.to_string())
            .tabindex(if self.focus == Some(node.id.as_str()) {
                0
            } else {
                -1
            });
        if node.is_expandable() {
            item = item.aria("expanded", open.to_string());
        }
        if state.is_selectable() {
            item = item.aria("selected", view.selected.contains(&node.id).to_string());
        }
        if state.is_checkable() {
            item = item.aria("checked", check_value(markup, &node.id));
        }
        if node.disabled {
            item = item.aria("disabled", "true");
        } else if markup.interactive && state.is_draggable() {
            item = item.attr("draggable", "true");
        }
        if matched {
            item = item.data("kxed-tree-match", "true");
        }
        item = item.child(self.row(node, open));
        if let Some(error) = state.error(&node.id) {
            item = item.child(
                HtmlP::new()
                    .class(ElementKind::TREE_ERROR.default_classes())
                    .role("alert")
                    .child(Html::text(error)),
            );
        }
        if open {
            let children = node.children.as_deref().unwrap_or_default();
            let group = HtmlUl::new()
                .class(ElementKind::TREE_GROUP.default_classes())
                .role("group")
                .children(self.nodes(children, level + 1, under_match || matched));
            item = item.child(group);
        }
        item.to_html()
    }

    fn row(&self, node: &TreeNode, open: bool) -> Html {
        let markup = self.markup;
        let state = markup.state;
        let enabled = markup.interactive && !node.disabled;
        let params = serde_json::to_string(&[node.id.as_str()]).expect("tree node id serializes");
        let action = |span: HtmlSpan, operation: &str, allowed: bool| {
            if allowed {
                span.data("livecell-click", state.action(operation))
                    .data("livecell-params", params.clone())
            } else {
                span
            }
        };
        let mut row = HtmlDiv::new().class(ElementKind::TREE_ROW.default_classes());
        let toggle = HtmlSpan::new().class(ElementKind::TREE_TOGGLE.default_classes());
        row = row.child(if node.is_expandable() {
            action(
                toggle.data("state", if open { "open" } else { "closed" }),
                "toggle",
                markup.interactive,
            )
        } else {
            toggle.data("state", "leaf")
        });
        if state.is_checkable() {
            let checkbox = HtmlSpan::new()
                .class(ElementKind::TREE_CHECKBOX.default_classes())
                .data("state", check_value(markup, &node.id));
            row = row.child(action(checkbox, "check", enabled));
        }
        if markup.show_icon {
            if let Some(icon) = &node.icon {
                row = row.child(
                    HtmlSpan::new()
                        .class(ElementKind::TREE_ICON.default_classes())
                        .child(icon.clone()),
                );
            }
        }
        let text = match self.filter {
            Some(filter) => filter.highlight(&node.label),
            None => Html::text(&node.label),
        };
        let selects = enabled && (state.is_selectable() || state.is_checkable());
        let operation = if state.is_selectable() {
            "select"
        } else {
            "check"
        };
        let mut label = action(
            HtmlSpan::new().class(ElementKind::TREE_LABEL.default_classes()),
            operation,
            selects,
        );
        if selects && markup.close_on_select {
            label = label.attr("x-on:click", "open = false");
        }
        row.child(label.child(text)).to_html()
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
