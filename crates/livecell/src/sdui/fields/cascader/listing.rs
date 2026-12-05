//! Cascader 浮层里的选项列表：按展开路径逐列浏览，或在有搜索词时平铺匹配的整条路径。

use super::checked::Mark;
use super::render::View;
use super::tree::{self, Node, Path};
use crate::sdui::fields::autocomplete::listbox;
use crate::sdui::schema::ElementKind;
use crate::sdui::{Html, HtmlDiv, HtmlLi, HtmlSpan, HtmlUl, ToHtml};

const COLUMNS: ElementKind = ElementKind::new("kxed-cascader-columns");
const CHEVRON: ElementKind = ElementKind::new("kxed-cascader-chevron");
const CHECK: ElementKind = ElementKind::new("kxed-cascader-check");

/// 展开路径取 `{name}:active`，没有时单选沿当前值展开。展开到尚未加载子级的节点时补一条加载提示。
pub(super) fn columns(view: &View<'_>, name: &str) -> (Html, bool) {
    let active = match view.ctx.get(&format!("{name}:active")) {
        Some(value) => tree::parse_path(value).unwrap_or_default(),
        None if !view.multiple => view.paths.first().cloned().unwrap_or_default(),
        None => Vec::new(),
    };
    let mut lists = vec![column(view, &[], &view.roots, &active, 0)];
    let mut level = view.roots.as_slice();
    let mut pending = false;
    for (depth, segment) in active.iter().enumerate() {
        let Some(node) = level.iter().find(|node| &node.value == segment) else {
            break;
        };
        if node.children.is_empty() {
            pending = node.lazy;
            break;
        }
        lists.push(column(
            view,
            &active[..=depth],
            &node.children,
            &active,
            depth + 1,
        ));
        level = &node.children;
    }
    let mut body = HtmlDiv::new()
        .class(COLUMNS.default_classes())
        .children(lists);
    if pending {
        body = body.child(listbox::status(
            &view.cascader.texts.loading_message.get(&view.ctx),
        ));
    }
    (body.to_html(), view.roots.is_empty())
}

fn column(
    view: &View<'_>,
    prefix: &[String],
    nodes: &[Node],
    active: &[String],
    depth: usize,
) -> Html {
    let list_id = format!("{}-{depth}", view.popup_id);
    let items = nodes.iter().enumerate().map(|(index, node)| {
        let mut path = prefix.to_vec();
        path.push(node.value.clone());
        let expanded = active.get(..path.len()) == Some(path.as_slice());
        let id = listbox::option_id(&list_id, index);
        if node.disabled {
            option_disabled(id, &path, &node.label)
        } else {
            option(
                view,
                id,
                &path,
                node,
                &node.label,
                Placement::Column { expanded },
            )
        }
    });
    HtmlUl::new()
        .id(&list_id)
        .class(listbox::LIST.default_classes())
        .role("listbox")
        .aria(
            "label",
            view.ctx.sdui_with(
                "sdui-cascader-level",
                &[("level", ((depth + 1) as f64).into())],
            ),
        )
        .aria("multiselectable", view.multiple.to_string())
        .children(items)
        .to_html()
}

pub(super) fn search_results(view: &View<'_>, search: &str) -> (Html, bool) {
    let needle = search.trim().to_lowercase();
    let separator = view.cascader.separator.get(&view.ctx);
    let list_id = format!("{}-search", view.popup_id);
    let parents = view.multiple || view.change_on_select;
    let matches: Vec<Html> = tree::flatten(&view.roots, parents)
        .into_iter()
        .filter_map(|(path, nodes)| {
            let label = nodes
                .iter()
                .map(|node| node.label.as_str())
                .collect::<Vec<_>>()
                .join(&separator);
            label
                .to_lowercase()
                .contains(&needle)
                .then_some((path, nodes, label))
        })
        .take(view.cascader.search_limit.get(&view.ctx))
        .enumerate()
        .map(|(index, (path, nodes, label))| {
            let id = listbox::option_id(&list_id, index);
            match nodes.last() {
                Some(node) if nodes.iter().all(|node| !node.disabled) => {
                    option(view, id, &path, node, &label, Placement::Search)
                }
                _ => option_disabled(id, &path, &label),
            }
        })
        .collect();
    let empty = matches.is_empty();
    let list = HtmlUl::new()
        .id(list_id)
        .class(listbox::LIST.default_classes())
        .role("listbox")
        .aria("label", view.ctx.sdui("sdui-cascader-search-results"))
        .aria("multiselectable", view.multiple.to_string())
        .children(matches);
    (list.to_html(), empty)
}

/// 选项出现的位置：逐列浏览时非末级只展开，搜索结果是平铺的整条路径，点击即选中。
#[derive(Clone, Copy)]
enum Placement {
    Column { expanded: bool },
    Search,
}

/// 一条选项。单选时末级（或 `change_on_select` 下任意一级）点击即选中；多选时勾选标记带切换后的完整值，末级点击整行等同勾选，非末级点击整行只展开。
fn option(
    view: &View<'_>,
    id: String,
    path: &Path,
    node: &Node,
    label: &str,
    placement: Placement,
) -> Html {
    let path_json = serde_json::to_string(path).expect("cascader path serializes");
    let flat = matches!(placement, Placement::Search);
    let mut item = HtmlLi::new()
        .id(id)
        .class(listbox::OPTION.default_classes())
        .role("option")
        .data(
            "livecell-key",
            format!("cascader:{}:{}", view.popup_id, path.join("/")),
        )
        .data("kxed-path", &path_json);
    if let Placement::Column { expanded: true } = placement {
        item = item.data("kxed-expanded", "");
    }
    match &view.checked {
        Some(checked) => {
            let mark = checked.mark(path);
            let next = serde_json::to_string(&checked.toggled(path, view.cascader.strategy))
                .expect("cascader value serializes");
            item = item
                .aria("selected", (mark == Mark::Checked).to_string())
                .aria("checked", mark.aria())
                .child(
                    HtmlSpan::new()
                        .class(CHECK.default_classes())
                        .attr("aria-hidden", "true")
                        .data("kxed-check", &next)
                        .data("kxed-mark", mark.aria()),
                );
            if node.is_leaf() || flat {
                item = item.data("kxed-pick", next);
            }
        }
        None => {
            let selected = view.paths.first() == Some(path);
            item = item.aria("selected", selected.to_string());
            if node.is_leaf() || view.change_on_select || flat {
                item = item.data("kxed-pick", &path_json);
            }
            if node.is_leaf() || flat {
                item = item.data("kxed-close", "");
            }
        }
    }
    item = item.child(HtmlSpan::new().child(Html::text(label)));
    if node.is_expandable() && !flat {
        item = item.data("kxed-expand", "").child(
            HtmlSpan::new()
                .class(CHEVRON.default_classes())
                .attr("aria-hidden", "true")
                .child(crate::sdui::icons::chevron_right()),
        );
    }
    item.to_html()
}

fn option_disabled(id: String, path: &Path, label: &str) -> Html {
    HtmlLi::new()
        .id(id)
        .class(listbox::OPTION.default_classes())
        .role("option")
        .aria("selected", "false")
        .aria("disabled", "true")
        .data(
            "livecell-key",
            format!("cascader-disabled:{}", path.join("/")),
        )
        .child(Html::text(label))
        .to_html()
}
