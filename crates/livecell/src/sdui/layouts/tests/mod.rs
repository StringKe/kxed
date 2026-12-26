//! 布局组件的合同验证。断言只看渲染出的 HTML 与状态来源，不看源码文本。

mod collapse;
mod containers;
mod localized_tabs;
mod section_heading;
mod tab_groups;
mod tabs;
mod wizard;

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
