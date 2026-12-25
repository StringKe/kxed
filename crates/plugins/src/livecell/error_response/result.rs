//! 首屏结果页的外观：全部经 `Layout::static_document` 共享 `title_suffix`、`favicon`、`PageHead`、`STYLE_CSS` 与 `theme.js`；
//! 开了 SDUI 时与 Fly 账户结论页共用 `AccountPage` 壳加 `ResultView`（有 Fly 时再挂后台主题）；只用 runtime 层时按同一份 token 与按钮样式输出最小页面。

use kxed_core::http::StatusCode;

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
    pub brand: Option<super::BrandView>,
    /// 请求编号从 viewer 取；只有 SDUI 的 `ResultView` 会显示它。
    #[cfg(feature = "livecell-sdui")]
    pub viewer: &'a kxed_livecell::Viewer,
}

#[cfg(feature = "livecell-sdui")]
pub(super) fn document(input: &ResultPage<'_>) -> String {
    use kxed_livecell::sdui::account::AccountPage;
    use kxed_livecell::sdui::{
        Color, Lazy, Link, RenderCtx, RenderOperation, RenderSink, RenderSsr, ResultStatus,
        ResultView, Schema, SchemaRender,
    };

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
        .request_id()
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
                        link.variant_default()
                    })
                });
        result = result.extra(actions);
    }
    // 结果页自己带标题，面板顶部不再重复一个页面标题；`title` 只写进文档标题。
    // 请求编号只能从渲染上下文里的 viewer 读到，`AccountPage::child` 不带上下文，所以在这里自带一份。
    let viewer = input.viewer.clone();
    let result = Lazy::new(move |sink: &mut RenderSink<'_>| {
        let state = serde_json::Value::Null;
        let base = RenderCtx::new("kxed-result-page", 0);
        let ctx = base.with_schema(&state, &viewer, RenderOperation::Direct);
        ctx.render_ref(&result).render_to(sink);
    });
    let mut page = AccountPage::new(input.title)
        .headless()
        .lang(input.lang)
        .dir(input.dir)
        .child(result);
    if let Some(brand) = input.brand.clone() {
        page = page.brand(brand);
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
    use kxed_livecell::{Layout, StaticDocumentOptions};

    let brand = &input.brand;
    let status_code = input.status.as_u16().to_string();
    let main = kxed_view::view! {
        <div class="kxed-simple-page">
            <main class="kxed-simple-page-panel">
                @match brand {
                    Some(raw_brand) => {
                        <div class="kxed-simple-page-brand">{raw_brand}</div>
                    },
                    None => {},
                }
                <span class="kxed-result-code">{status_code.as_str()}</span>
                <h1>{input.title}</h1>
                <p>{input.detail}</p>
                <p>
                    @for (index, exit) in input.exits.iter().enumerate() key=index {
                        <a
                            href={exit.href}
                            class={if index == 0 {
                                "kxed-button kxed-color-primary"
                            } else {
                                "kxed-button kxed-button-default"
                            }}
                        >
                            {exit.label.as_str()}
                        </a>
                    }
                </p>
            </main>
        </div>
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
