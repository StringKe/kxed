//! Pagination 组件的构造项与界面文案。组件只读 `PaginationState`，render 不取数也不改状态。

use super::render;
use super::state::PaginationState;
use crate::sdui::i18n::msg;
use crate::sdui::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, IntoClosure, SchemaComponent, Size,
};
use crate::sdui::{Assets, MessageArg, RenderSink, RenderSsr, RenderSsrExt};
use serde_json::Value;

/// 两侧保留页数的上限。页码序列的长度随它线性增长，上限让单次渲染的 DOM 规模有界。
pub const MAX_PAGE_SIBLINGS: u32 = 5;

pub struct Pagination {
    pub(super) state: PaginationState,
    pub(super) siblings: u32,
    pub(super) boundaries: u32,
    pub(super) edges: bool,
    pub(super) controls: bool,
    pub(super) simple: bool,
    pub(super) total_count: bool,
    pub(super) size_changer: bool,
    pub(super) hidden_on_single_page: bool,
    pub(super) size: Closure<Size>,
    pub(super) texts: PaginationTexts,
    pub(super) assets: Assets,
}

/// 分页的全部界面文案。缺省按 page 的语言取 `sdui-*` 内置文案，产品可以整组替换。
pub struct PaginationTexts {
    pub label: Closure<String>,
    pub first: Closure<String>,
    pub previous: Closure<String>,
    pub next: Closure<String>,
    pub last: Closure<String>,
    /// 页码按钮可访问名称的前缀，读屏听到的是「Page 3」而不是孤零零的「3」。
    pub page: Closure<String>,
    pub per_page: Closure<String>,
    /// 每页条数选项的后缀，选项写成「20 / page」。
    pub per_page_unit: Closure<String>,
    /// 总数文案，求值根是 `{"total", "start", "end", "page", "pages"}`。
    pub total: Closure<String>,
}

impl Default for PaginationTexts {
    fn default() -> Self {
        Self {
            label: msg("sdui-pagination"),
            first: msg("sdui-pagination-first"),
            previous: msg("sdui-pagination-previous"),
            next: msg("sdui-pagination-next"),
            last: msg("sdui-pagination-last"),
            page: msg("sdui-pagination-page"),
            per_page: msg("sdui-per-page"),
            per_page_unit: msg("sdui-pagination-per-page-unit"),
            total: Closure::new(|ctx: &ClosureCtx<'_>| {
                let number = |key: &str| {
                    MessageArg::Number(ctx.get(key).and_then(Value::as_u64).unwrap_or(0) as f64)
                };
                ctx.sdui_with(
                    "sdui-pagination-total",
                    &[
                        ("start", number("start")),
                        ("end", number("end")),
                        ("total", number("total")),
                    ],
                )
            }),
        }
    }
}

impl Pagination {
    /// 按当前状态建组件。`SchemaComponent` 要求 'static，这里克隆一份状态。
    pub fn make(state: &PaginationState) -> Self {
        Self {
            state: state.clone(),
            siblings: 1,
            boundaries: 1,
            edges: false,
            controls: true,
            simple: false,
            total_count: false,
            size_changer: true,
            hidden_on_single_page: false,
            size: Closure::value(Size::Md),
            texts: PaginationTexts::default(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    /// 当前页两侧各保留几页，缺省 1，上限 `MAX_PAGE_SIBLINGS`。
    pub fn siblings(mut self, siblings: u32) -> Self {
        self.siblings = siblings.min(MAX_PAGE_SIBLINGS);
        self
    }

    /// 首尾各保留几页，缺省 1，上限 `MAX_PAGE_SIBLINGS`。0 表示首尾页也可以被折叠。
    pub fn boundaries(mut self, boundaries: u32) -> Self {
        self.boundaries = boundaries.min(MAX_PAGE_SIBLINGS);
        self
    }

    /// 显示首页与末页按钮。
    pub fn with_edges(mut self) -> Self {
        self.edges = true;
        self
    }

    /// 隐藏上一页与下一页按钮。
    pub fn without_controls(mut self) -> Self {
        self.controls = false;
        self
    }

    /// 简洁模式：只有上一页、「当前页 / 总页数」与下一页，不显示页码序列与条数下拉。
    pub fn simple(mut self) -> Self {
        self.simple = true;
        self
    }

    /// 显示总数文案，缺省形如「11-20 of 95」，经 `PaginationTexts::total` 替换。
    pub fn with_total_count(mut self) -> Self {
        self.total_count = true;
        self
    }

    /// 状态声明了可选条数时缺省显示条数下拉，这里把它关掉。
    pub fn without_size_changer(mut self) -> Self {
        self.size_changer = false;
        self
    }

    /// 只有一页时整个组件不渲染。
    pub fn hidden_on_single_page(mut self) -> Self {
        self.hidden_on_single_page = true;
        self
    }

    /// 页码、每页条数下拉与跳页输入同取这一档；表格分页条固定取 `Size::Sm`。
    pub fn size(mut self, size: impl IntoClosure<Size>) -> Self {
        self.size = size.into_closure();
        self
    }

    /// 整组替换界面文案。
    pub fn texts(mut self, texts: PaginationTexts) -> Self {
        self.texts = texts;
        self
    }

    /// 导航区域的可访问名称。同页有多个分页时要给出能区分它们的名字。
    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.texts.label = label.into_closure();
        self
    }

    pub fn total_text(mut self, text: impl IntoClosure<String>) -> Self {
        self.texts.total = text.into_closure();
        self.total_count = true;
        self
    }

    pub fn render(&self, sink: &mut RenderSink<'_>) {
        render::render(self, &ClosureCtx::empty(), sink);
    }

    pub fn render_to_string(&self) -> String {
        RenderSsrExt::render_to_string(self)
    }
}

impl RenderSsr for Pagination {
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        render::render(self, &ClosureCtx::empty(), sink);
    }
}

impl SchemaComponent for Pagination {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        render::render(self, ctx, sink);
    }
}
