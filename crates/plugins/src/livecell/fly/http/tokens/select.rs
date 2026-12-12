use kxed_livecell::RenderSink;

/// 账户中心原生 HTTP 表单用的原生 `<select class="kxed-select">`，复用 `livecell.css`
/// `:is(.kxed-field, .kxed-pagination-size) > .kxed-select` 样式，与同排 `名称` 输入框等高对齐。
pub(super) fn render_expiry_select(
    aria_label: &str,
    selected: &str,
    options: &[(String, String)],
    disabled: bool,
    sink: &mut RenderSink<'_>,
) {
    sink.render(kxed_view::view! {
        <select
            id="kxed-fly-pat-expiry"
            name="expires_in_days"
            class="kxed-select"
            aria-label={aria_label}
            disabled={disabled}
        >
            @for (value, label) in options key=value.as_str() {
                <option value={value.as_str()} selected={value.as_str() == selected}>
                    {label.as_str()}
                </option>
            }
        </select>
    });
}
