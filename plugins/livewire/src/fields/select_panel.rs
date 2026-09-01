use super::select::{Select, SelectOption};
use crate::elements::HtmlAttributes;
use crate::schema::{ClosureCtx, ElementKind};
use crate::{Html, HtmlButton, HtmlDiv, HtmlInput, HtmlP, ToHtml};

pub(super) fn render_combobox(
    field: &Select,
    name: &str,
    control: HtmlAttributes,
    ctx: &ClosureCtx<'_>,
    selected_values: &[String],
    configured_options: &[SelectOption],
    searchable: bool,
    remote_search: bool,
    search_value: &str,
) -> Html {
    let mut search = HtmlInput::new()
        .class(ElementKind::OptionsSearch.default_classes())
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
        .class(ElementKind::SelectList.default_classes())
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
    let mut panel = HtmlDiv::new()
        .class(ElementKind::SelectPanel.default_classes())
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
                .with_attributes(control)
                .id(name)
                .r#type("hidden")
                .name(name)
                .value(&selected_values.join(",")),
        )
        .child(list);
    if field.loading.get(ctx) {
        panel = panel.child(
            HtmlP::new()
                .class(ElementKind::SelectStatus.default_classes())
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
                .class(ElementKind::SelectMore.default_classes())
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
        .class(ElementKind::SelectOption.default_classes())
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
