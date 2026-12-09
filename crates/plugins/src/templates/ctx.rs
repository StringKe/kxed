use crate::templates::request_ctx::{
    current_request_data, merge_kxed_context, with_render_runtime,
};
use crate::templates::{Rendered, Templates};
use kxed_core::{AppCtx, AppErr};
use kxed_web_site::AppCtxSite;
use serde::Serialize;

/// 从任何带 `AppCtx` 的上下文渲染模板；没有安装 `TemplatesPlugin` 时返回 500，code `state_not_registered`。
/// 渲染前自动合并 `kxed` 请求级上下文（调用方显式传入的键始终优先）并绑定内建函数运行态，同时按 `SitePolicy.template.namespace` 路由到对应站点模板环境。
pub trait AppCtxTemplates {
    fn render_template<S: Serialize>(&self, name: &str, context: S) -> Result<Rendered, AppErr>;

    /// 仅渲染指定 `{% block ... %}` 局部片段（HTMX / Turbo 友好），保留自动转义、`Content-Type` 与 `kxed` 上下文注入。
    fn render_template_block<S: Serialize>(
        &self,
        name: &str,
        block: &str,
        context: S,
    ) -> Result<Rendered, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxTemplates for C {
    #[track_caller]
    fn render_template<S: Serialize>(&self, name: &str, context: S) -> Result<Rendered, AppErr> {
        let ctx = self.as_ref();
        let templates = ctx.require_state::<Templates>()?;
        let merged = merge_kxed_context(ctx, templates.context_extenders(), context)?;
        let namespace = resolve_namespace(ctx);
        with_render_runtime(ctx, || {
            templates.render_for_site(namespace.as_deref(), name, merged)
        })
    }

    #[track_caller]
    fn render_template_block<S: Serialize>(
        &self,
        name: &str,
        block: &str,
        context: S,
    ) -> Result<Rendered, AppErr> {
        let ctx = self.as_ref();
        let templates = ctx.require_state::<Templates>()?;
        let merged = merge_kxed_context(ctx, templates.context_extenders(), context)?;
        let namespace = resolve_namespace(ctx);
        with_render_runtime(ctx, || {
            templates.render_block_for_site(namespace.as_deref(), name, block, merged)
        })
    }
}

fn resolve_namespace(ctx: &AppCtx) -> Option<String> {
    ctx.site_policy()
        .and_then(|policy| policy.template.namespace.clone())
        .or_else(|| current_request_data().and_then(|data| data.template_namespace.clone()))
}
