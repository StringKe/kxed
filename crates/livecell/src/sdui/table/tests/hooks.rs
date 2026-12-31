use super::support::{Render, users};
use crate::hooks::{
    HookAmbient, HookPayload, HookResourcePageKind, HookScope, RenderHookRegistration,
    RenderHookRegistry, RenderHookRuntime, TableHook,
};
use crate::sdui::table::column::TextColumn;
use crate::sdui::table::filter::{FilterOption, SelectFilter};
use crate::sdui::table::query::TableQuery;
use crate::sdui::table::records::MemoryRecords;
use crate::sdui::table::state::TableState;
use crate::sdui::table::{Table, TableTab};
use crate::sdui::{Button, RenderCtx, RenderSink, SchemaComponentExt};
use serde_json::json;
use std::sync::Arc;

fn write_marker(sink: &mut RenderSink<'_>, tag: &'static str) {
    sink.render(crate::view! {
        <span data-hook={tag}></span>
    });
}

fn register_marker(registry: &mut RenderHookRegistry, slot: TableHook, tag: &'static str) {
    registry.add(RenderHookRegistration::new(slot, move |_, sink| {
        write_marker(sink, tag);
    }));
}

#[tokio::test]
async fn all_non_empty_table_hooks_render_in_exact_order_with_payload() {
    let build_table = |state: &TableState| {
        Table::make(state)
            .tab(TableTab::make("all", "All"))
            .tab(TableTab::make("open", "Open"))
            .searchable()
            .filter(SelectFilter::make("status").options([
                FilterOption::new("open", "Open"),
                FilterOption::new("closed", "Closed"),
            ]))
            .selectable()
            .bulk_actions((Button::make("Archive"),))
            .column(TextColumn::make("name"))
    };
    let state = TableState::new(
        "users",
        Arc::new(MemoryRecords::new(super::support::rows())),
    )
    .with_defaults(TableQuery::new().with_per_page(2));
    let capabilities = build_table(&state).capabilities();
    let mut state = state.declare(capabilities);
    state.read_location("/users", Some("users_f_status=open"));
    state.load().await;

    let mut registry = RenderHookRegistry::new();
    let slots = [
        (TableHook::WrapBefore, "wrap-before"),
        (TableHook::WrapAfter, "wrap-after"),
        (TableHook::TabsBefore, "tabs-before"),
        (TableHook::TabsAfter, "tabs-after"),
        (TableHook::ToolbarStart, "toolbar-start"),
        (TableHook::ToolbarSearchBefore, "search-before"),
        (TableHook::ToolbarSearchAfter, "search-after"),
        (TableHook::ToolbarEnd, "toolbar-end"),
        (TableHook::FilterIndicatorsBefore, "indicators-before"),
        (TableHook::FilterIndicatorsAfter, "indicators-after"),
        (TableHook::SelectionBarActionsBefore, "sel-actions-before"),
        (TableHook::SelectionBarActionsAfter, "sel-actions-after"),
        (TableHook::ContentBefore, "content-before"),
        (TableHook::ContentAfter, "content-after"),
        (TableHook::PaginationBefore, "pagination-before"),
    ];
    for (slot, tag) in slots {
        register_marker(&mut registry, slot, tag);
    }
    registry.add(RenderHookRegistration::new(
        TableHook::WrapBefore,
        |ctx, sink| {
            let HookPayload::Table {
                table_id,
                total_rows,
                selected_count,
                has_active_filters,
            } = ctx.payload
            else {
                panic!("expected Table payload");
            };
            assert_eq!(table_id, Some("users"));
            assert_eq!(total_rows, Some(4));
            assert_eq!(selected_count, 1);
            assert!(has_active_filters);
            write_marker(sink, "payload-ok");
        },
    ));

    let ambient = HookAmbient::new().with_resource("users", HookResourcePageKind::List, None);
    let runtime = RenderHookRuntime::new(&registry, ambient);
    let render_ctx = RenderCtx::new("table-hooks", 0).with_hook_runtime(runtime);
    let render = Render::new(json!({"$table": {"users": {"selected": ["1"]}}}));
    let ctx = render.ctx().with_render_ctx(&render_ctx);

    let html = build_table(&state).render_schema_to_string(&ctx);

    let ordered_markers = [
        "data-hook=\"wrap-before\"",
        "data-hook=\"payload-ok\"",
        "class=\"kxed-table-wrap\"",
        "class=\"kxed-table-block\"",
        "class=\"kxed-table-toolbar\"",
        "data-hook=\"toolbar-start\"",
        "data-hook=\"search-before\"",
        "class=\"kxed-table-search\"",
        "data-hook=\"search-after\"",
        "class=\"kxed-table-toolbar-options\"",
        "data-hook=\"toolbar-end\"",
        "data-hook=\"indicators-before\"",
        "class=\"kxed-filter-chips\"",
        "data-hook=\"indicators-after\"",
        "data-hook=\"content-before\"",
        "class=\"kxed-table-panel\"",
        "data-hook=\"tabs-before\"",
        "class=\"kxed-table-tabs\"",
        "data-hook=\"tabs-after\"",
        "class=\"kxed-table-scroll\"",
        "data-hook=\"content-after\"",
        "class=\"kxed-action-bar",
        "class=\"kxed-action-bar-actions\"",
        "data-hook=\"sel-actions-before\"",
        "data-hook=\"sel-actions-after\"",
        "kxed-action-bar-close",
        "data-hook=\"pagination-before\"",
        "kxed-table-pagination",
        "data-hook=\"wrap-after\"",
    ];
    let mut last = 0usize;
    for needle in ordered_markers {
        let pos = html
            .find(needle)
            .unwrap_or_else(|| panic!("missing `{needle}` in rendered table:\n{html}"));
        assert!(
            pos >= last,
            "expected `{needle}` (at {pos}) after previous marker (at {last})"
        );
        last = pos;
    }
}

