//! Alert：页面内的持久提示。关闭是纯客户端状态，Alpine 在 morph 中保留作用域状态，关掉的提示不会被下一次服务端渲染重新弹出；需要服务端记住「已读」时用 `close_action` 同时回传一次调用。

use super::feedback_style;
use crate::sdui::schema::{
    Closure, ClosureCtx, Color, Condition, IntoClosure, IntoSchema, SchemaSource,
};
use crate::sdui::{AttrBag, AttrBagExt, PreEscaped, RenderSsr, stylesheet};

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
    title: Option<Closure<String>>,
    description: Option<Closure<String>>,
    icon: Option<Closure<PreEscaped<String>>>,
    show_icon: bool,
    actions: Option<SchemaSource>,
    closable: bool,
    close_label: Closure<String>,
    close_action: Option<Closure<String>>,
    close_params: Option<String>,
    banner: bool,
    visible_when: Option<Condition>,
}

impl Alert {
    pub fn make(kind: AlertKind, title: impl IntoClosure<String>) -> Self {
        Self {
            kind,
            title: Some(title.into_closure()),
            description: None,
            icon: None,
            show_icon: true,
            actions: None,
            closable: false,
            close_label: crate::sdui::i18n::msg("sdui-close"),
            close_action: None,
            close_params: None,
            banner: false,
            visible_when: None,
        }
    }

    /// 只有一段说明、没有标题的提示：正文常规字重、正文色，对应 Mantine 只写 children 的 Alert。`info(..)` 等写法的文字是标题，加粗并取语义色，适合「保存失败」这类短标题。
    pub fn message(kind: AlertKind, text: impl IntoClosure<String>) -> Self {
        let mut alert = Self::make(kind, String::new());
        alert.title = None;
        alert.description = Some(text.into_closure());
        alert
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

    /// 供 Fly 页面级操作反馈为未指定关闭动作的提示补齐可关闭按钮与服务端清理回调。
    #[cfg(feature = "fly")]
    pub(crate) fn ensure_close_action(
        &mut self,
        action: impl IntoClosure<String>,
        params: Option<String>,
    ) {
        self.closable = true;
        if self.close_action.is_none() {
            self.close_action = Some(action.into_closure());
            self.close_params = params;
        }
    }

    /// 字段值满足 `condition` 时才显示，例如 `Condition::field("weight").gt(100.0)`。
    /// 浏览器随字段值当帧切换，服务端求值为假时首屏即隐藏；与 `closable` 同用时两者须同时成立。
    /// 路径按所在 Repeater 条目限定，规则同字段的 `visible_when`。
    pub fn visible_when(mut self, condition: Condition) -> Self {
        self.visible_when = Some(condition);
        self
    }

    /// 页面顶部通栏形态：去掉圆角与侧边框。
    pub fn banner(mut self) -> Self {
        self.banner = true;
        self
    }

    /// Mantine Alert 的关闭键是 transparent 的 CloseButton，尺寸与颜色由 `kxed-alert-close` 改写。
    fn close_button(&self, ctx: &ClosureCtx<'_>) -> impl RenderSsr {
        let mut extra = AttrBag::new()
            .class("kxed-alert-close")
            .attr("x-on:click", "shown=false");
        if let Some(action) = &self.close_action {
            extra = extra.data("livecell-click", action.get(ctx));
            if let Some(params) = &self.close_params {
                extra = extra.data("livecell-params", params.clone());
            }
        }
        crate::sdui::close_button(
            self.close_label.get(ctx),
            crate::sdui::Size::Md,
            crate::sdui::CloseVariant::Transparent,
            extra,
        )
    }

    fn view<'a>(&'a self, ctx: &'a ClosureCtx<'_>) -> impl RenderSsr + 'a {
        let mut attrs = AttrBag::new()
            .class("kxed-alert")
            .class(self.kind.color().class())
            .data("kind", self.kind.token())
            .role(self.kind.role());
        if self.banner {
            attrs = attrs.class("kxed-alert-banner");
        }
        let concealed = self
            .visible_when
            .as_ref()
            .is_some_and(|condition| !condition.matches_for_x_show(ctx));
        let condition = self
            .visible_when
            .as_ref()
            .map(|condition| condition.expression(ctx));
        if self.closable {
            // 只有离开阶段：Alert 随页面渲染出现，关闭是用户刚做的动作，需要交代它去了哪里。
            let show = condition.map_or_else(
                || "shown".to_owned(),
                |condition| format!("shown && ({condition})"),
            );
            attrs = attrs
                .attr("x-data", "{shown:true}")
                .attr("x-show", show)
                .attr("x-transition:leave", "kxed-alert-leave")
                .attr("x-transition:leave-end", "kxed-alert-hidden");
        } else if let Some(condition) = condition {
            attrs = attrs.attr("x-data", "{}").attr("x-show", condition);
        }
        if concealed {
            attrs = attrs.attr("style", "display:none");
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
        let title = self.title.as_ref().map(|t| t.get(ctx));
        let description = self.description.as_ref().map(|d| d.get(ctx));
        let actions_view = self.actions.as_ref().map(|actions| actions.view_in(ctx));
        let close_view = self.closable.then(|| self.close_button(ctx));
        let body = crate::view! {
            <div ..attrs>
                @if let Some(ref icon) = icon {
                    <div class="kxed-alert-icon" aria-hidden="true">{PreEscaped(icon.0.as_str())}</div>
                }
                <div class="kxed-alert-body">
                    @if let Some(ref title) = title {
                        <p class="kxed-alert-title">{title}</p>
                    }
                    @if let Some(ref desc) = description {
                        <p class="kxed-alert-description">{desc}</p>
                    }
                </div>
                @if let Some(ref actions_view) = actions_view {
                    <div class="kxed-alert-actions">{actions_view}</div>
                }
                {close_view}
            </div>
        };
        (body, stylesheet(feedback_style()))
    }
}

crate::sdui::schema::impl_schema_render!(view Alert);

/// 默认图标：统一使用 `sdui::icons` 的语义线性图标，颜色随当前角色色渲染。
fn glyph(kind: AlertKind) -> PreEscaped<String> {
    match kind {
        AlertKind::Success => crate::sdui::icons::check_circle(),
        AlertKind::Info => crate::sdui::icons::info(),
        AlertKind::Warning => crate::sdui::icons::alert_triangle(),
        AlertKind::Error => crate::sdui::icons::x_circle(),
    }
}
