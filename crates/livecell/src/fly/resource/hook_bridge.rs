//! Resource 页统一 RenderHook 桥接层：负责派生资源作用域 `HookAmbient`，并把
//! `ResourceContract::render_hook`（默认 `weight = 0`）与 `RenderHookRegistry` 合并排序输出。

use super::ResourceContract;
use crate::hooks::{
    HookPayload, HookResourcePageKind, PageHook, PreRenderedHook, RenderHookCtx, RenderHookSlot,
    ResourceHook,
};
use crate::sdui::{render_with_assets, Lazy, RenderCtx, RenderSink, RenderSsr, SchemaRender};
use serde_json::Value;

/// 计算资源用于 `HookScope::Resource` 匹配的稳定 slug（与默认路由 `routes::slug(&R::plural_label())` 一致）。
pub(crate) fn resource_slug<R: ResourceContract>() -> String {
    super::routes::slug(&R::plural_label())
}

/// 单个预渲染钩子槽位（保留 HTML 与上浮资产）。
#[derive(Default)]
pub(crate) struct RenderedSlot {
    pub(crate) html: String,
    pub(crate) assets: kxed_view::Assets,
}

impl RenderedSlot {
    pub(crate) fn write_to(&self, sink: &mut RenderSink<'_>) {
        if !self.html.is_empty() {
            sink.buf.push_raw(&self.html);
        }
        sink.assets.extend_assets(&self.assets);
    }
}

/// 关联子表区域的 4 个槽位渲染结果（仅在存在内嵌子表时求值）。
#[derive(Default)]
pub(crate) struct RelationsHooks {
    pub(crate) before: RenderedSlot,
    pub(crate) tabs_start: RenderedSlot,
    pub(crate) tabs_end: RenderedSlot,
    pub(crate) after: RenderedSlot,
}

/// 派生当前资源页的 `RenderCtx`，写入 `resource_slug` / `resource_page_kind` / `has_inner_page = true`，
/// 并保留外层（如 `BoundPage` 或 `EmbeddedRelations`）传入的 `parent_id`。
pub(crate) fn resource_ctx<'a>(
    ctx: RenderCtx<'a>,
    slug: &'a str,
    kind: HookResourcePageKind,
    parent_id: Option<&'a str>,
) -> RenderCtx<'a> {
    let Some(runtime) = ctx.hook_runtime() else {
        return ctx;
    };
    let ambient = runtime.ambient();
    let effective_parent = parent_id.or(ambient.parent_id);
    ctx.with_hook_ambient(
        ambient
            .with_resource(slug, kind, effective_parent)
            .with_inner_page(true),
    )
}

/// 派生资源页错误态的 `RenderCtx`，补齐 `status_code` 供 `HookScope::StatusError` / `StatusCode` 匹配。
pub(crate) fn error_ctx<'a>(
    ctx: RenderCtx<'a>,
    slug: &'a str,
    kind: HookResourcePageKind,
    status_code: Option<u16>,
) -> RenderCtx<'a> {
    let Some(runtime) = ctx.hook_runtime() else {
        return ctx;
    };
    let ambient = runtime.ambient();
    ctx.with_hook_ambient(
        ambient
            .with_resource(slug, kind, ambient.parent_id)
            .with_status_code(status_code)
            .with_inner_page(true),
    )
}

/// 为 `EmbeddedRelations` / `BoundPage` 子资源派生仅覆盖 `parent_id` 的局部 `RenderCtx`，隔离父/子作用域。
pub(crate) fn with_parent_id<'a>(ctx: RenderCtx<'a>, parent_id: Option<&'a str>) -> RenderCtx<'a> {
    let Some(runtime) = ctx.hook_runtime() else {
        return ctx;
    };
    let mut ambient = runtime.ambient();
    ambient.parent_id = parent_id;
    ctx.with_hook_ambient(ambient)
}

/// 求值单个 `ResourceHook` 槽位：合并 `ResourceContract::render_hook`（`weight = 0`）与 `RenderHookRegistry`。
pub(crate) fn render_slot<R: ResourceContract>(
    resource: &R,
    ctx: &RenderCtx<'_>,
    hook: ResourceHook,
    record: Option<&Value>,
    sink: &mut RenderSink<'_>,
) -> bool {
    let payload = HookPayload::Resource { record };
    let ambient = ctx
        .hook_runtime()
        .map(|rt| rt.ambient())
        .unwrap_or_default();
    let hook_ctx = RenderHookCtx::new(ctx, ambient, payload);
    let Some(runtime) = ctx.hook_runtime() else {
        let start_len = sink.buf.len();
        resource.render_hook(hook, &hook_ctx, sink);
        return sink.buf.len() > start_len;
    };
    let (contract_html, contract_assets) =
        render_with_assets(|s| resource.render_hook(hook, &hook_ctx, s));
    let slot: RenderHookSlot = hook.into();
    if contract_html.is_empty() && contract_assets.is_empty() {
        runtime.render_slot_to(ctx, slot, payload, sink)
    } else {
        let mut pre = runtime.pre_rendered().to_vec();
        pre.push(
            PreRenderedHook::new(slot.clone(), 0, u64::MAX, contract_html)
                .with_assets(contract_assets),
        );
        runtime
            .registry()
            .render_slot_to(&slot, &hook_ctx, &pre, sink)
    }
}

