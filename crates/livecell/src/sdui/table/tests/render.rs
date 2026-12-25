use super::support::{Render, rows, users};
use crate::sdui::table::query::{TableCapabilities, TableQuery};
use crate::sdui::table::records::{MemoryRecords, Record, RecordError, RecordPage, RecordSource};
use crate::sdui::table::state::TableState;
use crate::sdui::table::{Table, TextColumn, ToggleColumn};
use crate::sdui::{Button, ClosureCtx, SchemaComponentExt, TextInput};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// 只成功一次的数据源，用来证明临时失败时上一页记录仍在。
struct FlakySource {
    served: AtomicBool,
}

impl RecordSource for FlakySource {
    async fn load(&self, _query: &TableQuery) -> Result<RecordPage, RecordError> {
        if self.served.swap(true, Ordering::SeqCst) {
            return Err(RecordError::new("upstream unavailable"));
        }
        Ok(RecordPage::new(vec![Record::new("1", json!({"name": "Ada"}))]).with_total(1))
    }
}

async fn located(query: Option<&str>) -> TableState {
    let mut state = TableState::new("users", Arc::new(MemoryRecords::new(rows())))
        .with_defaults(TableQuery::new().with_per_page(2))
        .declare(TableCapabilities::new().sortable(["name"]));
    state.read_location("/users", query);
    state.load().await;
    state
}

#[tokio::test]
async fn sortable_headers_link_through_the_three_state_cycle_and_report_aria_sort() {
    let context = Render::empty();
    let table = |state: &TableState| {
        super::support::strip_kx_anchors(
            &Table::make(state)
                .column(TextColumn::make("name").sortable())
                .column(TextColumn::make("team").sortable_by("team.name"))
                .render_schema_to_string(&context.ctx()),
        )
    };

    let unsorted = table(&located(None).await);
    assert!(unsorted.contains("aria-sort=\"none\""));
    assert!(unsorted.contains("href=\"/users?users_sort=name&amp;users_dir=asc\">Name</a>"));
    assert!(unsorted.contains("href=\"/users?users_sort=team.name&amp;users_dir=asc\">Team</a>"));

    let ascending = table(&located(Some("users_sort=name&users_dir=asc")).await);
    assert!(ascending.contains("aria-sort=\"ascending\""));
    assert!(ascending.contains("href=\"/users?users_sort=name&amp;users_dir=desc\">Name</a>"));

    let descending = table(&located(Some("users_sort=name&users_dir=desc")).await);
    assert!(descending.contains("aria-sort=\"descending\""));
    assert!(descending.contains("href=\"/users\">Name</a>"));
}

#[tokio::test]
async fn rows_carry_a_stable_key_and_cells_follow_the_declared_order() {
    let state = located(Some("users_page=2")).await;
    let context = Render::empty();
    let html = super::support::strip_kx_anchors(
        &Table::make(&state)
            .caption("Users")
            .column(TextColumn::make("name"))
            .column(TextColumn::make("team.name").label("Team"))
            .render_schema_to_string(&context.ctx()),
    );

    assert!(html.contains("<caption>Users</caption>"));
    assert!(html.contains("data-livecell-key=\"row:3\""));
    assert!(html.contains("data-livecell-key=\"row:4\""));
    assert!(!html.contains("data-livecell-key=\"row:1\""));
    let row = html
        .split("data-livecell-key=\"row:3\"")
        .nth(1)
        .expect("third row is rendered");
    assert!(row.starts_with(
        "><td class=\"kxed-table-cell\">row 3</td><td class=\"kxed-table-cell\">team 3</td>"
    ));
}

