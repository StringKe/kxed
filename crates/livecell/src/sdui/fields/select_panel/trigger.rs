use super::{ComboboxState, SELECT_TRIGGER};
use crate::sdui::fields::autocomplete::listbox::{list_id, render_combobox_chevron};
use crate::sdui::fields::select::Select;
use crate::sdui::schema::{ClosureCtx, ElementKind, Size};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr, view};

const SKIP_CLEAR_TOGGLE: &str =
    "open = $el.contains($event.target.closest('[data-livecell-click]')) ? false : !open";

/// 收起时显示当前选中项的触发器。可访问名称与 listbox 同指向字段 label。
pub(super) fn render_trigger(
    field: &Select,
    ctx: &ClosureCtx<'_>,
    state: &ComboboxState<'_>,
    sink: &mut RenderSink<'_>,
) {
    let target = ctx.item_path(state.name);
    let size = field.field.size.get(ctx);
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
            // 清除键与标签移除键在触发器里：它们的 click 要冒泡到 document 让 runtime 派发事件，所以不 stop，改由触发器跳过。
            .attr("x-on:click", SKIP_CLEAR_TOGGLE)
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
        let show_clear = state.interactive && state.clearable && !state.selected_values.is_empty();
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
                                        // 照 Mantine Pill 不进 Tab 序：触发器上的 Backspace 移除末项。
                                        let extra = AttrBag::new()
                                            .class(ElementKind::TAG_CLOSE.default_classes())
                                            .aria("hidden", "true")
                                            .tabindex(-1)
                                            .data("kxed-select-remove-tag", value)
                                            .data("livecell-click", crate::sdui::FIELD_TOGGLE)
                                            .data("livecell-params", remove_params);
                                        crate::sdui::close_button(
                                            remove_label,
                                            Size::Md,
                                            crate::sdui::CloseVariant::Transparent,
                                            extra,
                                        )
                                        .render_to(s);
                                    })}
                                }
                            </span>
                        }
                    }
                </span>
                @if state.interactive && state.clearable {
                    {Lazy::new(|s| render_clear_button(ctx, target_ref, true, size, !show_clear, s))}
                    {Lazy::new(|s| render_chevron_toggle(show_clear, s))}
                } else {
                    {Lazy::new(render_combobox_chevron)}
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
            .map(|option| (option.label.get(ctx), option.lead_html()))
    });
    let show_clear = state.interactive && state.clearable && selected.is_some();
    let selected_ref = selected.as_ref().map(|(label, _)| label.as_str());
    let lead_ref = selected.as_ref().and_then(|(_, lead)| lead.as_ref());
    let target_ref = target.as_str();
    sink.render(view! {
        <div ..trigger>
            <span data-livecell-selected-label={target_ref}>
                @if selected_ref.is_some() {
                    {lead_ref}
                    {selected_ref}
                } else {
                    {Lazy::new(|s| render_placeholder_span(&state.placeholder, s))}
                }
            </span>
            @if state.interactive && state.clearable {
                {Lazy::new(|s| render_clear_button(ctx, target_ref, false, size, !show_clear, s))}
                {Lazy::new(|s| render_chevron_toggle(show_clear, s))}
            } else {
                {Lazy::new(render_combobox_chevron)}
            }
        </div>
    });
}

pub(super) fn render_clear_button(
    ctx: &ClosureCtx<'_>,
    target: &str,
    multiple: bool,
    size: Size,
    hidden: bool,
    sink: &mut RenderSink<'_>,
) {
    let params = if multiple {
        serde_json::to_string(&serde_json::json!([target, []]))
            .expect("select clear multiple params serialize")
    } else {
        serde_json::to_string(&[target, ""]).expect("select clear params serialize")
    };
    // 清除键保持可聚焦：有键盘替代操作后照 Mantine 改成 tabindex -1 加 aria-hidden。
    // 单选的替代操作是 allowDeselect（对已选项再按回车取消选中，层 2 做 Select 时补），多选是触发器上的 Backspace。
    let mut extra = AttrBag::new()
        .class("kxed-select-clear")
        .data("livecell-click", crate::sdui::FIELD_SELECT)
        .data("livecell-params", params)
        .attr("x-on:keydown.enter.stop", "")
        .attr("x-on:keydown.space.stop", "");
    if hidden {
        extra = extra.boolean("hidden", true);
    }
    crate::sdui::close_button(
        ctx.sdui("sdui-clear-selection"),
        size,
        crate::sdui::CloseVariant::Transparent,
        extra,
    )
    .render_to(sink);
}

fn render_chevron_toggle(hidden: bool, sink: &mut RenderSink<'_>) {
    if hidden {
        sink.render(view! {
            <span class="kxed-combobox-chevron" aria-hidden="true" hidden="">
                {crate::sdui::icons::chevron_down()}
            </span>
        });
    } else {
        render_combobox_chevron(sink);
    }
}

fn render_placeholder_span(placeholder: &str, sink: &mut RenderSink<'_>) {
    sink.render(view! {
        <span class={ElementKind::TREE_SELECT_PLACEHOLDER.default_classes()}>{placeholder}</span>
    });
}
