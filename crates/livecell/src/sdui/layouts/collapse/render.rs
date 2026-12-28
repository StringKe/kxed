//! `Collapse` 的外壳与单面板 `<details>` 渲染，含 `visible_when` 条件传播与非空 `extra` 判定。

use super::{Collapse, CollapsePanel, panel_path};
use crate::sdui::icons::chevron_down;
use crate::sdui::layouts::span::{
    GridColumns, effective_condition, layouts_style, span_declarations, style_attribute,
};
use crate::sdui::schema::nested::collecting_hidden;
use crate::sdui::schema::{Closure, ClosureCtx, ColumnSpan, Size, Surface, shape};
use crate::sdui::{
    AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsr, push_assets, push_style,
};

impl Collapse {
    fn collect_panels(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        for panel in &self.panels {
            let panel_cond = effective_condition(ctx, panel.visible_when.as_ref());
            let panel_ctx = panel_cond
                .as_ref()
                .map(|c| ctx.with_condition(c))
                .unwrap_or(*ctx);
            panel.schema.get(&panel_ctx).render(&panel_ctx, sink);
            if let Some(content) = &panel.content {
                content.render(&panel_ctx, sink);
            }
            if let Some(extra) = &panel.extra {
                extra.render(&panel_ctx, sink);
            }
        }
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let cond = effective_condition(ctx, self.visible_when.as_ref());
        let group_ctx = cond.as_ref().map(|c| ctx.with_condition(c)).unwrap_or(*ctx);
        if !self.visible.get(ctx) {
            if collecting_hidden(ctx) {
                self.collect_panels(&group_ctx, sink);
            }
            return;
        }
        if collecting_hidden(&group_ctx) {
            self.collect_panels(&group_ctx, sink);
            return;
        }
        let open = self.open_panels(&group_ctx);
        let surface = self.surface.get(&group_ctx);
        let (block, look) = (shape::Block::Panels, (surface, false));
        let _shape = shape::open_as(&group_ctx, block, look, &GridColumns::default(), &self.span);
        let mut attrs = AttrBag::new()
            .class("kxed-collapse")
            .data(Surface::DATA, surface.name())
            .data("livecell-key", format!("collapse:{}", self.name));
        let mut declarations = span_declarations(&self.span, &group_ctx);
        if let Some(condition) = &self.visible_when {
            attrs = attrs
                .attr("x-data", "{}")
                .attr("x-show", condition.expression(ctx));
            if !condition.matches_for_x_show(ctx) {
                declarations.push("display:none".to_string());
            }
        }
        if let Some(style) = style_attribute(declarations) {
            attrs = attrs.attr("style", style);
        }
        let panels = Lazy::new(|s: &mut RenderSink<'_>| {
            for panel in self
                .panels
                .iter()
                .filter(|panel| panel.visible.get(&group_ctx))
            {
                self.render_panel(panel, open.contains(&panel.key), &group_ctx, s);
            }
        });
        crate::view! {
            <div ..attrs>{panels}</div>
        }
        .render_to(sink);
        push_style(sink, layouts_style());
        push_style(sink, crate::sdui::style!(file: "assets/collapse.css"));
        // 标题间的方向键在这个脚本里。
        crate::sdui::bundles::push_ui_extras(sink);
        push_assets(sink, &self.assets);
    }

    fn render_panel(
        &self,
        panel: &CollapsePanel,
        open: bool,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let panel_cond = effective_condition(ctx, panel.visible_when.as_ref());
        let panel_ctx = panel_cond
            .as_ref()
            .map(|c| ctx.with_condition(c))
            .unwrap_or(*ctx);
        // 面板标题占一行，收起的面板只有标题。标题记成开关字段，跨列写 full 才不会在默认两列里并排。
        let row = ColumnSpan {
            full: Some(Closure::value(true)),
            ..ColumnSpan::default()
        };
        shape::leaf(&panel_ctx, shape::Leaf::Toggle, &row);
        let panel_ctx = panel_ctx.shaped_if(open);
        let disabled = panel.disabled.get(&panel_ctx);
        let size = self.size.get(&panel_ctx).data_value();
        let mut extra_html = None;
        if let Some(slot) = &panel.extra {
            slot.render_non_empty(&panel_ctx, sink, |html, _| {
                extra_html = Some(html.to_owned());
            });
        }
        let mut item_attrs = AttrBag::new().class("kxed-collapse-item");
        if extra_html.is_some() {
            item_attrs = item_attrs.class("kxed-collapse-has-extra");
        }
        if let Some(condition) = &panel.visible_when {
            item_attrs = item_attrs
                .attr("x-data", "{}")
                .attr("x-show", condition.expression(ctx));
            if !condition.matches_for_x_show(ctx) {
                item_attrs = item_attrs.attr("style", "display:none");
            }
        }
        let mut details_attrs = AttrBag::new().class("kxed-collapse-panel").data(
            "livecell-key",
            format!("collapse:{}:{}", self.name, panel.key),
        );
        let group = self.group_in(&panel_ctx);
        let path = panel_path(&group, &panel.key);
        if !self.multiple {
            details_attrs = details_attrs.attr("name", format!("kxed-collapse-{group}"));
        }
        if open {
            details_attrs = details_attrs.boolean("open", true);
        }
        if disabled {
            details_attrs = details_attrs.class("kxed-collapse-disabled");
        } else {
            details_attrs = details_attrs
                .attr("x-data", "{}")
                .data("kxed-fold", path.clone())
                .attr("x-on:toggle", self.toggle_script(&path));
        }
        let mut summary_attrs = AttrBag::new().class("kxed-collapse-header");
        if let Some(size) = size {
            summary_attrs = summary_attrs.data(Size::DATA, size);
        }
        if disabled {
            // summary 的激活行为无法用 disabled 关掉：拦下 click（键盘的 Enter 与 Space 也经由 click），同时移出 Tab 顺序并声明 aria-disabled。
            summary_attrs = summary_attrs
                .aria("disabled", "true")
                .tabindex(-1)
                .attr("x-data", "{}")
                .attr("x-on:click", "$event.preventDefault()");
        }
        let header = panel.header.get(&panel_ctx);
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            panel.schema.get(&panel_ctx).render(&panel_ctx, s);
            if let Some(content) = &panel.content {
                content.render(&panel_ctx, s);
            }
        });
        let icon = Lazy::new(|s: &mut RenderSink<'_>| {
            if let Some(icon) = &panel.icon {
                crate::view! {
                    <span class="kxed-collapse-icon">{PreEscaped(icon.0.clone())}</span>
                }
                .render_to(s);
            }
        });
        crate::view! {
            <div ..item_attrs>
                <details ..details_attrs>
                    <summary ..summary_attrs>
                        {icon}
                        <span class="kxed-collapse-title">{header}</span>
                        <span class="kxed-collapse-chevron" aria-hidden="true">{chevron_down()}</span>
                    </summary>
                    <div class="kxed-collapse-body">{body}</div>
                </details>
                @if let Some(ref html) = extra_html {
                    <div class="kxed-collapse-extra" data-kxed-size=size>
                        {PreEscaped(html.as_str())}
                    </div>
                }
            </div>
        }
        .render_to(sink);
    }

    /// 路径只含规整后的标识符，嵌进 Alpine 字符串字面量不需要再转义。单开时的互斥由同名 `<details name>` 交给浏览器，被收起的面板各自触发 toggle 写回自己的状态。
    fn toggle_script(&self, path: &str) -> String {
        if self.live {
            // 浏览器为定位校验错误而展开时只暂存：此刻发请求，重绘会抹掉刚显示的错误。
            format!(
                "$el.dataset.kxedReopened ? $set('{path}', $el.open) : $kxed.request.update('field:{path}', $el.open)"
            )
        } else {
            format!("$set('{path}', $el.open)")
        }
    }
}
