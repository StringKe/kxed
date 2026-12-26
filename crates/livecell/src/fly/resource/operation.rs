//! 统一业务操作契约组合器：声明、授权、预览、执行、审计与表单/确认一处定义，
//! 无损进入资源页、自定义页、表格、字段插槽与弹窗。

use super::operation_backend::OperationBackend;
pub use super::operation_types::{
    OperationAuditEvent, OperationCtx, OperationOutcome, OperationPreview, OperationRequest,
    OperationTargetCtx,
};
use crate::fly::audit::RecordAudit;
use crate::fly::resource::{ActionScope, ResourceAction, ResourceError, ResourceErrorKind};
use crate::sdui::{ClosureCtx, ComponentFuture, FieldErrors, RenderSink, SchemaComponent};
use std::fmt::Display;
use std::future::Future;
use std::str::FromStr;
use std::sync::Arc;

/// 统一业务操作组合器：默认记录 ID 类型为 `String`，支持页头、单条记录与批量三种作用域。
/// 实现 `Clone`，转换进 `ResourceAction` 或嵌入 `Schema` 时完整保留全部回调。
pub struct OperationAction<I = String>
where
    I: Clone + Send + Sync + Display + FromStr + 'static,
{
    pub(super) action: ResourceAction,
    backend: OperationBackend<I>,
    uses_procedure: bool,
}

impl<I> Clone for OperationAction<I>
where
    I: Clone + Send + Sync + Display + FromStr + 'static,
{
    fn clone(&self) -> Self {
        Self {
            action: self.action.clone(),
            backend: self.backend.clone(),
            uses_procedure: self.uses_procedure,
        }
    }
}

