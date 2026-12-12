//! Cascader 的 HTML。选项上的 `data-kxed-path`、`data-kxed-expand`、`data-kxed-pick` 与 `data-kxed-check` 交给浏览器插件：展开发 `{name}:active` 更新，选中发 `$field.select`，两者在同一个请求里送达。
//! 选中值在服务端按本次渲染的树算好，浏览器不拼数组。

use super::checked::Checked;
use super::listing::{render_columns, render_search_results};
use super::tree::{self, Node, Path};
use super::Cascader;
use crate::sdui::fields::autocomplete::listbox::{self, CLOSE_ON_PICK, POPUP, ROOT, TAG_LIST};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind};
use crate::sdui::{write_el, write_void_el, AttrBag, AttrBagExt, PreparedField, RenderSink};

const PLACEHOLDER: ElementKind = ElementKind::new("kxed-cascader-placeholder");

pub(super) struct Texts {
    pub search_placeholder: Closure<String>,
    pub loading: Closure<bool>,
    pub loading_message: Closure<String>,
    pub empty: Closure<String>,
}

impl Default for Texts {
    fn default() -> Self {
        Self {
            search_placeholder: crate::sdui::i18n::msg("sdui-search"),
            loading: Closure::value(false),
            loading_message: crate::sdui::i18n::msg("sdui-loading"),
            empty: crate::sdui::i18n::msg("sdui-no-options"),
        }
    }
}

/// 一次渲染里各处共用的已求值状态。
pub(super) struct View<'a> {
    pub cascader: &'a Cascader,
    pub ctx: ClosureCtx<'a>,
    pub roots: Vec<Node>,
    pub paths: &'a [Path],
    pub multiple: bool,
    pub change_on_select: bool,
    pub checked: Option<Checked>,
    pub popup_id: String,
    pub search_label: String,
}

pub(super) fn render(
    cascader: &Cascader,
    prepared: &PreparedField<'_>,
    paths: &[Path],
    multiple: bool,
    sink: &mut RenderSink<'_>,
) {
    let ctx = prepared.ctx();
    let name = prepared.name.as_str();
    let target = ctx.item_path(name);
    let interactive = cascader.field.is_interactive(&ctx);
    let roots = cascader.source.roots(&ctx);
    let checked = multiple.then(|| Checked::new(&roots, paths));
    let view = View {
        cascader,
        ctx,
        roots,
        paths,
        multiple,
        change_on_select: cascader.source.change_on_select.get(&ctx),
        checked,
        popup_id: format!("{name}-popup"),
        search_label: prepared.search_label(),
    };
    let list_id = multiple.then(|| listbox::tag_list_id(name));
    let mut root_attrs = AttrBag::new()
        .class(ROOT.default_classes())
        .class("kxed-cascader-root");
    if interactive {
        root_attrs = root_attrs
            .data("livecell-cascader", &target)
            .attr("x-on:click.outside", "open = false")
            .attr("x-on:keydown.escape", "escape($event)");
    }
    let removable = list_id.as_deref().filter(|_| interactive);
    write_el(sink, "div", &root_attrs, |s| {
        if let Some(list_id) = &list_id {
            render_tag_list(&view, list_id, &target, interactive, s);
        }
        render_trigger(&view, prepared, removable, interactive, s);
        if interactive {
            render_popup(&view, name, &target, s);
        }
    });
}

fn display(view: &View<'_>, path: &Path) -> String {
    let labels = tree::labels(&view.roots, path);
    if view.cascader.last_level_only.get(&view.ctx) {
        return labels.last().cloned().unwrap_or_default();
    }
    labels.join(&view.cascader.separator.get(&view.ctx))
}

fn strip_attrs(source: AttrBag, excluded: &[&str]) -> AttrBag {
    let mut attrs = AttrBag::new();
    for (k, v) in source.entries() {
        if excluded.contains(&k.as_str()) {
            continue;
        }
        match v {
            Some(val) => attrs = attrs.attr(k.clone(), val.clone()),
            None => attrs = attrs.bool_attr(k.clone(), true),
        }
    }
    attrs
}

