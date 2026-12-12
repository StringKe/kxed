//! 页头与帮助弹窗槽位：`PageHeader::help_action` 允许页面声明使用说明入口，弹窗支持图文 `Callout` 与嵌入视频片段。

mod blocks;

pub use blocks::{HelpCallout, HelpCalloutTone, HelpContent, HelpVideo};

use crate::sdui::panel::hook_slots::render_page_header_with_hooks;
use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure, SchemaComponent, SchemaNode,
};
use crate::sdui::{push_style, AttrBag, AttrBagExt, Lazy, PageLanguage, RenderSink, RenderSsr};

/// 页头帮助入口：按钮 + 客户端开合弹窗，不额外占用服务端往返。
#[derive(Clone)]
pub struct HelpAction {
    trigger_label: Option<String>,
    title: String,
    description: Option<String>,
    blocks: Vec<HelpContent>,
}

impl HelpAction {
    pub fn make(title: impl Into<String>) -> Self {
        Self {
            trigger_label: None,
            title: title.into(),
            description: None,
            blocks: Vec::new(),
        }
    }

    pub fn trigger_label(mut self, label: impl Into<String>) -> Self {
        self.trigger_label = Some(label.into());
        self
    }

    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn callout(mut self, callout: HelpCallout) -> Self {
        self.blocks.push(HelpContent::Callout(callout));
        self
    }

    pub fn video(mut self, video: HelpVideo) -> Self {
        self.blocks.push(HelpContent::Video(video));
        self
    }

    pub fn content(mut self, content: HelpContent) -> Self {
        self.blocks.push(content);
        self
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn trigger_text(&self) -> &str {
        self.trigger_label.as_deref().unwrap_or("Help")
    }

    pub fn blocks(&self) -> &[HelpContent] {
        &self.blocks
    }

    pub fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let title_id = "kxed-page-help-title";
        let close_label = ctx.sdui("sdui-close");
        let trigger_label = self
            .trigger_label
            .clone()
            .unwrap_or_else(|| default_help_label(ctx));

        let root_attrs = AttrBag::new()
            .class("kxed-page-help")
            .data("kxed-page-help", "true")
            .attr(
                "x-data",
                "kxedDisclosure({trigger: 'kxedActionTrigger', panel: 'kxedModalPanel'})",
            );
        let trigger_attrs = AttrBag::new()
            .attr("type", "button")
            .class("kxed-button kxed-page-help-trigger")
            .attr("x-ref", "kxedActionTrigger")
            .attr("x-on:click", "show('panel')")
            .aria("haspopup", "dialog")
            .attr("x-bind:aria-expanded", "open");
        let panel_attrs = AttrBag::new()
            .class("kxed-modal-panel kxed-page-help-modal")
            .role("dialog")
            .aria("modal", "true")
            .aria("labelledby", title_id)
            .tabindex(-1)
            .attr("x-ref", "kxedModalPanel")
            .attr("x-show", "open")
            .attr("x-cloak", "")
            .attr("x-on:keydown.escape.stop", "dismiss()");

        sink.buf.push_static("<div");
        root_attrs.write_to(sink.buf);
        sink.buf.push_static("><button");
        trigger_attrs.write_to(sink.buf);
        sink.buf
            .push_static("><span class=\"kxed-page-help-icon\" aria-hidden=\"true\">");
        crate::sdui::icons::help_circle().render_to(sink);
        sink.buf.push_static("</span>");
        sink.buf.push_escaped(&trigger_label);
        sink.buf.push_static(
            "</button><div class=\"kxed-modal-backdrop\" x-show=\"open\" x-cloak=\"\" x-on:click=\"dismiss()\" aria-hidden=\"true\"></div><div",
        );
        panel_attrs.write_to(sink.buf);
        sink.buf
            .push_static("><div class=\"kxed-modal-header\"><h2 id=\"");
        sink.buf.push_static(title_id);
        sink.buf.push_static("\" class=\"kxed-modal-heading\">");
        sink.buf.push_escaped(&self.title);
        sink.buf
            .push_static("</h2><button type=\"button\" class=\"kxed-modal-close\" aria-label=\"");
        sink.buf.push_attr_escaped(&close_label);
        sink.buf.push_static("\" x-on:click=\"dismiss()\">");
        crate::sdui::icons::x().render_to(sink);
        sink.buf
            .push_static("</button></div><div class=\"kxed-modal-body kxed-page-help-body\">");
        if let Some(description) = &self.description {
            sink.buf
                .push_static("<p class=\"kxed-page-help-description\">");
            sink.buf.push_escaped(description);
            sink.buf.push_static("</p>");
        }
        for block in &self.blocks {
            block.render(sink);
        }
        sink.buf.push_static("</div></div></div>");

        push_style(sink, crate::sdui::style!(file: "assets/overlay.css"));
    }
}

/// 声明式页头组件：标题、副标题、动作槽位与帮助弹窗入口 `help_action`。
pub struct PageHeader {
    heading: Closure<String>,
    subheading: Option<Closure<String>>,
    actions: Vec<SchemaNode>,
    help: Option<HelpAction>,
}

impl PageHeader {
    pub fn make(heading: impl IntoClosure<String>) -> Self {
        Self {
            heading: heading.into_closure(),
            subheading: None,
            actions: Vec::new(),
            help: None,
        }
    }

    pub fn subheading(mut self, subheading: impl IntoClosure<String>) -> Self {
        self.subheading = Some(subheading.into_closure());
        self
    }

    pub fn action(mut self, action: impl SchemaComponent) -> Self {
        self.actions.push(SchemaNode::component(action));
        self
    }

    /// 声明页头帮助/使用说明弹窗槽位（支持图文 `Callout` 或嵌入视频片段）。
    pub fn help_action(mut self, help: HelpAction) -> Self {
        self.help = Some(help);
        self
    }

    pub fn help(&self) -> Option<&HelpAction> {
        self.help.as_ref()
    }

    pub fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let heading = self.heading.get(ctx);
        let subheading = self.subheading.as_ref().map(|s| s.get(ctx));
        let titles = Lazy(|sink: &mut RenderSink<'_>| {
            sink.buf.push_static("<div><h1 class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::PANEL_HEADING.default_classes());
            sink.buf.push_static("\">");
            sink.buf.push_escaped(&heading);
            sink.buf.push_static("</h1>");
            if let Some(sub) = &subheading {
                sink.buf.push_static("<p class=\"");
                sink.buf
                    .push_attr_escaped(ElementKind::PANEL_SUBHEADING.default_classes());
                sink.buf.push_static("\">");
                sink.buf.push_escaped(sub);
                sink.buf.push_static("</p>");
            }
            sink.buf.push_static("</div>");
        });
        let actions = Lazy(|sink: &mut RenderSink<'_>| {
            for action in &self.actions {
                action.render(ctx, sink);
            }
            if let Some(help) = &self.help {
                help.render_with_context(ctx, sink);
            }
        });
        render_page_header_with_hooks(ctx, titles, actions, sink);
    }
}

fn default_help_label(ctx: &ClosureCtx<'_>) -> String {
    if let Some(catalog) = ctx.catalog() {
        let resolved = catalog.message(ctx.locale(), "fly-help");
        if resolved != "fly-help" {
            return resolved;
        }
    }
    ctx.sdui("sdui-help")
}
