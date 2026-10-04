//! 工具栏的 Alpine 作用域与调用表达式。改写 textarea 并派发冒泡 input 的逻辑在 runtime 的
//! `kxedMarkdown` 组件里，这里只拼调用参数。

/// textarea 的 `x-ref` 名，工具栏表达式按这个名字取控件，两处必须一致。
pub(super) const EDITOR_REF: &str = "mdEditor";

/// 字段 wrapper 的 `x-data`。
pub(super) const TOOLBAR_SCOPE: &str = "kxedMarkdown()";

/// 一个按钮的 `x-on:click` 表达式，控件由 `$refs` 直接传进 `insert`。
pub(super) fn insert_call(before: &str, after: &str, mode: &str) -> String {
    format!(
        "insert($refs.{EDITOR_REF}, {}, {}, {})",
        js_string(before),
        js_string(after),
        js_string(mode)
    )
}

/// 把标记写成 JS 单引号字符串字面量。自定义按钮可以带任意字符，
/// 引号与反斜杠不转义会让整段表达式解析失败。
fn js_string(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len() + 2);
    escaped.push('\'');
    for character in value.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            '\'' => escaped.push_str("\\'"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            _ => escaped.push(character),
        }
    }
    escaped.push('\'');
    escaped
}
