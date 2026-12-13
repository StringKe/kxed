//! Autocomplete、Mentions 与 Cascader 共用的弹出列表件。
//! 焦点始终留在 combobox 控件上，选项经 aria-activedescendant 指向，方向键与 Enter 由 browser runtime 的 combobox 插件处理。

use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{view, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr, Style};

/// 控件与浮层的共同容器，边框画在这里：`FieldChrome::Input` 的 overflow 会裁掉浮层。
pub(in crate::sdui::fields) const ROOT: ElementKind = ElementKind::new("kxed-picker-root");
pub(in crate::sdui::fields) const POPUP: ElementKind = ElementKind::new("kxed-picker-popup");
pub(in crate::sdui::fields) const LIST: ElementKind = ElementKind::new("kxed-picker-list");
pub(in crate::sdui::fields) const OPTION: ElementKind = ElementKind::new("kxed-picker-option");
pub(in crate::sdui::fields) const STATUS: ElementKind = ElementKind::new("kxed-picker-status");
/// Cascader 与 TreeSelect 多选的已选项排在触发器之外：按钮嵌进 `role="combobox"` 会成为嵌套的可交互元素。
/// 触发器的 `data-livecell-tag-remove` 写这个容器的 id，聚焦触发器按 Backspace 移除最后一项。
pub(in crate::sdui::fields) const TAG_LIST: ElementKind = ElementKind::new("kxed-tag-list");

/// 已选项容器的 id，触发器的 `data-livecell-tag-remove` 指向它。
pub(in crate::sdui::fields) fn tag_list_id(name: &str) -> String {
    format!("{name}-tags")
}

/// 弹层开合是 Alpine 局部状态，morph 保留组件 state，服务端重渲染选项时浮层不会被收起。
pub(in crate::sdui::fields) const OPEN_SCOPE: &str = "kxedPicker()";

/// 只有标了 `data-kxed-close` 的选项在点击后收起浮层，Cascader 展开下一级时浮层保持打开。
pub(in crate::sdui::fields) const CLOSE_ON_PICK: &str =
    "open = $event.target.closest('[data-kxed-close]') ? false : open";

/// 已选项标签上的移除键，TagsInput、Cascader 与 TreeSelect 同一结构：可 Tab 聚焦的 button 加叉号图标，动作由调用方经 `extra` 补上。
pub(in crate::sdui::fields) fn remove_key(
    label: impl Into<String>,
    extra: AttrBag,
    sink: &mut RenderSink<'_>,
) {
    let attrs = AttrBag::new()
        .attr("type", "button")
        .class(ElementKind::TAG_CLOSE.default_classes())
        .aria("label", label)
        .merge(&extra);
    sink.render(view! {
        <button ..attrs>
            <span class="kxed-close-icon" aria-hidden="true">
                {Lazy::new(|s: &mut RenderSink<'_>| crate::sdui::icons::x().render_to(s))}
            </span>
        </button>
    });
}

pub(in crate::sdui::fields) fn picker_style() -> Style {
    crate::sdui::style!(file: "assets/pickers.css")
}

/// 字段下拉面板挂上 `DROPDOWN_TRANSITION`，与 Menu 共用同一对 class。
pub(crate) fn slide_motion(panel: AttrBag) -> AttrBag {
    crate::sdui::overlay::DROPDOWN_TRANSITION
        .into_iter()
        .fold(panel, |panel, (name, value)| panel.attr(name, value))
}

pub(in crate::sdui::fields) fn list_id(name: &str) -> String {
    format!("{name}-listbox")
}

pub(in crate::sdui::fields) fn option_id(list_id: &str, index: usize) -> String {
    format!("{list_id}-{index}")
}

/// combobox 控件的 ARIA 与键盘接线。`aria-expanded` 由 Alpine 按 `open` 绑定，服务端不写静态值，否则 morph 会把打开中的浮层标回收起。
pub(in crate::sdui::fields) fn combobox(attributes: AttrBag, list_id: &str) -> AttrBag {
    attributes
        .role("combobox")
        .aria("controls", list_id)
        .aria("haspopup", "listbox")
        .attr("x-bind:aria-expanded", "open ? 'true' : 'false'")
        .data("livecell-combobox", list_id)
}

/// 一条已求值的列表选项。`action` 为空时选项只承载展示，交给浏览器插件自行处理点击。
pub(in crate::sdui::fields) struct ListOption<'a> {
    pub id: String,
    pub key: String,
    pub label: &'a str,
    pub selected: bool,
    pub disabled: bool,
    pub action: Option<(&'static str, String)>,
    pub close: bool,
    /// 交给浏览器插件的附加 `data-*` 属性，只在选项可用时输出。
    pub data: Vec<(&'static str, String)>,
}

impl ListOption<'_> {
    pub fn render(self, sink: &mut RenderSink<'_>) {
        crate::sdui::bundles::push_sdui_components(sink);
        crate::sdui::bundles::push_form_widgets(sink);
        let mut attrs = AttrBag::new()
            .id(self.id)
            .class(OPTION.default_classes())
            .role("option")
            .aria("selected", self.selected.to_string())
            .data("livecell-key", self.key);
        if self.disabled {
            attrs = attrs.aria("disabled", "true");
        } else {
            for (name, value) in self.data {
                attrs = attrs.data(name, value);
            }
            if let Some((action, params)) = self.action {
                attrs = attrs
                    .data("livecell-click", action)
                    .data("livecell-params", params);
            }
            if self.close {
                attrs = attrs.data("kxed-close", "");
            }
        }
        sink.render(view! { <li ..attrs>{self.label}</li> });
    }
}

pub(in crate::sdui::fields) fn listbox(
    id: &str,
    label: &str,
    body: impl FnOnce(&mut RenderSink<'_>),
    sink: &mut RenderSink<'_>,
) {
    let body = std::cell::Cell::new(Some(body));
    let class = LIST.default_classes();
    sink.render(view! {
        <ul id=id class=class role="listbox" aria-label=label>
            {Lazy::new(|s: &mut RenderSink<'_>| {
                if let Some(f) = body.take() {
                    f(s);
                }
            })}
        </ul>
    });
}

/// 加载中与空结果的提示。两者都是 live region，屏幕阅读器在服务端重渲染后读出变化。
pub(in crate::sdui::fields) fn status(text: &str, sink: &mut RenderSink<'_>) {
    let class = STATUS.default_classes();
    sink.render(view! { <p class=class role="status">{text}</p> });
}

pub(in crate::sdui::fields) fn store_text(ctx: &ClosureCtx<'_>, path: &str) -> String {
    ctx.get(path)
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string()
}
