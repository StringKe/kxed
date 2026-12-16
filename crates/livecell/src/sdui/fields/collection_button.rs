//! Repeater、Builder、KeyValue 与上传列表共用的条目按钮：只有图标的画成 subtle ActionIcon，文字键用默认变体的 Button。
//! 标签都已由调用方按语言解好，渲染不需要请求上下文，因此用空 `ClosureCtx`。

use crate::sdui::actions::{ActionIcon, Button};
use crate::sdui::icons;
use crate::sdui::schema::{ClosureCtx, Color, SchemaComponent};
use crate::sdui::{PreEscaped, RenderSink};

/// 条目按钮的图标与语义：删除红色，其余中性灰。
#[derive(Clone, Copy)]
pub(super) enum CollectionIcon {
    Up,
    Down,
    Clone,
    Remove,
    Toggle,
}

impl CollectionIcon {
    fn svg(self) -> PreEscaped<String> {
        match self {
            Self::Up => icons::chevron_up(),
            Self::Down => icons::chevron_down(),
            Self::Clone => icons::copy(),
            Self::Remove => icons::trash(),
            Self::Toggle => icons::chevrons_up_down(),
        }
    }

    fn color(self) -> Color {
        match self {
            Self::Remove => Color::Danger,
            _ => Color::Gray,
        }
    }
}

pub(super) fn icon_button(label: &str, icon: CollectionIcon) -> Button {
    ActionIcon::make(label.to_string(), icon.svg())
        .subtle()
        .color(icon.color())
}

/// 文字键（添加条目、添加块类型）：default 变体，不带虚线框。
pub(super) fn text_button(label: &str) -> Button {
    Button::make(label.to_string()).variant_default()
}

pub(super) fn wire(button: Button, action: &str, params: &serde_json::Value) -> Button {
    let arguments = params
        .as_array()
        .cloned()
        .expect("collection action params are an array");
    button.action(action.to_string()).arguments(arguments)
}

pub(super) fn render_button(button: &Button, sink: &mut RenderSink<'_>) {
    button.render_schema(&ClosureCtx::empty(), sink);
}

pub(super) fn button_html(button: &Button) -> String {
    crate::sdui::render_to_string(|sink| render_button(button, sink))
}

/// 本地预览条目由 Alpine 模板循环生成，删除键只挂前端点击。
pub(super) fn local_remove_html(label: &str) -> String {
    button_html(
        &icon_button(label, CollectionIcon::Remove).alpine("x-on:click", "removePreview(item.id)"),
    )
}

pub(super) fn render_collection_action_button(
    label: &str,
    icon: CollectionIcon,
    action: &str,
    params: &serde_json::Value,
    sink: &mut RenderSink<'_>,
) {
    render_button(&wire(icon_button(label, icon), action, params), sink);
}

/// 折叠开关只切 Alpine 局部状态，不发请求：Repeater 与 Builder 共用。
pub(super) fn render_collection_toggle_button(
    aria_label_key: &str,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let label = ctx.sdui(aria_label_key);
    let button = icon_button(&label, CollectionIcon::Toggle)
        .alpine("x-on:click", "open=!open")
        .alpine(":aria-expanded", "open");
    render_button(&button, sink);
}
