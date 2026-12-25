//! 可搜索单选的触发器照 Mantine Select searchable：触发器本身就是输入框，点击或按 Tab 进入即展开、打字即过滤，浮层里只剩选项。
//! 已选项的标签写在输入框的 placeholder 上，失焦时搜索词随浮层收起清空，输入框自然回到已选项的标签。

use super::trigger::render_clear_button;
use super::{ComboboxState, SELECT_TRIGGER, search_attrs};
use crate::sdui::fields::autocomplete::listbox::{list_id, render_combobox_chevron};
use crate::sdui::fields::select::Select;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, view};

/// 外框点击展开，落在清除键上的点击除外：清除键的 click 要冒泡到 document 由 runtime 派发。
const OPEN_UNLESS_CLEAR: &str =
    "open = $el.contains($event.target.closest('[data-livecell-click]')) ? false : true";

/// 可搜索单选且可交互时由它代替普通触发器。
pub(super) const fn inline_search(state: &ComboboxState<'_>) -> bool {
    state.searchable && !state.multiple && state.interactive
}

pub(super) fn render_search_trigger(
    field: &Select,
    ctx: &ClosureCtx<'_>,
    state: &ComboboxState<'_>,
    sink: &mut RenderSink<'_>,
) {
    let target = ctx.item_path(state.name);
    let size = field.field.size.get(ctx);
    let selected = state.selected_values.first().and_then(|value| {
        state
            .configured_options
            .iter()
            .find(|option| &option.value.get(ctx) == value)
            .map(|option| option.label.get(ctx))
    });
    let shell = AttrBag::new()
        .class(ElementKind::INPUT.default_classes())
        .class(SELECT_TRIGGER.default_classes())
        .class("kxed-select-search-trigger")
        .data("livecell-invalid-for", &target)
        .attr("x-on:click", OPEN_UNLESS_CLEAR);
    let mut input = search_attrs(field, ctx, state)
        .merge(&state.list_name)
        .class("kxed-select-search-input")
        .attr("type", "text")
        .attr("autocomplete", "off")
        .role("combobox")
        .aria("haspopup", "listbox")
        .aria("autocomplete", "list")
        .aria("controls", list_id(state.name))
        .attr("x-bind:aria-expanded", "open")
        .attr(
            "placeholder",
            selected.as_deref().unwrap_or(&state.placeholder),
        )
        .data("livecell-selected-label", &target)
        // 只认 Tab 进入，不监听 focus：选中、弹窗打开和补丁后脚本都会把焦点放回这里，那时展开会盖住下面的按钮。
        .attr("x-on:keyup.tab", "open = true")
        .attr("x-on:input", "open = true")
        .attr("x-on:keydown.arrow-down", "open = true")
        .attr("x-on:keydown.tab", "open = false");
    if selected.is_some() {
        input = input.data("kxed-has-value", "");
    }
    if ctx.validation_error(state.name).is_some() || field.field.error.is_some() {
        input = input
            .aria("invalid", "true")
            .aria("describedby", format!("{}-error", state.name));
    }
    let show_clear = state.clearable && selected.is_some();
    let target_ref = target.as_str();
    sink.render(view! {
        <div ..shell>
            <input ..input>
            @if show_clear {
                {Lazy::new(|s| render_clear_button(ctx, target_ref, false, size, s))}
            } else {
                {Lazy::new(render_combobox_chevron)}
            }
        </div>
    });
}
