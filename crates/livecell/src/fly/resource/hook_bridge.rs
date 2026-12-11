//! Resource 页统一 RenderHook 桥接层：负责派生资源作用域 `HookAmbient`，并把
//! `ResourceContract::render_hook`（默认 `weight = 0`）与 `RenderHookRegistry` 合并排序输出。

use super::ResourceContract;
use crate::hooks::{
    HookAmbient, HookPayload, HookResourcePageKind, PageHook, PreRenderedHook, RenderHookCtx,
    RenderHookSlot, ResourceHook,
};
use crate::sdui::{Html, RenderCtx};
use serde_json::Value;

/// 计算资源用于 `HookScope::Resource` 匹配的稳定 slug（与默认路由 `routes::slug(&R::plural_label())` 一致）。
pub(crate) fn resource_slug<R: ResourceContract>() -> String {
    super::routes::slug(&R::plural_label())
}

/// 关联子表区域的 4 个槽位渲染结果（仅在存在内嵌子表时求值）。
#[derive(Default)]
pub(crate) struct RelationsHooks {
    pub(crate) before: Vec<Html>,
    pub(crate) tabs_start: Vec<Html>,
    pub(crate) tabs_end: Vec<Html>,
    pub(crate) after: Vec<Html>,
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
) -> Vec<Html> {
    let payload = HookPayload::Resource { record };
    let ambient = ctx
        .hook_runtime()
        .map(|rt| rt.ambient())
        .unwrap_or_else(HookAmbient::new);
    let hook_ctx = RenderHookCtx::new(ctx, ambient, payload);
    let contract_html = resource.render_hook(hook, &hook_ctx);
    let Some(runtime) = ctx.hook_runtime() else {
        return contract_html.into_iter().collect();
    };
    let slot: RenderHookSlot = hook.into();
    match contract_html {
        None => runtime.render_slot(ctx, slot, payload),
        Some(html) => {
            let mut pre = runtime.pre_rendered().to_vec();
            pre.push(PreRenderedHook::new(slot.clone(), 0, u64::MAX, html));
            runtime.registry().render_slot(&slot, &hook_ctx, &pre)
        }
    }
}

/// 列表页错误态正文：跳过全部 `ResourceHook`，仅触发 `PageHook::ErrorPageBefore/After`。
pub(crate) fn wrap_error_body(ctx: &RenderCtx<'_>, body: Html) -> Html {
    let before = ctx.render_hook(PageHook::ErrorPageBefore, HookPayload::Page);
    let after = ctx.render_hook(PageHook::ErrorPageAfter, HookPayload::Page);
    combine_parts(before, body, after)
}

/// 列表页正常态正文：`ListBefore` -> `header_widgets` -> `ListHeaderWidgetsAfter` -> `body` -> `ListAfter`。
pub(crate) fn render_list_body<R: ResourceContract>(
    resource: &R,
    ctx: &RenderCtx<'_>,
    header_widgets: Option<Html>,
    body: Html,
) -> Html {
    let before = render_slot(resource, ctx, ResourceHook::ListBefore, None);
    let after_widgets = render_slot(resource, ctx, ResourceHook::ListHeaderWidgetsAfter, None);
    let after = render_slot(resource, ctx, ResourceHook::ListAfter, None);
    if before.is_empty() && header_widgets.is_none() && after_widgets.is_empty() && after.is_empty()
    {
        return body;
    }
    let mut parts = Vec::with_capacity(before.len() + after_widgets.len() + after.len() + 2);
    parts.extend(before);
    if let Some(widgets) = header_widgets {
        parts.push(widgets);
    }
    parts.extend(after_widgets);
    parts.push(body);
    parts.extend(after);
    Html::fragment(parts)
}

/// 新建页表单正文：`CreateFormBefore` -> `body` -> `CreateFormAfter`。
pub(crate) fn wrap_create_body<R: ResourceContract>(
    resource: &R,
    ctx: &RenderCtx<'_>,
    body: Html,
) -> Html {
    let before = render_slot(resource, ctx, ResourceHook::CreateFormBefore, None);
    let after = render_slot(resource, ctx, ResourceHook::CreateFormAfter, None);
    combine_parts(before, body, after)
}

