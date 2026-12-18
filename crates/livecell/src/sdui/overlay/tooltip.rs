//! Tooltip：悬停或键盘聚焦时显示的一段说明，键盘可达且可被读屏关联。
//! 纯文本 Tooltip 默认直接挂 `data-kxed-tooltip-text` 零冗余 DOM 节点，由文档级 `tooltipPlugin` 按需懒复用全局唯一浮层；
//! 含服务端局部 morph 目标、自定义锚点 class 或内部控件预写 `aria-describedby` 的 Tooltip 保留内联隐藏面板路径。

use super::tooltip_inline::{attach_inline_tooltip, describe};
use super::{overlay_style, state_key, OverlayPlacement};
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, SchemaComponent, SchemaNode};
use crate::sdui::{push_style, AttrBag, AttrBagExt, HtmlBuffer, Lazy, RenderSink, RenderSsr};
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
    arrow: bool,
}

/// 显式 `key` 导出的说明 id。根元素不是被说明的控件时（下拉菜单的根是容器），调用方把它写到真正的控件上。
pub(crate) fn tooltip_id(key: &str) -> String {
    format!("kxed-tooltip-{}", state_key(key, "tooltip"))
}

/// 字段 label 与分节标题后的问号标记：说明出在问号的行尾一侧，Tooltip 不做视口碰撞检测，居中在上方时贴着容器起始边的标记会被视口裁掉一截。
pub(crate) fn help_mark(text: String, key: String, ctx: &ClosureCtx<'_>) -> Tooltip {
    let aria_label = ctx.sdui("sdui-field-tooltip");
    let mark = crate::sdui::render_to_string(|s| {
        crate::view! {
            <button
                type="button"
                class={crate::sdui::schema::ElementKind::FIELD_TOOLTIP.default_classes()}
                aria-label={aria_label.as_str()}
            >
                <span aria-hidden="true">"?"</span>
            </button>
        }
        .render_to(s);
    });
    Tooltip::raw_html(text, mark)
        .key(key)
        .inline_panel()
        .with_arrow()
}

impl Tooltip {
    /// `target` 是被说明的 schema 组件，说明关联到它渲染出的根元素上。
    pub fn make(text: impl IntoClosure<String>, target: impl SchemaComponent) -> Self {
        Self::node(text, SchemaNode::component(target))
    }

    /// 目标是一段现成的可信 HTML 字符串，例如图标或预渲染片段。
    pub fn raw_html(text: impl IntoClosure<String>, target: impl Into<String>) -> Self {
        Self::node(text, SchemaNode::raw_html(target))
    }

    /// 目标是任意实现 `RenderSsr` 的视图，例如 `PreEscaped`、文本或内联视图。
    pub fn view<V: RenderSsr + Send + Sync + 'static>(
        text: impl IntoClosure<String>,
        target: V,
    ) -> Self {
        Self::node(text, SchemaNode::view(target))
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
            arrow: false,
        }
    }

    /// 面板带指向触发器的箭头并与触发器居中对齐，照 Mantine Tooltip 的 `withArrow`；只有内联面板能带箭头，开启后不走全局复用浮层。
    pub(crate) fn with_arrow(mut self) -> Self {
        self.arrow = true;
        self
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

    pub fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        crate::sdui::bundles::push_ui_extras(sink);
        let text = self.text.get(ctx);
        if text.is_empty() {
            self.target.render(ctx, sink);
            return;
        }
        let mut target_buf = HtmlBuffer::new();
        let mut target_sink = RenderSink::new(&mut target_buf, sink.assets);
        self.target.render(ctx, &mut target_sink);
        let target_html = target_buf.into_string();
        if !self.inline_panel
            && !self.arrow
            && self.text_target.is_none()
            && self.describes_root
            && self.class.is_none()
        {
            attach_inline_tooltip(
                &target_html,
                &text,
                self.placement,
                self.focusable,
                self.open_delay,
                self.close_delay,
                sink,
            );
            push_style(sink, overlay_style());
            return;
        }
        let key = self
            .key
            .as_ref()
            .map_or_else(|| hashed_key(&text), |key| key.get(ctx));
        let id = tooltip_id(&key);
        let panel_attrs = AttrBag::new()
            .id(&id)
            .class("kxed-tooltip-panel")
            .boolean("hidden", true)
            .role("tooltip")
            .data("placement", self.placement.token());
        let mut anchor_attrs = AttrBag::new()
            .class("kxed-overlay-anchor kxed-tooltip")
            .data("kxed-tooltip", "");
        if let Some(delay) = self.open_delay {
            anchor_attrs = anchor_attrs.data("kxed-open-delay", delay.as_millis().to_string());
        }
        if let Some(delay) = self.close_delay {
            anchor_attrs = anchor_attrs.data("kxed-close-delay", delay.as_millis().to_string());
        }
        if let Some(class) = self.class {
            anchor_attrs = anchor_attrs.class(class);
        }
        let target = Lazy::new(|sink: &mut RenderSink<'_>| {
            if self.describes_root {
                describe(&target_html, &id, self.focusable, sink);
            } else {
                sink.buf.push_raw(&target_html);
            }
        });
        let text_ref = text.as_str();
        let content = Lazy::new(|sink: &mut RenderSink<'_>| {
            crate::view! {
                @if let Some(ref morph) = self.text_target {
                    <span id={format!("lc-{morph}")} data-livecell-id={morph.as_str()}>{text_ref}</span>
                } else {
                    {text_ref}
                }
            }
            .render_to(sink);
        });
        // 箭头是真实元素，Floating UI 的 arrow 中间件要量它；分两支渲染，不带箭头的说明面板结构保持不变。
        if self.arrow {
            crate::view! {
                <div ..anchor_attrs>
                    {target}
                    <span ..panel_attrs>{content}<span class="kxed-tooltip-arrow" aria-hidden="true"></span></span>
                </div>
            }
            .render_to(sink);
        } else {
            crate::view! {
                <div ..anchor_attrs>
                    {target}
                    <span ..panel_attrs>
                        @if let Some(ref morph) = self.text_target {
                            <span id={format!("lc-{morph}")} data-livecell-id={morph.as_str()}>{text_ref}</span>
                        } else {
                            {text_ref}
                        }
                    </span>
                </div>
            }
            .render_to(sink);
        }
        push_style(sink, overlay_style());
    }
}

crate::sdui::schema::impl_schema_render!(Tooltip);

/// 同一文字导出同一个 key，不同文字导出不同 key，结果只含十六进制字符，可直接进 id。FNV-1a 足够区分页面上的说明与行键，不需要密码学强度。
pub(crate) fn hashed_key(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}")
}