#[tokio::test]
async fn empty_state_actions_before_hook_covers_normal_and_filtered_empty() {
    let mut registry = RenderHookRegistry::new();
    register_marker(
        &mut registry,
        TableHook::EmptyStateActionsBefore,
        "empty-actions-before",
    );
    let runtime = RenderHookRuntime::new(&registry, HookAmbient::new());
    let render_ctx = RenderCtx::new("table-empty-hooks", 0).with_hook_runtime(runtime);
    let render = Render::empty();
    let ctx = render.ctx().with_render_ctx(&render_ctx);

    let mut empty_state = TableState::new("empty", Arc::new(MemoryRecords::new(Vec::new())));
    empty_state.read_location("/empty", None);
    empty_state.load().await;
    let html = Table::make(&empty_state)
        .column(TextColumn::make("name"))
        .empty_actions((Button::make("Create"),))
        .render_schema_to_string(&ctx);
    let hook_pos = html
        .find("data-hook=\"empty-actions-before\"")
        .expect("normal empty hook");
    let actions_pos = html
        .find("class=\"kxed-table-state-actions\"")
        .expect("normal empty actions");
    assert!(hook_pos < actions_pos);

    let build_filtered = |state: &TableState| {
        Table::make(state)
            .searchable()
            .column(TextColumn::make("name"))
    };
    let filtered_state = TableState::new("filtered", Arc::new(MemoryRecords::new(Vec::new())));
    let caps = build_filtered(&filtered_state).capabilities();
    let mut filtered_state = filtered_state.declare(caps);
    filtered_state.read_location("/filtered", Some("filtered_search=missing"));
    filtered_state.load().await;
    let filtered_html = build_filtered(&filtered_state).render_schema_to_string(&ctx);
    let filtered_hook_pos = filtered_html
        .find("data-hook=\"empty-actions-before\"")
        .expect("filtered empty hook");
    let filtered_actions_pos = filtered_html
        .find("class=\"kxed-table-state-actions\"")
        .expect("filtered empty actions");
    assert!(filtered_hook_pos < filtered_actions_pos);
}

#[tokio::test]
async fn table_hooks_respect_scope_and_keep_dom_identical_when_unused() {
    let state = users(2).await;
    let render = Render::empty();
    let baseline = Table::make(&state)
        .searchable()
        .column(TextColumn::make("name"))
        .render_schema_to_string(&render.ctx());

    let empty_registry = RenderHookRegistry::new();
    let empty_rt = RenderHookRuntime::new(&empty_registry, HookAmbient::new());
    let empty_rctx = RenderCtx::new("table-zero", 0).with_hook_runtime(empty_rt);
    let with_empty_registry = Table::make(&state)
        .searchable()
        .column(TextColumn::make("name"))
        .render_schema_to_string(&render.ctx().with_render_ctx(&empty_rctx));
    assert_eq!(baseline, with_empty_registry);

    let mut scoped_registry = RenderHookRegistry::new();
    scoped_registry
        .add(
            RenderHookRegistration::new(TableHook::ContentBefore, |_, sink| {
                write_marker(sink, "users-only");
            })
            .scope(HookScope::all([
                HookScope::resource("users"),
                HookScope::ResourcePage(HookResourcePageKind::List),
            ])),
        )
        .add(
            RenderHookRegistration::new(TableHook::ContentBefore, |_, sink| {
                write_marker(sink, "orders-only");
            })
            .scope(HookScope::resource("orders")),
        );
    let ambient = HookAmbient::new().with_resource("users", HookResourcePageKind::List, None);
    let scoped_rt = RenderHookRuntime::new(&scoped_registry, ambient);
    let scoped_rctx = RenderCtx::new("table-scope", 0).with_hook_runtime(scoped_rt);
    let scoped_html = Table::make(&state)
        .searchable()
        .column(TextColumn::make("name"))
        .render_schema_to_string(&render.ctx().with_render_ctx(&scoped_rctx));
    assert!(scoped_html.contains("data-hook=\"users-only\""));
    assert!(!scoped_html.contains("data-hook=\"orders-only\""));
}
