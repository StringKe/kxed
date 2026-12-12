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
    sink.buf.push_static(
        "<select id=\"kxed-fly-pat-expiry\" name=\"expires_in_days\" class=\"kxed-select\" aria-label=\"",
    );
    sink.buf.push_attr_escaped(aria_label);
    sink.buf.push_static("\"");
    if disabled {
        sink.buf.push_static(" disabled");
    }
    sink.buf.push_static(">");
    for (value, label) in options {
        sink.buf.push_static("<option value=\"");
        sink.buf.push_attr_escaped(value);
        sink.buf.push_static("\"");
        if value == selected {
            sink.buf.push_static(" selected");
        }
        sink.buf.push_static(">");
        sink.buf.push_escaped(label);
        sink.buf.push_static("</option>");
    }
    sink.buf.push_static("</select>");
}
