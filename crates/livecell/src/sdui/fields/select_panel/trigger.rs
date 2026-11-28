use super::{ComboboxState, SELECT_TRIGGER};
use crate::sdui::fields::autocomplete::listbox::list_id;
use crate::sdui::fields::select::Select;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{Html, HtmlDiv, HtmlSpan, ToHtml};

/// 收起时显示当前选中项的触发器。可访问名称与 listbox 同指向字段 label。
pub(super) fn trigger(field: &Select, ctx: &ClosureCtx<'_>, state: &ComboboxState<'_>) -> Html {
    let target = ctx.item_path(state.name);
    let mut trigger = HtmlDiv::new()
        .with_attributes(state.list_name.clone())
        .class(ElementKind::INPUT.default_classes())
        .class(SELECT_TRIGGER.default_classes())
        .role("combobox")
        .aria("haspopup", "listbox")
        .aria("expanded", "false")
        .aria("controls", list_id(state.name))
        .data("livecell-invalid-for", &target);
    if ctx.validation_error(state.name).is_some() || field.field.error.is_some() {
        trigger = trigger
            .aria("invalid", "true")
            .aria("describedby", format!("{}-error", state.name));
    }
    trigger = if state.interactive {
        trigger
            .tabindex(0)
            .attr("x-bind:aria-expanded", "open")
            .attr("x-on:click", "open = !open")
            .attr("x-on:keydown.enter.prevent", "open = !open")
            .attr("x-on:keydown.space.prevent", "open = !open")
            .attr("x-on:keydown.arrow-down.prevent", "open = true")
    } else {
        trigger.aria("disabled", "true").tabindex(-1)
    };
    let selected = state.selected_values.first().and_then(|value| {
        state
            .configured_options
            .iter()
            .find(|option| &option.value.get(ctx) == value)
            .map(|option| option.label.get(ctx))
    });
    let text = match selected {
        Some(label) => Html::text(&label),
        None => {
            let placeholder = field
                .field
                .placeholder
                .as_ref()
                .map_or_else(|| ctx.sdui("sdui-select-placeholder"), |text| text.get(ctx));
            HtmlSpan::new()
                .class(ElementKind::TREE_SELECT_PLACEHOLDER.default_classes())
                .child(Html::text(&placeholder))
                .to_html()
        }
    };
    trigger
        .child(
            HtmlSpan::new()
                .data("livecell-selected-label", target)
                .child(text),
        )
        .to_html()
}
