//! 首屏结果页的外观：开了 SDUI 时与 Fly 账户结论页共用 `AccountPage` 壳加 `ResultView`（有 Fly 时再挂后台主题）；只用 runtime 层时按同一份 token 与按钮样式输出最小页面。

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
    pub theme: Option<&'a kxed_livecell::HeadTag>,
    pub extra_head: &'a [kxed_livecell::HeadTag],
    pub brand: Option<&'a kxed_livecell::Html>,
}

#[cfg(feature = "livecell-sdui")]
pub(super) fn document(input: &ResultPage<'_>) -> String {
    use kxed_livecell::sdui::account::AccountPage;
    use kxed_livecell::sdui::{Color, Link, ResultStatus, ResultView, Schema};
    use kxed_livecell::{AssetSource, Style};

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
    let block = result.render();
    let feedback = block.assets().file("feedback.css");
    // 结果页自己带标题，面板顶部不再重复一个页面标题；`title` 只写进文档标题。
    let mut page = AccountPage::new(input.title)
        .headless()
        .lang(input.lang)
        .dir(input.dir)
        .child(block);
    if let Some(content) = feedback {
        page = page.style(Style {
            source: AssetSource::File {
                logical_path: "assets/feedback.css",
                content,
            },
        });
    }
    if let Some(theme) = input.theme {
        page = page.head(theme.clone());
    }
    for tag in input.extra_head {
        page = page.head(tag.clone());
    }
    if let Some(brand) = input.brand {
        page = page.brand(brand.clone());
    }
    #[cfg(feature = "livecell-fly")]
    {
        page = page
            .class("kxed-fly")
            .style(kxed_livecell::fly::ADMIN_STYLE);
    }
    page.document("")
}

#[cfg(not(feature = "livecell-sdui"))]
pub(super) fn document(input: &ResultPage<'_>) -> String {
    use kxed_livecell::elements::{
        HtmlA, HtmlBody, HtmlDiv, HtmlH1, HtmlHead, HtmlHtml, HtmlMain, HtmlMeta, HtmlP, HtmlSpan,
        HtmlStyle, HtmlTitle, ToHtml,
    };
    use kxed_livecell::{Assets, Html};

    let links = input.exits.iter().enumerate().map(|(index, exit)| {
        let color = if index == 0 { "primary" } else { "default" };
        HtmlA::new()
            .href(exit.href)
            .class(format!("kxed-button kxed-color-{color}"))
            .child(Html::text(&exit.label))
            .to_html()
    });
    let mut card = HtmlMain::new().class("kxed-simple-page-panel");
    if let Some(brand) = input.brand {
        card = card.child(
            HtmlDiv::new()
                .class("kxed-simple-page-brand")
                .child(brand.clone()),
        );
    }
    let main = HtmlDiv::new().class("kxed-simple-page").child(
        card.child(
            HtmlSpan::new()
                .class("kxed-result-code")
                .child(Html::text(&input.status.as_u16().to_string())),
        )
        .child(HtmlH1::new().child(Html::text(input.title)))
        .child(HtmlP::new().child(Html::text(input.detail)))
        .child(HtmlP::new().children(links)),
    );
    let mut head = HtmlHead::new()
        .child(HtmlMeta::new().charset("utf-8"))
        .child(
            HtmlMeta::new()
                .name("viewport")
                .content("width=device-width,initial-scale=1"),
        )
        .child(HtmlTitle::new().child(Html::text(input.title)));
    let assets = Assets::livecell();
    for name in [
        "tokens.css",
        "livecell.css",
        "buttons.css",
        "color.css",
        "account-page.css",
        "feedback.css",
    ] {
        if let Some(css) = assets.file(name) {
            head = head.child(HtmlStyle::new().child(Html::dangerously_from_raw(css)));
        }
    }
    if let Some(theme) = input.theme.and_then(|tag| tag.to_html().ok()) {
        head = head.child(Html::dangerously_from_raw(theme));
    }
    for tag in input.extra_head {
        if let Ok(rendered) = tag.to_html() {
            head = head.child(Html::dangerously_from_raw(rendered));
        }
    }
    let document = HtmlHtml::new()
        .lang(input.lang.to_string())
        .dir(input.dir.to_string())
        .child(head)
        .child(HtmlBody::new().class("kxed-account-body").child(main))
        .to_html();
    format!("<!doctype html>{}", document.into_string())
}
