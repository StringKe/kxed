//! 多标签页栏：只记录打开过的地址并在它们之间切换，不保活页面实例，页面状态仍只在当前 page 里。
//! 标签列表存在浏览器 localStorage，由 runtime 的 `kxedTabsBar` 生成；服务端只写当前页的路径与标题，换页 morph 之后组件按新值并入列表再重排。

use crate::hooks::ShellHook;
use crate::sdui::panel::hook_slots::wrap_shell;
use crate::sdui::panel::scroll_edges;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{push_style, AttrBag, AttrBagExt, RenderSink};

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
    pub(crate) fn render(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        wrap_shell(
            ctx,
            ShellHook::TabsBarBefore,
            ShellHook::TabsBarAfter,
            sink,
            |sink| {
                let mut bar_attrs = AttrBag::new()
                    .class(ElementKind::PANEL_TABS.default_classes())
                    .data("livecell-key", "kxed-panel-tabs")
                    .data("kxed-tabs-key", &self.storage_key)
                    .data("kxed-tab-path", self.path)
                    .data("kxed-tab-title", &self.title);
                if let Some((path, title)) = &self.home {
                    bar_attrs = bar_attrs
                        .data("kxed-tab-home", *path)
                        .data("kxed-tab-home-title", title);
                }
                bar_attrs = bar_attrs.attr("x-data", "kxedTabsBar()");

                sink.buf.push_static("<div");
                bar_attrs.write_to(sink.buf);
                sink.buf.push_static("><nav class=\"");
                sink.buf
                    .push_attr_escaped(ElementKind::PANEL_SCROLL_EDGES.default_classes());
                sink.buf.push_static("\" x-ref=\"edges\" aria-label=\"");
                sink.buf.push_attr_escaped(&ctx.sdui("sdui-panel-tabs"));
                sink.buf.push_static("\">");
                scroll_edges::push_arrow(sink, "start");
                sink.buf.push_static("<ul class=\"");
                sink.buf
                    .push_attr_escaped(ElementKind::PANEL_TABS_LIST.default_classes());
                sink.buf.push_static("\" x-ref=\"list\"></ul>");
                scroll_edges::push_arrow(sink, "end");
                sink.buf.push_static("</nav><span id=\"");
                sink.buf.push_static(CLOSE_LABEL_ID);
                sink.buf.push_static("\" class=\"kxed-sr-only\">");
                sink.buf
                    .push_escaped(&ctx.sdui("sdui-panel-tab-close"));
                sink.buf.push_static("</span><button type=\"button\" class=\"");
                sink.buf
                    .push_attr_escaped(ElementKind::PANEL_TABS_CLOSE_OTHERS.default_classes());
                sink.buf
                    .push_static("\" x-ref=\"others\" x-on:click=\"closeOthers()\">");
                sink.buf
                    .push_escaped(&ctx.sdui("sdui-panel-tabs-close-others"));
                sink.buf.push_static("</button></div>");

                push_style(sink, crate::sdui::style!(file: "assets/panel-tabs.css"));
                scroll_edges::push_scroll_edges_style(sink);
            },
        );
    }
}
