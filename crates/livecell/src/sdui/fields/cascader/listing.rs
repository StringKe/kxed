//! Cascader 浮层里的选项列表：按展开路径逐列浏览，或在有搜索词时平铺匹配的整条路径。

use super::checked::Mark;
use super::render::View;
use super::tree::{self, Node, Path};
use crate::sdui::fields::autocomplete::listbox;
use crate::sdui::schema::ElementKind;
use crate::sdui::{write_el, AttrBag, AttrBagExt, RenderSink, RenderSsr};

const COLUMNS: ElementKind = ElementKind::new("kxed-cascader-columns");
const CHEVRON: ElementKind = ElementKind::new("kxed-cascader-chevron");
const CHECK: ElementKind = ElementKind::new("kxed-cascader-check");

/// 展开路径取 `{name}:active`，没有时单选沿当前值展开。展开到尚未加载子级的节点时补一条加载提示。
pub(super) fn render_columns(view: &View<'_>, name: &str, sink: &mut RenderSink<'_>) -> bool {
    let active = match view.ctx.get(&format!("{name}:active")) {
        Some(value) => tree::parse_path(value).unwrap_or_default(),
        None if !view.multiple => view.paths.first().cloned().unwrap_or_default(),
        None => Vec::new(),
    };
    let attrs = AttrBag::new().class(COLUMNS.default_classes());
    write_el(sink, "div", &attrs, |s| {
        render_column(view, &[], &view.roots, &active, 0, s);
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
            render_column(
                view,
                &active[..=depth],
                &node.children,
                &active,
                depth + 1,
                s,
            );
            level = &node.children;
        }
        if pending {
            listbox::status(&view.cascader.texts.loading_message.get(&view.ctx), s);
        }
    });
    view.roots.is_empty()
}

fn render_column(
    view: &View<'_>,
    prefix: &[String],
    nodes: &[Node],
    active: &[String],
    depth: usize,
    sink: &mut RenderSink<'_>,
) {
    let list_id = format!("{}-{depth}", view.popup_id);
    let ul_attrs = AttrBag::new()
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
        .aria("multiselectable", view.multiple.to_string());
    write_el(sink, "ul", &ul_attrs, |s| {
        for (index, node) in nodes.iter().enumerate() {
            let mut path = prefix.to_vec();
            path.push(node.value.clone());
            let expanded = active.get(..path.len()) == Some(path.as_slice());
            let id = listbox::option_id(&list_id, index);
            if node.disabled {
                render_option_disabled(id, &path, &node.label, s);
            } else {
                render_option(
                    view,
                    id,
                    &path,
                    node,
                    &node.label,
                    Placement::Column { expanded },
                    s,
                );
            }
        }
    });
}

pub(super) fn render_search_results(
    view: &View<'_>,
    search: &str,
    sink: &mut RenderSink<'_>,
) -> bool {
    let needle = search.trim().to_lowercase();
    let separator = view.cascader.separator.get(&view.ctx);
    let list_id = format!("{}-search", view.popup_id);
    let parents = view.multiple || view.change_on_select;
    let matches: Vec<_> = tree::flatten(&view.roots, parents)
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
        .collect();
    let empty = matches.is_empty();
    let ul_attrs = AttrBag::new()
        .id(&list_id)
        .class(listbox::LIST.default_classes())
        .role("listbox")
        .aria("label", view.ctx.sdui("sdui-cascader-search-results"))
        .aria("multiselectable", view.multiple.to_string());
    write_el(sink, "ul", &ul_attrs, |s| {
        for (index, (path, nodes, label)) in matches.into_iter().enumerate() {
            let id = listbox::option_id(&list_id, index);
            match nodes.last() {
                Some(node) if nodes.iter().all(|node| !node.disabled) => {
                    render_option(view, id, &path, node, &label, Placement::Search, s);
                }
                _ => render_option_disabled(id, &path, &label, s),
            }
        }
    });
    empty
}

/// 选项出现的位置：逐列浏览时非末级只展开，搜索结果是平铺的整条路径，点击即选中。
#[derive(Clone, Copy)]
enum Placement {
    Column { expanded: bool },
    Search,
}

/// 一条选项。单选时末级（或 `change_on_select` 下任意一级）点击即选中；多选时勾选标记带切换后的完整值，末级点击整行等同勾选，非末级点击整行只展开。
fn render_option(
    view: &View<'_>,
    id: String,
    path: &Path,
    node: &Node,
    label: &str,
    placement: Placement,
    sink: &mut RenderSink<'_>,
) {
    let path_json = serde_json::to_string(path).expect("cascader path serializes");
    let flat = matches!(placement, Placement::Search);
    let mut item_attrs = AttrBag::new()
        .id(id)
        .class(listbox::OPTION.default_classes())
        .role("option")
        .data(
            "livecell-key",
            format!("cascader:{}:{}", view.popup_id, path.join("/")),
        )
        .data("kxed-path", &path_json);
    if let Placement::Column { expanded: true } = placement {
        item_attrs = item_attrs.data("kxed-expanded", "");
    }
    let check_attrs = match &view.checked {
        Some(checked) => {
            let mark = checked.mark(path);
            let next = serde_json::to_string(&checked.toggled(path, view.cascader.strategy))
                .expect("cascader value serializes");
            item_attrs = item_attrs
                .aria("selected", (mark == Mark::Checked).to_string())
                .aria("checked", mark.aria());
            if node.is_leaf() || flat {
                item_attrs = item_attrs.data("kxed-pick", &next);
            }
            Some(
                AttrBag::new()
                    .class(CHECK.default_classes())
                    .aria("hidden", "true")
                    .data("kxed-check", next)
                    .data("kxed-mark", mark.aria()),
            )
        }
        None => {
            let selected = view.paths.first() == Some(path);
            item_attrs = item_attrs.aria("selected", selected.to_string());
            if node.is_leaf() || view.change_on_select || flat {
                item_attrs = item_attrs.data("kxed-pick", &path_json);
            }
            if node.is_leaf() || flat {
                item_attrs = item_attrs.data("kxed-close", "");
            }
            None
        }
    };
    let expandable = node.is_expandable() && !flat;
    if expandable {
        item_attrs = item_attrs.data("kxed-expand", "");
    }
    write_el(sink, "li", &item_attrs, |s| {
        if let Some(check) = &check_attrs {
            write_el(s, "span", check, |_| {});
        }
        write_el(s, "span", &AttrBag::new(), |s2| s2.buf.push_escaped(label));
        if expandable {
            let chevron_attrs = AttrBag::new()
                .class(CHEVRON.default_classes())
                .aria("hidden", "true");
            write_el(s, "span", &chevron_attrs, |s2| {
                crate::sdui::icons::chevron_right().render_to(s2);
            });
        }
    });
}

fn render_option_disabled(id: String, path: &Path, label: &str, sink: &mut RenderSink<'_>) {
    let attrs = AttrBag::new()
        .id(id)
        .class(listbox::OPTION.default_classes())
        .role("option")
        .aria("selected", "false")
        .aria("disabled", "true")
        .data(
            "livecell-key",
            format!("cascader-disabled:{}", path.join("/")),
        );
    write_el(sink, "li", &attrs, |s| s.buf.push_escaped(label));
}
