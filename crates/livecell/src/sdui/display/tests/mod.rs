//! 展示组件的合同验证。断言只看公开 API 渲染出的 HTML 与资产，不看源码文本。

mod badge;
mod burger;
mod code;
mod divider;
mod indicator;
mod money;
mod number;
mod phone_preview;
mod tag;
mod text;
mod value;

/// 取出第一个 `name="..."` 属性的值。
fn attribute<'a>(html: &'a str, name: &str) -> Option<&'a str> {
    let marker = format!(" {name}=\"");
    let start = html.find(&marker)? + marker.len();
    html[start..].split('"').next()
}
