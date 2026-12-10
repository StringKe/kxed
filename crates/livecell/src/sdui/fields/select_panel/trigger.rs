use super::{ComboboxState, SELECT_TRIGGER};
use crate::sdui::fields::autocomplete::listbox::list_id;
use crate::sdui::fields::select::Select;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{Html, HtmlButton, HtmlDiv, HtmlSpan, ToHtml};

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
    trigger = if state.disabled {
        trigger.aria("disabled", "true").tabindex(-1)
    } else if state.readonly {
        trigger
            .aria("readonly", "true")
            .data("kxed-readonly", "true")
            .tabindex(0)
    } else {
        trigger
            .tabindex(0)
            .attr("x-bind:aria-expanded", "open")
            .attr("x-on:click", "open = !open")
            .attr("x-on:keydown.enter.prevent", "open = !open")
            .attr("x-on:keydown.space.prevent", "open = !open")
            .attr("x-on:keydown.arrow-down.prevent", "open = true")
    };
    if state.multiple {
        let selected_items: Vec<(String, String)> = state
            .configured_options
            .iter()
            .filter_map(|option| {
                let value = option.value.get(ctx);
                state
                    .selected_values
                    .contains(&value)
                    .then(|| (value, option.label.get(ctx)))
            })
            .collect();
        let mut trigger_text = HtmlSpan::new().class("kxed-select-trigger-text");
        if selected_items.is_empty() {
            trigger_text = trigger_text.child(placeholder_span(&state.placeholder));
        } else {
            trigger_text = trigger_text.class("kxed-select-tags");
            for (value, label) in selected_items {
                let mut tag = HtmlSpan::new()
                    .class(ElementKind::TAG.default_classes())
                    .class("kxed-select-tag")
                    .data("kxed-select-tag-value", &value)
                    .child(HtmlSpan::new().child(Html::text(&label)));
                if state.interactive {
                    let remove_params = serde_json::to_string(&[target.as_str(), value.as_str()])
                        .expect("select tag remove params serialize");
                    let remove_label =
                        ctx.sdui_with("sdui-remove-item", &[("item", label.as_str().into())]);
                    tag = tag.child(
                        HtmlButton::new()
                            .class("kxed-tag-close")
                            .r#type("button")
                            .aria("label", remove_label)
                            .data("kxed-select-remove-tag", &value)
                            .data("livecell-click", crate::sdui::FIELD_TOGGLE)
                            .data("livecell-params", remove_params)
                            .attr("x-on:click.stop", "")
                            .attr("x-on:keydown.enter.stop", "")
                            .attr("x-on:keydown.space.stop", "")
                            .child(crate::sdui::icons::x()),
                    );
                }
                trigger_text = trigger_text.child(tag);
            }
        }
        let mut rendered = trigger.child(trigger_text);
        if state.interactive && !state.required && !state.selected_values.is_empty() {
            rendered = rendered.child(clear_button(ctx, &target, true));
        }
        return rendered.to_html();
    }
    let selected = state.selected_values.first().and_then(|value| {
        state
            .configured_options
            .iter()
            .find(|option| &option.value.get(ctx) == value)
            .map(|option| option.label.get(ctx))
    });
    let has_selection = selected.is_some();
    let text = match selected {
        Some(label) => Html::text(&label),
        None => placeholder_span(&state.placeholder),
    };
    let mut rendered = trigger.child(
        HtmlSpan::new()
            .data("livecell-selected-label", &target)
            .child(text),
    );
    if state.interactive && !state.required && state.searchable && has_selection {
        rendered = rendered.child(clear_button(ctx, &target, false));
    }
    rendered.to_html()
}

fn clear_button(ctx: &ClosureCtx<'_>, target: &str, multiple: bool) -> Html {
    let params = if multiple {
        serde_json::to_string(&serde_json::json!([target, []]))
            .expect("select clear multiple params serialize")
    } else {
        serde_json::to_string(&[target, ""]).expect("select clear params serialize")
    };
    HtmlButton::new()
        .class("kxed-select-clear")
        .r#type("button")
        .aria("label", ctx.sdui("sdui-clear-selection"))
        .data("livecell-click", crate::sdui::FIELD_SELECT)
        .data("livecell-params", params)
        .attr("x-on:click.stop", "open = false")
        .attr("x-on:keydown.enter.stop", "")
        .attr("x-on:keydown.space.stop", "")
        .child(crate::sdui::icons::x())
        .to_html()
}

fn placeholder_span(placeholder: &str) -> Html {
    HtmlSpan::new()
        .class(ElementKind::TREE_SELECT_PLACEHOLDER.default_classes())
        .child(Html::text(placeholder))
        .to_html()
}
