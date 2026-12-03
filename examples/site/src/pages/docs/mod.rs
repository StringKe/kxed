//! 文档页：左栏是文档分区切换与当前大区的目录，中间是带位置面包屑的正文，右边是本页目录，正文底部是上一篇下一篇。
//! `/docs` 是站点生成的文档导览首页，每个大区有生成的总览页（`/docs/<大区>`），其余路由与仓库路径一一对应；
//! 过长的文档拆成子页，整篇页面列出各节入口，拆分子页提供所属整篇文档与全章节切换栏。

mod parts;

pub use parts::breadcrumb;

use super::{landing, Site};
use crate::demos::Host;
use crate::layout::{doc_footer, docs_home_sidebar, shell, sidebar, with_mobile_toc, Place, Shell};
use crate::library::decode_path;
use crate::meta::{extract_faq_items, PageMeta};
use kxed::plugins::livecell::elements::{HtmlArticle, ToHtml};
use kxed::plugins::livecell::sdui::{
    ComponentEvent, EventCtx, GlobalSearchState, HeadTag, Html, LiveComponent, LiveError,
    LiveResult, MountCtx, RenderCtx, StreamItem, StreamSpec,
};
use parts::{doc_breadcrumb, part_banner, parts_list, parts_switcher};

const HOME: &str = "/docs";
const HOME_DESCRIPTION: &str = "按目的找文档：教程带你做出能运行的应用，概念讲清边界，参考与架构给出合同，运维负责部署与排错。";

#[derive(Default)]
enum View {
    #[default]
    Home,
    /// 大区总览页，值是大区的 key。
    Overview(String),
    Doc(String),
}

pub struct DocPage {
    site: Site,
    search: GlobalSearchState,
    view: View,
    /// 本页文档里正在运行的实时示例，状态随这个页面存活。
    demos: Host,
}

impl DocPage {
    pub fn new(site: Site) -> Self {
        Self {
            search: site.search(),
            site,
            view: View::Home,
            demos: Host::default(),
        }
    }
}

