//! 保存前确认的两种外观：单纯的确认是提交按钮旁的气泡，带明细或危险的确认是居中弹窗。两者都由服务端的挂起状态决定出现与消失。

use super::FormConfirm;
use crate::sdui::overlay::{OverlayPlacement, overlay_style, popconfirm_panel, state_key};
use crate::sdui::schema::{Color, ElementKind};
use crate::sdui::{
    AttrBag, AttrBagExt, Button, ClosureCtx, Lazy, RenderCtx, RenderSink, RenderSsr,
    SchemaComponent, SchemaRender, push_style,
};

/// 传给 `FormShell` 渲染确认的视图参数。
pub(crate) struct FormConfirmView<'a> {
    pub confirm: &'a FormConfirm,
    pub confirm_action: String,
    pub cancel_action: String,
}

impl FormConfirmView<'_> {
    /// 取消在前，确认在后。
    fn buttons(&self, ctx: &RenderCtx<'_>) -> (Button, Button) {
        let ctx = crate::sdui::resource::closure_ctx(ctx).with_render_ctx(ctx);
        let label = |own: &Option<String>, key| own.clone().unwrap_or_else(|| ctx.sdui(key));
        let cancel = Button::make(label(&self.confirm.cancel_label, "sdui-cancel"))
            .variant_default()
            .action(self.cancel_action.clone())
            .alpine("x-ref", "formConfirmCancel");
        let confirm = Button::make(label(&self.confirm.confirm_label, "sdui-confirm"))
            .color(self.confirm.color)
            .action(self.confirm_action.clone());
        (cancel, confirm)
    }
}

/// 提交按钮旁的确认气泡，紧跟在提交按钮后面输出，浏览器按前一个元素定位。
pub(super) struct ConfirmBubble {
    token: String,
    title: String,
    description: Option<String>,
    buttons: (Button, Button),
}

impl ConfirmBubble {
    /// 只有标题和一句说明时用气泡；有明细要核对或是危险操作时返回 `None`，由弹窗承接。
    pub fn new(ctx: &RenderCtx<'_>, view: &FormConfirmView<'_>) -> Option<Self> {
        let confirm = view.confirm;
        if !confirm.details.is_empty() || confirm.color == Color::Danger {
            return None;
        }
        Some(Self {
            token: state_key(&view.confirm_action, "form"),
            title: confirm.title.clone(),
            description: confirm.description.clone(),
            buttons: view.buttons(ctx),
        })
    }
}

impl SchemaComponent for ConfirmBubble {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        crate::sdui::bundles::push_sdui_components(sink);
        crate::sdui::bundles::push_ui_extras(sink);
        push_style(sink, overlay_style());
        let ctx = &ctx.without_position();
        let (cancel, confirm) = &self.buttons;
        let panel = Lazy::new(|sink: &mut RenderSink<'_>| {
            let actions = Lazy::new(|sink: &mut RenderSink<'_>| {
                cancel.render_with_context(ctx, sink);
                confirm.render_with_context(ctx, sink);
            });
            // 带 x-show 的元素重绘时保留浏览器写的行内样式，定位结果不会被服务端的 HTML 抹掉。
            let attrs = AttrBag::new()
                .class("kxed-motion-pop-enter")
                .attr("x-show", "open")
                .attr("x-on:click.outside", "outside($event)")
                .attr("x-on:keydown.tab", "trap($event)");
            popconfirm_panel(
                &self.token,
                OverlayPlacement::Top,
                &attrs,
                &self.title,
                self.description.as_deref(),
                actions,
                sink,
            );
        });
        let key = format!("form-confirm:{}", self.token);
        crate::view! {
            <div
                class="kxed-form-confirm-bubble"
                data-livecell-key={key.as_str()}
                data-kxed-form-confirm="true"
                x-data="kxedFormConfirm()"
                x-on:keydown.escape="escape($event)"
            >
                {panel}
            </div>
        }
        .render_to(sink);
    }
}

/// 渲染由服务端状态控制的确认弹窗，复用 `kxed-modal` 样式与 Livecell 动作派发。
pub(super) fn render_confirm_modal(
    ctx: &RenderCtx<'_>,
    view: &FormConfirmView<'_>,
    sink: &mut RenderSink<'_>,
) {
    let (cancel, confirm) = view.buttons(ctx);
    let details = &view.confirm.details;
    let body = crate::view! {
        @if !details.is_empty() {
            <div class="kxed-modal-body">
                <ul class="kxed-form-confirm-details">
                    @for item in details {
                        <li>{item.as_str()}</li>
                    }
                </ul>
            </div>
        }
    };
    let footer_actions = Lazy::new(|s: &mut RenderSink<'_>| {
        s.render(ctx.render_ref(&cancel));
        s.render(ctx.render_ref(&confirm));
    });
    render_confirm_shell(
        ctx,
        view.confirm.title.as_str(),
        view.confirm.description.as_deref(),
        body,
        footer_actions,
        sink,
    );
}

/// 受控确认弹窗的外壳。`footer` 里的取消按钮要带 `x-ref="formConfirmCancel"`，Escape、关闭键与点遮罩都点它。
pub(crate) fn render_confirm_shell(
    ctx: &RenderCtx<'_>,
    title: &str,
    description: Option<&str>,
    body: impl RenderSsr,
    footer: impl RenderSsr,
    sink: &mut RenderSink<'_>,
) {
    crate::sdui::bundles::push_sdui_components(sink);
    crate::sdui::bundles::push_ui_extras(sink);
    let close_label = crate::sdui::resource::closure_ctx(ctx)
        .with_render_ctx(ctx)
        .sdui("sdui-close");
    let heading_id = "kxed-form-confirm-heading";
    let description_id = "kxed-form-confirm-description";
    let mut panel_attrs = AttrBag::new()
        .class("kxed-modal-panel")
        .role("dialog")
        .aria("modal", "true")
        .aria("labelledby", heading_id)
        .tabindex(-1);
    if description.is_some() {
        panel_attrs = panel_attrs.aria("describedby", description_id);
    }
    crate::view! {
        <div
            class="kxed-modal"
            data-kxed-open="true"
            data-kxed-form-confirm="true"
            x-data="kxedFormConfirm()"
            x-on:keydown.escape.window="escape($event)"
            x-on:keydown.tab.window="trap($event)"
        >
            <div class="kxed-modal-backdrop" x-on:click="cancel()"></div>
            <div ..panel_attrs>
                <div class={ElementKind::MODAL_HEADER.default_classes()}>
                    <h2 id={heading_id} class="kxed-modal-heading">{title}</h2>
                    {crate::sdui::close_button(
                        close_label.as_str(),
                        crate::sdui::Size::Md,
                        crate::sdui::CloseVariant::Subtle,
                        AttrBag::new()
                            .class(ElementKind::MODAL_CLOSE.default_classes())
                            .attr("x-on:click", "cancel()"),
                    )}
                </div>
                @if let Some(description) = description {
                    <p id={description_id} class="kxed-modal-description">{description}</p>
                }
                {body}
                <div class={ElementKind::MODAL_FOOTER.default_classes()}>
                    {footer}
                </div>
            </div>
        </div>
    }
    .render_to(sink);
}
