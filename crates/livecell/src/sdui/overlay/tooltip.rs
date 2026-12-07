//! Tooltip：悬停或键盘聚焦时显示的一段说明，键盘可达且可被读屏关联。`aria-describedby` 在服务端写进目标的根元素，morph 不会把它冲掉，也不依赖 Alpine 初始化。

use super::{hover_data, overlay_style, state_key, OverlayPlacement, ANCHORED_TRANSITION};
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, SchemaComponent, SchemaNode};
use crate::sdui::{Html, HtmlDiv, HtmlSpan, ToHtml};
use std::time::Duration;

/// 原生可聚焦的根元素。其他根元素只有调用 `focusable` 才补 `tabindex`，否则一个包着按钮的容器会在 Tab 序列里多出一站。
const FOCUSABLE_TAGS: [&str; 5] = ["a", "button", "input", "select", "textarea"];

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
        }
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
        let key = self
            .key
            .as_ref()
            .map_or_else(|| hashed_key(&text), |key| key.get(ctx));
        let id = tooltip_id(&key);
        let mut panel = HtmlSpan::new()
            .id(&id)
            .class("kxed-tooltip-panel")
            .data("placement", self.placement.token())
            .role("tooltip")
            .attr("x-show", "open")
            .attr("x-cloak", "");
        for (name, value) in ANCHORED_TRANSITION {
            panel = panel.attr(name, value);
        }
        let mut anchor = HtmlDiv::new().class("kxed-overlay-anchor kxed-tooltip");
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
            .attr("x-data", hover_data(self.open_delay, self.close_delay))
            .attr("x-on:mouseenter", "enter()")
            .attr("x-on:mouseleave", "leave()")
            .attr("x-on:focusin", "focusIn()")
            .attr("x-on:focusout", "focusOut($event)")
            .attr("x-on:keydown.escape", "escape($event)")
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

/// 在目标根元素的开始标签里补 `aria-describedby`。目标是服务端渲染出的受信 HTML，第一个字符就是根元素的 `<`；不是元素（纯文本或空）时包一层 span 承载关联。
fn describe(target: Html, id: &str, focusable: bool) -> Html {
    let markup = target.__rendered();
    let tag_end = markup
        .strip_prefix('<')
        .and_then(|rest| {
            rest.find(|character: char| {
                character.is_ascii_whitespace() || character == '>' || character == '/'
            })
        })
        .map(|index| index + 1);
    let tag = tag_end
        .map(|end| &markup[1..end])
        .filter(|tag| !tag.is_empty() && tag.bytes().all(|byte| byte.is_ascii_alphanumeric()));
    let (Some(end), Some(tag)) = (tag_end, tag) else {
        let mut span = HtmlSpan::new()
            .class("kxed-tooltip-target")
            .aria("describedby", id);
        if focusable {
            span = span.tabindex(0);
        }
        return span.child(target).to_html();
    };
    let escaped_id = kxed_utils::text::escape_html_attr(id);
    let needs_tabindex = focusable && !FOCUSABLE_TAGS.iter().any(|t| tag.eq_ignore_ascii_case(t));
    let extra_len = " aria-describedby=\"\"".len()
        + escaped_id.len()
        + if needs_tabindex {
            " tabindex=\"0\"".len()
        } else {
            0
        };
    let mut output = String::with_capacity(markup.len() + extra_len);
    output.push_str(&markup[..end]);
    output.push_str(" aria-describedby=\"");
    output.push_str(&escaped_id);
    output.push('"');
    if needs_tabindex {
        output.push_str(" tabindex=\"0\"");
    }
    output.push_str(&markup[end..]);
    Html::dangerously_from_raw(output).with_assets(target.assets())
}
