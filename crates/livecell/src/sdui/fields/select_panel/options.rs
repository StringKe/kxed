//! Select 面板的选项列表与分组渲染。相邻同名分组折进同一段带标题的 `role="group"`，本地过滤时整组跟随组内选项一起显隐。

use super::ComboboxState;
use crate::sdui::fields::choice::OptionText;
use crate::sdui::fields::select::SelectOption;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{Html, HtmlButton, HtmlDiv, HtmlP, HtmlSpan, ToHtml};

struct PanelOption {
    group: Option<String>,
    label: String,
    html: Html,
}

/// 渲染面板选项列表。非搜索的非必填单选在顶部提供一条空值选项，点击可清空回未选态。
pub(super) fn render_options(ctx: &ClosureCtx<'_>, state: &ComboboxState<'_>) -> Vec<Html> {
    let filter = state.searchable && !state.remote_search;
    let target = ctx.item_path(state.name);
    let mut children = Vec::new();
    if !state.searchable && !state.multiple && !state.required && !state.placeholder.is_empty() {
        children.push(empty_option(ctx, state, &target));
    }
    let options: Vec<PanelOption> = state
        .configured_options
        .iter()
        .map(|option| panel_option(option, ctx, state, &target, filter))
        .collect();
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

fn empty_option(ctx: &ClosureCtx<'_>, state: &ComboboxState<'_>, target: &str) -> Html {
    let matched = state
        .configured_options
        .iter()
        .any(|option| state.selected_values.contains(&option.value.get(ctx)));
    let params = serde_json::to_string(&[target, ""]).expect("select empty params serialize");
    let mut button = HtmlButton::new()
        .class(ElementKind::SELECT_OPTION.default_classes())
        .class("kxed-select-option-empty")
        .r#type("button")
        .role("option")
        .aria("selected", (!matched).to_string())
        .data("kxed-value", "")
        .data("livecell-click", crate::sdui::FIELD_SELECT)
        .data("livecell-params", params)
        .data("livecell-label", &state.placeholder)
        .data("livecell-key", format!("option:{}:", state.name))
        .attr("x-on:click", "open = false")
        .child(Html::text(&state.placeholder));
    if !state.interactive {
        button = button.disabled();
    }
    button.to_html()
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
        .data("kxed-value", &value)
        .data("livecell-click", action)
        .data("livecell-params", params)
        .data("livecell-label", &label)
        .data("livecell-key", format!("option:{}:{value}", state.name));
    if state.multiple {
        let mut indicator = HtmlSpan::new()
            .class("kxed-select-option-check")
            .aria("hidden", "true")
            .data("checked", if selected { "true" } else { "false" });
        if selected {
            indicator = indicator.child(crate::sdui::icons::check());
        }
        button = button.child(indicator);
    }
    button = button.child(text.render());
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

/// 本地过滤无匹配时的 Alpine 表达式。搜索词非空且全部选项均不命中时返回 true。
pub(super) fn no_match_expression(ctx: &ClosureCtx<'_>, state: &ComboboxState<'_>) -> String {
    let clauses: Vec<String> = state
        .configured_options
        .iter()
        .map(|option| {
            let encoded = serde_json::to_string(&option.label.get(ctx))
                .expect("select option label serializes");
            format!("{encoded}.toLowerCase().includes(search.toLowerCase())")
        })
        .collect();
    if clauses.is_empty() {
        return "search !== ''".to_string();
    }
    format!("search !== '' && !({})", clauses.join(" || "))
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
