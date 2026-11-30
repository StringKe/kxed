//! 「找不到」页面的内容：状态码与 noindex 由 `not_found` 的 `ErrorPages` 阶段设置，这里只负责版式。

use super::{landing, search_event, Site};
use crate::layout::{shell, Place, Shell};
use crate::library::Library;
use crate::meta::PageMeta;
use kxed::plugins::livecell::elements::{
    HtmlArticle, HtmlButton, HtmlDiv, HtmlH1, HtmlP, HtmlSpan, ToHtml,
};
use kxed::plugins::livecell::sdui::{
    ComponentEvent, EventCtx, GlobalSearchState, HeadTag, Html, LiveComponent, LiveResult,
    RenderCtx,
};

const TITLE: &str = "找不到页面 - kxed";
const DESCRIPTION: &str = "没有这个页面，可以从文档首页或搜索找到要看的内容。";
const MISSING_ART: &str = include_str!("../../assets/missing.svg");

pub struct MissingPage {
    site: Site,
    search: GlobalSearchState,
}

impl MissingPage {
    pub fn new(site: Site) -> Self {
        Self {
            search: site.search(),
            site,
        }
    }
}

impl LiveComponent for MissingPage {
    fn title(&self) -> Option<String> {
        Some(TITLE.into())
    }

    fn head(&self) -> Vec<HeadTag> {
        PageMeta::unlisted(DESCRIPTION).head_tags(TITLE)
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        search_event(&mut self.search, event, ctx).await
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        shell(
            &ctx,
            Shell {
                library: &self.site.library,
                place: Place::Missing,
                search: &self.search,
                sidebar: None,
                main: view(&self.site.library),
                toc: &[],
            },
        )
    }
}

fn view(library: &Library) -> Html {
    let lead = HtmlP::new()
        .class("site-lead")
        .child(Html::text(
            "地址可能写错了，或者这篇文档已经移动到了新位置。",
        ))
        .child(
            HtmlSpan::new()
                .class("site-hint-keys")
                .child(Html::text("按 ⌘K 或 / 搜索全部文档"))
                .to_html(),
        )
        .child(
            HtmlSpan::new()
                .class("site-hint-touch")
                .child(Html::text("点顶栏的搜索按钮搜索全部文档"))
                .to_html(),
        )
        .child(Html::text("，也可以从下方分区入口继续浏览。"))
        .to_html();
    let actions = HtmlDiv::new()
        .class("site-actions")
        .child(landing::link(
            "/",
            "site-button site-button-primary",
            "回到首页",
        ))
        .child(landing::link("/docs", "site-button", "打开文档总览"))
        .child(
            HtmlButton::new()
                .r#type("button")
                .class("site-button")
                .attr("x-on:click", "show()")
                .child(Html::text("搜索全部文档"))
                .to_html(),
        )
        .to_html();
    let head = HtmlDiv::new()
        .class("site-missing-head")
        .child(
            HtmlDiv::new()
                .class("site-missing-art")
                .child(Html::dangerously_from_raw(MISSING_ART.to_owned()))
                .to_html(),
        )
        .child(HtmlH1::new().child(Html::text("找不到这个页面")).to_html())
        .child(lead)
        .child(actions)
        .to_html();
    HtmlArticle::new()
        .class("site-prose site-landing site-missing")
        .child(head)
        .child(landing::block(
            "按分区浏览",
            "site-card-grid",
            landing::section_cards(library),
        ))
        .to_html()
}
