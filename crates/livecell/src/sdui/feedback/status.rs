//! StatusView：把一块内容区的加载、空态、读取失败、权限拒绝与资源不存在分开呈现。调用方在 mount 或 event 里得出 `ViewState`，这里只做多选一；每种状态都有默认呈现，也可以换成自己的组件。

use super::{EmptyState, ResultStatus, ResultView, Skeleton};
use crate::sdui::schema::{
    Closure, ClosureCtx, IntoClosure, IntoSchema, Schema, SchemaComponent, SchemaNode, SchemaSource,
};
use crate::sdui::{Button, RenderSink};

/// 内容区此刻的状态。`Error` 携带给最终用户看的文案，不能带 SQL、连接串或堆栈。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewState {
    Ready,
    Loading,
    Empty,
    Error(String),
    Forbidden,
    /// 404：要看的记录或页面不存在，与空列表和读取失败区分。
    NotFound,
}

impl ViewState {
    /// 需要用结果页呈现的状态对应的 `ResultStatus`；就绪、加载与空态不是结论，返回 `None`。
    pub const fn result_status(&self) -> Option<ResultStatus> {
        match self {
            Self::Error(_) => Some(ResultStatus::Error),
            Self::Forbidden => Some(ResultStatus::Forbidden),
            Self::NotFound => Some(ResultStatus::NotFound),
            Self::Ready | Self::Loading | Self::Empty => None,
        }
    }
}

pub struct StatusView {
    state: Closure<ViewState>,
    content: Option<SchemaSource>,
    loading: SchemaNode,
    empty: SchemaNode,
    error: Option<SchemaNode>,
    retry: Option<Closure<String>>,
    retry_label: Closure<String>,
    forbidden: SchemaNode,
    not_found: SchemaNode,
}

impl StatusView {
    pub fn make(state: impl IntoClosure<ViewState>) -> Self {
        Self {
            state: state.into_closure(),
            content: None,
            loading: SchemaNode::component(Skeleton::make().active()),
            empty: SchemaNode::component(EmptyState::make()),
            error: None,
            retry: None,
            retry_label: crate::sdui::i18n::msg("sdui-retry"),
            forbidden: SchemaNode::component(
                ResultView::forbidden().subtitle(crate::sdui::i18n::msg("sdui-status-forbidden")),
            ),
            not_found: SchemaNode::component(
                ResultView::not_found().subtitle(crate::sdui::i18n::msg("sdui-status-not-found")),
            ),
        }
    }

    /// `Ready` 时渲染的真实内容。
    pub fn content(mut self, schema: impl IntoSchema) -> Self {
        self.content = Some(schema.into_schema());
        self
    }

    pub fn loading(mut self, loading: impl SchemaComponent) -> Self {
        self.loading = SchemaNode::component(loading);
        self
    }

    pub fn empty(mut self, empty: impl SchemaComponent) -> Self {
        self.empty = SchemaNode::component(empty);
        self
    }

    /// 替换读取失败的呈现；替换后不自动显示 `ViewState::Error` 携带的文案。
    pub fn error(mut self, error: impl SchemaComponent) -> Self {
        self.error = Some(SchemaNode::component(error));
        self
    }

    /// 默认读取失败呈现下方的重试按钮，点击发出 `action`。加载失败要给出重试这条出路。
    pub fn retry(mut self, action: impl IntoClosure<String>) -> Self {
        self.retry = Some(action.into_closure());
        self
    }

    /// 重试按钮文字，缺省取 `sdui-retry`。
    pub fn retry_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.retry_label = label.into_closure();
        self
    }

    pub fn forbidden(mut self, forbidden: impl SchemaComponent) -> Self {
        self.forbidden = SchemaNode::component(forbidden);
        self
    }

    pub fn not_found(mut self, not_found: impl SchemaComponent) -> Self {
        self.not_found = SchemaNode::component(not_found);
        self
    }

    fn render_default_error(
        &self,
        message: String,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let mut result = ResultView::make(ResultStatus::Error)
            .title(ctx.sdui("sdui-status-error"))
            .subtitle(message);
        if let Some(action) = &self.retry {
            let retry = Button::make(self.retry_label.get(ctx))
                .variant_default()
                .action(action.get(ctx));
            result = result.extra(Schema::new().component(retry));
        }
        result.render_schema(ctx, sink);
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        match self.state.get(ctx) {
            ViewState::Ready => {
                if let Some(content) = &self.content {
                    content.get(ctx).render(ctx, sink);
                }
            }
            ViewState::Loading => self.loading.render(ctx, sink),
            ViewState::Empty => self.empty.render(ctx, sink),
            ViewState::Forbidden => self.forbidden.render(ctx, sink),
            ViewState::NotFound => self.not_found.render(ctx, sink),
            ViewState::Error(message) => match &self.error {
                Some(error) => error.render(ctx, sink),
                None => self.render_default_error(message, ctx, sink),
            },
        }
    }
}

crate::sdui::schema::impl_schema_render!(StatusView);
