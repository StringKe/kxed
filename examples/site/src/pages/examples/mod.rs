mod card;
mod detail;

pub use detail::ExamplePage;

use super::{home::demo_showcase, search_event, Site};
use crate::catalog::category_anchor;
use crate::layout::{shell, Place, Shell};
use crate::meta::PageMeta;
use card::card;
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlArticle, HtmlH1, HtmlH2, HtmlH3, HtmlLi, HtmlNav, HtmlP, HtmlSection, HtmlUl, ToHtml,
};
use kxed::plugins::livecell::sdui::{
    ComponentEvent, EventCtx, GlobalSearchState, HeadTag, Html, LiveComponent, LiveResult,
    RenderCtx,
};

const TITLE: &str = "案例与示例 - kxed";
const LEAD: &str = "看看 kxed 能交付什么，再按任务选择可以在浏览器体验或本地复现的工程。";

pub struct ExamplesPage {
    site: Site,
    search: GlobalSearchState,
}

impl ExamplesPage {
    pub fn new(site: Site) -> Self {
        Self {
            search: site.search(),
            site,
        }
    }
}

impl LiveComponent for ExamplesPage {
    fn title(&self) -> Option<String> {
        Some(TITLE.into())
    }

    fn head(&self) -> Vec<HeadTag> {
        PageMeta::new("/examples", LEAD).head_tags(TITLE)
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        search_event(&mut self.search, event, ctx).await
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let groups = self.site.catalog.categories();
        let jump_links = groups.iter().map(|(category, _)| {
            HtmlLi::new()
                .child(
                    HtmlA::new()
                        .href(format!("#{}", category_anchor(category)))
                        .child(Html::text(category))
                        .to_html(),
                )
                .to_html()
        });
        let sections = groups.iter().map(|(category, examples)| {
            HtmlSection::new()
                .class("site-example-category")
                .child(
                    HtmlH3::new()
                        .id(category_anchor(category))
                        .child(Html::text(category))
                        .to_html(),
                )
                .child(
                    HtmlUl::new()
                        .class("site-example-list")
                        .children(examples.iter().map(|example| card(example)))
                        .to_html(),
                )
                .to_html()
        });
        let main = HtmlArticle::new()
            .class("site-prose site-examples")
            .child(HtmlH1::new().child(Html::text("案例与示例")).to_html())
            .child(
                HtmlP::new()
                    .class("site-lead")
                    .child(Html::text(LEAD))
                    .to_html(),
            )
            .child(
                HtmlA::new()
                    .href("#example-directory")
                    .child(Html::text("按任务找工程"))
                    .to_html(),
            )
            .child(demo_showcase(&self.site.demos))
            .child(
                HtmlH2::new()
                    .id("example-directory")
                    .child(Html::text("按任务找工程"))
                    .to_html(),
            )
            .child(
                HtmlNav::new()
                    .class("site-example-jumps")
                    .aria("label", "按任务选择示例")
                    .child(HtmlUl::new().children(jump_links).to_html())
                    .to_html(),
            )
            .children(sections)
            .to_html();
        shell(
            &ctx,
            Shell {
                library: &self.site.library,
                place: Place::Examples,
                search: &self.search,
                sidebar: None,
                main,
                toc: &[],
            },
        )
    }
}
