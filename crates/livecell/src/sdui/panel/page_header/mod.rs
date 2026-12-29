//! 页头与帮助弹窗槽位：`PageHeader::help_action` 允许页面声明使用说明入口，弹窗支持图文 `Callout` 与嵌入视频片段。

mod blocks;

pub use blocks::{HelpCallout, HelpCalloutTone, HelpContent, HelpVideo};

use crate::sdui::panel::hook_slots::render_page_header_with_hooks;
use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure, PositionDefault, SchemaComponent, SchemaNode,
};
use crate::sdui::{
    AttrBag, AttrBagExt, Lazy, PageLanguage, RenderSink, RenderSsr, push_style, view,
};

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
        crate::sdui::bundles::push_sdui_components(sink);
        let key = crate::sdui::overlay::state_key(&self.title, "help");
        let panel_id = format!("kxed-page-help-modal-{key}");
        let title_id = format!("kxed-page-help-title-{key}");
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
            .class("kxed-button kxed-button-default kxed-page-help-trigger")
            .attr("x-ref", "kxedActionTrigger")
            .attr("x-on:click", "show('entry')")
            .aria("haspopup", "dialog")
            .aria("expanded", "false")
            .aria("controls", &panel_id)
            .attr("x-bind:aria-expanded", "open");
        // 根与动作弹窗同一套类名、过渡和开合标记，`kxedDisclosure` 打开时把它搬进 Portal 并停用背景。
        let modal_attrs = AttrBag::new()
            .class("kxed-modal")
            .attr("x-show", "open")
            .attr("x-bind:data-kxed-open", "open")
            .attr("x-cloak", "")
            .attr("x-transition:enter", "kxed-modal-enter")
            .attr("x-transition:enter-start", "kxed-modal-hidden")
            .attr("x-transition:leave", "kxed-modal-leave")
            .attr("x-transition:leave-end", "kxed-modal-hidden")
            .attr("x-on:keydown.escape.window", "escape($event)");
        let panel_attrs = AttrBag::new()
            .id(&panel_id)
            .class("kxed-modal-panel kxed-page-help-modal")
            .role("dialog")
            .aria("modal", "true")
            .aria("labelledby", &title_id)
            .tabindex(-1)
            .attr("x-ref", "kxedModalPanel")
            .attr("x-on:keydown.tab", "trap($event)");

        let title = self.title.as_str();
        let description = self.description.as_deref();
        view! {
            <div ..&root_attrs>
                <button ..&trigger_attrs>
                    <span class="kxed-page-help-icon" aria-hidden="true">
                        {crate::sdui::icons::help_circle()}
                    </span>
                    {&trigger_label}
                </button>
                <div ..&modal_attrs>
                    <div class="kxed-modal-backdrop" x-on:click="dismiss()"></div>
                    <div ..&panel_attrs>
                        <div class="kxed-modal-header">
                            <h2 id={&title_id} class="kxed-modal-heading">{title}</h2>
                            {crate::sdui::close_button(
                                close_label.as_str(),
                                crate::sdui::Size::Md,
                                crate::sdui::CloseVariant::Subtle,
                                crate::sdui::AttrBag::new()
                                    .class("kxed-modal-close")
                                    .attr("x-on:click", "dismiss()"),
                            )}
                        </div>
                        <div class="kxed-modal-body kxed-page-help-body">
                            @if let Some(description) = description {
                                <p class="kxed-page-help-description">{description}</p>
                            }
                            {Lazy::new(|s| {
                                for block in &self.blocks {
                                    block.render(s);
                                }
                            })}
                        </div>
                    </div>
                </div>
            </div>
        }
        .render_to(sink);

        push_style(sink, crate::sdui::style!(file: "assets/overlay.css"));
        push_style(sink, crate::sdui::style!(file: "assets/panel-page-nav.css"));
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
        let heading_ref = heading.as_str();
        let subheading = self.subheading.as_ref().map(|s| s.get(ctx));
        let subheading_ref = subheading.as_deref();
        let heading_class = ElementKind::PANEL_HEADING.default_classes();
        let subheading_class = ElementKind::PANEL_SUBHEADING.default_classes();
        let titles = Lazy(|sink: &mut RenderSink<'_>| {
            view! {
                <div>
                    <h1 class={heading_class}>{heading_ref}</h1>
                    @if let Some(sub) = subheading_ref {
                        <p class={subheading_class}>{sub}</p>
                    }
                </div>
            }
            .render_to(sink);
        });
        let actions_ctx = ctx.at_position(PositionDefault::PAGE_HEADER);
        let actions = Lazy(|sink: &mut RenderSink<'_>| {
            for action in &self.actions {
                action.render(&actions_ctx, sink);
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
