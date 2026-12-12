use super::filters::{self, DashboardFilters};
use crate::hooks::{DashboardHook, HookPayload};
use crate::sdui::{Dashboard, Lazy, LiveComponent, RenderCtx, RenderSink, ResourcePage, Schema};
use kxed_view::{view, PreEscaped};

pub(super) fn render_dashboard_page(
    page: &ResourcePage,
    dashboard: &Dashboard,
    filters_schema: Option<&Schema>,
    current_filters: &DashboardFilters,
    ctx: RenderCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let payload = HookPayload::Dashboard {
        id: (!ctx.component_id().is_empty()).then_some(ctx.component_id()),
    };
    let (filters_before, before_assets) =
        ctx.render_hook_string(DashboardHook::FiltersBefore, payload);
    let (filters_after, after_assets) =
        ctx.render_hook_string(DashboardHook::FiltersAfter, payload);

    if let Some(schema) = filters_schema {
        let empty = serde_json::Value::Null;
        let closure = filters::closure_ctx(&ctx, ctx.schema_state().unwrap_or(&empty));
        let closure = &closure;
        let filters_before = filters_before.as_str();
        let filters_after = filters_after.as_str();
        let before_assets = before_assets.as_slice();
        let after_assets = after_assets.as_slice();
        page.render(
            &ctx,
            Lazy(|sink: &mut crate::RenderSink<'_>| {
                for asset in before_assets {
                    sink.push_asset(asset.clone());
                }
                for asset in after_assets {
                    sink.push_asset(asset.clone());
                }
                sink.render(view! {
                    <div class="kxed-dashboard-with-filters">
                        @if !filters_before.is_empty() {
                            {PreEscaped(filters_before)}
                        }
                        {kxed_view::Lazy::new(|s: &mut RenderSink<'_>| {
                            filters::render_bar(schema, current_filters, &ctx, s);
                        })}
                        @if !filters_after.is_empty() {
                            {PreEscaped(filters_after)}
                        }
                        {kxed_view::Lazy::new(|s: &mut RenderSink<'_>| {
                            dashboard.render_widgets(closure, s);
                        })}
                    </div>
                });
            }),
            sink,
        );
        return;
    }

    if !filters_before.is_empty()
        || !filters_after.is_empty()
        || !before_assets.is_empty()
        || !after_assets.is_empty()
    {
        let empty = serde_json::Value::Null;
        let closure = filters::closure_ctx(&ctx, ctx.schema_state().unwrap_or(&empty));
        page.render(
            &ctx,
            Lazy(|sink: &mut crate::RenderSink<'_>| {
                if !filters_before.is_empty() {
                    sink.buf.push_raw(&filters_before);
                }
                for asset in before_assets.as_slice() {
                    sink.push_asset(asset.clone());
                }
                if !filters_after.is_empty() {
                    sink.buf.push_raw(&filters_after);
                }
                for asset in after_assets.as_slice() {
                    sink.push_asset(asset.clone());
                }
                dashboard.render_widgets(&closure, sink);
            }),
            sink,
        );
        return;
    }

    LiveComponent::render(dashboard, ctx, sink);
}
