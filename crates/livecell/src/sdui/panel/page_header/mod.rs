//! 页头与帮助弹窗槽位：`PageHeader::help_action` 允许页面声明使用说明入口，弹窗支持图文 `Callout` 与嵌入视频片段。

mod blocks;

pub use blocks::{HelpCallout, HelpCalloutTone, HelpContent, HelpVideo};

use crate::sdui::elements::{
    HtmlButton, HtmlDiv, HtmlH1, HtmlH2, HtmlHeader, HtmlP, HtmlSpan, ToHtml,
};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure, SchemaComponent};
use crate::sdui::{Html, PageLanguage};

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

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let title_id = "kxed-page-help-title";
        let close_label = ctx.sdui("sdui-close");
        let trigger_label = self
            .trigger_label
            .clone()
            .unwrap_or_else(|| default_help_label(ctx));
        let trigger = HtmlButton::new()
            .r#type("button")
            .class("kxed-button kxed-page-help-trigger")
            .attr("x-ref", "kxedActionTrigger")
            .attr("x-on:click", "show('panel')")
            .aria("haspopup", "dialog")
            .attr("x-bind:aria-expanded", "open")
            .child(
                HtmlSpan::new()
                    .class("kxed-page-help-icon")
                    .aria("hidden", "true")
                    .child(Html::dangerously_from_raw(HELP_ICON)),
            )
            .child(Html::text(&trigger_label));

        let mut body = HtmlDiv::new().class("kxed-modal-body kxed-page-help-body");
        if let Some(description) = &self.description {
            body = body.child(
                HtmlP::new()
                    .class("kxed-page-help-description")
                    .child(Html::text(description)),
            );
        }
        for block in &self.blocks {
            body = body.child(block.render());
        }

        let header = HtmlDiv::new()
            .class("kxed-modal-header")
            .child(
                HtmlH2::new()
                    .id(title_id)
                    .class("kxed-modal-heading")
                    .child(Html::text(&self.title)),
            )
            .child(
                HtmlButton::new()
                    .r#type("button")
                    .class("kxed-modal-close")
                    .aria("label", &close_label)
                    .attr("x-on:click", "dismiss()")
                    .child(Html::text("×")),
            );

        let panel = HtmlDiv::new()
            .class("kxed-modal-panel kxed-page-help-modal")
            .role("dialog")
            .aria("modal", "true")
            .aria("labelledby", title_id)
            .tabindex(-1)
            .attr("x-ref", "kxedModalPanel")
            .attr("x-show", "open")
            .attr("x-cloak", "")
            .attr("x-on:keydown.escape.stop", "dismiss()")
            .child(header)
            .child(body);

        let backdrop = HtmlDiv::new()
            .class("kxed-modal-backdrop")
            .attr("x-show", "open")
            .attr("x-cloak", "")
            .attr("x-on:click", "dismiss()")
            .aria("hidden", "true");

        HtmlDiv::new()
            .class("kxed-page-help")
            .data("kxed-page-help", "true")
            .attr(
                "x-data",
                "kxedDisclosure({trigger: 'kxedActionTrigger', panel: 'kxedModalPanel'})",
            )
            .child(trigger)
            .child(backdrop)
            .child(panel)
            .to_html()
            .style(crate::sdui::style!(file: "assets/overlay.css"))
    }
}

impl SchemaComponent for HelpAction {
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        self.render_with_context(ctx)
    }
}

/// 声明式页头组件：标题、副标题、动作槽位与帮助弹窗入口 `help_action`。
pub struct PageHeader {
    heading: Closure<String>,
    subheading: Option<Closure<String>>,
    actions: Vec<Closure<Html>>,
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

    pub fn action(mut self, action: impl IntoClosure<Html>) -> Self {
        self.actions.push(action.into_closure());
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

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut titles = HtmlDiv::new().child(
            HtmlH1::new()
                .class(ElementKind::PANEL_HEADING.default_classes())
                .child(Html::text(&self.heading.get(ctx))),
        );
        if let Some(subheading) = &self.subheading {
            titles = titles.child(
                HtmlP::new()
                    .class(ElementKind::PANEL_SUBHEADING.default_classes())
                    .child(Html::text(&subheading.get(ctx))),
            );
        }
        let mut header = HtmlHeader::new()
            .class(ElementKind::PANEL_HEADER.default_classes())
            .child(titles);
        let mut action_nodes: Vec<Html> = self.actions.iter().map(|a| a.get(ctx)).collect();
        if let Some(help) = &self.help {
            action_nodes.push(help.render_with_context(ctx));
        }
        if !action_nodes.is_empty() {
            header = header.child(
                HtmlDiv::new()
                    .class(ElementKind::PANEL_HEADER_ACTIONS.default_classes())
                    .children(action_nodes),
            );
        }
        header.to_html()
    }
}

impl SchemaComponent for PageHeader {
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        self.render_with_context(ctx)
    }
}

fn default_help_label(ctx: &ClosureCtx<'_>) -> String {
    if let Some(catalog) = ctx.catalog() {
        let resolved = catalog.message(ctx.locale(), "fly-help");
        if resolved != "fly-help" {
            return resolved;
        }
    }
    match ctx
        .locale()
        .as_str()
        .split(['-', '_'])
        .next()
        .unwrap_or("en")
    {
        "zh" => "帮助".to_owned(),
        "hi" => "सहायता".to_owned(),
        _ => "Help".to_owned(),
    }
}

const HELP_ICON: &str = "<svg viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><circle cx=\"12\" cy=\"12\" r=\"9\"/><path d=\"M9.5 9a2.5 2.5 0 1 1 3.8 2.1c-.8.5-1.3 1-1.3 1.9\"/><path d=\"M12 17h.01\"/></svg>";
