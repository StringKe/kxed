//! Result：一次操作或一个页面的结论。403、404、500 是整页结论：自带插画与状态码，在内容区里垂直居中；错误类结论带 `role="alert"`，读屏在页面换成错误结论时立即播报。

use super::{feedback_style, illustration};
use crate::sdui::schema::{
    Closure, ClosureCtx, Color, IntoClosure, IntoSchema, SchemaComponent, SchemaSource,
};
use crate::sdui::{
    Html, HtmlDiv, HtmlElement, HtmlH1, HtmlH2, HtmlP, HtmlSection, HtmlSpan, ToHtml,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultStatus {
    Success,
    Error,
    Info,
    Warning,
    /// 403：已登录但无权访问。
    Forbidden,
    /// 404：记录或页面不存在。
    NotFound,
    /// 500：服务端失败。
    ServerError,
}

impl ResultStatus {
    /// 写进 `data-status` 的取值。
    pub const fn token(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Error => "error",
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Forbidden => "403",
            Self::NotFound => "404",
            Self::ServerError => "500",
        }
    }

    pub const fn color(self) -> Color {
        match self {
            Self::Success => Color::Success,
            Self::Error | Self::ServerError => Color::Danger,
            Self::Info => Color::Info,
            Self::Warning | Self::Forbidden => Color::Warning,
            Self::NotFound => Color::Default,
        }
    }

    /// 缺省标题按「动作 + 结果」组织；失败类用「无法完成」陈述客观结果，不写冷冰冰的 failed。
    pub const fn default_title_key(self) -> &'static str {
        match self {
            Self::Success => "sdui-result-success",
            Self::Error => "sdui-result-error",
            Self::Info => "sdui-result-info",
            Self::Warning => "sdui-result-warning",
            Self::Forbidden => "sdui-result-forbidden",
            Self::NotFound => "sdui-result-not-found",
            Self::ServerError => "sdui-result-server-error",
        }
    }

    pub fn default_title(self, ctx: &ClosureCtx<'_>) -> String {
        ctx.sdui(self.default_title_key())
    }

    /// 错误类结论立即播报，其余结论礼貌播报。
    pub const fn role(self) -> &'static str {
        match self {
            Self::Error | Self::ServerError => "alert",
            _ => "status",
        }
    }

    const fn code(self) -> Option<&'static str> {
        match self {
            Self::Forbidden => Some("403"),
            Self::NotFound => Some("404"),
            Self::ServerError => Some("500"),
            _ => None,
        }
    }
}

pub struct ResultView {
    status: ResultStatus,
    status_code: Option<String>,
    title: Option<Closure<String>>,
    subtitle: Option<Closure<String>>,
    icon: Option<Closure<Html>>,
    extra: Option<SchemaSource>,
    content: Option<SchemaSource>,
    page_heading: bool,
    full_page: bool,
}

impl ResultView {
    pub fn make(status: ResultStatus) -> Self {
        Self {
            status,
            status_code: None,
            title: None,
            subtitle: None,
            icon: None,
            extra: None,
            content: None,
            page_heading: false,
            full_page: false,
        }
    }

    /// 显式指定状态码徽标（例如 `429`、`503`、`504`），同时展示单色浏览器插画与状态码胶囊。
    pub fn status_code(mut self, code: impl Into<String>) -> Self {
        self.status_code = Some(code.into());
        self
    }

    /// 整页结论模式：写入 `data-full-page="true"`，使 429/503 等非 403/404/500 状态同样垂直居中。
    pub fn full_page(mut self) -> Self {
        self.full_page = true;
        self
    }

    /// 结论就是整页唯一内容、外层不出页面标题时，标题写成 `h1`，读屏与大纲才有页面标题。
    pub fn page_heading(mut self) -> Self {
        self.page_heading = true;
        self
    }

    pub fn success() -> Self {
        Self::make(ResultStatus::Success)
    }

    pub fn error() -> Self {
        Self::make(ResultStatus::Error)
    }

    pub fn forbidden() -> Self {
        Self::make(ResultStatus::Forbidden)
    }

    pub fn not_found() -> Self {
        Self::make(ResultStatus::NotFound)
    }

    pub fn server_error() -> Self {
        Self::make(ResultStatus::ServerError)
    }

