//! Select 的可搜索面板。选项渲染成按钮而不是 `<option>`，因此这里能承载描述、
//! 分组标题与本地过滤，代价是要自己维护 hidden input 上的提交值。

use super::choice::OptionText;
use super::select::{Select, SelectOption};
use crate::elements::HtmlAttributes;
use crate::schema::{ClosureCtx, ElementKind};
use crate::{Html, HtmlButton, HtmlDiv, HtmlInput, HtmlP, ToHtml};

/// combobox 渲染所需的已求值状态，从 `Select::render_with_context` 里对 closure
/// 求值后传入，与 `field`（静态配置）和 `ctx`（求值上下文）职责分开。
pub(super) struct ComboboxState<'a> {
    pub name: &'a str,
    pub control: HtmlAttributes,
    pub selected_values: &'a [String],
    pub configured_options: &'a [SelectOption],
    pub searchable: bool,
    pub remote_search: bool,
    pub search_value: &'a str,
    pub multiple: bool,
    pub wrap_labels: bool,
    pub trusted_html: bool,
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
    let search = search_input(field, ctx, &state);
    let mut list = HtmlDiv::new()
        .class(ElementKind::SELECT_LIST.default_classes())
        .role("listbox");
    for child in render_options(ctx, &state) {
        list = list.child(child);
    }
    // 多选值以逗号拼接进 hidden input；恢复期浏览器按 array 形状拆分，
    // 不加标记会把 "a,b" 当成单个字符串写回 store。
    let mut hidden_control = state.control;
    if ctx.restore_enabled() && state.multiple {
        hidden_control = hidden_control.data("livecell-value", "array");
    }
    let mut panel = HtmlDiv::new()
        .class(ElementKind::SELECT_PANEL.default_classes())
        .attr(
            "x-data",
            format!(
                "{{search:{}}}",
                serde_json::to_string(state.search_value).expect("select search value serializes")
            ),
        )
        .child(search)
        .child(
            HtmlInput::new()
                .with_attributes(hidden_control)
                .id(state.name)
                .r#type("hidden")
                .name(state.name)
                .value(state.selected_values.join(",")),
        )
        .child(list);
    if field.loading.get(ctx) {
        panel = panel.child(
            HtmlP::new()
                .class(ElementKind::SELECT_STATUS.default_classes())
                .role("status")
                .child(Html::text(&field.loading_message.get(ctx))),
        );
    }
    if field.has_more.get(ctx) {
        panel = panel.child(load_more_button(field, ctx, state.name, state.search_value));
    }
    panel.to_html()
}

fn search_input(field: &Select, ctx: &ClosureCtx<'_>, state: &ComboboxState<'_>) -> HtmlInput {
    let mut search = HtmlInput::new()
        .class(ElementKind::OPTIONS_SEARCH.default_classes())
        .r#type("search")
        .value(state.search_value)
        .placeholder(field.search_placeholder.get(ctx))
        .attr("x-model", "search");
    if !state.remote_search {
        return search;
    }
    let target = field
        .search_target
        .as_ref()
        .map(|target| target.get(ctx))
        .unwrap_or_else(|| format!("field:{}:search", state.name));
    search = search
        .data("livecell-model", target)
        .data("livecell-events", "input")
        .data(
            "livecell-debounce",
            field.field.debounce.get(ctx).to_string(),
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
        .unwrap_or_else(|| crate::FIELD_LOAD_MORE.to_string());
    HtmlButton::new()
        .class(ElementKind::SELECT_MORE.default_classes())
        .r#type("button")
        .data("livecell-click", action)
        .data(
            "livecell-params",
            serde_json::to_string(&[name, search_value])
                .expect("select load more params serialize"),
        )
        .child(Html::text(&field.load_more_label.get(ctx)))
}

/// 相邻同名的选项折进一段带标题的分组，未分组的选项按原位输出。
/// 本地过滤时分组整体跟着组内选项一起显隐，否则会留下没有条目的空标题。
fn render_options(ctx: &ClosureCtx<'_>, state: &ComboboxState<'_>) -> Vec<Html> {
    let filter = state.searchable && !state.remote_search;
    let options: Vec<PanelOption> = state
        .configured_options
        .iter()
        .map(|option| panel_option(option, ctx, state, filter))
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
    filter: bool,
) -> PanelOption {
    let value = option.value.get(ctx);
    let label = option.label.get(ctx);
    let description = option.description_text(ctx);
    let selected = state.selected_values.iter().any(|item| item == &value);
    let text = OptionText::plain(&label)
        .describe(description.as_deref())
        .with_trusted(state.trusted_html)
        .with_wrap(state.wrap_labels);
    let mut button = HtmlButton::new()
        .class(ElementKind::SELECT_OPTION.default_classes())
        .r#type("button")
        .role("option")
        .aria("selected", selected.to_string())
        .data("livecell-click", crate::FIELD_SELECT)
        .data("livecell-params", select_params(state, &value, selected))
        .data("livecell-key", format!("option:{}:{value}", state.name))
        .child(text.render());
    if filter {
        button = button.attr("x-show", filter_expression(&[label.as_str()]));
    }
    if option.disabled.get(ctx) {
        button = button.disabled();
    }
    PanelOption {
        group: option.group_name(ctx),
        label,
        html: button.to_html(),
    }
}

/// 多选点一项是切换：整组新值按本次渲染的合并视图算好，`$field.select` 只写不读，只带这一项会盖掉其余已选值。
fn select_params(state: &ComboboxState<'_>, value: &str, selected: bool) -> String {
    let params = if state.multiple {
        let mut values: Vec<&str> = state
            .selected_values
            .iter()
            .map(String::as_str)
            .filter(|item| *item != value)
            .collect();
        if !selected {
            values.push(value);
        }
        serde_json::json!([state.name, values])
    } else {
        serde_json::json!([state.name, value])
    };
    serde_json::to_string(&params).expect("select option params serialize")
}

/// 本地过滤的 Alpine 表达式。搜索词为空时全部显示，否则任一标签命中即显示，
/// 因此同一个函数既能管单条选项也能管一整个分组。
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
