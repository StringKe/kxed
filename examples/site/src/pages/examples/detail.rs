//! 单个示例详情页：左栏目录、位置面包屑、结构化元信息头卡、README 正文与上下示例导航。

use super::card::{clone_block, source_url};
use super::RUN_NOTE;
use crate::layout::{examples_sidebar, icons, mobile_toc, shell, Place, Shell};
use crate::library::{escape, example_route};
use crate::meta::PageMeta;
use crate::pages::{docs::breadcrumb, search_event, Site};
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlArticle, HtmlDiv, HtmlFooter, HtmlNav, HtmlP, HtmlSection, HtmlSpan, ToHtml,
};
use kxed::plugins::livecell::sdui::{
    ComponentEvent, EventCtx, GlobalSearchState, HeadTag, Html, LiveComponent, LiveError,
    LiveResult, MountCtx, RenderCtx,
};

pub struct ExamplePage {
    site: Site,
    search: GlobalSearchState,
    name: String,
}

impl ExamplePage {
    pub fn new(site: Site) -> Self {
        Self {
            search: site.search(),
            site,
            name: String::new(),
        }
    }
}

impl LiveComponent for ExamplePage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        let name = ctx.param("name").unwrap_or_default();
        if self.site.catalog.get(name).is_none() {
            return Err(LiveError::not_found(
                "没有这个示例，可以回到示例目录查看全部示例。",
            ));
        }
        self.name = name.to_owned();
        Ok(())
    }

    fn title(&self) -> Option<String> {
        let heading = self
            .site
            .library
            .doc(&example_route(&self.name))
            .map_or(self.name.as_str(), |doc| doc.title.as_str());
        Some(format!("{heading} - kxed 示例"))
    }

    fn head(&self) -> Vec<HeadTag> {
        let Some(example) = self.site.catalog.get(&self.name) else {
            return Vec::new();
        };
        let Some(title) = self.title() else {
            return Vec::new();
        };
        let route = example_route(&example.name);
        PageMeta::new(route, format!("{}：{}", example.name, example.brief()))
            .article()
            .head_tags(&title)
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        search_event(&mut self.search, event, ctx).await
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let Some(example) = self.site.catalog.get(&self.name) else {
            return Html::default();
        };
        let library = &self.site.library;
        let route = example_route(&example.name);
        let readme = library.doc(&route);
        let crumbs = breadcrumb(&[
            ("示例", Some("/examples")),
            (&example.category, Some("/examples")),
            (&example.name, None),
        ]);
        let mut actions = HtmlDiv::new().class("site-actions");
        if let Some(demo) = &example.demo {
            actions = actions.child(
                HtmlA::new()
                    .class("site-button site-button-primary")
                    .href(demo.url.clone())
                    .attr("rel", "noopener")
                    .child(Html::text("打开在线演示"))
                    .to_html(),
            );
        }
        actions = actions.child(
            HtmlA::new()
                .class("site-button")
                .href(source_url(&library.repository, example))
                .attr("rel", "noopener")
                .child(Html::text("查看源码"))
                .to_html(),
        );
        let mut facts = HtmlDiv::new()
            .class("site-example-facts")
            .child(fact("所属分类", &example.category))
            .child(fact("监听端口", &example.ports));
        if let Some(note) = example.demo.as_ref().and_then(|demo| demo.note.as_ref()) {
            facts = facts.child(fact("演示凭据", note));
        }
        let intro = HtmlSection::new()
            .class("site-example-intro")
            .child(
                HtmlP::new()
                    .class("site-lead")
                    .child(Html::text(&example.summary))
                    .to_html(),
            )
            .child(facts.to_html())
            .child(actions.to_html())
            .child(
                HtmlP::new()
                    .class("site-example-run-note")
                    .child(Html::text(RUN_NOTE))
                    .to_html(),
            )
            .child(Html::dangerously_from_raw(clone_block(&library.repository)));
        let body = readme.map(|doc| doc.html.as_str()).unwrap_or_default();
        let rest = match body.split_once("</h1>") {
            Some((title, rest)) if title.starts_with("<h1") => rest,
            _ => body,
        };
        let title = format!("<h1>{}</h1>", escape(&example.name));
        let mut main = vec![HtmlArticle::new()
            .class("site-prose")
            .child(crumbs)
            .child(Html::dangerously_from_raw(title))
            .child(intro.to_html())
            .child(mobile_toc(readme.map_or(&[], |doc| doc.toc.as_slice())))
            .child(Html::dangerously_from_raw(rest.to_owned()))
            .to_html()];
        if let Some(doc) = readme {
            let (previous, next) = self.site.catalog.neighbors(&example.name);
            main.push(example_footer(previous, next, &library.edit_url(&doc.path)));
        }
        shell(
            &ctx,
            Shell {
                library,
                place: Place::Examples,
                search: &self.search,
                sidebar: Some(examples_sidebar(&self.site.catalog, &route)),
                main: Html::fragment(main),
                toc: readme.map_or(&[], |doc| doc.toc.as_slice()),
            },
        )
    }
}

fn fact(label: &str, value: &str) -> Html {
    HtmlDiv::new()
        .class("site-fact")
        .child(
            HtmlSpan::new()
                .class("site-fact-label")
                .child(Html::text(label))
                .to_html(),
        )
        .child(
            HtmlSpan::new()
                .class("site-fact-value")
                .child(Html::text(value))
                .to_html(),
        )
        .to_html()
}

fn example_footer(
    previous: Option<&crate::catalog::Example>,
    next: Option<&crate::catalog::Example>,
    edit_url: &str,
) -> Html {
    let item = |target: Option<&crate::catalog::Example>,
                cls: &str,
                label: &str,
                icon: &str,
                left: bool| {
        let Some(ex) = target else {
            return HtmlSpan::new().class("site-pager-gap").to_html();
        };
        let icon_el = HtmlSpan::new()
            .class("site-pager-icon")
            .aria("hidden", "true")
            .child(Html::dangerously_from_raw(icon))
            .to_html();
        let text_el = HtmlSpan::new()
            .class("site-pager-text")
            .child(
                HtmlSpan::new()
                    .class("site-pager-label")
                    .child(Html::text(label))
                    .to_html(),
            )
            .child(
                HtmlSpan::new()
                    .class("site-pager-title")
                    .child(Html::text(&ex.name))
                    .to_html(),
            )
            .to_html();
        let link = HtmlA::new()
            .class(format!("site-pager-link {cls}"))
            .href(example_route(&ex.name))
            .data("livecell-navigate", "");
        if left {
            link.child(icon_el).child(text_el).to_html()
        } else {
            link.child(text_el).child(icon_el).to_html()
        }
    };
    let mut footer = HtmlFooter::new().class("site-doc-footer");
    if previous.is_some() || next.is_some() {
        footer = footer.child(
            HtmlNav::new()
                .class("site-pager")
                .aria("label", "上一个与下一个示例")
                .child(item(
                    previous,
                    "site-pager-previous",
                    "上一个示例",
                    icons::ARROW_LEFT,
                    true,
                ))
                .child(item(
                    next,
                    "site-pager-next",
                    "下一个示例",
                    icons::ARROW_RIGHT,
                    false,
                ))
                .to_html(),
        );
    }
    footer
        .child(
            HtmlA::new()
                .class("site-edit-link")
                .href(edit_url.to_owned())
                .attr("rel", "noopener")
                .child(Html::dangerously_from_raw(icons::EDIT))
                .child(Html::text("在 GitHub 上编辑此页"))
                .to_html(),
        )
        .to_html()
}
