//! 单个 `role="treeitem"` 的渲染。展开钮、勾选框与文案是不可聚焦的 span，点击走 livecell call；roving tabindex 落在 treeitem 与它的移动按钮上，初始落点由服务端给出。

use super::TreeMarkup;
use super::move_menu::{self, Around};
use crate::sdui::tree::index::TreeIndex;
use crate::sdui::tree::node::TreeNode;
use crate::sdui::tree::search::TreeFilter;
use crate::sdui::{ElementKind, Lazy, RenderSink, RenderSsr, view};

pub(super) struct Walk<'a> {
    pub markup: &'a TreeMarkup<'a>,
    pub filter: Option<&'a TreeFilter>,
    pub focus: Option<&'a str>,
}

impl Walk<'_> {
    pub fn nodes(
        &self,
        nodes: &[TreeNode],
        parent: Option<&str>,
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
        for index in 0..shown.len() {
            self.item(&shown, index, parent, level, under_match, sink);
        }
    }

    fn item(
        &self,
        siblings: &[&TreeNode],
        index: usize,
        parent: Option<&str>,
        level: usize,
        under_match: bool,
        sink: &mut RenderSink<'_>,
    ) {
        let node = siblings[index];
        let markup = self.markup;
        let view = &markup.view;
        let state = markup.state;
        let matched = self.filter.is_some_and(|filter| filter.is_match(&node.id));
        let open = is_open(node, markup, self.filter);
        let item_class = ElementKind::TREE_ITEM.default_classes();
        let livecell_key = format!("tree:{}:{}", state.field_root(), node.id);
        let node_id = node.id.as_str();
        let level_s = level.to_string();
        let size_s = siblings.len().to_string();
        let pos_s = (index + 1).to_string();
        let tabindex = if self.focus == Some(node.id.as_str()) {
            "0"
        } else {
            "-1"
        };
        let aria_expanded = node
            .is_expandable()
            .then_some(if open { "true" } else { "false" });
        let aria_selected = state
            .is_selectable()
            .then_some(if view.selected.contains(&node.id) {
                "true"
            } else {
                "false"
            });
        let aria_checked = state.is_checkable().then(|| check_value(markup, &node.id));
        let aria_disabled = node.disabled.then_some("true");
        let draggable =
            (!node.disabled && markup.interactive && state.is_draggable()).then_some("true");
        let around = draggable.map(|_| Around {
            parent,
            previous: index.checked_sub(1).map(|previous| siblings[previous]),
            next: siblings.get(index + 1).copied(),
        });
        // 行里多了移动按钮，节点名称固定成文案，不把按钮字样读进去。
        let name = draggable.map(|_| node.label.as_str());
        let match_attr = matched.then_some("true");
        let error = state.error(&node.id);
        let error_class = ElementKind::TREE_ERROR.default_classes();
        let group_class = ElementKind::TREE_GROUP.default_classes();
        let children = node.children.as_deref().unwrap_or_default();
        view! {
            <li
                class={item_class}
                role="treeitem"
                data-livecell-key={&livecell_key}
                data-kxed-tree-id={node_id}
                aria-level={&level_s}
                aria-setsize={&size_s}
                aria-posinset={&pos_s}
                tabindex={tabindex}
                aria-expanded={aria_expanded}
                aria-selected={aria_selected}
                aria-checked={aria_checked}
                aria-disabled={aria_disabled}
                draggable={draggable}
                aria-label={name}
                data-kxed-tree-match={match_attr}
            >
                {Lazy::new(|s| self.row(node, open, tabindex, around, s))}
                @if let Some(error) = error {
                    <p class={error_class} role="alert">{error}</p>
                }
                @if open {
                    <ul class={group_class} role="group">
                        {Lazy::new(|s| self.nodes(children, Some(node_id), level + 1, under_match || matched, s))}
                    </ul>
                }
            </li>
        }
        .render_to(sink);
    }

    fn row(
        &self,
        node: &TreeNode,
        open: bool,
        tabindex: &str,
        around: Option<Around<'_>>,
        sink: &mut RenderSink<'_>,
    ) {
        let markup = self.markup;
        let state = markup.state;
        let menu_id = around.map(|_| move_menu::menu_id(&state.field_root(), &node.id));
        let label_id = menu_id.as_ref().map(|id| format!("{id}-label"));
        let enabled = markup.interactive && !node.disabled;
        let params = serde_json::to_string(&[node.id.as_str()]).expect("tree node id serializes");
        let params_ref = params.as_str();
        let row_class = ElementKind::TREE_ROW.default_classes();
        let toggle_class = ElementKind::TREE_TOGGLE.default_classes();
        let toggle_state = if node.is_expandable() {
            if open { "open" } else { "closed" }
        } else {
            "leaf"
        };
        let toggle_click =
            (node.is_expandable() && markup.interactive).then(|| state.action("toggle"));
        let toggle_params = (node.is_expandable() && markup.interactive).then_some(params_ref);

        let checkable = state.is_checkable();
        let checkbox_class = ElementKind::TREE_CHECKBOX.default_classes();
        let checkbox_state = check_value(markup, &node.id);
        let check_click = (checkable && enabled).then(|| state.action("check"));
        let check_click_ref = check_click.as_deref();
        let check_params = (checkable && enabled).then_some(params_ref);

        let icon = if markup.show_icon {
            node.icon.as_ref()
        } else {
            None
        };
        let icon_class = ElementKind::TREE_ICON.default_classes();

        let selects = enabled && (state.is_selectable() || state.is_checkable());
        let operation = if state.is_selectable() {
            "select"
        } else {
            "check"
        };
        let label_class = ElementKind::TREE_LABEL.default_classes();
        let label_click = selects.then(|| state.action(operation));
        let label_params = selects.then_some(params_ref);
        let close_click = (selects && markup.close_on_select).then_some("close()");

        view! {
            <div class={row_class}>
                <span
                    class={toggle_class}
                    data-state={toggle_state}
                    data-livecell-click={toggle_click.as_deref()}
                    data-livecell-params={toggle_params}
                ></span>
                @if checkable {
                    <span
                        class={checkbox_class}
                        data-state={checkbox_state}
                        data-livecell-click={check_click_ref}
                        data-livecell-params={check_params}
                    ></span>
                }
                @if let Some(icon) = icon {
                    <span class={icon_class}>{icon}</span>
                }
                <span
                    id={label_id.as_deref()}
                    class={label_class}
                    data-livecell-click={label_click.as_deref()}
                    data-livecell-params={label_params}
                    x-on:click={close_click}
                >
                    {Lazy::new(|s| match self.filter {
                        Some(filter) => filter.highlight(&node.label, s.buf),
                        None => s.buf.push_escaped(&node.label),
                    })}
                </span>
                {Lazy::new(|s| {
                    if let (Some(around), Some(id)) = (around, menu_id.as_deref()) {
                        move_menu::render(&markup.move_labels, id, tabindex, around, s);
                    }
                })}
            </div>
        }
        .render_to(sink);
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
