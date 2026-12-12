//! Alert：页面内的持久提示。关闭是纯客户端状态，Alpine 在 morph 中保留作用域状态，关掉的提示不会被下一次服务端渲染重新弹出；需要服务端记住「已读」时用 `close_action` 同时回传一次调用。

use super::feedback_style;
use crate::sdui::schema::{Closure, ClosureCtx, Color, IntoClosure, IntoSchema, SchemaSource};
use crate::sdui::{push_style, AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsr};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AlertKind {
    Success,
    #[default]
    Info,
    Warning,
    Error,
}

impl AlertKind {
    pub const fn token(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }

    pub const fn color(self) -> Color {
        match self {
            Self::Success => Color::Success,
            Self::Info => Color::Info,
            Self::Warning => Color::Warning,
            Self::Error => Color::Danger,
        }
    }

    /// 警告与错误打断播报，成功与信息礼貌播报。
    pub const fn role(self) -> &'static str {
        match self {
            Self::Warning | Self::Error => "alert",
            Self::Success | Self::Info => "status",
        }
    }
}

pub struct Alert {
    kind: AlertKind,
    title: Closure<String>,
    description: Option<Closure<String>>,
    icon: Option<Closure<PreEscaped<String>>>,
    show_icon: bool,
    actions: Option<SchemaSource>,
    closable: bool,
    close_label: Closure<String>,
    close_action: Option<Closure<String>>,
    banner: bool,
}

impl Alert {
    pub fn make(kind: AlertKind, title: impl IntoClosure<String>) -> Self {
        Self {
            kind,
            title: title.into_closure(),
            description: None,
            icon: None,
            show_icon: true,
            actions: None,
            closable: false,
            close_label: crate::sdui::i18n::msg("sdui-close"),
            close_action: None,
            banner: false,
        }
    }

    pub fn success(title: impl IntoClosure<String>) -> Self {
        Self::make(AlertKind::Success, title)
    }

    pub fn info(title: impl IntoClosure<String>) -> Self {
        Self::make(AlertKind::Info, title)
    }

    pub fn warning(title: impl IntoClosure<String>) -> Self {
        Self::make(AlertKind::Warning, title)
    }

    pub fn error(title: impl IntoClosure<String>) -> Self {
        Self::make(AlertKind::Error, title)
    }

    pub fn description(mut self, description: impl IntoClosure<String>) -> Self {
        self.description = Some(description.into_closure());
        self
    }

    /// 替换默认图标。
    pub fn icon(mut self, icon: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.icon = Some(icon.into_closure());
        self
    }

    pub fn without_icon(mut self) -> Self {
        self.show_icon = false;
        self
    }

    /// 右侧操作区，例如「查看详情」或「重试」。
    pub fn actions(mut self, schema: impl IntoSchema) -> Self {
        self.actions = Some(schema.into_schema());
        self
    }

    pub fn closable(mut self) -> Self {
        self.closable = true;
        self
    }

    pub fn close_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.close_label = label.into_closure();
        self
    }

    /// 关闭时回传的动作名，服务端据此持久化「已关闭」。隐含 `closable`。
    pub fn close_action(mut self, action: impl IntoClosure<String>) -> Self {
        self.closable = true;
        self.close_action = Some(action.into_closure());
        self
    }

    /// 页面顶部通栏形态：去掉圆角与侧边框。
    pub fn banner(mut self) -> Self {
        self.banner = true;
        self
    }

    fn render_close_button(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let close_label = self.close_label.get(ctx);
        let close_action = self.close_action.as_ref().map(|a| a.get(ctx));
        let icon = crate::sdui::icons::x();
        crate::view! {
            <button
                type="button"
                class="kxed-alert-close"
                aria-label={close_label.as_str()}
                x-on:click="shown=false"
                data-livecell-click=close_action
            >{icon}</button>
        }
        .render_to(sink);
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let mut attrs = AttrBag::new()
            .class("kxed-alert")
            .class(self.kind.color().class())
            .data("kind", self.kind.token())
            .role(self.kind.role());
        if self.banner {
            attrs = attrs.class("kxed-alert-banner");
        }
        if self.closable {
            // 只有离开阶段：Alert 随页面渲染出现，关闭是用户刚做的动作，需要交代它去了哪里。
            attrs = attrs
                .attr("x-data", "{shown:true}")
                .attr("x-show", "shown")
                .attr("x-transition:leave", "kxed-alert-leave")
                .attr("x-transition:leave-end", "kxed-alert-hidden");
        }
        let icon = if self.show_icon {
            Some(
                self.icon
                    .as_ref()
                    .map_or_else(|| glyph(self.kind), |icon| icon.get(ctx)),
            )
        } else {
            None
        };
        let title = self.title.get(ctx);
        let description = self.description.as_ref().map(|d| d.get(ctx));
        let actions_view = self.actions.as_ref().map(|actions| {
            Lazy::new(|s: &mut RenderSink<'_>| {
                actions.get(ctx).render(ctx, s);
            })
        });
        let close_view = Lazy::new(|s: &mut RenderSink<'_>| {
            if self.closable {
                self.render_close_button(ctx, s);
            }
        });
        crate::view! {
            <div ..attrs>
                @if let Some(ref icon) = icon {
                    <div class="kxed-alert-icon" aria-hidden="true">{PreEscaped(icon.0.as_str())}</div>
                }
                <div class="kxed-alert-body">
                    <p class="kxed-alert-title">{title}</p>
                    @if let Some(ref desc) = description {
                        <p class="kxed-alert-description">{desc}</p>
                    }
                </div>
                @if let Some(ref actions_view) = actions_view {
                    <div class="kxed-alert-actions">{actions_view}</div>
                }
                {close_view}
            </div>
        }
        .render_to(sink);
        push_style(sink, feedback_style());
    }
}

crate::sdui::schema::impl_schema_render!(Alert);

/// 默认图标：统一使用 `sdui::icons` 的语义线性图标，颜色随当前角色色渲染。
fn glyph(kind: AlertKind) -> PreEscaped<String> {
    match kind {
        AlertKind::Success => crate::sdui::icons::check_circle(),
        AlertKind::Info => crate::sdui::icons::info(),
        AlertKind::Warning => crate::sdui::icons::alert_triangle(),
        AlertKind::Error => crate::sdui::icons::x_circle(),
    }
}
