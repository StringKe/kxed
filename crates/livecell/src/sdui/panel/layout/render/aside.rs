//! 面板侧栏与窄屏抽屉的渲染：品牌位、分域标题、应用切换器、导航段落、底部启动器与桌面收起键。

use super::{Pane, SIDEBAR_ID};
use crate::hooks::ShellHook;
use crate::sdui::panel::NavigationMode;
use crate::sdui::panel::hook_slots::{
    render_shell_hook, shell_hook_string, wrap_brand_in_sidebar, wrap_shell,
};
use crate::sdui::panel::layout::PanelLayout;
use crate::sdui::panel::navigation::{collapsed_tooltip, render_navigation};
use crate::sdui::panel::page_layout::render_slots_with_assets;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr, render_with_assets, view};

impl PanelLayout {
    /// Mix 的品牌位在顶栏上，侧栏不重复；Top 的抽屉顶上仍放品牌位，窄屏打开抽屉时知道在哪个产品里。
    pub(super) fn render_aside(
        &self,
        ctx: &ClosureCtx<'_>,
        panes: &[Pane<'_>],
        drawer: bool,
        sink: &mut RenderSink<'_>,
    ) {
        let label = panes
            .iter()
            .find(|pane| pane.active)
            .map_or("", |pane| pane.label.as_str());
        let mut aside_attrs = AttrBag::new()
            .id(SIDEBAR_ID)
            .class(ElementKind::PANEL_SIDEBAR.default_classes());
        if drawer {
            aside_attrs = aside_attrs
                .attr("x-ref", "sidebar")
                .attr("x-on:click", "closeOnLink($event)");
        }
        let has_brand = self.app.page.brand.is_some() && self.mode != NavigationMode::Mix;
        let has_section = self.mode == NavigationMode::Mix && !label.is_empty();
        let switcher = (self.mode == NavigationMode::Side)
            .then(|| {
                self.app_switcher.as_ref().and_then(|node| {
                    let (html, assets) = render_with_assets(|s| node.render(ctx, s));
                    if html.is_empty() {
                        sink.assets.extend_assets(&assets);
                        None
                    } else {
                        Some((html, assets))
                    }
                })
            })
            .flatten();
        let (extra_header_html, extra_header_assets) =
            render_slots_with_assets(&self.sidebar_header, ctx);
        let has_extra = has_section || switcher.is_some() || !extra_header_html.is_empty();
        let show_header = has_brand || drawer || has_extra;
        let close_label = drawer.then(|| ctx.sdui("sdui-panel-close-navigation"));
        let close_label_ref = close_label.as_deref().unwrap_or_default();

        let launcher = self.app.app_launcher_resolved(ctx);
        let (footer_html, footer_assets) = render_slots_with_assets(&self.sidebar_footer, ctx);
        let hook_footer = shell_hook_string(ctx, ShellHook::SidebarFooter);
        let show_footer = launcher.is_some() || !footer_html.is_empty() || hook_footer.is_some();

        let header_class = ElementKind::PANEL_SIDEBAR_HEADER.default_classes();
        let section_class = ElementKind::PANEL_SIDEBAR_SECTION.default_classes();
        let close_class = ElementKind::PANEL_SIDEBAR_CLOSE.default_classes();
        let body_class = ElementKind::PANEL_SIDEBAR_BODY.default_classes();
        let footer_class = ElementKind::PANEL_SIDEBAR_FOOTER.default_classes();
        let switcher_ref = switcher.as_ref();
        let extra_header_html_ref = extra_header_html.as_str();
        let extra_header_assets_ref = &extra_header_assets;
        let launcher_ref = launcher.as_ref();
        let footer_html_ref = footer_html.as_str();
        let footer_assets_ref = &footer_assets;
        let hook_footer_ref = hook_footer.as_ref();

        view! {
            <aside ..&aside_attrs>
                {Lazy::new(|s| {
                    render_shell_hook(ctx, ShellHook::SidebarStart, s);
                })}
                @if show_header {
                    <div class={header_class}>
                        {Lazy::new(|s| {
                            if has_brand {
                                if let Some(brand) = &self.app.page.brand {
                                    wrap_brand_in_sidebar(ctx, s, |inner| {
                                        brand.render_with_context(ctx, inner)
                                    });
                                }
                            }
                        })}
                        @if has_section {
                            <div class={section_class} aria-hidden="true" data-kxed-section-title="">
                                {label}
                            </div>
                        }
                        {Lazy::new(|s| {
                            if let Some((switcher_html, switcher_assets)) = switcher_ref {
                                s.buf.push_raw(switcher_html);
                                s.assets.extend_assets(switcher_assets);
                            }
                            if !extra_header_html_ref.is_empty() {
                                s.buf.push_raw(extra_header_html_ref);
                            }
                            s.assets.extend_assets(extra_header_assets_ref);
                        })}
                        @if drawer {
                            {crate::sdui::close_button(
                                close_label_ref,
                                crate::sdui::Size::Md,
                                crate::sdui::CloseVariant::Subtle,
                                AttrBag::new()
                                    .class(close_class)
                                    .title(close_label_ref)
                                    .attr("x-on:click", "close()"),
                            )}
                        }
                    </div>
                }
                <div class={body_class}>
                    {Lazy::new(|s| {
                        wrap_shell(
                            ctx,
                            ShellHook::SidebarNavStart,
                            ShellHook::SidebarNavEnd,
                            s,
                            |inner| {
                                for pane in panes {
                                    render_pane(pane, ctx, inner);
                                }
                            },
                        );
                    })}
                </div>
                @if show_footer {
                    <div class={footer_class}>
                        {Lazy::new(|s| {
                            if let Some((url, label)) = launcher_ref {
                                Self::render_sidebar_launcher_link(url, label, s);
                            }
                            // 下游页尾可能是裸文本；包一层元素，CSS 的「只剩启动器链接」判断才不会把它一起藏掉。
                            if !footer_html_ref.is_empty() || hook_footer_ref.is_some() {
                                s.buf.push_raw("<div class=\"kxed-panel-sidebar-footer-content\">");
                                s.buf.push_raw(footer_html_ref);
                                if let Some((hook_html, _)) = hook_footer_ref {
                                    s.buf.push_raw(hook_html);
                                }
                                s.buf.push_raw("</div>");
                            }
                            s.assets.extend_assets(footer_assets_ref);
                            if let Some((_, hook_assets)) = hook_footer_ref {
                                s.assets.extend_assets(hook_assets);
                            }
                        })}
                    </div>
                }
                {Lazy::new(|s| {
                    if drawer && self.mode != NavigationMode::Top {
                        self.render_collapse_button(ctx, s);
                    }
                })}
            </aside>
        }
        .render_to(sink);
        if !show_header {
            sink.assets.extend_assets(extra_header_assets_ref);
        }
        if !show_footer {
            sink.assets.extend_assets(footer_assets_ref);
        }
    }

    /// 桌面侧栏底部的收起键。外观与折叠态沿用菜单项的 class，图标因此与菜单同列；窄屏由 panel.css 隐藏，抽屉用顶栏的三线键开合。
    fn render_collapse_button(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let collapse = ctx.sdui("sdui-panel-collapse-sidebar");
        let expand = ctx.sdui("sdui-panel-expand-sidebar");
        let open = self.default_sidebar_state() == "open";
        let quoted = |text: &str| serde_json::to_string(text).expect("sidebar label serializes");
        let attrs = AttrBag::new()
            .class(ElementKind::NAV_ITEM.default_classes())
            .attr("type", "button")
            .aria("controls", SIDEBAR_ID)
            .aria("expanded", open.to_string())
            .aria("label", if open { &collapse } else { &expand })
            .attr("x-bind:aria-expanded", "sidebar")
            .attr(
                "x-bind:aria-label",
                format!("sidebar ? {} : {}", quoted(&collapse), quoted(&expand)),
            )
            .attr("x-on:click", "toggle()");
        let button = crate::sdui::render_to_string(|s| {
            view! {
                <button ..&attrs>
                    <span class={ElementKind::NAV_ITEM_ICON.default_classes()} aria-hidden="true">
                        {crate::sdui::icons::panel_left()}
                    </span>
                    <span class={ElementKind::NAV_ITEM_LABEL.default_classes()}>{&collapse}</span>
                </button>
            }
            .render_to(s);
        });
        let tooltip =
            collapsed_tooltip(expand, Some("panel-collapse".to_owned()), button).described_inside();
        view! {
            <div class={ElementKind::PANEL_SIDEBAR_COLLAPSE.default_classes()}>
                {Lazy::new(|s| tooltip.render_with_context(ctx, s))}
            </div>
        }
        .render_to(sink);
    }

    /// 窄屏抽屉底部的应用启动器入口（桌面展开侧栏由 CSS 隐藏，窄屏抽屉展示）。
    fn render_sidebar_launcher_link(url: &str, label: &str, sink: &mut RenderSink<'_>) {
        view! {
            <a class="kxed-sidebar-launcher-link" href={url} data-livecell-external="true">
                <span class="kxed-sidebar-launcher-icon" aria-hidden="true">
                    {crate::sdui::icons::grid()}
                </span>
                <span class="kxed-sidebar-launcher-label">{label}</span>
                <span class="kxed-sidebar-launcher-arrow" aria-hidden="true">{crate::sdui::icons::arrow_right()}</span>
            </a>
        }
        .render_to(sink);
    }
}

/// Mix 的段落包一层 `data-kxed-section`，非当前的先藏起来；Side 与 Top 的整棵导航不包。
fn render_pane(pane: &Pane<'_>, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    if pane.navigation.is_empty() {
        return;
    }
    let Some(index) = pane.index else {
        render_navigation(&pane.navigation, ctx, &pane.label, sink);
        return;
    };
    let index_s = index.to_string();
    let hidden = !pane.active;
    view! {
        <div data-kxed-section={&index_s} hidden={hidden}>
            {Lazy::new(|s| render_navigation(&pane.navigation, ctx, &pane.label, s))}
        </div>
    }
    .render_to(sink);
}