fn capture_slot<R: ResourceContract>(
    resource: &R,
    ctx: &RenderCtx<'_>,
    hook: ResourceHook,
    record: Option<&Value>,
) -> RenderedSlot {
    let (html, assets) = render_with_assets(|sink| {
        render_slot(resource, ctx, hook, record, sink);
    });
    RenderedSlot { html, assets }
}

/// 列表页错误态正文：跳过全部 `ResourceHook`，仅触发 `PageHook::ErrorPageBefore/After`。
pub(crate) fn wrap_error_body(
    ctx: &RenderCtx<'_>,
    body: impl RenderSsr,
    sink: &mut RenderSink<'_>,
) {
    ctx.render_hook_to(PageHook::ErrorPageBefore, HookPayload::Page, sink);
    body.render_to(sink);
    ctx.render_hook_to(PageHook::ErrorPageAfter, HookPayload::Page, sink);
}

/// 列表页正常态正文：`ListBefore` -> `header_widgets` -> `ListHeaderWidgetsAfter` -> `body` -> `ListAfter`。
pub(crate) fn render_list_body<R: ResourceContract>(
    resource: &R,
    ctx: &RenderCtx<'_>,
    header_widgets: impl RenderSsr,
    body: impl RenderSsr,
    sink: &mut RenderSink<'_>,
) {
    render_slot(resource, ctx, ResourceHook::ListBefore, None, sink);
    header_widgets.render_to(sink);
    render_slot(
        resource,
        ctx,
        ResourceHook::ListHeaderWidgetsAfter,
        None,
        sink,
    );
    body.render_to(sink);
    render_slot(resource, ctx, ResourceHook::ListAfter, None, sink);
}

/// 新建页表单正文：`CreateFormBefore` -> `body` -> `CreateFormAfter`。
pub(crate) fn wrap_create_body<R: ResourceContract>(
    resource: &R,
    ctx: &RenderCtx<'_>,
    body: impl RenderSsr,
    sink: &mut RenderSink<'_>,
) {
    render_slot(resource, ctx, ResourceHook::CreateFormBefore, None, sink);
    body.render_to(sink);
    render_slot(resource, ctx, ResourceHook::CreateFormAfter, None, sink);
}

/// 编辑页表单正文：`EditFormBefore` -> `body` -> `EditFormAfter`（载荷携带当前 `record`）。
pub(crate) fn wrap_edit_body<R: ResourceContract>(
    resource: &R,
    ctx: &RenderCtx<'_>,
    record: &Value,
    body: impl RenderSsr,
    sink: &mut RenderSink<'_>,
) {
    render_slot(
        resource,
        ctx,
        ResourceHook::EditFormBefore,
        Some(record),
        sink,
    );
    body.render_to(sink);
    render_slot(
        resource,
        ctx,
        ResourceHook::EditFormAfter,
        Some(record),
        sink,
    );
}

/// 详情页正文：`ViewBefore` -> `detail` -> `ViewDetailAfter` -> `relations` -> `ViewAfter`（载荷携带当前 `record`）。
pub(crate) fn render_view_body<R: ResourceContract>(
    resource: &R,
    ctx: &RenderCtx<'_>,
    record: &Value,
    detail: impl RenderSsr,
    relations: impl RenderSsr,
    sink: &mut RenderSink<'_>,
) {
    render_slot(resource, ctx, ResourceHook::ViewBefore, Some(record), sink);
    detail.render_to(sink);
    render_slot(
        resource,
        ctx,
        ResourceHook::ViewDetailAfter,
        Some(record),
        sink,
    );
    relations.render_to(sink);
    render_slot(resource, ctx, ResourceHook::ViewAfter, Some(record), sink);
}

/// 收集详情页内嵌关联子表区域的 4 个槽位（载荷携带父记录 `record`）。
pub(crate) fn collect_relations_hooks<R: ResourceContract>(
    resource: &R,
    ctx: &RenderCtx<'_>,
    record: &Value,
) -> RelationsHooks {
    RelationsHooks {
        before: capture_slot(resource, ctx, ResourceHook::RelationsBefore, Some(record)),
        tabs_start: capture_slot(
            resource,
            ctx,
            ResourceHook::RelationsTabsStart,
            Some(record),
        ),
        tabs_end: capture_slot(resource, ctx, ResourceHook::RelationsTabsEnd, Some(record)),
        after: capture_slot(resource, ctx, ResourceHook::RelationsAfter, Some(record)),
    }
}

/// 资源页错误结论统一渲染：派生带 `status_code` 的 `RenderCtx` 并调用 `ResourcePage::render_outcome`。
pub(crate) fn render_failure_outcome<R: ResourceContract>(
    page: &crate::sdui::ResourcePage,
    ctx: RenderCtx<'_>,
    kind: HookResourcePageKind,
    error: &super::ResourceError,
    list_url: String,
    location: String,
    sink: &mut RenderSink<'_>,
) {
    let slug = resource_slug::<R>();
    let ctx = error_ctx(ctx, &slug, kind, error.page_status());
    page.render_outcome(
        &ctx,
        Lazy(|s: &mut crate::RenderSink<'_>| {
            let back =
                super::feedback::back_link(R::localized_plural_label(&ctx), list_url.clone());
            let view = super::feedback::failure_view(error, Some(back), location.clone());
            ctx.render(view, s);
        }),
        sink,
    );
}
