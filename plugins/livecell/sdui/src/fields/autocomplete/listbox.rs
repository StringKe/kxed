//! Autocomplete、Mentions 与 Cascader 共用的弹出列表件。焦点始终留在 combobox 控件上，
//! 选项经 aria-activedescendant 指向，方向键与 Enter 由 browser runtime 的 combobox 插件处理。

use crate::schema::{ClosureCtx, ElementKind};
use crate::{Html, HtmlAttributes, HtmlDiv, HtmlLi, HtmlP, HtmlUl, Style, ToHtml};

/// 控件与浮层的共同容器，边框画在这里：`FieldChrome::Input` 的 overflow 会裁掉浮层。
pub(in crate::fields) const ROOT: ElementKind = ElementKind::new("kxed-picker-root");
pub(in crate::fields) const POPUP: ElementKind = ElementKind::new("kxed-picker-popup");
pub(in crate::fields) const LIST: ElementKind = ElementKind::new("kxed-picker-list");
pub(in crate::fields) const OPTION: ElementKind = ElementKind::new("kxed-picker-option");
pub(in crate::fields) const STATUS: ElementKind = ElementKind::new("kxed-picker-status");

/// 弹层开合是 Alpine 局部状态，morph 保留组件 state，服务端重渲染选项时浮层不会被收起。
pub(in crate::fields) const OPEN_SCOPE: &str = "{open:false}";

/// 只有标了 `data-kxed-close` 的选项在点击后收起浮层，Cascader 展开下一级时浮层保持打开。
pub(in crate::fields) const CLOSE_ON_PICK: &str =
    "open = $event.target.closest('[data-kxed-close]') ? false : open";

pub(in crate::fields) fn picker_style() -> Style {
    crate::style!(file: "assets/pickers.css")
}

/// 下拉面板的开合过渡：`x-show` 切换时进入与离开各挂一个 class，动画由 engine 的 motion 样式定义。
pub(crate) fn slide_motion(panel: HtmlDiv) -> HtmlDiv {
    panel
        .attr("x-transition:enter", "kxed-motion-slide-enter")
        .attr("x-transition:leave", "kxed-motion-slide-leave")
}

pub(in crate::fields) fn list_id(name: &str) -> String {
    format!("{name}-listbox")
}

pub(in crate::fields) fn option_id(list_id: &str, index: usize) -> String {
    format!("{list_id}-{index}")
}

/// combobox 控件的 ARIA 与键盘接线。`aria-expanded` 由 Alpine 按 `open` 绑定，
/// 服务端不写静态值，否则 morph 会把打开中的浮层标回收起。
pub(in crate::fields) fn combobox(attributes: HtmlAttributes, list_id: &str) -> HtmlAttributes {
    attributes
        .role("combobox")
        .aria("controls", list_id)
        .aria("haspopup", "listbox")
        .attr("x-bind:aria-expanded", "open ? 'true' : 'false'")
        .data("livecell-combobox", list_id)
}

/// 一条已求值的列表选项。`action` 为空时选项只承载展示，交给浏览器插件自行处理点击。
pub(in crate::fields) struct ListOption<'a> {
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
    pub fn render(self) -> Html {
        let mut item = HtmlLi::new()
            .id(self.id)
            .class(OPTION.default_classes())
            .role("option")
            .aria("selected", self.selected.to_string())
            .data("livecell-key", self.key)
            .child(Html::text(self.label));
        if self.disabled {
            return item.aria("disabled", "true").to_html();
        }
        for (name, value) in self.data {
            item = item.data(name, value);
        }
        if let Some((action, params)) = self.action {
            item = item
                .data("livecell-click", action)
                .data("livecell-params", params);
        }
        if self.close {
            item = item.data("kxed-close", "");
        }
        item.to_html()
    }
}

pub(in crate::fields) fn listbox(id: &str, label: &str, options: Vec<Html>) -> Html {
    HtmlUl::new()
        .id(id)
        .class(LIST.default_classes())
        .role("listbox")
        .aria("label", label)
        .children(options)
        .to_html()
}

/// 加载中与空结果的提示。两者都是 live region，屏幕阅读器在服务端重渲染后读出变化。
pub(in crate::fields) fn status(text: &str) -> Html {
    HtmlP::new()
        .class(STATUS.default_classes())
        .role("status")
        .child(Html::text(text))
        .to_html()
}

pub(in crate::fields) fn store_text(ctx: &ClosureCtx<'_>, path: &str) -> String {
    ctx.get(path)
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string()
}
