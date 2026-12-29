//! Cascader 的 HTML。选项上的 `data-kxed-path`、`data-kxed-expand`、`data-kxed-pick` 与 `data-kxed-check` 交给浏览器插件：展开发 `{name}:active` 更新，选中发 `$field.select`，两者在同一个请求里送达。
//! 选中值在服务端按本次渲染的树算好，浏览器不拼数组。

use super::Cascader;
use super::checked::Checked;
use super::listing::{render_columns, render_search_results};
use super::tree::{self, Node, Path};
use crate::sdui::fields::autocomplete::listbox::{self, CLOSE_ON_PICK, POPUP, ROOT, TAG_LIST};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, Size};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, PreparedField, RenderSink, view};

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
    crate::sdui::bundles::push_form_widgets(sink);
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
            .attr("x-on:click.outside", "close()")
            .attr("x-on:keydown.escape", "escape($event)");
    }
    let removable = list_id.as_deref().filter(|_| interactive);
    let list_id_ref = list_id.as_deref();
    let target_ref = target.as_str();
    let view_ref = &view;
    sink.render(view! {
        <div ..root_attrs>
            @match list_id_ref {
                Some(list_id) => {
                    {Lazy::new(|s: &mut RenderSink<'_>| render_tag_list(view_ref, list_id, target_ref, interactive, s))}
                },
                None => {},
            }
            {Lazy::new(|s: &mut RenderSink<'_>| render_trigger(view_ref, prepared, removable, interactive, s))}
            @if interactive {
                {Lazy::new(|s: &mut RenderSink<'_>| render_popup(view_ref, name, target_ref, s))}
            }
        </div>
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
        // 不带搜索框时焦点留在触发器上，下方向键要能传到 combobox 导航；带搜索框时焦点会移进浮层。
        let open_key = if view.cascader.searchable.get(&view.ctx) {
            "x-on:keydown.down.prevent"
        } else {
            "x-on:keydown.down"
        };
        let attributes = listbox::combobox(attributes, &view.popup_id)
            .attr("x-on:click", "toggle()")
            .attr(open_key, "show()");
        match list_id {
            Some(list_id) => attributes.data("livecell-tag-remove", list_id),
            None => attributes,
        }
    } else {
        let readonly = view.cascader.field.is_readonly(&view.ctx);
        attributes
            .role("combobox")
            .aria("expanded", "false")
            .aria("readonly", readonly.to_string())
    };
    attributes = attributes.id(&prepared.name).attr("type", "button");
    let selected_text = view
        .paths
        .first()
        .filter(|_| !view.multiple)
        .map(|path| display(view, path));
    let placeholder_text = selected_text.is_none().then(|| {
        view.cascader
            .field
            .placeholder
            .as_ref()
            .map(|text| text.get(&view.ctx))
            .unwrap_or_else(|| view.ctx.sdui("sdui-select-placeholder"))
    });
    let selected_ref = selected_text.as_deref();
    let placeholder_ref = placeholder_text.as_deref();
    let placeholder_class = PLACEHOLDER.default_classes();
    sink.render(view! {
        <button ..attributes>
            @match selected_ref {
                Some(text) => { <span>{text}</span> },
                None => {
                    @match placeholder_ref {
                        Some(placeholder) => { <span class=placeholder_class>{placeholder}</span> },
                        None => {},
                    }
                },
            }
        </button>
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
    let list_class = TAG_LIST.default_classes();
    let tag_class = ElementKind::TAG.default_classes();
    let tags: Vec<_> = view
        .paths
        .iter()
        .map(|path| {
            let label = display(view, path);
            let key = format!("cascader-tag:{target}:{}", path.join("/"));
            let remove_data = interactive.then(|| {
                let rest: Vec<&Path> = view.paths.iter().filter(|other| *other != path).collect();
                // 照 Mantine Pill 不进 Tab 序：触发器上的 Backspace 移除末项（`data-livecell-tag-remove`）。
                let extra = AttrBag::new()
                    .class(ElementKind::TAG_CLOSE.default_classes())
                    .aria("hidden", "true")
                    .tabindex(-1)
                    .data("livecell-click", crate::sdui::FIELD_SELECT)
                    .data(
                        "livecell-params",
                        serde_json::to_string(&(target, rest))
                            .expect("cascader tag params serialize"),
                    );
                let aria_label = view
                    .ctx
                    .sdui_with("sdui-remove-item", &[("item", label.clone().into())]);
                (aria_label, extra)
            });
            (key, label, remove_data)
        })
        .collect();
    sink.render(view! {
        <div id=id class=list_class>
            @for (key, label, remove_data) in &tags key=key.as_str() {
                <span class=tag_class data-livecell-key=key.as_str()>
                    {label.as_str()}
                    @match remove_data {
                        Some((aria_label, extra)) => {
                            {crate::sdui::close_button(
                                aria_label.as_str(),
                                Size::Md,
                                crate::sdui::CloseVariant::Transparent,
                                extra.clone(),
                            )}
                        },
                        None => {},
                    }
                </span>
            }
        </div>
    });
}

fn render_popup(view: &View<'_>, name: &str, target: &str, sink: &mut RenderSink<'_>) {
    let ctx = &view.ctx;
    let search = listbox::store_text(ctx, &format!("{name}:search"));
    let popup_attrs = AttrBag::new()
        .id(&view.popup_id)
        .class(POPUP.default_classes())
        .class("kxed-cascader-popup")
        .attr("x-show", "open")
        .attr("x-cloak", "")
        .attr("x-on:click", CLOSE_ON_PICK);
    let search_attrs = view.cascader.searchable.get(ctx).then(|| {
        let placeholder = view.cascader.texts.search_placeholder.get(ctx);
        listbox::combobox(AttrBag::new(), &view.popup_id)
            // 局部更新后靠 id 恢复这个输入框上的当前项。
            .id(format!("{}-input", view.popup_id))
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
            )
    });
    let search_attrs_ref = search_attrs.as_ref();
    let search_ref = search.as_str();
    sink.render(view! {
        <div ..popup_attrs>
            @match search_attrs_ref {
                Some(attrs) => { <input ..attrs> },
                None => {},
            }
            {Lazy::new(|s: &mut RenderSink<'_>| {
                let empty = if search_ref.trim().is_empty() {
                    render_columns(view, name, s)
                } else {
                    render_search_results(view, search_ref, s)
                };
                if view.cascader.texts.loading.get(ctx) {
                    listbox::status(&view.cascader.texts.loading_message.get(ctx), s);
                } else if empty {
                    listbox::status(&view.cascader.texts.empty.get(ctx), s);
                }
            })}
        </div>
    });
}
