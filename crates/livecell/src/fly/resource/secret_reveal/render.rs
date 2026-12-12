//! 一次性密文回显安全 UI 卡片：警示文案 + 等宽代码块 + 零内联脚本一键复制 + 关闭按钮。

use super::{OneTimeSecret, ACTION_DISMISS_SECRET};
use crate::fly::i18n;
use crate::sdui::{push_style, Alert, Button, Code, RenderCtx, RenderSink, SchemaRender, Size};
use kxed_view::{view, Lazy};
use std::cell::RefCell;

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

    /// 渲染一次性密文回显卡片；不写入 `schema_state()`，明文仅出现在当次响应 DOM 中。
    pub fn render(&self, ctx: &RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let title = self
            .secret
            .title_text()
            .map(str::to_owned)
            .unwrap_or_else(|| i18n::text(ctx, "fly-secret-reveal-title", &[]));
        let warning = self
            .secret
            .warning_text()
            .map(str::to_owned)
            .unwrap_or_else(|| i18n::text(ctx, "fly-secret-reveal-warning", &[]));
        let copy_label = self
            .secret
            .copy_label_text()
            .map(str::to_owned)
            .unwrap_or_else(|| i18n::text(ctx, "fly-secret-reveal-copy", &[]));

        let alert = RefCell::new(Some(Alert::warning(title).description(warning)));
        let code = RefCell::new(Some(
            Code::block(self.secret.expose().to_owned())
                .copyable()
                .copy_label(copy_label),
        ));
        let label = self.secret.label_text().filter(|value| !value.is_empty());

        push_style(sink, crate::sdui::style!(file: "assets/resource.css"));
        sink.render(view! {
            <section
                class="kxed-secret-reveal"
                role="status"
                aria-live="polite"
                data-kxed-secret-reveal="once"
            >
                {Lazy::new(|s: &mut RenderSink<'_>| {
                    if let Some(alert) = alert.borrow_mut().take() {
                        ctx.render(alert, s);
                    }
                })}
                @if let Some(label) = label {
                    <p class="kxed-secret-reveal-label">{label}</p>
                }
                <div class="kxed-secret-reveal-value">
                    {Lazy::new(|s: &mut RenderSink<'_>| {
                        if let Some(code) = code.borrow_mut().take() {
                            ctx.render(code, s);
                        }
                    })}
                </div>
                @if let Some(action) = &self.dismiss_action {
                    <div class="kxed-secret-reveal-actions">
                        {Lazy::new(|s: &mut RenderSink<'_>| {
                            let dismiss_label = self
                                .secret
                                .dismiss_label_text()
                                .map(str::to_owned)
                                .unwrap_or_else(|| {
                                    i18n::text(ctx, "fly-secret-reveal-dismiss", &[])
                                });
                            ctx.render(
                                Button::make(dismiss_label)
                                    .size(Size::Sm)
                                    .action(action.clone()),
                                s,
                            );
                        })}
                    </div>
                }
            </section>
        });
    }
}

/// 在 Fly Resource 页面主体顶部插入一次性密文回显卡片；没有待回显密文时什么也不写。
pub(crate) fn render_secret_reveal(
    ctx: &RenderCtx<'_>,
    secret: Option<&OneTimeSecret>,
    sink: &mut RenderSink<'_>,
) {
    let Some(secret) = secret else {
        return;
    };
    SecretReveal::new(secret)
        .dismiss_action(ACTION_DISMISS_SECRET)
        .render(ctx, sink);
}
