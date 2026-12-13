use super::filters::{self, DashboardFilters};
use crate::hooks::{DashboardHook, HookPayload};
use crate::sdui::{
    Dashboard, Lazy, RenderCtx, RenderSsr, ResourcePage, Schema, SchemaComponentExt, SchemaRender,
};
use kxed_view::{view, PreEscaped};

pub(super) fn render_dashboard_page<'a>(
    page: ResourcePage,
    dashboard: Dashboard,
    filters_schema: Option<&'a Schema>,
    current_filters: &'a DashboardFilters,
    ctx: RenderCtx<'a>,
) -> impl RenderSsr + 'a {
    let payload = HookPayload::Dashboard {
        id: (!ctx.component_id().is_empty()).then_some(ctx.component_id()),
    };
    let (filters_before, before_assets) =
        ctx.render_hook_string(DashboardHook::FiltersBefore, payload);
    let (filters_after, after_assets) =
        ctx.render_hook_string(DashboardHook::FiltersAfter, payload);

    let body = Lazy::new(move |sink| {
        if filters_schema.is_none()
            && filters_before.is_empty()
            && filters_after.is_empty()
            && before_assets.is_empty()
            && after_assets.is_empty()
        {
            sink.render(ctx.render_ref(&dashboard));
            return;
        }
        let empty = serde_json::Value::Null;
        let closure = filters::closure_ctx(&ctx, ctx.schema_state().unwrap_or(&empty));
        let filters_before = filters_before.as_str();
        let filters_after = filters_after.as_str();
        if let Some(schema) = filters_schema {
            sink.merge_assets(&before_assets);
            sink.merge_assets(&after_assets);
            let widgets = dashboard.view_in(&closure);
            sink.render(view! {
                <div class="kxed-dashboard-with-filters">
                    @if !filters_before.is_empty() {
                        {PreEscaped(filters_before)}
                    }
                    {filters::render_bar(schema, current_filters, &ctx)}
                    @if !filters_after.is_empty() {
                        {PreEscaped(filters_after)}
                    }
                    {&widgets}
                </div>
            });
        } else {
            sink.buf.push_raw(filters_before);
            sink.merge_assets(&before_assets);
            sink.buf.push_raw(filters_after);
            sink.merge_assets(&after_assets);
            sink.render(dashboard.view_in(&closure));
        }
    });
    page.render(ctx, body)
}
