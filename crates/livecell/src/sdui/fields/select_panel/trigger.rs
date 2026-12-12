use super::{ComboboxState, SELECT_TRIGGER};
use crate::sdui::fields::autocomplete::listbox::list_id;
use crate::sdui::fields::select::Select;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{view, AttrBag, AttrBagExt, Lazy, RenderSink};

/// 收起时显示当前选中项的触发器。可访问名称与 listbox 同指向字段 label。
pub(super) fn render_trigger(
    field: &Select,
    ctx: &ClosureCtx<'_>,
    state: &ComboboxState<'_>,
    sink: &mut RenderSink<'_>,
) {
    let target = ctx.item_path(state.name);
    let mut trigger = state
        .list_name
        .clone()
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
        let mut text_attrs = AttrBag::new().class("kxed-select-trigger-text");
        if !selected_items.is_empty() {
            text_attrs = text_attrs.class("kxed-select-tags");
        }
        let show_clear =
            state.interactive && !state.required && !state.selected_values.is_empty();
        let tag_class = format!("{} kxed-select-tag", ElementKind::TAG.default_classes());
        let target_ref = target.as_str();
        let tag_class_ref = tag_class.as_str();
        let selected_items_ref = &selected_items;
        sink.render(view! {
            <div ..trigger>
                <span ..text_attrs>
                    @if selected_items_ref.is_empty() {
                        {Lazy::new(|s| render_placeholder_span(&state.placeholder, s))}
                    } else {
                        @for (value, label) in selected_items_ref key=value.as_str() {
                            <span class={tag_class_ref} data-kxed-select-tag-value={value}>
                                <span>{label}</span>
                                @if state.interactive {
                                    {Lazy::new(|s| {
                                        let remove_params =
                                            serde_json::to_string(&[target_ref, value.as_str()])
                                                .expect("select tag remove params serialize");
                                        let remove_label = ctx.sdui_with(
                                            "sdui-remove-item",
                                            &[("item", label.as_str().into())],
                                        );
                                        s.render(view! {
                                            <button
                                                class="kxed-tag-close"
                                                type="button"
                                                aria-label={&remove_label}
                                                data-kxed-select-remove-tag={value}
                                                data-livecell-click={crate::sdui::FIELD_TOGGLE}
                                                data-livecell-params={&remove_params}
                                                x-on:click.stop=""
                                                x-on:keydown.enter.stop=""
                                                x-on:keydown.space.stop=""
                                            >
                                                {crate::sdui::icons::x()}
                                            </button>
                                        });
                                    })}
                                }
                            </span>
                        }
                    }
                </span>
                @if show_clear {
                    {Lazy::new(|s| render_clear_button(ctx, target_ref, true, s))}
                }
            </div>
        });
        return;
    }
    let selected = state.selected_values.first().and_then(|value| {
        state
            .configured_options
            .iter()
            .find(|option| &option.value.get(ctx) == value)
            .map(|option| option.label.get(ctx))
    });
    let show_clear = state.interactive && !state.required && state.searchable && selected.is_some();
    let selected_ref = selected.as_deref();
    let target_ref = target.as_str();
    sink.render(view! {
        <div ..trigger>
            <span data-livecell-selected-label={target_ref}>
                @if selected_ref.is_some() {
                    {selected_ref}
                } else {
                    {Lazy::new(|s| render_placeholder_span(&state.placeholder, s))}
                }
            </span>
            @if show_clear {
                {Lazy::new(|s| render_clear_button(ctx, target_ref, false, s))}
            }
        </div>
    });
}

fn render_clear_button(
    ctx: &ClosureCtx<'_>,
    target: &str,
    multiple: bool,
    sink: &mut RenderSink<'_>,
) {
    let params = if multiple {
        serde_json::to_string(&serde_json::json!([target, []]))
            .expect("select clear multiple params serialize")
    } else {
        serde_json::to_string(&[target, ""]).expect("select clear params serialize")
    };
    let aria_label = ctx.sdui("sdui-clear-selection");
    sink.render(view! {
        <button
            class="kxed-select-clear"
            type="button"
            aria-label={&aria_label}
            data-livecell-click={crate::sdui::FIELD_SELECT}
            data-livecell-params={&params}
            x-on:click.stop="open = false"
            x-on:keydown.enter.stop=""
            x-on:keydown.space.stop=""
        >
            {crate::sdui::icons::x()}
        </button>
    });
}

fn render_placeholder_span(placeholder: &str, sink: &mut RenderSink<'_>) {
    sink.render(view! {
        <span class={ElementKind::TREE_SELECT_PLACEHOLDER.default_classes()}>{placeholder}</span>
    });
}