impl<I> OperationAction<I>
where
    I: Clone + Send + Sync + Display + FromStr + 'static,
{
    pub fn new(name: impl Into<String>, scope: ActionScope) -> Self {
        let name = name.into();
        let action = ResourceAction::new(name.clone(), scope);
        Self {
            action,
            backend: OperationBackend {
                name,
                scope,
                require_idempotency: false,
                authorize_target: None,
                authorize: None,
                preview: None,
                handler: None,
                audit_stamper: None,
                audit_hook: None,
            },
            uses_procedure: false,
        }
    }

    pub fn record(name: impl Into<String>) -> Self {
        Self::new(name, ActionScope::Record)
    }

    pub fn bulk(name: impl Into<String>) -> Self {
        Self::new(name, ActionScope::Bulk)
    }

    /// 绑定 procedure 执行源；与内联 `authorize`/`preview`/`handler`/`audit` 互斥。
    #[must_use]
    pub fn run(mut self, procedure: impl Into<&'static str>) -> Self {
        assert!(
            !self.has_inline_callbacks(),
            "OperationAction `{}` cannot mix .run(procedure) with inline callbacks",
            self.backend.name
        );
        self.uses_procedure = true;
        self.action = self.action.run(procedure);
        self
    }

    fn assert_no_procedure(&self, method: &str) {
        assert!(
            !self.uses_procedure,
            "OperationAction `{}` cannot mix .{method}() with .run(procedure)",
            self.backend.name
        );
    }

    fn has_inline_callbacks(&self) -> bool {
        self.backend.authorize_target.is_some()
            || self.backend.authorize.is_some()
            || self.backend.preview.is_some()
            || self.backend.handler.is_some()
            || self.backend.audit_hook.is_some()
            || self.backend.require_idempotency
    }

    #[must_use]
    pub fn require_idempotency_key(mut self) -> Self {
        self.assert_no_procedure("require_idempotency_key");
        self.backend.require_idempotency = true;
        self
    }

    /// 声明展示期/目标级授权判断（仅看 `Viewer` 与目标，不依赖尚未提交的表单数据）。
    #[must_use]
    pub fn authorize_target<F>(mut self, authorize: F) -> Self
    where
        F: for<'a> Fn(
                &'a OperationTargetCtx<'a, I>,
            ) -> ComponentFuture<'a, Result<bool, ResourceError>>
            + Send
            + Sync
            + 'static,
    {
        self.assert_no_procedure("authorize_target");
        self.backend.authorize_target = Some(Arc::new(authorize));
        self
    }

    /// 声明提交期授权判断（可读取已校验的真实表单数据；未单独设 `authorize_target` 时也用于展示判断）。
    #[must_use]
    pub fn authorize<F>(mut self, authorize: F) -> Self
    where
        F: for<'a> Fn(&'a OperationCtx<'a, I>) -> ComponentFuture<'a, Result<bool, ResourceError>>
            + Send
            + Sync
            + 'static,
    {
        self.assert_no_procedure("authorize");
        self.backend.authorize = Some(Arc::new(authorize));
        self
    }

    /// 声明预览回调并自动开启两步预览确认，无需额外调用 `.with_preview()`。
    #[must_use]
    pub fn preview<F>(mut self, preview: F) -> Self
    where
        F: for<'a> Fn(
                &'a OperationCtx<'a, I>,
            ) -> ComponentFuture<'a, Result<OperationPreview, ResourceError>>
            + Send
            + Sync
            + 'static,
    {
        self.assert_no_procedure("preview");
        self.backend.preview = Some(Arc::new(preview));
        self.action = self.action.with_preview();
        self
    }

    #[must_use]
    pub fn handler<F>(mut self, handler: F) -> Self
    where
        F: for<'a> Fn(&'a OperationCtx<'a, I>) -> ComponentFuture<'a, Result<(), ResourceError>>
            + Send
            + Sync
            + 'static,
    {
        self.assert_no_procedure("handler");
        self.backend.handler = Some(Arc::new(handler));
        self
    }

    #[must_use]
    pub fn audit<F, Fut>(mut self, stamper: Arc<dyn RecordAudit>, hook: F) -> Self
    where
        F: Fn(OperationAuditEvent<I>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.assert_no_procedure("audit");
        self.backend.audit_stamper = Some(stamper);
        self.backend.audit_hook = Some(Arc::new(move |event| Box::pin(hook(event))));
        self
    }

    pub fn name(&self) -> &str {
        self.action.name()
    }

    pub const fn scope(&self) -> ActionScope {
        self.action.scope()
    }

    pub fn method(&self) -> String {
        self.action.method()
    }

    pub fn key(&self, record: Option<&str>) -> String {
        self.action.key(record)
    }

    /// 无损转换为统一 `ResourceAction`，完整保留授权、预览、执行与审计回调。
    pub fn into_action(self) -> ResourceAction {
        if self.uses_procedure {
            return self.action;
        }
        self.action.with_backend(Arc::new(self.backend))
    }

    /// 脱离页面上下文直接执行操作流水线（供纯业务调用与单元测试）。
    pub async fn execute(&self, request: &OperationRequest<I>) -> OperationOutcome {
        self.backend.execute_request(request).await
    }
}

impl OperationAction<String> {
    /// 构造页面级统一动作，无需指定记录 ID 泛型参数。
    pub fn page(name: impl Into<String>) -> Self {
        Self::new(name, ActionScope::Page)
    }
}

impl<I> From<OperationAction<I>> for ResourceAction
where
    I: Clone + Send + Sync + Display + FromStr + 'static,
{
    fn from(op: OperationAction<I>) -> Self {
        op.into_action()
    }
}

impl<I> SchemaComponent for OperationAction<I>
where
    I: Clone + Send + Sync + Display + FromStr + 'static,
{
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        self.clone().into_action().render_schema(ctx, sink);
    }
}

/// 将领域/AppErr 字段错误映射为 `ResourceError`，便于在操作回调中直接回填表单字段。
pub fn field_errors_to_resource_error(
    kind: ResourceErrorKind,
    message: impl Into<String>,
    fields: FieldErrors,
) -> ResourceError {
    ResourceError::from_validation(fields).unwrap_or_else(|| ResourceError::new(kind, message))
}
