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
}

pub(super) fn render_combobox(
    field: &Select,
    ctx: &ClosureCtx<'_>,
    state: ComboboxState<'_>,
) -> Html {
    let ComboboxState {
        name,
        control,
        selected_values,
        configured_options,
        searchable,
        remote_search,
        search_value,
        multiple,
    } = state;
    let mut search = HtmlInput::new()
        .class(ElementKind::OPTIONS_SEARCH.default_classes())
        .r#type("search")
        .value(search_value)
        .placeholder(field.search_placeholder.get(ctx))
        .attr("x-model", "search");
    let search_target = field
        .search_target
        .as_ref()
        .map(|target| target.get(ctx))
        .unwrap_or_else(|| format!("field:{name}:search"));
    if remote_search {
        search = search
            .data("livewire-model", search_target)
            .data("livewire-events", "input")
            .data(
                "livewire-debounce",
                field.field.debounce.get(ctx).to_string(),
            );
    }
    let mut list = HtmlDiv::new()
        .class(ElementKind::SELECT_LIST.default_classes())
        .role("listbox");
    for option in configured_options {
        list = list.child(option_button(
            option,
            ctx,
            name,
            selected_values,
            searchable && !remote_search,
        ));
    }
    // 多选值以逗号拼接进 hidden input；恢复期浏览器按 array 形状拆分，
    // 不加标记会把 "a,b" 当成单个字符串写回 store。
    let mut hidden_control = control;
    if ctx.restore_enabled() && multiple {
        hidden_control = hidden_control.data("livewire-value", "array");
    }
    let mut panel = HtmlDiv::new()
        .class(ElementKind::SELECT_PANEL.default_classes())
        .attr(
            "x-data",
            format!(
                "{{search:{}}}",
                serde_json::to_string(search_value).expect("select search value serializes")
            ),
        )
        .child(search)
        .child(
            HtmlInput::new()
                .with_attributes(hidden_control)
                .id(name)
                .r#type("hidden")
                .name(name)
                .value(selected_values.join(",")),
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
        let action = field
            .load_more_action
            .as_ref()
            .map(|action| action.get(ctx))
            .unwrap_or_else(|| crate::FIELD_LOAD_MORE.to_string());
        panel = panel.child(
            HtmlButton::new()
                .class(ElementKind::SELECT_MORE.default_classes())
                .r#type("button")
                .data("livewire-click", action)
                .data(
                    "livewire-params",
                    serde_json::to_string(&[name, search_value])
                        .expect("select load more params serialize"),
                )
                .child(Html::text(&field.load_more_label.get(ctx))),
        );
    }
    panel.to_html()
}

fn option_button(
    option: &SelectOption,
    ctx: &ClosureCtx<'_>,
    name: &str,
    selected_values: &[String],
    filter: bool,
) -> Html {
    let value = option.value.get(ctx);
    let label = option.label.get(ctx);
    let selected = selected_values.iter().any(|selected| selected == &value);
    let mut button = HtmlButton::new()
        .class(ElementKind::SELECT_OPTION.default_classes())
        .r#type("button")
        .role("option")
        .aria("selected", selected.to_string())
        .data("livewire-click", crate::FIELD_SELECT)
        .data(
            "livewire-params",
            serde_json::to_string(&[name, value.as_str()]).expect("select option params serialize"),
        )
        .data("livewire-key", format!("option:{name}:{value}"))
        .child(Html::text(&label));
    if filter {
        let encoded = serde_json::to_string(&label).expect("select option label serializes");
        button = button.attr(
            "x-show",
            format!("search === '' || {encoded}.toLowerCase().includes(search.toLowerCase())"),
        );
    }
    if option.disabled.get(ctx) {
        button = button.disabled();
    }
    button.to_html()
}
