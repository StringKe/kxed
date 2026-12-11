//! Tooltip：悬停或键盘聚焦时显示的一段说明，键盘可达且可被读屏关联。
//! 纯文本 Tooltip 默认直接挂 `data-kxed-tooltip-text` 零冗余 DOM 节点，由文档级 `tooltipPlugin` 按需懒复用全局唯一浮层；
//! 含服务端局部 morph 目标、自定义锚点 class 或内部控件预写 `aria-describedby` 的 Tooltip 保留内联隐藏面板路径。

use super::tooltip_inline::{attach_inline_tooltip, describe};
use super::{overlay_style, state_key, OverlayPlacement};
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, SchemaComponent, SchemaNode};
use crate::sdui::{Html, HtmlDiv, HtmlSpan, ToHtml};
use std::time::Duration;

pub struct Tooltip {
    text: Closure<String>,
    target: SchemaNode,
    key: Option<Closure<String>>,
    placement: OverlayPlacement,
    focusable: bool,
    describes_root: bool,
    open_delay: Option<Duration>,
    close_delay: Option<Duration>,
    class: Option<&'static str>,
    text_target: Option<String>,
    inline_panel: bool,
}

/// 显式 `key` 导出的说明 id。根元素不是被说明的控件时（下拉菜单的根是容器），调用方把它写到真正的控件上。
pub(crate) fn tooltip_id(key: &str) -> String {
    format!("kxed-tooltip-{}", state_key(key, "tooltip"))
}

impl Tooltip {
    /// `target` 是被说明的 schema 组件，说明关联到它渲染出的根元素上。
    pub fn make(text: impl IntoClosure<String>, target: impl SchemaComponent) -> Self {
        Self::node(text, SchemaNode::component(target))
    }

    /// 目标是一段现成的 `Html`，例如图标。
    pub fn html(text: impl IntoClosure<String>, target: impl Into<Html>) -> Self {
        Self::node(text, SchemaNode::html(target))
    }

    fn node(text: impl IntoClosure<String>, target: SchemaNode) -> Self {
        Self {
            text: text.into_closure(),
            target,
            key: None,
            placement: OverlayPlacement::Top,
            focusable: false,
            describes_root: true,
            open_delay: None,
            close_delay: None,
            class: None,
            text_target: None,
            inline_panel: false,
        }
    }

    /// 强制渲染内联隐藏面板（例如表单字段输入框在外部通过 `aria-describedby="kxed-tooltip-field-*"` 直接引用面板 id）。
    pub(crate) fn inline_panel(mut self) -> Self {
        self.inline_panel = true;
        self
    }

    /// 说明文字包进一个 morph target，推送端用 `Effect::Morph` 只换这段文字，面板与关联保留。
    pub(crate) fn text_target(mut self, target: String) -> Self {
        self.text_target = Some(target);
        self
    }

    /// 组件库内部给外层锚点加一个 class，例如侧栏导航按折叠态决定是否显示说明。
    pub(crate) fn class(mut self, class: &'static str) -> Self {
        self.class = Some(class);
        self
    }

    /// 不往目标根元素里写 `aria-describedby`，由调用方按 `tooltip_id(key)` 写到根元素里面的控件上。
    pub(crate) fn described_inside(mut self) -> Self {
        self.describes_root = false;
        self
    }

    /// 页面上的唯一标识，决定说明元素的 id。默认由说明文字导出，同一文字导出同一个 id；同一段说明在一页里出现多次（列表、表格的每一行）时按行键或序号给出不同的 key，否则 id 重复。
    pub fn key(mut self, key: impl IntoClosure<String>) -> Self {
        self.key = Some(key.into_closure());
        self
    }

    pub fn placement(mut self, placement: OverlayPlacement) -> Self {
        self.placement = placement;
        self
    }

    /// 目标根元素本身不可聚焦（图标、文本）时给它补 `tabindex="0"`，键盘用户才能触发说明。
    pub fn focusable(mut self) -> Self {
        self.focusable = true;
        self
    }

    /// 覆盖 `--kxed-delay-hover-open`。
    pub fn open_delay(mut self, delay: Duration) -> Self {
        self.open_delay = Some(delay);
        self
    }

    /// 覆盖 `--kxed-delay-hover-close`。
    pub fn close_delay(mut self, delay: Duration) -> Self {
        self.close_delay = Some(delay);
        self
    }

    pub fn render(&self) -> Html {
        self.render_schema(&ClosureCtx::empty())
    }
}

impl SchemaComponent for Tooltip {
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        let text = self.text.get(ctx);
        let target = self.target.render(ctx);
        if text.is_empty() {
            return target;
        }
        if !self.inline_panel
            && self.text_target.is_none()
            && self.describes_root
            && self.class.is_none()
        {
            return attach_inline_tooltip(
                target,
                &text,
                self.placement,
                self.focusable,
                self.open_delay,
                self.close_delay,
            )
            .style(overlay_style());
        }
        let key = self
            .key
            .as_ref()
            .map_or_else(|| hashed_key(&text), |key| key.get(ctx));
        let id = tooltip_id(&key);
        let panel = HtmlSpan::new()
            .id(&id)
            .class("kxed-tooltip-panel")
            .data("placement", self.placement.token())
            .role("tooltip")
            .attr("hidden", "");
        let mut anchor = HtmlDiv::new()
            .class("kxed-overlay-anchor kxed-tooltip")
            .data("kxed-tooltip", "");
        if let Some(delay) = self.open_delay {
            anchor = anchor.data("kxed-open-delay", delay.as_millis().to_string());
        }
        if let Some(delay) = self.close_delay {
            anchor = anchor.data("kxed-close-delay", delay.as_millis().to_string());
        }
        if let Some(class) = self.class {
            anchor = anchor.class(class);
        }
        let target = if self.describes_root {
            describe(target, &id, self.focusable)
        } else {
            target
        };
        let content = match &self.text_target {
            Some(morph) => HtmlSpan::new()
                .id(format!("lc-{morph}"))
                .data("livecell-id", morph)
                .child(Html::text(&text))
                .to_html(),
            None => Html::text(&text),
        };
        anchor
            .child(target)
            .child(panel.child(content))
            .to_html()
            .style(overlay_style())
    }
}

/// 同一文字导出同一个 key，不同文字导出不同 key，结果只含十六进制字符，可直接进 id。FNV-1a 足够区分页面上的说明与行键，不需要密码学强度。
pub(crate) fn hashed_key(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}")
}
