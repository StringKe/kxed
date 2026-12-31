//! Repeater、Builder、KeyValue 与上传列表共用的条目按钮：只有图标的画成 subtle ActionIcon，文字键用默认变体的 Button。
//! 标签都已由调用方按语言解好，渲染不需要请求上下文，因此用空 `ClosureCtx`。

use crate::sdui::actions::{ActionIcon, Button};
use crate::sdui::icons;
use crate::sdui::schema::{ClosureCtx, Color, SchemaComponent, Size};
use crate::sdui::{AttrBag, PreEscaped, RenderSink};

/// 条目按钮的图标与语义：删除红色，折叠主色，其余中性灰。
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
            // 展开时朝上；收起时由 collection.css 转半圈。
            Self::Toggle => icons::chevron_up(),
        }
    }

    fn color(self) -> Color {
        match self {
            Self::Remove => Color::Danger,
            Self::Toggle => Color::Primary,
            _ => Color::Gray,
        }
    }
}

/// 图标键比字段常规档高一档，点击区随输入一起放大；Xl 已是顶档。
pub(super) fn icon_size(field_size: Size) -> Size {
    match field_size.regular() {
        Size::Xs => Size::Sm,
        Size::Sm => Size::Md,
        Size::Md => Size::Lg,
        _ => Size::Xl,
    }
}

pub(super) fn icon_button(label: &str, icon: CollectionIcon, field_size: Size) -> Button {
    let button = ActionIcon::make(label.to_string(), icon.svg())
        .subtle()
        .color(icon.color())
        .size(icon_size(field_size));
    // 上下移、删除、折叠看图标就懂；复制图标和「复制到剪贴板」同形，靠说明区分。
    match icon {
        CollectionIcon::Clone => button.tooltip(label.to_string()),
        _ => button,
    }
}

/// 文字键（添加条目、添加块类型）：default 变体，档位取所在字段的档，与同字段的输入同高。
pub(super) fn text_button(label: &str, field_size: Size) -> Button {
    Button::make(label.to_string())
        .variant_default()
        .size(field_size.regular())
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

/// 上传入口与失败说明旁的键只调前端组件的方法，不发请求。`click` 是组件方法，其余指令原样挂上。
pub(super) fn local_button_html(
    button: Button,
    click: &str,
    directives: &[(&str, &str)],
) -> String {
    let button = directives.iter().fold(
        button.alpine("x-on:click", click.to_string()),
        |button, (name, value)| button.alpine(name.to_string(), value.to_string()),
    );
    button_html(&button)
}

pub(super) fn render_collection_action_button(
    label: &str,
    icon: CollectionIcon,
    field_size: Size,
    action: &str,
    params: &serde_json::Value,
    sink: &mut RenderSink<'_>,
) {
    render_button(
        &wire(icon_button(label, icon, field_size), action, params),
        sink,
    );
}

/// 上移、下移：多于一条时每条都画两个键，到头的一个禁用而不是省掉，各行按钮列位一致。
pub(super) fn render_collection_step_button(
    label: &str,
    direction: i8,
    disabled: bool,
    field_size: Size,
    action: &str,
    params: &serde_json::Value,
    sink: &mut RenderSink<'_>,
) {
    let icon = if direction < 0 {
        CollectionIcon::Up
    } else {
        CollectionIcon::Down
    };
    let mut button = wire(icon_button(label, icon, field_size), action, params);
    // 参数里的现下标：字段内置动作排在字段名之后，应用动作排在最前。点下后由 kxed:reorder 念出新位置。
    let at = usize::from(action.starts_with("$field."));
    if !disabled && let Some(index) = params[at].as_i64() {
        let to = index + i64::from(direction) + 1;
        button = button.alpine("data-livecell-moved", to.to_string());
    }
    render_button(&button.disabled_if(disabled), sink);
}

/// 可折叠条目的作用域，挂在条目外壳上。简化形态的条目没有折叠键也带它，脚本因此在这里登记。
pub(super) fn collection_item_scope(
    shell: AttrBag,
    collapsed: bool,
    sink: &mut RenderSink<'_>,
) -> AttrBag {
    crate::sdui::bundles::push_sdui_components(sink);
    shell.attr(
        "x-data",
        format!("kxedCollectionItem({{open: {}}})", !collapsed),
    )
}

/// 行内按钮名带上条目名，读屏与语音控制靠它分清是哪一条。语序由各语言的 `{ $item }` 文案决定。
pub(super) fn item_button_label(ctx: &ClosureCtx<'_>, key: &str, item: &str) -> String {
    ctx.sdui_with(key, &[("item", item.into())])
}

/// 折叠开关只切条目的局部状态，不发请求：Repeater 与 Builder 共用。
pub(super) fn render_collection_toggle_button(
    label: &str,
    field_size: Size,
    sink: &mut RenderSink<'_>,
) {
    let button = icon_button(label, CollectionIcon::Toggle, field_size)
        .extra_attribute("data-kxed-item-toggle", "")
        .alpine("x-on:click", "toggleItem()")
        .alpine(":aria-expanded", "open");
    render_button(&button, sink);
}
