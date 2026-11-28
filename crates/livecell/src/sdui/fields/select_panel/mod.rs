//! Select 的可搜索面板。选项渲染成按钮而不是 `<option>`，因此这里能承载描述、分组标题与本地过滤，代价是要自己维护 hidden input 上的提交值。

mod trigger;

use self::trigger::trigger;
use super::autocomplete::listbox::{list_id, picker_style, slide_motion, ROOT};
use super::choice::OptionText;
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
    pub selected_values: &'a [String],
    pub configured_options: &'a [SelectOption],
    pub searchable: bool,
    pub remote_search: bool,
    pub has_more: bool,
    pub search_value: &'a str,
    pub multiple: bool,
    pub wrap_labels: bool,
    pub option_html: bool,
    /// 字段既不禁用也不只读；为假时选项按钮一律禁用，否则只读的面板照样能点选。
    pub interactive: bool,
}

/// 一条已求值的面板选项。分组按相邻同名项合并，因此还要留着 group 与 label 供后续折叠。
struct PanelOption {
    group: Option<String>,
    label: String,
    html: Html,
}

pub(super) fn render_combobox(
    field: &Select,
    ctx: &ClosureCtx<'_>,
    state: ComboboxState<'_>,
) -> Html {
    if state.multiple && field.field.visible.get(ctx) {
        register_toggled(ctx, &state);
    }
    let dropdown = !state.multiple;
    let search = search_input(field, ctx, &state);
    let mut list = HtmlDiv::new()
        .with_attributes(state.list_name.clone())
        .id(list_id(state.name))
        .class(ElementKind::SELECT_LIST.default_classes())
        .role("listbox");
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
    let mut body = vec![search.to_html(), list.to_html()];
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
    if !dropdown {
        return panel
            .attr("x-data", format!("{{search:{search_value}}}"))
            .children(body)
            .to_html();
    }
    // 单选：收起时只占一个输入框高，点开后在浮层里搜索与选择。
    panel
        .class(ROOT.default_classes())
        .attr("x-data", format!("kxedPicker({{search:{search_value}}})"))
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

const SELECT_DROPDOWN: ElementKind = ElementKind::new("kxed-select-dropdown");
const SELECT_TRIGGER: ElementKind = ElementKind::new("kxed-select-trigger");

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

/// 相邻同名的选项折进一段带标题的分组，未分组的选项按原位输出。
/// 本地过滤时分组整体跟着组内选项一起显隐，否则会留下没有条目的空标题。
fn render_options(ctx: &ClosureCtx<'_>, state: &ComboboxState<'_>) -> Vec<Html> {
    let filter = state.searchable && !state.remote_search;
    let target = ctx.item_path(state.name);
    let options: Vec<PanelOption> = state
        .configured_options
        .iter()
        .map(|option| panel_option(option, ctx, state, &target, filter))
        .collect();
    let mut children = Vec::new();
    let mut index = 0;
    while index < options.len() {
        let Some(group) = options[index].group.clone() else {
            children.push(options[index].html.clone());
            index += 1;
            continue;
        };
        let mut end = index;
        while end < options.len() && options[end].group.as_deref() == Some(group.as_str()) {
            end += 1;
        }
        children.push(group_section(&group, &options[index..end], filter));
        index = end;
    }
    children
}

fn group_section(name: &str, options: &[PanelOption], filter: bool) -> Html {
    let mut section = HtmlDiv::new()
        .class(ElementKind::SELECT_GROUP.default_classes())
        .role("group")
        .aria("label", name)
        .child(
            HtmlP::new()
                .class(ElementKind::SELECT_GROUP_LABEL.default_classes())
                .child(Html::text(name)),
        );
    if filter {
        let labels: Vec<&str> = options.iter().map(|option| option.label.as_str()).collect();
        section = section.attr("x-show", filter_expression(&labels));
    }
    for option in options {
        section = section.child(option.html.clone());
    }
    section.to_html()
}

fn panel_option(
    option: &SelectOption,
    ctx: &ClosureCtx<'_>,
    state: &ComboboxState<'_>,
    target: &str,
    filter: bool,
) -> PanelOption {
    let value = option.value.get(ctx);
    let label = option.label.get(ctx);
    let description = option.description_text(ctx);
    let selected = state.selected_values.iter().any(|item| item == &value);
    let text = OptionText::plain(&label)
        .describe(description.as_deref())
        .with_html(state.option_html)
        .with_wrap(state.wrap_labels);
    // 多选发 `$field.toggle`：只带被点的这一项，已选值由服务端在应用时按合并视图取，同一次渲染上连点两项不会互相覆盖。
    let action = if state.multiple {
        crate::sdui::FIELD_TOGGLE
    } else {
        crate::sdui::FIELD_SELECT
    };
    let params =
        serde_json::to_string(&[target, value.as_str()]).expect("select option params serialize");
    let mut button = HtmlButton::new()
        .class(ElementKind::SELECT_OPTION.default_classes())
        .r#type("button")
        .role("option")
        .aria("selected", selected.to_string())
        .data("livecell-click", action)
        .data("livecell-params", params)
        .data("livecell-label", &label)
        .data("livecell-key", format!("option:{}:{value}", state.name))
        .child(text.render());
    if filter {
        button = button.attr("x-show", filter_expression(&[label.as_str()]));
    }
    if !state.multiple {
        button = button.attr("x-on:click", "open = false");
    }
    if option.disabled.get(ctx) || !state.interactive {
        button = button.disabled();
    }
    PanelOption {
        group: option.group_name(ctx),
        label,
        html: button.to_html(),
    }
}

/// 本地过滤的 Alpine 表达式。搜索词为空时全部显示，否则任一标签命中即显示，因此同一个函数既能管单条选项也能管一整个分组。
fn filter_expression(labels: &[&str]) -> String {
    let clauses: Vec<String> = labels
        .iter()
        .map(|label| {
            let encoded = serde_json::to_string(label).expect("select option label serializes");
            format!("{encoded}.toLowerCase().includes(search.toLowerCase())")
        })
        .collect();
    if clauses.is_empty() {
        return "false".to_string();
    }
    format!("search === '' || {}", clauses.join(" || "))
}
