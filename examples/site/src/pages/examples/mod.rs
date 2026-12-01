//! 示例栏目：顶部置顶三个在线可交互演示站，下方按 `examples/README.md` 的场景分类列出全部 24 个独立工程；
//! 单个示例详情页见 [`ExamplePage`]。

mod card;
mod detail;

pub use detail::ExamplePage;

use super::{home::demo_showcase, search_event, Site};
use crate::layout::{examples_sidebar, shell, Place, Shell};
use crate::meta::PageMeta;
use card::{card, clone_block};
use kxed::plugins::livecell::elements::{
    HtmlArticle, HtmlDiv, HtmlH1, HtmlH2, HtmlP, HtmlSection, HtmlSpan, HtmlUl, ToHtml,
};
use kxed::plugins::livecell::sdui::{
    ComponentEvent, EventCtx, GlobalSearchState, HeadTag, Html, LiveComponent, LiveResult,
    RenderCtx,
};

const TITLE: &str = "示例与在线演示 - kxed";
const LEAD: &str = "全部 24 个示例均只调用公开 API，涵盖接口契约、前后端分离与 SPA 托管、持久队列、实时状态、复式账本与分布式共识集群、插件组合与纯 Rust 管理后台。带在线演示的工程可直接在浏览器中登录操作。";
pub(super) const RUN_NOTE: &str =
    "示例共享本仓库的 Cargo workspace，首次在本地试跑前先克隆仓库并进入根目录：";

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
        let catalog = &self.site.catalog;
        let repository = &self.site.library.repository;
        let sections = catalog
            .categories()
            .into_iter()
            .map(|(category, examples)| {
                HtmlSection::new()
                    .class("site-example-category")
                    .child(
                        HtmlH2::new()
                            .child(Html::text(category))
                            .child(
                                HtmlSpan::new()
                                    .class("site-example-count")
                                    .child(Html::text(&format!("{} 个工程", examples.len())))
                                    .to_html(),
                            )
                            .to_html(),
                    )
                    .child(
                        HtmlUl::new()
                            .class("site-example-grid")
                            .children(examples.iter().map(|example| card(example, repository)))
                            .to_html(),
                    )
                    .to_html()
            });
        let main = HtmlArticle::new()
            .class("site-prose site-examples")
            .child(HtmlH1::new().child(Html::text("示例与在线演示")).to_html())
            .child(
                HtmlP::new()
                    .class("site-lead")
                    .child(Html::text(LEAD))
                    .to_html(),
            )
            .child(demo_showcase(&self.site.demos))
            .child(
                HtmlDiv::new()
                    .class("site-example-clone-banner")
                    .child(
                        HtmlP::new()
                            .class("site-example-run-note")
                            .child(Html::text(RUN_NOTE))
                            .to_html(),
                    )
                    .child(Html::dangerously_from_raw(clone_block(repository)))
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
                sidebar: Some(examples_sidebar(catalog, "/examples")),
                main,
                toc: &[],
            },
        )
    }
}
