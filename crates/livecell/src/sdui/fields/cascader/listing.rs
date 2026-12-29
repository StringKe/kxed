//! Cascader 浮层里的选项列表：按展开路径逐列浏览，或在有搜索词时平铺匹配的整条路径。

use super::checked::Mark;
use super::render::View;
use super::tree::{self, Node, Path};
use crate::sdui::fields::autocomplete::listbox;
use crate::sdui::schema::ElementKind;
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr, view};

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
    let columns_class = COLUMNS.default_classes();
    let active_ref = active.as_slice();
    sink.render(view! {
        <div class=columns_class>
            {Lazy::new(|s: &mut RenderSink<'_>| {
                render_column(view, &[], None, &view.roots, active_ref, 0, s);
                let mut level = view.roots.as_slice();
                let mut pending = false;
                for (depth, segment) in active_ref.iter().enumerate() {
                    let Some(node) = level.iter().find(|node| &node.value == segment) else {
                        break;
                    };
                    if node.children.is_empty() {
                        pending = node.lazy;
                        break;
                    }
                    render_column(
                        view,
                        &active_ref[..=depth],
                        Some(&node.label),
                        &node.children,
                        active_ref,
                        depth + 1,
                        s,
                    );
                    level = &node.children;
                }
                if pending {
                    listbox::status(&view.cascader.texts.loading_message.get(&view.ctx), s);
                }
            })}
        </div>
    });
    view.roots.is_empty()
}

fn render_column(
    view: &View<'_>,
    prefix: &[String],
    parent: Option<&str>,
    nodes: &[Node],
    active: &[String],
    depth: usize,
    sink: &mut RenderSink<'_>,
) {
    let list_id = format!("{}-{depth}", view.popup_id);
    let list_class = listbox::LIST.default_classes();
    // 子列用上级选项的名字，读屏才知道这一列是谁的下级。
    let aria_label = match parent {
        Some(parent) => parent.to_string(),
        None => view.ctx.sdui_with(
            "sdui-cascader-level",
            &[("level", ((depth + 1) as f64).into())],
        ),
    };
    let multiselectable = view.multiple.to_string();
    let list_id_ref = list_id.as_str();
    sink.render(view! {
        <ul
            id=list_id_ref
            class=list_class
            role="listbox"
            aria-label=aria_label.as_str()
            aria-multiselectable=multiselectable.as_str()
        >
            {Lazy::new(|s: &mut RenderSink<'_>| {
                for (index, node) in nodes.iter().enumerate() {
                    let mut path = prefix.to_vec();
                    path.push(node.value.clone());
                    let expanded =
                        node.is_expandable() && active.get(..path.len()) == Some(path.as_slice());
                    let id = listbox::option_id(list_id_ref, index);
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
            })}
        </ul>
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
    let list_class = listbox::LIST.default_classes();
    let aria_label = view.ctx.sdui("sdui-cascader-search-results");
    let multiselectable = view.multiple.to_string();
    let list_id_ref = list_id.as_str();
    let matches_ref = matches.as_slice();
    sink.render(view! {
        <ul
            id=list_id_ref
            class=list_class
            role="listbox"
            aria-label=aria_label.as_str()
            aria-multiselectable=multiselectable.as_str()
            data-kxed-results=""
        >
            {Lazy::new(|s: &mut RenderSink<'_>| {
                for (index, (path, nodes, label)) in matches_ref.iter().enumerate() {
                    let id = listbox::option_id(list_id_ref, index);
                    match nodes.last() {
                        Some(node) if nodes.iter().all(|node| !node.disabled) => {
                            render_option(view, id, path, node, label, Placement::Search, s);
                        }
                        _ => render_option_disabled(id, path, label, s),
                    }
                }
            })}
        </ul>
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
    let check_ref = check_attrs.as_ref();
    let chevron_class = CHEVRON.default_classes();
    // option 不支持 aria-expanded：有下级与已展开写进箭头的名称，随选项名一起读出。
    let branch_label = view.ctx.sdui(match placement {
        Placement::Column { expanded: true } => "sdui-cascader-expanded",
        _ => "sdui-cascader-has-children",
    });
    let branch_label = branch_label.as_str();
    sink.render(view! {
        <li ..item_attrs>
            @match check_ref {
                Some(check) => { <span ..check></span> },
                None => {},
            }
            <span>{label}</span>
            @if expandable {
                <span class=chevron_class role="img" aria-label=branch_label>
                    {Lazy::new(|s: &mut RenderSink<'_>| crate::sdui::icons::chevron_right().render_to(s))}
                </span>
            }
        </li>
    });
}

fn render_option_disabled(id: String, path: &Path, label: &str, sink: &mut RenderSink<'_>) {
    let class = listbox::OPTION.default_classes();
    let key = format!("cascader-disabled:{}", path.join("/"));
    sink.render(view! {
        <li
            id=id.as_str()
            class=class
            role="option"
            aria-selected="false"
            aria-disabled="true"
            data-livecell-key=key.as_str()
        >
            {label}
        </li>
    });
}
