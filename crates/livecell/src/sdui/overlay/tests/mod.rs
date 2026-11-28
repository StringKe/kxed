//! 浮层组件的合同验证。断言只看公开 API 渲染出的 HTML、store 往返与事件解析，不看源码文本。

mod anchored;
mod drawer;
mod popconfirm;

use crate::sdui::schema::ClosureCtx;
use crate::sdui::{RenderOperation, Viewer};
use serde_json::Value;
use std::collections::BTreeMap;

fn render_ctx<'a>(
    errors: &'a BTreeMap<String, Vec<String>>,
    state: &'a Value,
    viewer: &'a Viewer,
) -> ClosureCtx<'a> {
    ClosureCtx::for_render(errors, state, viewer, RenderOperation::Event, false)
}

/// 取出第一个 `name="..."` 属性的值。
fn attribute<'a>(html: &'a str, name: &str) -> Option<&'a str> {
    let marker = format!(" {name}=\"");
    let start = html.find(&marker)? + marker.len();
    html[start..].split('"').next()
}
