//! 官网一站式全组件实时展厅 `/components`：同页实时运行全部 SDUI 与 Livecell 组件，支持按分类筛选、左栏快速锚点定位、亮暗主题切换与折叠查看纯净 Rust 源码。

pub mod catalog;

use super::Site;
use crate::demos::{self, Host};
use crate::layout::{components_sidebar, icons, shell, Place, Shell};
use crate::library::code_block;
use crate::meta::PageMeta;
use catalog::{all_demo_names, total_count, Group, Item, GROUPS};
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlArticle, HtmlButton, HtmlDetails, HtmlDiv, HtmlH1, HtmlH2, HtmlH3, HtmlP,
    HtmlSection, HtmlSpan, HtmlSummary, ToHtml,
};
use kxed::plugins::livecell::sdui::{
    ComponentEvent, EventCtx, GlobalSearchState, HeadTag, Html, LiveComponent, LiveResult,
    MountCtx, RenderCtx, StreamItem, StreamSpec,
};

const TITLE: &str = "SDUI 组件库 - kxed";
const DESCRIPTION: &str = "在一个页面里实时体验 kxed 全部 SDUI 组件：Apache ECharts 6.1 全图谱、原生 Canvas 页面热力图、数据表格、层级树、表单字段、编辑器、布局与浮层。";

pub struct ComponentsPage {
    site: Site,
    search: GlobalSearchState,
    demos: Host,
    active_group: Option<&'static str>,
}

impl ComponentsPage {
    pub fn new(site: Site) -> Self {
        Self {
            search: site.search(),
            site,
            demos: Host::default(),
            active_group: None,
        }
    }
}

impl LiveComponent for ComponentsPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        if let Some(group) = ctx
            .query()
            .and_then(|q| q.split('&').find_map(|p| p.strip_prefix("group=")))
        {
            self.active_group = GROUPS.iter().find(|g| g.id == group).map(|g| g.id);
        }
        let names = all_demo_names();
        self.demos = Host::open_names(&names, &self.site.backend);
        self.demos.mount(ctx).await?;
        Ok(())
    }

    fn title(&self) -> Option<String> {
        Some(TITLE.to_owned())
    }

    fn head(&self) -> Vec<HeadTag> {
        PageMeta::new("/components", DESCRIPTION).head_tags(TITLE)
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.demos.control(&event, ctx) {
            return Ok(());
        }
        if event.target == "gallery_filter_all" {
            self.active_group = None;
            return Ok(());
        }
        if let Some(id) = event.target.strip_prefix("gallery_filter:") {
            self.active_group = GROUPS.iter().find(|g| g.id == id).map(|g| g.id);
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
        let visible_groups: Vec<&Group> = match self.active_group {
            Some(id) => GROUPS.iter().filter(|g| g.id == id).collect(),
            None => GROUPS.iter().collect(),
        };
        let sections = visible_groups
            .into_iter()
            .map(|group| self.render_group(group, ctx));
        let main = HtmlArticle::new()
            .class("site-components")
            .child(self.render_header())
            .children(sections)
            .to_html();
        shell(
            &ctx,
            Shell {
                library: &self.site.library,
                place: Place::Components,
                search: &self.search,
                sidebar: Some(components_sidebar(self.active_group)),
                main,
                toc: &[],
            },
        )
    }
}

impl ComponentsPage {
    fn render_header(&self) -> Html {
        let mut filters = Vec::with_capacity(GROUPS.len() + 1);
        filters.push(filter_chip(
            "全部组件",
            total_count(),
            "gallery_filter_all",
            self.active_group.is_none(),
        ));
        for group in GROUPS {
            filters.push(filter_chip(
                group.title,
                group.items.len(),
                &format!("gallery_filter:{}", group.id),
                self.active_group == Some(group.id),
            ));
        }
        HtmlSection::new()
            .class("site-components-hero")
            .child(
                HtmlH1::new()
                    .class("site-components-title")
                    .child(Html::text("SDUI 组件库"))
                    .to_html(),
            )
            .child(
                HtmlP::new()
                    .class("site-components-lead")
                    .child(Html::text(DESCRIPTION))
                    .to_html(),
            )
            .child(
                HtmlDiv::new()
                    .class("site-components-filters")
                    .role("tablist")
                    .aria("label", "按组件分类筛选")
                    .children(filters)
                    .to_html(),
            )
            .to_html()
    }