#[tokio::test]
async fn only_record_contents_omit_nested_anchors() {
    let state = located(None).await;
    let context = Render::empty();
    let html = Table::make(&state)
        .column(TextColumn::make("name").sortable())
        .column(TextColumn::make("team.name").badge())
        .stacked_on_narrow()
        .render_schema_to_string(&context.ctx());
    let (header, body) = html.split_once("<tbody").unwrap();
    let (body, _) = body.split_once("</tbody>").unwrap();
    let first = body.find("<tr").unwrap();
    let last = body.rfind("</tr>").unwrap();
    assert!(header.contains("<!--kx:"));
    assert!(body[..first].contains("<!--kx:"));
    assert!(body[last..].contains("<!--/kx:"));
    assert!(!body[first..last].contains("<!--kx:"));
    assert!(!body[first..last].contains("data-kx-s="));
    assert!(body.contains("team 1"));
    assert!(body.contains(r#"data-livecell-key="row:1""#));
}

#[tokio::test]
async fn a_toggle_cell_writes_its_state_next_to_the_switch() {
    let state = located(None).await;
    let context = Render::empty();
    let html = super::support::strip_kx_anchors(
        &Table::make(&state)
            .column(ToggleColumn::make("active"))
            .render_schema_to_string(&context.ctx()),
    );

    assert!(html.contains("role=\"switch\""), "{html}");
    assert!(html.contains("kxed-toggle-on\">On</span>"), "{html}");
    assert!(html.contains("kxed-toggle-off\">Off</span>"), "{html}");
}

#[tokio::test]
async fn empty_and_retryable_failed_states_span_the_whole_row_and_keep_the_last_page() {
    let context = Render::empty();
    let mut empty = TableState::new("users", Arc::new(MemoryRecords::new(Vec::new())));
    empty.load().await;
    let html = super::support::strip_kx_anchors(
        &Table::make(&empty)
            .column(TextColumn::make("name"))
            .empty_message("Nothing here")
            .render_schema_to_string(&context.ctx()),
    );
    assert!(html.contains("<td class=\"kxed-table-empty\" colspan=\"1\">"));
    assert!(html.contains("kxed-empty-icon"));
    assert!(html.contains("<p class=\"kxed-label\">Nothing here</p>"));

    let mut flaky = TableState::new(
        "users",
        Arc::new(FlakySource {
            served: AtomicBool::new(false),
        }),
    );
    flaky.load().await;
    flaky.load().await;
    let html = super::support::strip_kx_anchors(
        &Table::make(&flaky)
            .column(TextColumn::make("name"))
            .render_schema_to_string(&context.ctx()),
    );
    assert!(html.contains(
        "<td class=\"kxed-table-error\" colspan=\"1\"><div role=\"alert\">upstream unavailable</div><div class=\"kxed-table-state-actions\">"
    ));
    assert!(html.contains(&format!(
        "data-livecell-click=\"{}\"",
        flaky.reload_action()
    )));
    assert!(html.contains(">Ada</td>"));
}

#[tokio::test]
async fn pagination_marks_the_current_page_and_disables_the_unreachable_edges() {
    let context = Render::empty();
    let first = super::support::strip_kx_anchors(
        &Table::make(&located(None).await)
            .column(TextColumn::make("name"))
            .render_schema_to_string(&context.ctx()),
    );
    assert!(first.contains("<nav class=\"kxed-pagination kxed-table-pagination\" aria-label=\"Pagination\" data-kxed-size=\"xs\"><span class=\"kxed-pagination-total\">1-2 of 7</span><ul class=\"kxed-pagination-list\"><li><button class=\"kxed-pagination-item\" aria-label=\"Previous\" disabled type=\"button\"><span class=\"kxed-pagination-icon\" aria-hidden=\"true\" data-icon=\"prev\"></span></button></li>"), "{first}");
    assert!(first.contains("<a class=\"kxed-pagination-item\" aria-current=\"page\" aria-label=\"Page 1\" data-livecell-navigate=\"\" href=\"/users\">1</a>"), "{first}");
    assert!(first.contains("href=\"/users?users_page=2\""));
    assert!(
        first.contains("href=\"/users?users_page=3\""),
        "an ellipsis never hides a single page"
    );
    assert!(!first.contains("kxed-pagination-ellipsis"), "{first}");
    assert!(first.contains("href=\"/users?users_page=4\""));
    assert!(!first.contains("kxed-table-page-link"));
    let located_first = located(None).await;
    let (_, pagination_assets) =
        crate::RenderSsrExt::render_with_assets(&Table::make(&located_first));
    assert!(format!("{:?}", pagination_assets.items()).contains("pagination"));

    let last = super::support::strip_kx_anchors(
        &Table::make(&located(Some("users_page=4")).await)
            .column(TextColumn::make("name"))
            .render_schema_to_string(&context.ctx()),
    );
    assert!(last.contains("<button class=\"kxed-pagination-item\" aria-label=\"Next\" disabled type=\"button\"><span class=\"kxed-pagination-icon\" aria-hidden=\"true\" data-icon=\"next\"></span></button>"), "{last}");
    assert!(last.contains("rel=\"prev\""));
}

#[tokio::test]
async fn many_pages_collapse_into_ellipses_around_the_current_page() {
    let context = Render::empty();
    let rows = (1..=20).map(|id| json!({"id": id, "name": format!("row {id}")}));
    let render = |query: Option<&'static str>| {
        let rows: Vec<Value> = rows.clone().collect();
        async move {
            let mut state = TableState::new("users", Arc::new(MemoryRecords::new(rows)))
                .with_defaults(TableQuery::new().with_per_page(2));
            state.read_location("/users", query);
            state.load().await;
            state
        }
    };
    let pages = |html: &str| -> Vec<String> {
        html.split("kxed-pagination-")
            .skip(1)
            .filter_map(|chunk| {
                if chunk.starts_with("ellipsis") {
                    return Some("...".to_string());
                }
                let after = chunk.split_once('>')?.1;
                let text = after
                    .strip_prefix("<!--kx:t-->")
                    .unwrap_or(after)
                    .split('<')
                    .next()?;
                text.parse::<u32>().ok().map(|page| page.to_string())
            })
            .collect()
    };
    let gap = "<li><span class=\"kxed-pagination-ellipsis\" aria-hidden=\"true\">...</span></li>";

    let first = Table::make(&render(None).await)
        .column(TextColumn::make("name"))
        .render_schema_to_string(&context.ctx());
    assert_eq!(
        pages(&first),
        ["1", "2", "3", "4", "5", "...", "10"],
        "{first}"
    );
    assert!(first.contains(gap), "{first}");

    let middle = Table::make(&render(Some("users_page=5")).await)
        .column(TextColumn::make("name"))
        .render_schema_to_string(&context.ctx());
    assert_eq!(
        pages(&middle),
        ["1", "...", "4", "5", "6", "...", "10"],
        "{middle}"
    );
    assert!(
        super::support::strip_kx_anchors(&middle).contains(
            "aria-current=\"page\" aria-label=\"Page 5\" data-livecell-navigate=\"\" href=\"/users?users_page=5\">5</a>"
        ),
        "{middle}"
    );

    let last = Table::make(&render(Some("users_page=10")).await)
        .column(TextColumn::make("name"))
        .render_schema_to_string(&context.ctx());
    assert_eq!(
        pages(&last),
        ["1", "...", "6", "7", "8", "9", "10"],
        "{last}"
    );
}

#[tokio::test]
async fn selection_is_a_current_page_array_that_bulk_actions_read_back() {
    let state = users(2).await;
    let context = Render::new(json!({"$table": {"users": {"selected": ["1"]}}}));
    let html =
        Table::make(&state)
            .column(TextColumn::make("name"))
            .selectable()
            .searchable()
            .toolbar([TextInput::make(state.filter_path("status")).live()])
            .bulk_actions([Button::make("Archive").action("archive").arguments(
                |ctx: &ClosureCtx| vec![ctx.get("selected").cloned().unwrap_or(Value::Null)],
            )])
            .row_actions([Button::make("Edit")
                .action("edit")
                .arguments(|ctx: &ClosureCtx| vec![ctx.get("id").cloned().unwrap_or(Value::Null)])])
            .row_action(Button::make("Delete").action("delete"))
            .bulk_action(Button::make("Publish selected").action("publish"))
            .render_schema_to_string(&context.ctx());

    assert!(html.contains("data-livecell-field=\"$table.users.selected\""));
    assert!(html.contains("data-livecell-model=\"field:$table.users.search\""));
    assert!(html.contains("data-livecell-model=\"field:$table.users.f_status\""));
    assert!(html.contains(
        "aria-label=\"Select row\" checked data-livecell-events=\"change\" data-livecell-model=\"field:$table.users.selected\" data-livecell-value=\"array\" type=\"checkbox\" value=\"1\""
    ));
    assert!(html.contains(
        "data-livecell-update=\"field:$table.users.selected\" data-livecell-update-value=\"{&quot;$page&quot;:true}\""
    ));
    assert!(html.contains("data-livecell-params=\"[[&quot;1&quot;]]\""));
    let select_all = html
        .split("<button")
        .find(|tag| tag.contains("kxed-table-select-all"))
        .expect("select-all button");
    assert!(
        select_all.contains("data-kxed-tooltip-text=")
            && select_all.contains("data-kxed-tooltip-placement=\"end\""),
        "{select_all}"
    );
    crate::sdui::csp_subset::assert_csp_subset(&html);
    assert!(html.contains("data-livecell-click=\"edit\""));
    assert!(html.contains("data-livecell-click=\"delete\""));
    assert!(html.contains("data-livecell-click=\"archive\""));
    assert!(html.contains("data-livecell-click=\"publish\""));
    assert!(html.contains("data-livecell-params=\"[1]\""));
    assert!(html.contains("data-livecell-params=\"[2]\""));
}

#[tokio::test]
async fn selection_intents_stay_server_resolved_while_row_checkboxes_flip_natively() {
    let state = users(2).await;
    let context = Render::new(json!({}));
    let html = Table::make(&state)
        .column(TextColumn::make("name"))
        .selectable()
        .render_schema_to_string(&context.ctx());
    let select_all = html
        .split("<button")
        .find(|tag| tag.contains("kxed-table-select-all"))
        .expect("select-all button");
    assert!(
        select_all.contains("data-livecell-optimistic=\"false\""),
        "{select_all}"
    );
    let rows: Vec<&str> = html
        .split("<input")
        .filter(|tag| tag.contains("aria-label=\"Select row\""))
        .collect();
    assert_eq!(rows.len(), 2, "{html}");
    assert!(
        rows.iter().all(|tag| !tag.contains("data-livecell-update")),
        "{html}"
    );
}
