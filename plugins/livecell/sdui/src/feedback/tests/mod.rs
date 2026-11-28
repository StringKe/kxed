//! 反馈组件的合同验证。断言只看公开 API 渲染出的 HTML 与资产，不看源码文本。

mod indicators;
mod offline;
mod progress;
mod result;
mod status;

/// 取出第一个 `name="..."` 属性的值。
fn attribute<'a>(html: &'a str, name: &str) -> Option<&'a str> {
    let marker = format!(" {name}=\"");
    let start = html.find(&marker)? + marker.len();
    html[start..].split('"').next()
}