    fn render_group(&self, group: &Group, ctx: RenderCtx<'_>) -> Html {
        let cards = group.items.iter().map(|item| self.render_item(item, ctx));
        HtmlSection::new()
            .class("site-components-group")
            .id(group.id)
            .child(
                HtmlDiv::new()
                    .class("site-components-group-head")
                    .child(
                        HtmlH2::new()
                            .class("site-components-group-title")
                            .child(Html::text(group.title))
                            .child(
                                HtmlSpan::new()
                                    .class("site-components-group-count")
                                    .child(Html::text(&format!("{} 组", group.items.len())))
                                    .to_html(),
                            )
                            .to_html(),
                    )
                    .child(
                        HtmlP::new()
                            .class("site-components-group-summary")
                            .child(Html::text(group.summary))
                            .to_html(),
                    )
                    .to_html(),
            )
            .child(
                HtmlDiv::new()
                    .class("site-components-grid")
                    .children(cards)
                    .to_html(),
            )
            .to_html()
    }

    fn render_item(&self, item: &Item, ctx: RenderCtx<'_>) -> Html {
        let card_class = if item.wide {
            "site-component-card site-component-card-wide"
        } else {
            "site-component-card"
        };
        let source_html = demos::find(item.demo)
            .map(|demo| code_block("rust", &demo.source()))
            .unwrap_or_default();
        let source_details = HtmlDetails::new()
            .class("site-demo-source")
            .child(
                HtmlSummary::new()
                    .class("site-demo-source-bar")
                    .child(
                        HtmlSpan::new()
                            .class("site-demo-source-title")
                            .child(
                                HtmlSpan::new()
                                    .class("site-demo-source-chevron")
                                    .aria("hidden", "true")
                                    .child(Html::dangerously_from_raw(icons::CHEVRON_DOWN))
                                    .to_html(),
                            )
                            .child(Html::text("查看 Rust 源码"))
                            .to_html(),
                    )
                    .child(
                        HtmlSpan::new()
                            .class("site-demo-source-hint")
                            .child(Html::text(item.demo))
                            .to_html(),
                    )
                    .to_html(),
            )
            .child(Html::dangerously_from_raw(source_html))
            .to_html();
        HtmlSection::new()
            .class(card_class)
            .id(item.id)
            .data("livecell-key", format!("gallery:{}", item.demo))
            .child(
                HtmlDiv::new()
                    .class("site-component-card-head")
                    .child(
                        HtmlDiv::new()
                            .class("site-component-card-meta")
                            .child(
                                HtmlH3::new()
                                    .class("site-component-card-title")
                                    .child(Html::text(item.title))
                                    .to_html(),
                            )
                            .child(
                                HtmlP::new()
                                    .class("site-component-card-note")
                                    .child(Html::text(item.note))
                                    .to_html(),
                            )
                            .to_html(),
                    )
                    .child(
                        HtmlA::new()
                            .class("site-component-doc-link")
                            .href(item.doc_route)
                            .data("livecell-navigate", "")
                            .child(Html::text("文档"))
                            .to_html(),
                    )
                    .to_html(),
            )
            .child(
                HtmlDiv::new()
                    .class("site-demo-stage")
                    .role("group")
                    .aria("label", item.title)
                    .child(self.demos.render(item.demo, ctx))
                    .to_html(),
            )
            .child(source_details)
            .to_html()
    }
}

fn filter_chip(label: &str, count: usize, action: &str, active: bool) -> Html {
    let mut btn = HtmlButton::new()
        .r#type("button")
        .class("site-components-filter")
        .role("tab")
        .aria("selected", if active { "true" } else { "false" })
        .data("livecell-click", action)
        .child(Html::text(label))
        .child(
            HtmlSpan::new()
                .class("site-components-filter-count")
                .child(Html::text(&count.to_string()))
                .to_html(),
        );
    if active {
        btn = btn.data("active", "true");
    }
    btn.to_html()
}
