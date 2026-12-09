use kxed_livecell::elements::{HtmlOption, HtmlSelect, ToHtml};
use kxed_livecell::Html as Content;

/// 账户中心原生 HTTP 表单用的原生 `<select class="kxed-select">`，复用 `livecell.css`
/// `:is(.kxed-field, .kxed-pagination-size) > .kxed-select` 样式，与同排 `名称` 输入框等高对齐。
pub(super) fn expiry_select(
    aria_label: &str,
    selected: &str,
    options: &[(String, String)],
    disabled: bool,
) -> Content {
    let mut select = HtmlSelect::new()
        .id("kxed-fly-pat-expiry")
        .name("expires_in_days")
        .class("kxed-select")
        .aria("label", aria_label);
    if disabled {
        select = select.disabled();
    }
    let items = options.iter().map(|(value, label)| {
        let mut option = HtmlOption::new()
            .value(value)
            .child(Content::text(label));
        if value == selected {
            option = option.selected();
        }
        option.to_html()
    });
    select.children(items).to_html()
}
