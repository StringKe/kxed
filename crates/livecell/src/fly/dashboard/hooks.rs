use super::filters::{self, DashboardFilters};
use crate::hooks::{DashboardHook, HookPayload};
use crate::sdui::elements::{HtmlDiv, ToHtml};
use crate::sdui::{Dashboard, Html, LiveComponent, RenderCtx, ResourcePage, Schema};

pub(super) fn render_dashboard_page(
    page: &ResourcePage,
    dashboard: &Dashboard,
    filters_schema: Option<&Schema>,
    current_filters: &DashboardFilters,
    ctx: RenderCtx<'_>,
) -> Html {
    let payload = HookPayload::Dashboard {
        id: (!ctx.component_id().is_empty()).then_some(ctx.component_id()),
    };
    let filters_before = ctx.render_hook_html(DashboardHook::FiltersBefore, payload);
    let filters_after = ctx.render_hook_html(DashboardHook::FiltersAfter, payload);

    if let Some(schema) = filters_schema {
        let filter_bar = filters::render_bar(schema, current_filters, &ctx);
        let empty = serde_json::Value::Null;
        let closure = filters::closure_ctx(&ctx, ctx.schema_state().unwrap_or(&empty));
        let mut container = HtmlDiv::new().class("kxed-dashboard-with-filters");
        if let Some(before) = filters_before {
            container = container.child(before);
        }
        container = container.child(filter_bar);
        if let Some(after) = filters_after {
            container = container.child(after);
        }
        container = container.child(dashboard.render_widgets(&closure));
        return page.render(&ctx, container.to_html());
    }

    if filters_before.is_some() || filters_after.is_some() {
        let empty = serde_json::Value::Null;
        let closure = filters::closure_ctx(&ctx, ctx.schema_state().unwrap_or(&empty));
        let mut parts = Vec::with_capacity(3);
        if let Some(before) = filters_before {
            parts.push(before);
        }
        if let Some(after) = filters_after {
            parts.push(after);
        }
        parts.push(dashboard.render_widgets(&closure));
        return page.render(&ctx, Html::fragment(parts));
    }

    LiveComponent::render(dashboard, ctx)
}
