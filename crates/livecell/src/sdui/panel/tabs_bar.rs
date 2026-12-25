//! 多标签页栏：只记录打开过的地址并在它们之间切换，不保活页面实例，页面状态仍只在当前 page 里。
//! 标签列表存在浏览器 localStorage，由 runtime 的 `kxedTabsBar` 生成；服务端只写当前页的路径与标题，换页 morph 之后组件按新值并入列表再重排。

use crate::hooks::ShellHook;
use crate::sdui::panel::hook_slots::wrap_shell;
use crate::sdui::panel::scroll_edges;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr, push_style, view};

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
        crate::sdui::bundles::push_sdui_components(sink);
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

                let edges_class = ElementKind::PANEL_SCROLL_EDGES.default_classes();
                let list_class = ElementKind::PANEL_TABS_LIST.default_classes();
                let close_others_class = ElementKind::PANEL_TABS_CLOSE_OTHERS.default_classes();
                let tabs_label = ctx.sdui("sdui-panel-tabs");
                let close_label = ctx.sdui("sdui-panel-tab-close");
                let close_others_label = ctx.sdui("sdui-panel-tabs-close-others");
                view! {
                    <div ..&bar_attrs>
                        <nav class={edges_class} x-ref="edges" aria-label={&tabs_label}>
                            {Lazy::new(|s| scroll_edges::push_arrow(s, "start"))}
                            <ul class={list_class} x-ref="list"></ul>
                            {Lazy::new(|s| scroll_edges::push_arrow(s, "end"))}
                        </nav>
                        <span id={CLOSE_LABEL_ID} class="kxed-sr-only">{&close_label}</span>
                        <button
                            type="button"
                            class={close_others_class}
                            x-ref="others"
                            x-on:click="closeOthers()"
                        >
                            {&close_others_label}
                        </button>
                    </div>
                }
                .render_to(sink);

                push_style(sink, crate::sdui::style!(file: "assets/panel-tabs.css"));
                scroll_edges::push_scroll_edges_style(sink);
            },
        );
    }
}
