//! Alert：页面内的持久提示。关闭是纯客户端状态，Alpine 在 morph 中保留作用域状态，关掉的提示不会被下一次服务端渲染重新弹出；需要服务端记住「已读」时用 `close_action` 同时回传一次调用。

use super::feedback_style;
use crate::sdui::schema::{
    Closure, ClosureCtx, Color, IntoClosure, IntoSchema, SchemaComponent, SchemaSource,
};
use crate::sdui::{Html, HtmlButton, HtmlDiv, HtmlP, ToHtml};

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
    icon: Option<Closure<Html>>,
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
    pub fn icon(mut self, icon: impl IntoClosure<Html>) -> Self {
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

    pub fn render(&self) -> Html {
        self.render_schema(&ClosureCtx::empty())
    }

    fn close_button(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut button = HtmlButton::new()
            .r#type("button")
            .class("kxed-alert-close")
            .aria("label", self.close_label.get(ctx))
            .attr("x-on:click", "shown=false")
            .child(crate::sdui::close_icon());
        if let Some(action) = &self.close_action {
            button = button.data("livecell-click", action.get(ctx));
        }
        button.to_html()
    }
}

impl SchemaComponent for Alert {
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut root = HtmlDiv::new()
            .class("kxed-alert")
            .class(self.kind.color().class())
            .data("kind", self.kind.token())
            .role(self.kind.role());
        if self.banner {
            root = root.class("kxed-alert-banner");
        }
        if self.show_icon {
            let icon = self
                .icon
                .as_ref()
                .map_or_else(|| glyph(self.kind), |icon| icon.get(ctx));
            root = root.child(
                HtmlDiv::new()
                    .class("kxed-alert-icon")
                    .aria("hidden", "true")
                    .child(icon),
            );
        }
        let mut body = HtmlDiv::new().class("kxed-alert-body").child(
            HtmlP::new()
                .class("kxed-alert-title")
                .child(Html::text(&self.title.get(ctx))),
        );
        if let Some(description) = &self.description {
            body = body.child(
                HtmlP::new()
                    .class("kxed-alert-description")
                    .child(Html::text(&description.get(ctx))),
            );
        }
        root = root.child(body);
        if let Some(actions) = &self.actions {
            root = root.child(
                HtmlDiv::new()
                    .class("kxed-alert-actions")
                    .child(actions.get(ctx).render(ctx)),
            );
        }
        if self.closable {
            // 只有离开阶段：Alert 随页面渲染出现，关闭是用户刚做的动作，需要交代它去了哪里。
            root = root
                .attr("x-data", "{shown:true}")
                .attr("x-show", "shown")
                .attr("x-transition:leave", "kxed-alert-leave")
                .attr("x-transition:leave-end", "kxed-alert-hidden")
                .child(self.close_button(ctx));
        }
        root.to_html().style(feedback_style())
    }
}

/// 默认图标：统一使用 `sdui::icons` 的语义线性图标，颜色随当前角色色渲染。
fn glyph(kind: AlertKind) -> Html {
    match kind {
        AlertKind::Success => crate::sdui::icons::check_circle(),
        AlertKind::Info => crate::sdui::icons::info(),
        AlertKind::Warning => crate::sdui::icons::alert_triangle(),
        AlertKind::Error => crate::sdui::icons::x_circle(),
    }
}
