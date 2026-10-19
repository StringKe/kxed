//! Cascader 的 HTML。选项上的 `data-kxed-path`、`data-kxed-expand`、`data-kxed-pick` 与
//! `data-kxed-check` 交给浏览器插件：展开发 `{name}:active` 更新，选中发 `$field.select`，
//! 两者在同一个请求里送达。选中值在服务端按本次渲染的树算好，浏览器不拼数组。

use super::checked::Checked;
use super::listing::{columns, search_results};
use super::tree::{self, Node, Path};
use super::Cascader;
use crate::fields::autocomplete::listbox::{self, CHIPS, CLOSE_ON_PICK, POPUP, ROOT};
use crate::schema::{Closure, ClosureCtx, ElementKind};
use crate::{Html, HtmlButton, HtmlDiv, HtmlInput, HtmlSpan, PreparedField, ToHtml};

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
            search_placeholder: crate::i18n::msg("sdui-search"),
            loading: Closure::value(false),
            loading_message: crate::i18n::msg("sdui-loading"),
            empty: crate::i18n::msg("sdui-no-options"),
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
}

pub(super) fn render(
    cascader: &Cascader,
    prepared: &PreparedField<'_>,
    paths: &[Path],
    multiple: bool,
) -> Html {
    let ctx = prepared.ctx();
    let name = prepared.name.as_str();
    let target = ctx.item_path(name);
    let interactive = !cascader.field.disabled.get(&ctx) && !cascader.field.readonly.get(&ctx);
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
    };
    let chips_id = multiple.then(|| format!("{name}-chips"));
    let mut root = HtmlDiv::new()
        .class(ROOT.default_classes())
        .class("kxed-cascader-root");
    if let Some(chips_id) = &chips_id {
        root = root.child(chips(&view, chips_id, &target, interactive));
    }
    let removable = chips_id.as_deref().filter(|_| interactive);
    root = root.child(trigger(&view, prepared, removable, interactive));
    if interactive {
        root = root
            .data("livecell-cascader", &target)
            .child(popup(&view, name, &target));
    }
    root.to_html()
}

fn display(view: &View<'_>, path: &Path) -> String {
    let labels = tree::labels(&view.roots, path);
    if view.cascader.last_level_only.get(&view.ctx) {
        return labels.last().cloned().unwrap_or_default();
    }
    labels.join(&view.cascader.separator.get(&view.ctx))
}

fn trigger(
    view: &View<'_>,
    prepared: &PreparedField<'_>,
    chips_id: Option<&str>,
    interactive: bool,
) -> Html {
    let mut attributes = prepared
        .control_attributes()
        .without("placeholder")
        .without("required")
        .without("readonly");
    attributes = if interactive {
        let attributes = listbox::combobox(attributes, &view.popup_id)
            .attr("x-on:click", "open = !open")
            .attr("x-on:keydown.down.prevent", "open = true")
            .attr("x-on:keydown.escape", "open = false");
        match chips_id {
            Some(chips_id) => attributes.data("livecell-chip-remove", chips_id),
            None => attributes,
        }
    } else {
        let readonly = view.cascader.field.readonly.get(&view.ctx);
        attributes
            .role("combobox")
            .aria("expanded", "false")
            .aria("readonly", readonly.to_string())
    };
    let text = match view.paths.first().filter(|_| !view.multiple) {
        Some(path) => HtmlSpan::new().child(Html::text(&display(view, path))),
        None => {
            let placeholder = view
                .cascader
                .field
                .placeholder
                .as_ref()
                .map(|text| text.get(&view.ctx))
                .unwrap_or_else(|| view.ctx.sdui("sdui-select"));
            HtmlSpan::new()
                .class(PLACEHOLDER.default_classes())
                .child(Html::text(&placeholder))
        }
    };
    HtmlButton::new()
        .with_attributes(attributes)
        .id(&prepared.name)
        .r#type("button")
        .child(text)
        .to_html()
}

/// 多选的已选路径渲染成 chip，移除按钮带的是去掉这一条之后的完整数组。
fn chips(view: &View<'_>, id: &str, target: &str, interactive: bool) -> Html {
    let items = view.paths.iter().map(|path| {
        let label = display(view, path);
        let mut chip = HtmlSpan::new()
            .class(ElementKind::TAG.default_classes())
            .data(
                "livecell-key",
                format!("cascader-chip:{target}:{}", path.join("/")),
            )
            .child(Html::text(&label));
        if interactive {
            let rest: Vec<&Path> = view.paths.iter().filter(|other| *other != path).collect();
            chip = chip.child(
                listbox::remove_key(
                    view.ctx
                        .sdui_with("sdui-remove-item", &[("item", label.clone().into())]),
                )
                .data("livecell-click", crate::FIELD_SELECT)
                .data(
                    "livecell-params",
                    serde_json::to_string(&(target, rest)).expect("cascader chip params serialize"),
                ),
            );
        }
        chip.to_html()
    });
    HtmlDiv::new()
        .id(id)
        .class(CHIPS.default_classes())
        .children(items)
        .to_html()
}

fn popup(view: &View<'_>, name: &str, target: &str) -> Html {
    let ctx = &view.ctx;
    let search = listbox::store_text(ctx, &format!("{name}:search"));
    let mut popup = listbox::slide_motion(HtmlDiv::new())
        .id(&view.popup_id)
        .class(POPUP.default_classes())
        .class("kxed-cascader-popup")
        .attr("x-show", "open")
        .attr("x-cloak", "")
        .attr("x-on:click", CLOSE_ON_PICK);
    if view.cascader.searchable.get(ctx) {
        let placeholder = view.cascader.texts.search_placeholder.get(ctx);
        popup = popup.child(
            HtmlInput::new()
                .with_attributes(listbox::combobox(
                    crate::HtmlAttributes::new(),
                    &view.popup_id,
                ))
                .class(ElementKind::OPTIONS_SEARCH.default_classes())
                .r#type("search")
                .value(&search)
                .placeholder(&placeholder)
                .aria("label", placeholder)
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
                ),
        );
    }
    let (body, empty) = if search.trim().is_empty() {
        columns(view, name)
    } else {
        search_results(view, &search)
    };
    popup = popup.child(body);
    if view.cascader.texts.loading.get(ctx) {
        popup = popup.child(listbox::status(
            &view.cascader.texts.loading_message.get(ctx),
        ));
    } else if empty {
        popup = popup.child(listbox::status(&view.cascader.texts.empty.get(ctx)));
    }
    popup.to_html()
}