impl LiveComponent for DocPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        let path = decode_path(ctx.path());
        let route = path.trim_end_matches('/');
        let route = if route.is_empty() { HOME } else { route };
        let library = &self.site.library;
        self.view = if route == HOME {
            View::Home
        } else if let Some(section) = library.section_with_landing(route) {
            View::Overview(section.key.clone())
        } else if library.doc(route).is_some_and(|doc| doc.section.is_some()) {
            View::Doc(route.to_owned())
        } else {
            return Err(LiveError::not_found(
                "没有这篇文档，可以从左栏目录或搜索找到要看的内容。",
            ));
        };
        if let View::Doc(route) = &self.view {
            let blocks = library.doc(route).map(|doc| doc.demos.as_slice());
            self.demos = Host::open(blocks.unwrap_or_default(), &self.site.backend);
            self.demos.mount(ctx).await?;
        }
        Ok(())
    }

    fn title(&self) -> Option<String> {
        let library = &self.site.library;
        match &self.view {
            View::Home => Some("kxed 文档".to_owned()),
            View::Overview(key) => library
                .section_by_key(key)
                .map(|section| format!("{} - kxed 文档", section.title)),
            View::Doc(route) => library.doc(route).map(|doc| {
                if doc.is_part() {
                    format!("{} - {} - kxed 文档", doc.title, doc.doc_title)
                } else {
                    format!("{} - kxed 文档", doc.title)
                }
            }),
        }
    }

    fn head(&self) -> Vec<HeadTag> {
        let Some(title) = self.title() else {
            return Vec::new();
        };
        let library = &self.site.library;
        let meta = match &self.view {
            View::Home => {
                PageMeta::new(HOME, HOME_DESCRIPTION).breadcrumbs(&[("首页", "/"), ("文档", HOME)])
            }
            View::Overview(key) => {
                let Some(section) = library.section_by_key(key) else {
                    return Vec::new();
                };
                let mut meta = PageMeta::new(section.landing.clone(), section.lede.clone())
                    .breadcrumbs(&[
                        ("首页", "/"),
                        ("文档", HOME),
                        (&section.title, &section.landing),
                    ]);
                if section.key == "faq" {
                    let first = library.first(section);
                    meta = meta.faq(&extract_faq_items(&first.markdown));
                }
                meta
            }
            View::Doc(route) => {
                let Some(doc) = library.doc(route) else {
                    return Vec::new();
                };
                let canonical_md = library.parent_of(doc).unwrap_or(doc);
                let mut meta = PageMeta::new(doc.route.clone(), doc.description())
                    .article()
                    .markdown_alternate(&canonical_md.route)
                    .tech_article(&doc.display_title(), doc.lastmod.as_deref());
                if let Some(section) = library.section_of(doc) {
                    let mut crumbs = vec![
                        ("首页", "/"),
                        ("文档", HOME),
                        (section.title.as_str(), section.landing.as_str()),
                    ];
                    if let Some(parent) = library.parent_of(doc) {
                        crumbs.push((parent.title.as_str(), parent.route.as_str()));
                    }
                    crumbs.push((doc.title.as_str(), doc.route.as_str()));
                    meta = meta.breadcrumbs(&crumbs);
                    if section.key == "faq" {
                        meta = meta.faq(&extract_faq_items(&canonical_md.markdown));
                    }
                }
                meta
            }
        };
        meta.head_tags(&title)
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.demos.control(&event, ctx) {
            return Ok(());
        }
        let viewer = ctx.viewer().clone();
        if self.search.handle_event(&event, &viewer).await.is_applied() {
            return Ok(());
        }
        self.demos.event(event, ctx).await
    }

    fn streams(&self) -> Vec<StreamSpec> {
        self.demos.streams()
    }

    async fn on_stream(&mut self, item: StreamItem, ctx: &mut EventCtx<'_>) -> LiveResult {
        self.demos.on_stream(item, ctx).await
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let library = &self.site.library;
        match &self.view {
            View::Home => shell(
                &ctx,
                Shell {
                    library,
                    place: Place::Docs,
                    search: &self.search,
                    sidebar: Some(docs_home_sidebar(library)),
                    main: landing::intro(library),
                    toc: &[],
                },
            ),
            View::Overview(key) => {
                let Some(section) = library.section_by_key(key) else {
                    return Html::default();
                };
                let route = &section.landing;
                let crumbs = if section.key == "plugins" {
                    Html::default()
                } else {
                    breadcrumb(&[("文档", Some("/docs")), (&section.title, None)])
                };
                shell(
                    &ctx,
                    Shell {
                        library,
                        place: Place::Section(section),
                        search: &self.search,
                        sidebar: Some(sidebar(library, section, route, None)),
                        main: Html::fragment([crumbs, landing::overview(library, section)]),
                        toc: &[],
                    },
                )
            }
            View::Doc(route) => self.render_doc(&ctx, route),
        }
    }
}

impl DocPage {
    fn render_doc(&self, ctx: &RenderCtx<'_>, route: &str) -> Html {
        let library = &self.site.library;
        let Some(doc) = library.doc(route) else {
            return Html::default();
        };
        let Some(section) = library.section_of(doc) else {
            return Html::default();
        };
        let parent = library.parent_of(doc);
        let crumbs = doc_breadcrumb(section, doc, parent);
        let mut article = HtmlArticle::new().class("site-prose").child(crumbs);
        if let Some(parent) = parent {
            article = article.child(part_banner(library, parent, doc));
        }
        article = article.child(with_mobile_toc(&doc.html, &doc.toc, |name| {
            self.demos.render(name, *ctx)
        }));
        if !library.parts(doc).is_empty() {
            article = article.child(parts_list(library, doc));
        } else if let Some(parent) = parent {
            article = article.child(parts_switcher(library, parent, doc));
        }
        let (previous, next) = library.neighbors(&doc.route);
        let steps = library
            .quick_start()
            .map(|path| path.steps.as_slice())
            .unwrap_or_default();
        let in_start = |route: &str| steps.iter().any(|(step, _)| step == route);
        let related = |peer: &&crate::library::Doc| {
            peer.path == doc.path || in_start(&doc.route) && in_start(&peer.route)
        };
        let footer = doc_footer(
            previous.filter(related),
            next.filter(related),
            Some(&library.edit_url(&doc.path)),
        );
        shell(
            ctx,
            Shell {
                library,
                place: Place::Section(section),
                search: &self.search,
                sidebar: Some(sidebar(library, section, &doc.route, Some(&doc.path))),
                main: Html::fragment([article.to_html(), footer]),
                toc: &doc.toc,
            },
        )
    }
}
