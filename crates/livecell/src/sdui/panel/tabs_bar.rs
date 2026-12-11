//! 多标签页栏：只记录打开过的地址并在它们之间切换，不保活页面实例，页面状态仍只在当前 page 里。
//! 标签列表存在浏览器 localStorage，由 runtime 的 `kxedTabsBar` 生成；服务端只写当前页的路径与标题，换页 morph 之后组件按新值并入列表再重排。

use crate::hooks::ShellHook;
use crate::sdui::panel::hook_slots::wrap_shell;
use crate::sdui::panel::scroll_edges;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{Html, HtmlButton, HtmlDiv, HtmlNav, HtmlSpan, HtmlUl, ToHtml};

/// 关闭按钮的可访问名由这段文字与标签链接拼成（`aria-labelledby`），读屏读出「关闭 订单」。
const CLOSE_LABEL_ID: &str = "kxed-panel-tabs-close";

pub(crate) struct TabsBar<'a> {
    pub storage_key: String,
    pub path: &'a str,
    pub title: String,
    /// 首页的路径与标题：标签栏里固定在最前、不能关闭。
    pub home: Option<(&'a str, String)>,
}

impl TabsBar<'_> {
    pub(crate) fn render(&self, ctx: &ClosureCtx<'_>) -> Html {
        let list = HtmlUl::new()
            .class(ElementKind::PANEL_TABS_LIST.default_classes())
            .attr("x-ref", "list");
        let [start, end] = scroll_edges::arrows();
        let nav = HtmlNav::new()
            .class(ElementKind::PANEL_SCROLL_EDGES.default_classes())
            .attr("x-ref", "edges")
            .aria("label", ctx.sdui("sdui-panel-tabs"))
            .child(start)
            .child(list.to_html())
            .child(end);
        let close_label = HtmlSpan::new()
            .id(CLOSE_LABEL_ID)
            .class("kxed-sr-only")
            .child(Html::text(&ctx.sdui("sdui-panel-tab-close")))
            .to_html();
        let close_others = HtmlButton::new()
            .r#type("button")
            .class(ElementKind::PANEL_TABS_CLOSE_OTHERS.default_classes())
            .attr("x-ref", "others")
            .attr("x-on:click", "closeOthers()")
            .child(Html::text(&ctx.sdui("sdui-panel-tabs-close-others")))
            .to_html();
        let mut bar = HtmlDiv::new()
            .class(ElementKind::PANEL_TABS.default_classes())
            .data("livecell-key", "kxed-panel-tabs")
            .data("kxed-tabs-key", &self.storage_key)
            .data("kxed-tab-path", self.path)
            .data("kxed-tab-title", &self.title);
        if let Some((path, title)) = &self.home {
            bar = bar
                .data("kxed-tab-home", *path)
                .data("kxed-tab-home-title", title);
        }
        let bar = bar
            .attr("x-data", "kxedTabsBar()")
            .child(nav.to_html())
            .child(close_label)
            .child(close_others)
            .to_html()
            .style(crate::sdui::style!(file: "assets/panel-tabs.css"));
        let bar = scroll_edges::style(bar);
        wrap_shell(ctx, ShellHook::TabsBarBefore, bar, ShellHook::TabsBarAfter)
    }
}
