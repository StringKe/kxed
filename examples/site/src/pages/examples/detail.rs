use super::card::{source_url, LOCAL_RUN, ONLINE_DEMO};
use crate::catalog::{category_anchor, clone_command, Example};
use crate::layout::{doc_footer, examples_sidebar, mobile_toc, shell, Place, Shell};
use crate::library::{code_block, example_route, TocEntry};
use crate::meta::PageMeta;
use crate::pages::{docs::breadcrumb, search_event, Site};
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlArticle, HtmlDetails, HtmlDiv, HtmlH1, HtmlH2, HtmlLi, HtmlP, HtmlSection,
    HtmlSummary, HtmlUl, ToHtml,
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
        self.site
            .catalog
            .get(&self.name)
            .map(|example| format!("{} - kxed 示例", example.title))
    }

    fn head(&self) -> Vec<HeadTag> {
        let Some(example) = self.site.catalog.get(&self.name) else {
            return Vec::new();
        };
        let Some(title) = self.title() else {
            return Vec::new();
        };
        PageMeta::new(example_route(&example.name), example.summary.clone())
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
        let group = format!("/examples#{}", category_anchor(&example.category));
        let crumbs = breadcrumb(&[
            ("案例与示例", Some("/examples")),
            (&example.category, Some(&group)),
            (&example.title, None),
        ]);
        let toc = readme.map(|doc| doc.toc.as_slice()).unwrap_or_default();
        let body = readme.map(|doc| doc.html.as_str()).unwrap_or_default();
        let rest = match body.split_once("</h1>") {
            Some((title, rest)) if title.starts_with("<h1") => rest,
            _ => body,
        };
        let main = HtmlArticle::new()
            .class("site-prose")
            .child(crumbs)
            .child(HtmlH1::new().child(Html::text(&example.title)).to_html())
            .child(intro(example, &library.repository))
            .child(mobile_toc(toc))
            .child(local_run(example, &library.repository, toc))
            .child(Html::dangerously_from_raw(rest.to_owned()))
            .child(related(self.site.catalog.related(example).take(3), &group))
            .to_html();
        let edit = readme.map(|doc| library.edit_url(&doc.path));
        let main = Html::fragment([main, doc_footer(None, None, edit.as_deref())]);
        shell(
            &ctx,
            Shell {
                library,
                place: Place::Examples,
                search: &self.search,
                sidebar: Some(examples_sidebar(&self.site.catalog, &route)),
                main,
                toc,
            },
        )
    }
}

fn intro(example: &Example, repository: &str) -> Html {
    let plain = "site-button";
    let primary = "site-button site-button-primary";
    let mut actions = HtmlDiv::new().class("site-actions");
    if let Some(demo) = &example.demo {
        actions = actions.child(action(primary, &demo.url, "打开在线演示"));
    }
    let local_class = if example.demo.is_some() {
        plain
    } else {
        primary
    };
    let mut intro = HtmlSection::new()
        .class("site-example-overview")
        .id(ONLINE_DEMO)
        .child(
            HtmlP::new()
                .class("site-lead")
                .child(Html::text(&example.summary))
                .to_html(),
        );
    if let Some(note) = example.demo.as_ref().and_then(|demo| demo.note.as_deref()) {
        intro = intro.child(
            HtmlP::new()
                .class("site-example-demo-note")
                .child(Html::text(note))
                .to_html(),
        );
    }
    intro
        .child(
            actions
                .child(action(local_class, &format!("#{LOCAL_RUN}"), "本地运行"))
                .child(action(plain, &source_url(repository, example), "查看源码"))
                .to_html(),
        )
        .to_html()
}

fn action(class: &str, href: &str, label: &str) -> Html {
    HtmlA::new()
        .href(href.to_owned())
        .class(class.to_owned())
        .child(Html::text(label))
        .to_html()
}

fn local_run(example: &Example, repository: &str, toc: &[TocEntry]) -> Html {
    let prepare = HtmlDetails::new()
        .child(
            HtmlSummary::new()
                .child(Html::text("第一次运行，先克隆仓库"))
                .to_html(),
        )
        .child(Html::dangerously_from_raw(code_block(
            "bash",
            &clone_command(repository),
        )))
        .to_html();
    let mut section = HtmlSection::new()
        .class("site-example-setup")
        .child(
            HtmlH2::new()
                .id(LOCAL_RUN)
                .child(Html::text("本地运行准备"))
                .to_html(),
        )
        .child(
            HtmlP::new()
                .child(Html::text(&format!("本地端口 {}", example.ports)))
                .to_html(),
        )
        .child(prepare);
    if let Some(entry) = toc.iter().find(|entry| {
        matches!(entry.text.as_str(), "本地运行" | "单机运行")
            || entry.text.starts_with("1. 开发启动")
    }) {
        section = section.child(
            HtmlA::new()
                .href(format!("#{}", entry.id))
                .child(Html::text("查看启动命令"))
                .to_html(),
        );
    }
    section.to_html()
}

fn related<'a>(examples: impl Iterator<Item = &'a Example>, group: &str) -> Html {
    let links = examples.map(|example| {
        HtmlLi::new()
            .child(
                HtmlA::new()
                    .href(example_route(&example.name))
                    .data("livecell-navigate", "")
                    .child(Html::text(&example.title))
                    .to_html(),
            )
            .to_html()
    });
    HtmlSection::new()
        .child(HtmlH2::new().child(Html::text("同类示例")).to_html())
        .child(HtmlUl::new().children(links).to_html())
        .child(
            HtmlA::new()
                .href(group.to_owned())
                .child(Html::text("查看本组全部示例"))
                .to_html(),
        )
        .to_html()
}
