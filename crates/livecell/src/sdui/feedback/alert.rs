//! Alert：页面内的持久提示。关闭是纯客户端状态，Alpine 在 morph 中保留作用域状态，关掉的提示不会被下一次服务端渲染重新弹出；需要服务端记住「已读」时用 `close_action` 同时回传一次调用。

use super::feedback_style;
use crate::sdui::schema::{Closure, ClosureCtx, Color, IntoClosure, IntoSchema, SchemaSource};
use crate::sdui::{push_style, write_el, AttrBag, AttrBagExt, PreEscaped, RenderSink};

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
        let mut attrs = AttrBag::new()
            .attr("type", "button")
            .class("kxed-alert-close")
            .aria("label", self.close_label.get(ctx))
            .attr("x-on:click", "shown=false");
        if let Some(action) = &self.close_action {
            attrs = attrs.data("livecell-click", action.get(ctx));
        }
        let icon = crate::sdui::icons::x();
        write_el(sink, "button", &attrs, |s| s.buf.push_raw(&icon.0));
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
        write_el(sink, "div", &attrs, |s| {
            if self.show_icon {
                let icon = self
                    .icon
                    .as_ref()
                    .map_or_else(|| glyph(self.kind), |icon| icon.get(ctx));
                let icon_attrs = AttrBag::new()
                    .class("kxed-alert-icon")
                    .aria("hidden", "true");
                write_el(s, "div", &icon_attrs, |s2| s2.buf.push_raw(&icon.0));
            }
            let body_attrs = AttrBag::new().class("kxed-alert-body");
            write_el(s, "div", &body_attrs, |s2| {
                let title_attrs = AttrBag::new().class("kxed-alert-title");
                let title = self.title.get(ctx);
                write_el(s2, "p", &title_attrs, |s3| s3.buf.push_escaped(&title));
                if let Some(description) = &self.description {
                    let desc_attrs = AttrBag::new().class("kxed-alert-description");
                    let desc = description.get(ctx);
                    write_el(s2, "p", &desc_attrs, |s3| s3.buf.push_escaped(&desc));
                }
            });
            if let Some(actions) = &self.actions {
                let actions_attrs = AttrBag::new().class("kxed-alert-actions");
                write_el(s, "div", &actions_attrs, |s2| {
                    actions.get(ctx).render(ctx, s2);
                });
            }
            if self.closable {
                self.render_close_button(ctx, s);
            }
        });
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
