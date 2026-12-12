//! 首屏结果页的外观：全部经 `Layout::static_document` 共享 `title_suffix`、`favicon`、`PageHead`、`STYLE_CSS` 与 `theme.js`；
//! 开了 SDUI 时与 Fly 账户结论页共用 `AccountPage` 壳加 `ResultView`（有 Fly 时再挂后台主题）；只用 runtime 层时按同一份 token 与按钮样式输出最小页面。

use axum::http::StatusCode;

/// 结果页的一个出口；第一个是主操作。
pub(super) struct Exit<'a> {
    pub href: &'a str,
    pub label: String,
}

/// 结果页渲染输入：集中传递语言、方向、状态码、标题文案与宿主外观。
pub(super) struct ResultPage<'a> {
    pub lang: &'a str,
    pub dir: &'a str,
    pub status: StatusCode,
    pub title: &'a str,
    pub detail: &'a str,
    pub exits: &'a [Exit<'a>],
    pub layout: Option<&'a kxed_livecell::Layout>,
    pub brand: Option<&'a str>,
}

#[cfg(feature = "livecell-sdui")]
pub(super) fn document(input: &ResultPage<'_>) -> String {
    use kxed_livecell::sdui::account::AccountPage;
    use kxed_livecell::sdui::{Color, Link, PreEscaped, ResultStatus, ResultView, Schema};

    let status = match input.status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => ResultStatus::Forbidden,
        StatusCode::NOT_FOUND => ResultStatus::NotFound,
        StatusCode::SERVICE_UNAVAILABLE | StatusCode::TOO_MANY_REQUESTS => ResultStatus::Warning,
        _ => ResultStatus::ServerError,
    };
    let mut result = ResultView::make(status)
        .status_code(input.status.as_u16().to_string())
        .full_page()
        .page_heading()
        .title(input.title.to_string())
        .subtitle(input.detail.to_string());
    if !input.exits.is_empty() {
        let actions =
            input
                .exits
                .iter()
                .enumerate()
                .fold(Schema::new(), |actions, (index, exit)| {
                    let link = Link::make(exit.label.clone(), exit.href.to_string()).button();
                    actions.component(if index == 0 {
                        link.color(Color::Primary)
                    } else {
                        link
                    })
                });
        result = result.extra(actions);
    }
    // 结果页自己带标题，面板顶部不再重复一个页面标题；`title` 只写进文档标题。
    let mut page = AccountPage::new(input.title)
        .headless()
        .lang(input.lang)
        .dir(input.dir)
        .child(result);
    if let Some(brand) = input.brand {
        page = page.brand(PreEscaped(brand.to_owned()));
    }
    #[cfg(feature = "livecell-fly")]
    {
        page = page
            .class("kxed-fly")
            .style(kxed_livecell::fly::ADMIN_STYLE);
    }
    match input.layout {
        Some(layout) => page.document_with_layout(layout, ""),
        None => page.document(""),
    }
}

#[cfg(not(feature = "livecell-sdui"))]
pub(super) fn document(input: &ResultPage<'_>) -> String {
    use kxed_livecell::{Layout, RenderSink, RenderSsr, StaticDocumentOptions};

    struct ErrorPageBody<'a> {
        brand: Option<&'a str>,
        status_code: String,
        title: &'a str,
        detail: &'a str,
        exits: &'a [Exit<'a>],
    }

    impl RenderSsr for ErrorPageBody<'_> {
        fn render_to(&self, sink: &mut RenderSink<'_>) {
            sink.buf.push_static(
                r#"<div class="kxed-simple-page"><main class="kxed-simple-page-panel">"#,
            );
            if let Some(brand) = self.brand {
                sink.buf
                    .push_static(r#"<div class="kxed-simple-page-brand">"#);
                sink.buf.push_raw(brand);
                sink.buf.push_static("</div>");
            }
            sink.buf.push_static(r#"<span class="kxed-result-code">"#);
            sink.buf.push_escaped(&self.status_code);
            sink.buf.push_static("</span><h1>");
            sink.buf.push_escaped(self.title);
            sink.buf.push_static("</h1><p>");
            sink.buf.push_escaped(self.detail);
            sink.buf.push_static("</p><p>");
            for (index, exit) in self.exits.iter().enumerate() {
                let class_name = if index == 0 {
                    "kxed-button kxed-color-primary"
                } else {
                    "kxed-button kxed-color-default"
                };
                sink.buf.push_static(r#"<a href=""#);
                sink.buf.push_attr_escaped(exit.href);
                sink.buf.push_static(r#"" class=""#);
                sink.buf.push_static(class_name);
                sink.buf.push_static(r#"">"#);
                sink.buf.push_escaped(&exit.label);
                sink.buf.push_static("</a>");
            }
            sink.buf.push_static("</p></main></div>");
        }
    }

    let main = ErrorPageBody {
        brand: input.brand,
        status_code: input.status.as_u16().to_string(),
        title: input.title,
        detail: input.detail,
        exits: input.exits,
    };
    let fallback = Layout::new();
    let layout = input.layout.unwrap_or(&fallback);
    let assets = kxed_livecell::Assets::livecell();
    let mut extra_styles = Vec::new();
    for (file, logical_path) in [
        ("account-page.css", "assets/account-page.css"),
        ("feedback.css", "assets/feedback.css"),
    ] {
        if let Some(content) = assets.file(file) {
            extra_styles.push(kxed_livecell::Style {
                source: kxed_livecell::AssetSource::File {
                    logical_path,
                    content,
                },
            });
        }
    }
    layout.static_document(
        StaticDocumentOptions::new(input.title)
            .with_lang(input.lang)
            .with_dir(input.dir)
            .with_body_class("kxed-account-body")
            .with_scripts(false)
            .with_inline_core_styles(input.layout.is_none())
            .with_extra_styles(&extra_styles),
        main,
    )
}
