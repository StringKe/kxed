//! 全局搜索组件：输入框加结果面板。渲染是同步的，取数只发生在 mount 与 event，这里只把 `GlobalSearchState` 里已经取回的一批结果写成 HTML。

use super::panel;
use super::state::GlobalSearchState;
use crate::sdui::account::assets::search_assets;
use crate::sdui::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{push_assets, view, Assets, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr};
use std::time::Duration;

/// 输入静默期。全局搜索每次回车都要跨进程取数，比表内搜索更值得多等一会儿。
pub const DEFAULT_SEARCH_DEBOUNCE: Duration = Duration::from_millis(300);

/// 一个全局搜索框。结果面板里的每条结果都是普通链接，键盘上下选择与回车跳转由 Alpine 在浏览器本地完成，不额外发请求。
pub struct GlobalSearch {
    pub(super) state: GlobalSearchState,
    label: Closure<String>,
    placeholder: Closure<String>,
    debounce: Duration,
    autofocus: bool,
    pub(super) loading_message: Closure<String>,
    pub(super) empty_message: Closure<String>,
    pub(super) hint_message: Closure<String>,
    extra_classes: Vec<Closure<String>>,
    assets: Assets,
}

impl GlobalSearch {
    /// 按当前状态建一个搜索框。`SchemaComponent` 要求 'static，这里因此克隆一份状态；数据源是 `Arc`，克隆只复制当前这一批结果。
    pub fn make(state: &GlobalSearchState) -> Self {
        Self {
            state: state.clone(),
            label: crate::sdui::i18n::msg("sdui-search"),
            placeholder: crate::sdui::i18n::msg("sdui-search"),
            debounce: DEFAULT_SEARCH_DEBOUNCE,
            autofocus: false,
            loading_message: crate::sdui::i18n::msg("sdui-search-loading"),
            empty_message: crate::sdui::i18n::msg("sdui-search-empty"),
            hint_message: crate::sdui::i18n::msg("sdui-search-hint"),
            extra_classes: Vec::new(),
            assets: search_assets(),
        }
    }

    component_asset_builders!(assets);

    /// 控件的可访问名。搜索框通常没有可见 label，这里的文字写进 aria-label。
    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = label.into_closure();
        self
    }

    pub fn placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.placeholder = placeholder.into_closure();
        self
    }

    pub fn debounce(mut self, delay: Duration) -> Self {
        self.debounce = delay;
        self
    }

    pub fn autofocus(mut self) -> Self {
        self.autofocus = true;
        self
    }

    pub fn loading_message(mut self, message: impl IntoClosure<String>) -> Self {
        self.loading_message = message.into_closure();
        self
    }

    pub fn empty_message(mut self, message: impl IntoClosure<String>) -> Self {
        self.empty_message = message.into_closure();
        self
    }

    /// 搜索词还不够长时面板里的提示。
    pub fn hint_message(mut self, message: impl IntoClosure<String>) -> Self {
        self.hint_message = message.into_closure();
        self
    }

    pub fn class(mut self, classes: impl IntoClosure<String>) -> Self {
        self.extra_classes.push(classes.into_closure());
        self
    }

    /// 关闭判定挂在外壳而不是面板上：挂在面板上时点输入框算「点在面板之外」，聚焦刚打开的面板会被同一次点击立刻关掉。
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        crate::sdui::bundles::push_sdui_components(sink);
        push_assets(sink, &self.assets);
        let panel_id = format!("kxed-search-{}-panel", self.state.name());
        let has_content = panel::has_content(self);
        let mut wrapper = AttrBag::new().class(ElementKind::GLOBAL_SEARCH.default_classes());
        for class in &self.extra_classes {
            wrapper = wrapper.class(class.get(ctx));
        }
        const FOCUS_SHORTCUT: &str = "!$event.shiftKey && !$event.altKey && !$el.closest('[inert]') && !$el.ownerDocument.querySelector('[data-kxed-modal-open],[aria-modal=\"true\"]:not([hidden]):not([x-cloak]),dialog[open]') && ($event.preventDefault() || $refs.input.focus() || $refs.input.select())";

        wrapper = wrapper
            .attr("x-data", self.scope(has_content))
            .attr("x-on:keydown.escape", "escape($event)")
            .attr("x-on:click.outside", "open=false")
            .attr("x-on:keydown.meta.k.window", FOCUS_SHORTCUT)
            .attr("x-on:keydown.ctrl.k.window", FOCUS_SHORTCUT);
        let shortcut_class = ElementKind::GLOBAL_SEARCH_SHORTCUT.default_classes();
        let panel_id_ref = panel_id.as_str();
        view! {
            <div ..&wrapper>
                {Lazy::new(|s| {
                    render_decoration(
                        ElementKind::GLOBAL_SEARCH_ICON,
                        crate::sdui::icons::search(),
                        s,
                    );
                    self.render_input(ctx, panel_id_ref, s);
                })}
                <span
                    class={shortcut_class}
                    aria-hidden="true"
                    x-text="shortcutLabel('⌘K', 'Ctrl K')"
                >
                    "⌘K"
                </span>
                {Lazy::new(|s| panel::render_to(self, ctx, panel_id_ref, s))}
            </div>
        }
        .render_to(sink);
    }

    /// 面板初始是否展开由服务端算：重挂之后带着搜索词回来，结果要立刻可见。候选数随重渲染变化，`kxedSearch` 每次按键都从面板里现数。
    fn scope(&self, has_content: bool) -> String {
        format!("kxedSearch({{open: {has_content}}})")
    }

    fn render_input(&self, ctx: &ClosureCtx<'_>, panel_id: &str, sink: &mut RenderSink<'_>) {
        let label = self.label.get(ctx);
        let input = AttrBag::new()
            .class(ElementKind::INPUT.default_classes())
            .class(ElementKind::GLOBAL_SEARCH_INPUT.default_classes())
            .attr("type", "search")
            .role("combobox")
            .attr("value", self.state.term())
            .attr("placeholder", self.placeholder.get(ctx))
            .aria("label", label)
            .aria("keyshortcuts", "Meta+K Control+K")
            .attr("x-ref", "input")
            .aria("controls", panel_id)
            .aria("autocomplete", "list")
            .attr("x-bind:aria-expanded", "open")
            .attr("x-bind:aria-activedescendant", "activeId()")
            .attr("autocomplete", "off")
            .data("1p-ignore", "true")
            .bool_attr("autofocus", self.autofocus)
            .data("livecell-model", self.state.term_target())
            .data("livecell-events", "input")
            .data("livecell-debounce", self.debounce.as_millis().to_string())
            .attr("x-on:focus", "open=true")
            .attr("x-on:input", "reset()")
            .attr("x-on:keydown.arrow-down.prevent", "next()")
            .attr("x-on:keydown.arrow-up.prevent", "previous()")
            .attr("x-on:keydown.enter.prevent", "activate()");
        view! {
            <input ..&input>
        }
        .render_to(sink);
    }
}

fn render_decoration(kind: ElementKind, content: impl RenderSsr, sink: &mut RenderSink<'_>) {
    let class = kind.default_classes();
    view! {
        <span class={class} aria-hidden="true">{&content}</span>
    }
    .render_to(sink);
}