/// 编辑页表单正文：`EditFormBefore` -> `body` -> `EditFormAfter`（载荷携带当前 `record`）。
pub(crate) fn wrap_edit_body<R: ResourceContract>(
    resource: &R,
    ctx: &RenderCtx<'_>,
    record: &Value,
    body: Html,
) -> Html {
    let before = render_slot(resource, ctx, ResourceHook::EditFormBefore, Some(record));
    let after = render_slot(resource, ctx, ResourceHook::EditFormAfter, Some(record));
    combine_parts(before, body, after)
}

/// 详情页正文：`ViewBefore` -> `detail` -> `ViewDetailAfter` -> `relations` -> `ViewAfter`（载荷携带当前 `record`）。
pub(crate) fn render_view_body<R: ResourceContract>(
    resource: &R,
    ctx: &RenderCtx<'_>,
    record: &Value,
    detail: Html,
    relations: Option<Html>,
) -> Html {
    let before = render_slot(resource, ctx, ResourceHook::ViewBefore, Some(record));
    let detail_after = render_slot(resource, ctx, ResourceHook::ViewDetailAfter, Some(record));
    let after = render_slot(resource, ctx, ResourceHook::ViewAfter, Some(record));
    if before.is_empty() && detail_after.is_empty() && relations.is_none() && after.is_empty() {
        return detail;
    }
    let mut parts = Vec::with_capacity(before.len() + detail_after.len() + after.len() + 2);
    parts.extend(before);
    parts.push(detail);
    parts.extend(detail_after);
    if let Some(rel) = relations {
        parts.push(rel);
    }
    parts.extend(after);
    Html::fragment(parts)
}

/// 收集详情页内嵌关联子表区域的 4 个槽位（载荷携带父记录 `record`）。
pub(crate) fn collect_relations_hooks<R: ResourceContract>(
    resource: &R,
    ctx: &RenderCtx<'_>,
    record: &Value,
) -> RelationsHooks {
    RelationsHooks {
        before: render_slot(resource, ctx, ResourceHook::RelationsBefore, Some(record)),
        tabs_start: render_slot(
            resource,
            ctx,
            ResourceHook::RelationsTabsStart,
            Some(record),
        ),
        tabs_end: render_slot(resource, ctx, ResourceHook::RelationsTabsEnd, Some(record)),
        after: render_slot(resource, ctx, ResourceHook::RelationsAfter, Some(record)),
    }
}

/// 拼接关联子表容器、panel 与前后的 `RelationsBefore` / `RelationsAfter`。
pub(crate) fn wrap_relations_shell(
    list: crate::elements::HtmlDiv,
    active_slug: String,
    panel_body: Html,
    before: Vec<Html>,
    after: Vec<Html>,
) -> Html {
    use crate::elements::{HtmlDiv, ToHtml};
    let panel = HtmlDiv::new()
        .class("kxed-tab-panel")
        .role("tabpanel")
        .data("kxed-relation-panel", active_slug)
        .child(panel_body);
    let container = HtmlDiv::new()
        .class("kxed-tabs kxed-embedded-relations")
        .data("kxed-embedded-relations", "true")
        .child(list)
        .child(panel)
        .to_html()
        .style(crate::sdui::style!(file: "assets/tabs.css"));
    combine_parts(before, container, after)
}

/// 资源页错误结论统一渲染：派生带 `status_code` 的 `RenderCtx` 并调用 `ResourcePage::render_outcome`。
pub(crate) fn render_failure_outcome<R: ResourceContract>(
    page: &crate::sdui::ResourcePage,
    ctx: RenderCtx<'_>,
    kind: HookResourcePageKind,
    error: &super::ResourceError,
    list_url: String,
    location: String,
) -> Html {
    use crate::sdui::SchemaRender;
    let slug = resource_slug::<R>();
    let ctx = error_ctx(ctx, &slug, kind, error.page_status());
    let back = super::feedback::back_link(R::localized_plural_label(&ctx), list_url);
    let body = ctx.render(super::feedback::failure_view(error, Some(back), location));
    page.render_outcome(&ctx, body)
}

fn combine_parts(before: Vec<Html>, center: Html, after: Vec<Html>) -> Html {
    if before.is_empty() && after.is_empty() {
        return center;
    }
    let mut parts = Vec::with_capacity(before.len() + 1 + after.len());
    parts.extend(before);
    parts.push(center);
    parts.extend(after);
    Html::fragment(parts)
}