fn render_trigger(
    view: &View<'_>,
    prepared: &PreparedField<'_>,
    list_id: Option<&str>,
    interactive: bool,
    sink: &mut RenderSink<'_>,
) {
    let mut attributes = strip_attrs(
        prepared.control_attributes(),
        &["placeholder", "required", "readonly"],
    );
    attributes = if interactive {
        let attributes = listbox::combobox(attributes, &view.popup_id)
            .attr("x-on:click", "open = !open")
            .attr("x-on:keydown.down.prevent", "open = true");
        match list_id {
            Some(list_id) => attributes.data("livecell-tag-remove", list_id),
            None => attributes,
        }
    } else {
        let readonly = view.cascader.field.readonly.get(&view.ctx);
        attributes
            .role("combobox")
            .aria("expanded", "false")
            .aria("readonly", readonly.to_string())
    };
    attributes = attributes.id(&prepared.name).attr("type", "button");
    write_el(sink, "button", &attributes, |s| {
        match view.paths.first().filter(|_| !view.multiple) {
            Some(path) => {
                let text = display(view, path);
                write_el(s, "span", &AttrBag::new(), |s2| s2.buf.push_escaped(&text));
            }
            None => {
                let placeholder = view
                    .cascader
                    .field
                    .placeholder
                    .as_ref()
                    .map(|text| text.get(&view.ctx))
                    .unwrap_or_else(|| view.ctx.sdui("sdui-select-placeholder"));
                let ph_attrs = AttrBag::new().class(PLACEHOLDER.default_classes());
                write_el(s, "span", &ph_attrs, |s2| s2.buf.push_escaped(&placeholder));
            }
        }
    });
}

/// 多选的已选路径渲染成 `.kxed-tag`，移除按钮带的是去掉这一条之后的完整数组。
fn render_tag_list(
    view: &View<'_>,
    id: &str,
    target: &str,
    interactive: bool,
    sink: &mut RenderSink<'_>,
) {
    let list_attrs = AttrBag::new().id(id).class(TAG_LIST.default_classes());
    write_el(sink, "div", &list_attrs, |s| {
        for path in view.paths {
            let label = display(view, path);
            let tag_attrs = AttrBag::new()
                .class(ElementKind::TAG.default_classes())
                .data(
                    "livecell-key",
                    format!("cascader-tag:{target}:{}", path.join("/")),
                );
            write_el(s, "span", &tag_attrs, |s2| {
                s2.buf.push_escaped(&label);
                if interactive {
                    let rest: Vec<&Path> =
                        view.paths.iter().filter(|other| *other != path).collect();
                    let extra = AttrBag::new()
                        .data("livecell-click", crate::sdui::FIELD_SELECT)
                        .data(
                            "livecell-params",
                            serde_json::to_string(&(target, rest))
                                .expect("cascader tag params serialize"),
                        );
                    listbox::remove_key(
                        view.ctx
                            .sdui_with("sdui-remove-item", &[("item", label.clone().into())]),
                        extra,
                        s2,
                    );
                }
            });
        }
    });
}

fn render_popup(view: &View<'_>, name: &str, target: &str, sink: &mut RenderSink<'_>) {
    let ctx = &view.ctx;
    let search = listbox::store_text(ctx, &format!("{name}:search"));
    let popup_attrs = listbox::slide_motion(AttrBag::new())
        .id(&view.popup_id)
        .class(POPUP.default_classes())
        .class("kxed-cascader-popup")
        .attr("x-show", "open")
        .attr("x-cloak", "")
        .attr("x-on:click", CLOSE_ON_PICK);
    write_el(sink, "div", &popup_attrs, |s| {
        if view.cascader.searchable.get(ctx) {
            let placeholder = view.cascader.texts.search_placeholder.get(ctx);
            let search_attrs = listbox::combobox(AttrBag::new(), &view.popup_id)
                .class(ElementKind::OPTIONS_SEARCH.default_classes())
                .attr("type", "search")
                .attr("value", &search)
                .attr("placeholder", &placeholder)
                .aria("label", &view.search_label)
                .aria("autocomplete", "list")
                .data("livecell-model", format!("field:{target}:search"))
                .data("livecell-events", "input")
                .data(
                    "livecell-debounce",
                    view.cascader
                        .field
                        .debounce
                        .get(ctx)
                        .as_millis()
                        .to_string(),
                );
            write_void_el(s.buf, "input", &search_attrs);
        }
        let empty = if search.trim().is_empty() {
            render_columns(view, name, s)
        } else {
            render_search_results(view, &search, s)
        };
        if view.cascader.texts.loading.get(ctx) {
            listbox::status(&view.cascader.texts.loading_message.get(ctx), s);
        } else if empty {
            listbox::status(&view.cascader.texts.empty.get(ctx), s);
        }
    });
}
