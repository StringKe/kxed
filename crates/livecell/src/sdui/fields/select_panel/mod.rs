//! Select 的自定义浮层与搜索面板。选项渲染成按钮而不是原生 `<option>`，支持分组、描述、HTML 与本地过滤，提交值由 hidden input 承载。

mod options;
pub(crate) mod simple;
mod trigger;

use self::options::{no_match_expression, render_options};
use self::trigger::trigger;
use super::autocomplete::listbox::{list_id, picker_style, slide_motion, ROOT};
use super::select::{Select, SelectOption};
use crate::sdui::elements::HtmlAttributes;
use crate::sdui::schema::{nested::register_rendered, ClosureCtx, ElementKind};
use crate::sdui::store::rendered::RenderedCollection;
use crate::sdui::{Html, HtmlButton, HtmlDiv, HtmlInput, HtmlP, ToHtml};
use serde_json::Value;

/// combobox 渲染所需的已求值状态，从 `Select::render_with_context` 里对 closure 求值后传入，与 `field`（静态配置）和 `ctx`（求值上下文）职责分开。
pub(super) struct ComboboxState<'a> {
    pub name: &'a str,
    pub control: HtmlAttributes,
    /// listbox 的可访问名称。它是 div 而不是 labelable 控件，`<label for>` 管不到。
    pub list_name: HtmlAttributes,
    pub search_label: String,
    pub placeholder: String,
    pub selected_values: &'a [String],
    pub configured_options: &'a [SelectOption],
    pub searchable: bool,
    pub remote_search: bool,
    pub has_more: bool,
    pub search_value: &'a str,
    pub multiple: bool,
    pub required: bool,
    pub wrap_labels: bool,
    pub option_html: bool,
    pub disabled: bool,
    pub readonly: bool,
    /// 字段既不禁用也不只读；为假时选项按钮一律禁用，否则只读的面板照样能点选。
    pub interactive: bool,
}

pub(super) fn render_combobox(
    field: &Select,
    ctx: &ClosureCtx<'_>,
    state: ComboboxState<'_>,
) -> Html {
    if state.multiple && field.field.visible.get(ctx) {
        register_toggled(ctx, &state);
    }
    let mut list = HtmlDiv::new()
        .with_attributes(state.list_name.clone())
        .id(list_id(state.name))
        .class(ElementKind::SELECT_LIST.default_classes())
        .role("listbox");
    if state.multiple {
        list = list.aria("multiselectable", "true");
    }
    for child in render_options(ctx, &state) {
        list = list.child(child);
    }
    // 多选值以逗号拼接进 hidden input；随动作提交与恢复期回放时浏览器按 array 形状拆分，不加标记会把 "a,b" 当成单个字符串写回 store。
    let mut hidden_control = state.control.clone();
    if state.multiple {
        hidden_control = hidden_control.data("livecell-value", "array");
    }
    let search_value =
        serde_json::to_string(state.search_value).expect("select search value serializes");
    let hidden = HtmlInput::new()
        .with_attributes(hidden_control)
        .id(state.name)
        .r#type("hidden")
        .name(state.name)
        .value(state.selected_values.join(","));
    let mut body = Vec::new();
    if state.searchable {
        body.push(search_input(field, ctx, &state).to_html());
    }
    body.push(list.to_html());
    if state.searchable && !state.remote_search {
        body.push(
            HtmlP::new()
                .class(ElementKind::SELECT_STATUS.default_classes())
                .class("kxed-select-empty")
                .role("status")
                .attr("x-show", no_match_expression(ctx, &state))
                .attr("x-cloak", "")
                .child(Html::text(&ctx.sdui("sdui-no-matching-options")))
                .to_html(),
        );
    }
    if field.loading.get(ctx) {
        body.push(
            HtmlP::new()
                .class(ElementKind::SELECT_STATUS.default_classes())
                .role("status")
                .child(Html::text(&field.loading_message.get(ctx)))
                .to_html(),
        );
    }
    if state.has_more {
        body.push(load_more_button(field, ctx, state.name, state.search_value).to_html());
    }
    let panel = HtmlDiv::new()
        .class(ElementKind::SELECT_PANEL.default_classes())
        .child(hidden);
    let picker_data = if state.searchable {
        format!("kxedPicker({{search:{search_value}}})")
    } else {
        "kxedPicker()".to_string()
    };
    // 收起时只占一个输入框高，点开后在浮层里搜索或勾选，避免撑破表单布局。
    panel
        .class(ROOT.default_classes())
        .attr("x-data", picker_data)
        .attr("x-on:keydown.escape", "escape($event)")
        .attr("x-on:click.outside", "open=false")
        .child(trigger(field, ctx, &state))
        .child(
            slide_motion(HtmlDiv::new())
                .class(SELECT_DROPDOWN.default_classes())
                .attr("x-show", "open")
                .attr("x-cloak", "")
                .children(body),
        )
        .to_html()
        .style(picker_style())
        .style(crate::sdui::style!(file: "assets/select-dropdown.css"))
}

