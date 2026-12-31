//! 一次性密文回显安全 UI：警示文案 + 等宽代码块 + 零内联脚本一键复制 + 关闭按钮，缺省是页面顶部的卡片，`OneTimeSecret::modal` 改成居中弹窗。

use super::{ACTION_DISMISS_SECRET, OneTimeSecret};
use crate::fly::i18n;
use crate::sdui::actions::MODAL_TRANSITION;
use crate::sdui::{
    Alert, AttrBag, AttrBagExt, Button, Code, Lazy, OverlaySize, RenderCtx, RenderSink, RenderSsr,
    SchemaRender, Size, bundles, stylesheet,
};
use kxed_view::view;

/// 大字一行放得下的字符数，超过后换成中号字；再超过 `MEDIUM_CHARS` 用正文字号。
const LARGE_CHARS: usize = 16;
const MEDIUM_CHARS: usize = 48;

/// 一次性密文回显视图组件；复用 Livecell `data-livecell-copy` 一键复制能力，零内联复杂表达式。
pub struct SecretReveal<'a> {
    secret: &'a OneTimeSecret,
    dismiss_action: Option<String>,
}

impl<'a> SecretReveal<'a> {
    pub fn new(secret: &'a OneTimeSecret) -> Self {
        Self {
            secret,
            dismiss_action: None,
        }
    }

    /// 绑定关闭/确认已保存动作名（如 `ACTION_DISMISS_SECRET`），点击后立即销毁页面内存中的明文。
    pub fn dismiss_action(mut self, action: impl Into<String>) -> Self {
        self.dismiss_action = Some(action.into());
        self
    }

    /// 渲染一次性密文回显；不写入 `schema_state()`，明文仅出现在当次响应 DOM 中。
    pub fn render<'b, 'ctx>(&'b self, ctx: RenderCtx<'ctx>) -> impl RenderSsr + use<'a, 'b, 'ctx> {
        let modal = self.secret.is_modal();
        (
            stylesheet(crate::sdui::style!(file: "assets/resource.css")),
            (!modal).then(|| self.card(ctx)),
            modal.then(|| self.dialog(ctx)),
        )
    }

    fn title(&self, ctx: &RenderCtx<'_>) -> String {
        text_or(ctx, self.secret.title_text(), "fly-secret-reveal-title")
    }

    fn alert(&self, ctx: &RenderCtx<'_>) -> Alert {
        Alert::warning(self.title(ctx)).description(text_or(
            ctx,
            self.secret.warning_text(),
            "fly-secret-reveal-warning",
        ))
    }

    fn code(&self, ctx: &RenderCtx<'_>) -> Code {
        Code::block(self.secret.expose().to_owned())
            .copyable()
            .copy_label(text_or(
                ctx,
                self.secret.copy_label_text(),
                "fly-secret-reveal-copy",
            ))
    }

    fn label(&self) -> Option<&str> {
        self.secret.label_text().filter(|value| !value.is_empty())
    }

    fn dismiss_button(&self, ctx: &RenderCtx<'_>) -> Button {
        let label = text_or(
            ctx,
            self.secret.dismiss_label_text(),
            "fly-secret-reveal-dismiss",
        );
        Button::make(label).variant_default()
    }

    fn card<'b, 'ctx>(&'b self, ctx: RenderCtx<'ctx>) -> impl RenderSsr + use<'a, 'b, 'ctx> {
        let alert = ctx.render(self.alert(&ctx));
        let code = ctx.render(self.code(&ctx));
        let label = self.label();
        view! {
            <section
                class="kxed-secret-reveal"
                role="status"
                aria-live="polite"
                data-kxed-secret-reveal="once"
            >
                {&alert}
                @if let Some(label) = label {
                    <p class="kxed-secret-reveal-label">{label}</p>
                }
                <div class="kxed-secret-reveal-value">
                    {&code}
                </div>
                @if let Some(action) = &self.dismiss_action {
                    <div class="kxed-secret-reveal-actions">
                        {ctx.render(self.dismiss_button(&ctx).size(Size::Xs).action(action.clone()))}
                    </div>
                }
            </section>
        }
    }

    /// 与 `Modal` 同一套外壳与 `kxedDisclosure` 组件，差别是没有触发键、挂上就打开。
    /// 没绑关闭动作时确认按钮只在浏览器里收起，否则弹窗关不掉。
    fn dialog<'b, 'ctx>(&'b self, ctx: RenderCtx<'ctx>) -> impl RenderSsr + use<'a, 'b, 'ctx> {
        let alert = ctx.render(self.alert(&ctx));
        let code = ctx.render(self.code(&ctx));
        let label = self.label();
        let dismiss = match &self.dismiss_action {
            Some(action) => self.dismiss_button(&ctx).action(action.clone()),
            None => self.dismiss_button(&ctx).alpine("x-on:click", "dismiss()"),
        };
        let dismiss = ctx.render(dismiss);
        let title = self.title(&ctx);
        let length = match self.secret.expose().chars().count() {
            count if count <= LARGE_CHARS => "short",
            count if count <= MEDIUM_CHARS => "medium",
            _ => "long",
        };
        let mut root = AttrBag::new()
            .class("kxed-modal")
            .data("kxed-backdrop-close", "false")
            .data("kxed-escape-close", "false")
            .attr("x-show", "open")
            .attr("x-bind:data-kxed-open", "open")
            .attr("x-cloak", "");
        if let Some(size) = OverlaySize::Lg.data_value() {
            root = root.data(OverlaySize::DATA, size);
        }
        for (name, value) in MODAL_TRANSITION {
            root = root.attr(name, value);
        }
        let scripts = Lazy::new(|sink: &mut RenderSink<'_>| {
            bundles::push_sdui_components(sink);
            bundles::push_ui_extras(sink);
        });
        view! {
            <div
                class="kxed-secret-reveal-scope"
                data-livecell-key="secret-reveal"
                x-data="kxedDisclosure({openOnMount: true})"
            >
                <div ..&root>
                    <div class="kxed-modal-backdrop" data-kxed-backdrop-close="false"></div>
                    <div
                        class="kxed-modal-panel kxed-secret-reveal-panel"
                        role="dialog"
                        aria-modal="true"
                        aria-label={&title}
                        tabindex="-1"
                        x-ref="panel"
                        x-on:keydown.tab="trap($event)"
                        data-kxed-secret-reveal="modal"
                    >
                        {&alert}
                        @if let Some(label) = label {
                            <p class="kxed-secret-reveal-label">{label}</p>
                        }
                        <div class="kxed-secret-reveal-value" data-kxed-secret-length={length}>
                            {&code}
                        </div>
                        <div class="kxed-modal-footer">{&dismiss}</div>
                    </div>
                </div>
            </div>
            {scripts}
        }
    }
}

fn text_or(ctx: &RenderCtx<'_>, own: Option<&str>, key: &str) -> String {
    own.map_or_else(|| i18n::text(ctx, key, &[]), str::to_owned)
}

/// 在 Fly Resource 页面主体顶部插入一次性密文回显；没有待回显密文时什么也不写。
pub(crate) fn render_secret_reveal(
    ctx: &RenderCtx<'_>,
    secret: Option<&OneTimeSecret>,
    sink: &mut RenderSink<'_>,
) {
    let Some(secret) = secret else {
        return;
    };
    sink.render(
        SecretReveal::new(secret)
            .dismiss_action(ACTION_DISMISS_SECRET)
            .render(*ctx),
    );
}