    pub fn status(&self) -> ResultStatus {
        self.status
    }

    /// 标题，缺省取 `ResultStatus::default_title`。
    pub fn title(mut self, title: impl IntoClosure<String>) -> Self {
        self.title = Some(title.into_closure());
        self
    }

    pub fn subtitle(mut self, subtitle: impl IntoClosure<String>) -> Self {
        self.subtitle = Some(subtitle.into_closure());
        self
    }

    /// 替换默认图形。schema 层不自带图标集，图标由产品提供。
    pub fn icon(mut self, icon: impl IntoClosure<Html>) -> Self {
        self.icon = Some(icon.into_closure());
        self
    }

    /// 结论下方的操作，例如返回列表、重试或联系管理员。不超过 2 个，主操作放在最前。
    pub fn extra(mut self, schema: impl IntoSchema) -> Self {
        self.extra = Some(schema.into_schema());
        self
    }

    /// 操作下方的补充内容，例如失败明细。
    pub fn content(mut self, schema: impl IntoSchema) -> Self {
        self.content = Some(schema.into_schema());
        self
    }

    pub fn render(&self) -> Html {
        self.render_schema(&ClosureCtx::empty())
    }

    fn figure(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut figure = HtmlDiv::new()
            .class("kxed-result-icon")
            .aria("hidden", "true");
        let code = self.status_code.as_deref().or_else(|| self.status.code());
        figure = match (&self.icon, code) {
            (Some(icon), _) => figure.child(icon.get(ctx)),
            (None, Some(code)) => figure
                .child(illustration::art(self.status).unwrap_or_default())
                .child(
                    HtmlSpan::new()
                        .class("kxed-result-code")
                        .child(Html::text(code)),
                ),
            (None, None) => figure.child(glyph(self.status)),
        };
        figure.to_html()
    }
}

impl SchemaComponent for ResultView {
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        let title = self
            .title
            .as_ref()
            .map_or_else(|| self.status.default_title(ctx), |title| title.get(ctx));
        let heading = if self.page_heading {
            HtmlH1::new()
                .class("kxed-result-title")
                .child(Html::text(&title))
                .to_html()
        } else {
            HtmlH2::new()
                .class("kxed-result-title")
                .child(Html::text(&title))
                .to_html()
        };
        let mut section = HtmlSection::new()
            .class("kxed-result")
            .class(self.status.color().class())
            .data("status", self.status.token())
            .role(self.status.role())
            .child(self.figure(ctx))
            .child(heading);
        if self.full_page {
            section = section.data("full-page", "true");
        }
        if let Some(subtitle) = &self.subtitle {
            section = section.child(
                HtmlP::new()
                    .class("kxed-result-subtitle")
                    .child(Html::text(&subtitle.get(ctx))),
            );
        }
        if let Some(extra) = &self.extra {
            section = section.child(
                HtmlDiv::new()
                    .class("kxed-result-extra")
                    .child(extra.get(ctx).render(ctx)),
            );
        }
        if let Some(content) = &self.content {
            section = section.child(
                HtmlDiv::new()
                    .class("kxed-result-content")
                    .child(content.get(ctx).render(ctx)),
            );
        }
        section.to_html().style(feedback_style())
    }
}

/// 四种语义结论的默认图形：圆圈加一个笔画，颜色取语义色 `currentcolor`。
fn glyph(status: ResultStatus) -> Html {
    let mark = match status {
        ResultStatus::Success => "M15 25 l7 7 l12 -14",
        ResultStatus::Error => "M17 17 L31 31 M31 17 L17 31",
        ResultStatus::Info => "M24 21 V34 M24 14 V15",
        _ => "M24 13 V27 M24 33 V34",
    };
    HtmlElement::new("svg")
        .attr("xmlns", "http://www.w3.org/2000/svg")
        .attr("viewBox", "0 0 48 48")
        .attr("fill", "none")
        .attr("stroke", "currentcolor")
        .attr("stroke-width", "3")
        .attr("stroke-linecap", "round")
        .attr("stroke-linejoin", "round")
        .child(
            HtmlElement::new("circle")
                .attr("cx", "24")
                .attr("cy", "24")
                .attr("r", "21"),
        )
        .child(HtmlElement::new("path").attr("d", mark))
        .to_html()
}
