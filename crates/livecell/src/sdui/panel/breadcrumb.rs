//! 面包屑：一串 (label, url)，最后一段永远是当前页而不是链接。
//! 这条规则在渲染时强制，即使调用方给最后一段配了 url 也不会渲染成可点区域。

use super::navigation::ResolvedNavigation;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure, SchemaComponent};
use crate::sdui::{
    Html, HtmlA, HtmlLi, HtmlNav, HtmlOl, HtmlSpan, OverlayPlacement, ToHtml, Tooltip,
};

/// 层级之间的分隔符。它是纯装饰，`aria-hidden` 让读屏跳过，列表结构本身已经表达了层级。
const SEPARATOR: &str = "/";

/// 超过五段时只留首段与末尾三段，中间折成一个省略号，面包屑不会撑宽顶栏。
const MAX_VISIBLE: usize = 5;
const TAIL: usize = 3;

#[derive(Clone)]
pub struct BreadcrumbItem {
    label: Closure<String>,
    url: Option<String>,
}

impl BreadcrumbItem {
    pub fn label_text(&self, ctx: &ClosureCtx<'_>) -> String {
        self.label.get(ctx)
    }

    /// 这一段的目标。末段即使带 url 也按当前页渲染，因此这里返回的值只对中间层级有意义。
    pub fn url(&self) -> Option<&str> {
        self.url.as_deref()
    }
}

#[derive(Clone, Default)]
pub struct Breadcrumb {
    items: Vec<BreadcrumbItem>,
    label: Option<Closure<String>>,
}

impl Breadcrumb {
    pub const fn make() -> Self {
        Self {
            items: Vec::new(),
            label: None,
        }
    }

    /// 导航区的可访问名，默认 `Breadcrumb`。
    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    /// 带链接的一段。它落在末尾时仍然按当前页渲染。
    pub fn item(mut self, label: impl IntoClosure<String>, url: impl Into<String>) -> Self {
        self.items.push(BreadcrumbItem {
            label: label.into_closure(),
            url: Some(url.into()),
        });
        self
    }

    /// 不带链接的一段，中间层级没有落地页时用它。
    pub fn text(mut self, label: impl IntoClosure<String>) -> Self {
        self.items.push(BreadcrumbItem {
            label: label.into_closure(),
            url: None,
        });
        self
    }

    /// 从已解析导航的激活分支生成层级。没有条目激活时返回空面包屑，调用方可以继续 `item` 补自己的层级。
    pub fn from_navigation(navigation: &ResolvedNavigation) -> Self {
        let mut breadcrumb = Self::make();
        for item in navigation.active_trail() {
            breadcrumb.items.push(BreadcrumbItem {
                label: item.label.clone(),
                url: (!item.url_path().is_empty()).then(|| item.url_path().to_string()),
            });
        }
        breadcrumb
    }

    /// 把第 `index` 段的目标换成 `url`，例如所属列表那一段带回列表查询串；越界时不变。
    pub fn link_at(mut self, index: usize, url: impl Into<String>) -> Self {
        if let Some(item) = self.items.get_mut(index) {
            item.url = Some(url.into());
        }
        self
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn items(&self) -> &[BreadcrumbItem] {
        &self.items
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        if self.items.is_empty() {
            return Html::default();
        }
        let last = self.items.len() - 1;
        let entry = |index: usize| self.entry(&self.items[index], ctx, index == last);
        let entries: Vec<Html> = if self.items.len() > MAX_VISIBLE {
            let tail = self.items.len() - TAIL;
            std::iter::once(entry(0))
                .chain(std::iter::once(Self::ellipsis(&self.items[1..tail], ctx)))
                .chain((tail..=last).map(entry))
                .collect()
        } else {
            (0..=last).map(entry).collect()
        };
        let label = self
            .label
            .as_ref()
            .map_or_else(|| ctx.sdui("sdui-breadcrumb"), |label| label.get(ctx));
        HtmlNav::new()
            .aria("label", label)
            .child(
                HtmlOl::new()
                    .class(ElementKind::BREADCRUMBS.default_classes())
                    .children(entries)
                    .to_html(),
            )
            .to_html()
            .style(crate::sdui::style!(file: "assets/panel-page-nav.css"))
    }

    /// 折叠段在视觉上是省略号，读屏仍然读到被折叠的层级名。
    fn ellipsis(hidden: &[BreadcrumbItem], ctx: &ClosureCtx<'_>) -> Html {
        let names = hidden
            .iter()
            .map(|item| item.label.get(ctx))
            .collect::<Vec<_>>()
            .join(&format!(" {SEPARATOR} "));
        let mark = HtmlSpan::new()
            .class("kxed-breadcrumb-ellipsis")
            .child(
                HtmlSpan::new()
                    .aria("hidden", "true")
                    .child(Html::text("...")),
            )
            .child(
                HtmlSpan::new()
                    .class("kxed-sr-only")
                    .child(Html::text(&names)),
            )
            .to_html();
        // 悬停看全名与其他悬停提示同一种写法；面包屑贴着顶栏上沿，说明朝下展开。
        let hint = Tooltip::html(names, mark)
            .placement(OverlayPlacement::Bottom)
            .render_schema(ctx);
        HtmlLi::new()
            .class(ElementKind::BREADCRUMB_ITEM.default_classes())
            .child(hint)
            .child(separator())
            .to_html()
    }

    fn entry(&self, item: &BreadcrumbItem, ctx: &ClosureCtx<'_>, current: bool) -> Html {
        let text = item.label.get(ctx);
        let body = match (&item.url, current) {
            (Some(url), false) if crate::sdui::url::is_safe_href(url) => HtmlA::new()
                .class(ElementKind::BREADCRUMB_LINK.default_classes())
                .href(url.clone())
                .data("livecell-navigate", "")
                .child(Html::text(&text))
                .to_html(),
            (_, true) => HtmlSpan::new()
                .class(ElementKind::BREADCRUMB_CURRENT.default_classes())
                .aria("current", "page")
                .child(Html::text(&text))
                .to_html(),
            _ => HtmlSpan::new()
                .class(ElementKind::BREADCRUMB_CURRENT.default_classes())
                .child(Html::text(&text))
                .to_html(),
        };
        let mut entry = HtmlLi::new()
            .class(ElementKind::BREADCRUMB_ITEM.default_classes())
            .child(body);
        if !current {
            entry = entry.child(separator());
        }
        entry.to_html()
    }
}

fn separator() -> Html {
    HtmlSpan::new()
        .class(ElementKind::BREADCRUMB_SEPARATOR.default_classes())
        .aria("hidden", "true")
        .child(Html::text(SEPARATOR))
        .to_html()
}
