use kxed_livecell::elements::{HtmlButton, HtmlDiv, HtmlInput, HtmlSpan, ToHtml};
use kxed_livecell::Html as Content;

/// 账户中心原生 HTTP 表单用的自定义单选下拉，与 Livecell `SimpleSelect` 同 DOM 契约。
/// 提交表单时读取隐藏 input `name="expires_in_days"` 的值。
pub(super) fn expiry_select(
    aria_label: &str,
    selected: &str,
    options: &[(String, String)],
    disabled: bool,
) -> Content {
    let current_label = options
        .iter()
        .find(|(value, _)| value == selected)
        .or_else(|| options.first())
        .map_or(selected, |(_, label)| label.as_str());

    let mut hidden = HtmlInput::new()
        .r#type("hidden")
        .name("expires_in_days")
        .value(selected)
        .data("kxed-select-input", "");
    if disabled {
        hidden = hidden.disabled();
    }

    let mut trigger = HtmlButton::new()
        .r#type("button")
        .id("kxed-fly-pat-expiry")
        .class("kxed-input kxed-select-trigger")
        .role("combobox")
        .aria("haspopup", "listbox")
        .aria("expanded", "false")
        .aria("label", aria_label);
    trigger = if disabled {
        trigger.disabled().aria("disabled", "true")
    } else {
        trigger
            .attr("x-bind:aria-expanded", "open")
            .attr("x-on:click", "open = !open")
            .attr("x-on:keydown.arrow-down.prevent", "open = true")
    };
    trigger = trigger.child(
        HtmlSpan::new()
            .class("kxed-select-trigger-text")
            .data("kxed-select-label", "")
            .child(Content::text(current_label)),
    );

    let items = options.iter().map(|(value, label)| {
        let mut button = HtmlButton::new()
            .class("kxed-select-option")
            .r#type("button")
            .role("option")
            .aria("selected", (value == selected).to_string())
            .data("kxed-value", value)
            .data("kxed-label", label)
            .attr("x-on:click", "open = false")
            .child(Content::text(label));
        if disabled {
            button = button.disabled();
        }
        button.to_html()
    });

    let dropdown = HtmlDiv::new()
        .class("kxed-select-dropdown")
        .attr("x-show", "open")
        .attr("x-cloak", "")
        .attr("x-transition:enter", "kxed-motion-slide-enter")
        .attr("x-transition:leave", "kxed-motion-slide-leave")
        .child(
            HtmlDiv::new()
                .class("kxed-select-list")
                .role("listbox")
                .aria("label", aria_label)
                .children(items),
        );

    HtmlDiv::new()
        .class("kxed-select-panel kxed-picker-root")
        .data("livecell-custom-select", "")
        .attr("x-data", "kxedPicker()")
        .attr("x-on:keydown.escape", "escape($event)")
        .attr("x-on:click.outside", "open = false")
        .child(hidden)
        .child(trigger)
        .child(dropdown)
        .to_html()
}
