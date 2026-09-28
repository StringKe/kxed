//! StatusView：把一块内容区的加载、空态、读取失败、权限拒绝与资源不存在分开呈现。调用方在
//! mount 或 event 里得出 `ViewState`，这里只做多选一；每种状态都有默认呈现，也可以换成自己的组件。

use super::{EmptyState, ResultStatus, ResultView, Skeleton};
use crate::schema::{
    Closure, ClosureCtx, IntoClosure, IntoSchema, Schema, SchemaComponent, SchemaNode, SchemaSource,
};
use crate::{Button, Html};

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
            retry_label: Closure::value("Retry".to_string()),
            forbidden: SchemaNode::component(
                ResultView::forbidden()
                    .subtitle("You do not have permission to view this content."),
            ),
            not_found: SchemaNode::component(
                ResultView::not_found().subtitle("The content you are looking for does not exist."),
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

    /// 替换读取失败的呈现。替换后 `ViewState::Error` 携带的文案不再自动显示。
    pub fn error(mut self, error: impl SchemaComponent) -> Self {
        self.error = Some(SchemaNode::component(error));
        self
    }

    /// 默认读取失败呈现下方的重试按钮，点击发出 `action`。加载失败按 Ant 异常页规范要给出重试这条出路。
    pub fn retry(mut self, action: impl IntoClosure<String>) -> Self {
        self.retry = Some(action.into_closure());
        self
    }

    /// 重试按钮文字，默认 `Retry`。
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

    pub fn render(&self) -> Html {
        self.render_schema(&ClosureCtx::empty())
    }

    fn default_error(&self, message: String, context: &ClosureCtx<'_>) -> Html {
        let mut result = ResultView::make(ResultStatus::Error)
            .title("Unable to load")
            .subtitle(message);
        if let Some(action) = &self.retry {
            let retry = Button::make(self.retry_label.get(context)).action(action.get(context));
            result = result.extra(Schema::new().component(retry));
        }
        result.render_schema(context)
    }
}

impl SchemaComponent for StatusView {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        match self.state.get(context) {
            ViewState::Ready => self
                .content
                .as_ref()
                .map(|content| content.get(context).render(context))
                .unwrap_or_default(),
            ViewState::Loading => self.loading.render(context),
            ViewState::Empty => self.empty.render(context),
            ViewState::Forbidden => self.forbidden.render(context),
            ViewState::NotFound => self.not_found.render(context),
            ViewState::Error(message) => match &self.error {
                Some(error) => error.render(context),
                None => self.default_error(message, context),
            },
        }
    }
}