pub(crate) const SELECT_DROPDOWN: ElementKind = ElementKind::new("kxed-select-dropdown");
pub(crate) const SELECT_TRIGGER: ElementKind = ElementKind::new("kxed-select-trigger");

/// `$field.toggle` 在 store 缺值时按渲染登记建立数组：合并视图里有数组时按视图，没有取值时按展示出来的声明值，否则一次切换会丢掉页面上已选的默认项。
fn register_toggled(ctx: &ClosureCtx<'_>, state: &ComboboxState<'_>) {
    let collection = match ctx.get(state.name) {
        Some(Value::Array(_)) => RenderedCollection::View,
        None | Some(Value::Null) if !state.selected_values.is_empty() => {
            let items = state
                .selected_values
                .iter()
                .map(|value| Value::from(value.as_str()));
            RenderedCollection::Declared(items.collect())
        }
        _ => return,
    };
    register_rendered(ctx, state.name, collection);
}

fn search_input(field: &Select, ctx: &ClosureCtx<'_>, state: &ComboboxState<'_>) -> HtmlInput {
    let mut search = HtmlInput::new()
        .class(ElementKind::OPTIONS_SEARCH.default_classes())
        .r#type("search")
        .value(state.search_value)
        .placeholder(field.search_placeholder.get(ctx))
        .aria("label", &state.search_label)
        .attr("x-model", "search");
    if !state.remote_search {
        return search;
    }
    let target = field
        .search_target
        .as_ref()
        .map(|target| target.get(ctx))
        .unwrap_or_else(|| format!("field:{}:search", ctx.item_path(state.name)));
    search = search
        .data("livecell-model", target)
        .data("livecell-events", "input")
        .data(
            "livecell-debounce",
            field.field.debounce.get(ctx).as_millis().to_string(),
        );
    search
}

fn load_more_button(
    field: &Select,
    ctx: &ClosureCtx<'_>,
    name: &str,
    search_value: &str,
) -> HtmlButton {
    let action = field
        .load_more_action
        .as_ref()
        .map(|action| action.get(ctx))
        .unwrap_or_else(|| crate::sdui::FIELD_LOAD_MORE.to_string());
    let name = if action.starts_with("$field.") {
        ctx.item_path(name)
    } else {
        name.to_string()
    };
    HtmlButton::new()
        .class(ElementKind::SELECT_MORE.default_classes())
        .r#type("button")
        .data("livecell-click", action)
        .data(
            "livecell-params",
            serde_json::to_string(&[name.as_str(), search_value])
                .expect("select load more params serialize"),
        )
        .child(Html::text(&field.load_more_label.get(ctx)))
}

#[cfg(test)]
mod tests {
    use crate::sdui::fields::select::{Select, SelectOption};

    #[test]
    fn multiple_searchable_select_renders_as_dropdown_not_inline_list() {
        let html = Select::make("tags")
            .label("标签")
            .multiple()
            .searchable()
            .options([
                SelectOption::new("a", "选项 A"),
                SelectOption::new("b", "选项 B"),
            ])
            .render()
            .into_string();

        assert!(
            html.contains("kxed-select-trigger"),
            "multiple+searchable Select must render combobox trigger: {html}"
        );
        assert!(
            html.contains("kxed-select-dropdown"),
            "multiple+searchable Select must render floating dropdown: {html}"
        );
        assert!(
            html.contains("kxedPicker({search:"),
            "multiple+searchable Select must use kxedPicker scope: {html}"
        );
        assert!(
            html.contains("kxed-options-search") && html.contains("aria-multiselectable=\"true\""),
            "dropdown must keep search input and multiselectable listbox: {html}"
        );
    }
}
