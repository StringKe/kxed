//! Result：一次操作或一个页面的结论。403、404、500 是整页结论：自带插画与状态码，在内容区里垂直居中；错误类结论带 `role="alert"`，读屏在页面换成错误结论时立即播报。

use super::{feedback_style, illustration};
use crate::sdui::schema::{Closure, ClosureCtx, Color, IntoClosure, IntoSchema, SchemaSource};
use crate::sdui::{stylesheet, AttrBag, AttrBagExt, CopyButton, PreEscaped, RenderSink, RenderSsr};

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
            Self::NotFound => Color::Gray,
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
    icon: Option<Closure<PreEscaped<String>>>,
    extra: Option<SchemaSource>,
    content: Option<SchemaSource>,
    page_heading: bool,
    full_page: bool,
    request_id: bool,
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
            request_id: false,
        }
    }

    /// 在副文本下方显示当前 `Viewer` 携带的请求编号并带复制键，用户报障时能给出可追查的编号；`Viewer` 没有编号时不显示。
    pub fn request_id(mut self) -> Self {
        self.request_id = true;
        self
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
    pub fn icon(mut self, icon: impl IntoClosure<PreEscaped<String>>) -> Self {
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

    fn figure<'a>(&'a self, ctx: &ClosureCtx<'_>) -> impl crate::View + 'a {
        let code = self.status_code.as_deref().or_else(|| self.status.code());
        let icon = self.icon.as_ref().map(|icon| icon.get(ctx));
        crate::view! {
            <div class="kxed-result-icon" aria-hidden="true">
                @if let Some(ref icon) = icon {
                    {icon}
                } else if let Some(code) = code {
                    {illustration::art(self.status)}
                    <span class="kxed-result-code">{code}</span>
                } else {
                    {glyph(self.status)}
                }
            </div>
        }
    }

    fn request_line(&self, ctx: &ClosureCtx<'_>) -> Option<impl RenderSsr + use<>> {
        let id = ctx
            .viewer()
            .and_then(|viewer| viewer.request_id())
            .filter(|_| self.request_id)?
            .to_owned();
        let label = ctx.sdui("sdui-result-request-id");
        let copy = ctx.sdui("sdui-copy");
        let aria = CopyButton::named(ctx, &copy, &id);
        let copied = ctx.sdui("sdui-copied");
        // 复制键要经 sink 渲染才会带上说明浮层的样式与脚本，所以整行延迟到渲染时写出。
        Some(crate::Lazy::new(move |sink: &mut RenderSink<'_>| {
            let button = PreEscaped(sink.capture(|sink| {
                CopyButton::make(id.as_str())
                    .label(copy.as_str())
                    .aria_label(aria.as_str())
                    .copied_label(copied.as_str())
                    .render_with_context(&ClosureCtx::empty(), sink)
            }));
            let (label, id) = (label.as_str(), id.as_str());
            sink.render(crate::view! {
                <div class="kxed-result-request-id">
                    <span>{label}</span>
                    <code>{id}</code>
                    {button}
                </div>
            });
        }))
    }

    fn view<'a>(&'a self, ctx: &'a ClosureCtx<'_>) -> impl RenderSsr + 'a {
        let title = self
            .title
            .as_ref()
            .map_or_else(|| self.status.default_title(ctx), |title| title.get(ctx));
        let mut attrs = AttrBag::new()
            .class("kxed-result")
            .class(self.status.color().class())
            .role(self.status.role())
            .data("status", self.status.token());
        if self.full_page {
            attrs = attrs.data("full-page", "true");
        }
        let subtitle = self.subtitle.as_ref().map(|s| s.get(ctx));
        let request_line = self.request_line(ctx);
        let figure = self.figure(ctx);
        let extra_view = self.extra.as_ref().map(|extra| extra.view_in(ctx));
        let content_view = self.content.as_ref().map(|content| content.view_in(ctx));
        let body = crate::view! {
            <section ..attrs>
                {figure}
                @if self.page_heading {
                    <h1 class="kxed-result-title">{title}</h1>
                } else {
                    <h2 class="kxed-result-title">{title}</h2>
                }
                @if let Some(ref text) = subtitle {
                    <p class="kxed-result-subtitle">{text}</p>
                }
                @if let Some(ref line) = request_line {
                    {line}
                }
                @if let Some(ref extra_view) = extra_view {
                    <div class="kxed-result-extra">{extra_view}</div>
                }
                @if let Some(ref content_view) = content_view {
                    <div class="kxed-result-content">{content_view}</div>
                }
            </section>
        };
        (body, stylesheet(feedback_style()))
    }
}

crate::sdui::schema::impl_schema_render!(view ResultView);

/// 四种语义结论的默认图形：统一使用 `sdui::icons` 的语义线性图标，颜色取 `currentColor`。
fn glyph(status: ResultStatus) -> PreEscaped<String> {
    match status {
        ResultStatus::Success => crate::sdui::icons::check_circle(),
        ResultStatus::Error => crate::sdui::icons::x_circle(),
        ResultStatus::Info => crate::sdui::icons::info(),
        _ => crate::sdui::icons::alert_triangle(),
    }
}
