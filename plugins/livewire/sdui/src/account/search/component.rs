//! 全局搜索组件：输入框加结果面板。渲染是同步的，取数只发生在 mount 与 event，
//! 这里只把 `GlobalSearchState` 里已经取回的一批结果写成 HTML。

use super::panel;
use super::state::GlobalSearchState;
use crate::account::assets::account_assets;
use crate::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::{Assets, Html, HtmlDiv, HtmlInput, ToHtml};

/// 输入静默毫秒数。全局搜索每次回车都要跨进程取数，比表内搜索更值得多等一会儿。
pub const DEFAULT_SEARCH_DEBOUNCE: u64 = 300;

/// 一个全局搜索框。结果面板里的每条结果都是普通链接，键盘上下选择与回车跳转
/// 由 Alpine 在浏览器本地完成，不额外发请求。
pub struct GlobalSearch {
    pub(super) state: GlobalSearchState,
    label: Closure<String>,
    placeholder: Closure<String>,
    debounce: u64,
    autofocus: bool,
    pub(super) loading_message: Closure<String>,
    pub(super) empty_message: Closure<String>,
    pub(super) hint_message: Closure<String>,
    extra_classes: Vec<Closure<String>>,
    assets: Assets,
}

impl GlobalSearch {
    /// 按当前状态建一个搜索框。`SchemaComponent` 要求 'static，这里因此克隆一份状态；
    /// 数据源是 `Arc`，克隆只复制当前这一批结果。
    pub fn make(state: &GlobalSearchState) -> Self {
        Self {
            state: state.clone(),
            label: Closure::value("Search".to_string()),
            placeholder: Closure::value("Search".to_string()),
            debounce: DEFAULT_SEARCH_DEBOUNCE,
            autofocus: false,
            loading_message: Closure::value("Searching".to_string()),
            empty_message: Closure::value("No results".to_string()),
            hint_message: Closure::value("Keep typing to search".to_string()),
            extra_classes: Vec::new(),
            assets: account_assets(),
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

    pub fn debounce(mut self, milliseconds: u64) -> Self {
        self.debounce = milliseconds;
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

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    /// 关闭判定挂在外壳而不是面板上：挂在面板上时点输入框算「点在面板之外」，
    /// 聚焦刚打开的面板会被同一次点击立刻关掉。
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let panel_id = format!("kxed-search-{}-panel", self.state.name());
        let body = panel::render(self, ctx, &panel_id);
        let mut wrapper = HtmlDiv::new().class(ElementKind::GLOBAL_SEARCH.default_classes());
        for class in &self.extra_classes {
            wrapper = wrapper.class(class.get(ctx));
        }
        wrapper
            .attr("x-data", self.scope(&body))
            .attr("x-on:keydown.escape", "open=false")
            .attr("x-on:click.outside", "open=false")
            .child(self.input(ctx, &panel_id, &body))
            .child(body.html)
            .to_html()
            .with_assets(&self.assets)
    }

    /// 面板初始是否展开由服务端算：重挂之后带着搜索词回来，结果要立刻可见。
    fn scope(&self, body: &panel::PanelBody) -> String {
        format!("{{open:{},active:-1}}", body.has_content)
    }

    fn input(&self, ctx: &ClosureCtx<'_>, panel_id: &str, body: &panel::PanelBody) -> Html {
        let label = self.label.get(ctx);
        let last = i64::try_from(body.option_count)
            .unwrap_or(i64::MAX)
            .saturating_sub(1);
        HtmlInput::new()
            .class(ElementKind::INPUT.default_classes())
            .class(ElementKind::GLOBAL_SEARCH_INPUT.default_classes())
            .r#type("search")
            .role("combobox")
            .value(self.state.term())
            .placeholder(self.placeholder.get(ctx))
            .aria("label", label)
            .aria("controls", panel_id)
            .aria("autocomplete", "list")
            .attr("x-bind:aria-expanded", "open")
            .autocomplete("off")
            .autofocus(self.autofocus)
            .data("livewire-model", self.state.term_target())
            .data("livewire-events", "input")
            .data("livewire-debounce", self.debounce.to_string())
            .attr("x-on:focus", "open=true")
            .attr("x-on:input", "(active=-1, open=true)")
            .attr(
                "x-on:keydown.arrow-down.prevent",
                format!("active=Math.min(active+1,{last})"),
            )
            .attr(
                "x-on:keydown.arrow-up.prevent",
                "active=Math.max(active-1,-1)",
            )
            .attr("x-on:keydown.enter.prevent", ACTIVATE_EXPRESSION)
            .to_html()
    }
}

/// 回车激活当前高亮项。写成单表达式而不是语句序列：Alpine 的求值器把属性值当表达式，
/// 分号分隔的语句会直接抛语法错误。
const ACTIVATE_EXPRESSION: &str = "$refs.panel && $refs.panel.querySelectorAll('[role=option]')[active] && $refs.panel.querySelectorAll('[role=option]')[active].click()";
