use super::support::{rows, users, Render};
use crate::table::query::{TableCapabilities, TableQuery};
use crate::table::records::{
    MemoryRecords, Record, RecordError, RecordFuture, RecordPage, RecordSource,
};
use crate::table::state::TableState;
use crate::table::{Table, TextColumn};
use crate::{Button, ClosureCtx, SchemaComponent, TextInput};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// 只成功一次的数据源，用来证明临时失败时上一页记录仍在。
struct FlakySource {
    served: AtomicBool,
}

impl RecordSource for FlakySource {
    fn load<'a>(&'a self, _query: &'a TableQuery) -> RecordFuture<'a> {
        let served = self.served.swap(true, Ordering::SeqCst);
        Box::pin(async move {
            if served {
                return Err(RecordError::new("upstream unavailable"));
            }
            Ok(RecordPage::new(vec![Record::new("1", json!({"name": "Ada"}))]).with_total(1))
        })
    }
}

async fn located(query: Option<&str>) -> TableState {
    let mut state = TableState::new("users", Arc::new(MemoryRecords::new(rows())))
        .with_defaults(TableQuery::new().with_per_page(2))
        .declare(TableCapabilities::new().sortable(["name"]));
    state.from_location("/users", query);
    state.load().await;
    state
}

#[tokio::test]
async fn sortable_headers_link_through_the_three_state_cycle_and_report_aria_sort() {
    let context = Render::empty();
    let table = |state: &TableState| {
        Table::make(state)
            .column(TextColumn::make("name").sortable())
            .column(TextColumn::make("team").sortable_by("team.name"))
            .render_schema(&context.ctx())
            .into_string()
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
    let html = Table::make(&state)
        .caption("Users")
        .column(TextColumn::make("name"))
        .column(TextColumn::make("team.name").label("Team"))
        .render_schema(&context.ctx())
        .into_string();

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
async fn empty_and_retryable_failed_states_span_the_whole_row_and_keep_the_last_page() {
    let context = Render::empty();
    let mut empty = TableState::new("users", Arc::new(MemoryRecords::new(Vec::new())));
    empty.load().await;
    let html = Table::make(&empty)
        .column(TextColumn::make("name"))
        .empty_message("Nothing here")
        .render_schema(&context.ctx())
        .into_string();
    assert!(html.contains("<td class=\"kxed-table-empty\" colspan=\"1\">Nothing here</td>"));

    let mut flaky = TableState::new(
        "users",
        Arc::new(FlakySource {
            served: AtomicBool::new(false),
        }),
    );
    flaky.load().await;
    flaky.load().await;
    let html = Table::make(&flaky)
        .column(TextColumn::make("name"))
        .render_schema(&context.ctx())
        .into_string();
    assert!(html.contains(
        "<td class=\"kxed-table-error\" colspan=\"1\"><div role=\"alert\">upstream unavailable</div></td>"
    ));
    assert!(html.contains(">Ada</td>"));
}

#[tokio::test]
async fn pagination_marks_the_current_page_and_disables_the_unreachable_edges() {
    let context = Render::empty();
    let first = Table::make(&located(None).await)
        .column(TextColumn::make("name"))
        .render_schema(&context.ctx())
        .into_string();
    assert!(first.contains(
        "<button class=\"kxed-table-page-link\" disabled type=\"button\">Previous</button>"
    ));
    assert!(
        first.contains("aria-current=\"page\" data-livecell-navigate=\"\" href=\"/users\">1</a>")
    );
    assert!(first.contains("href=\"/users?users_page=2\">2</a>"));
    assert!(
        first.contains("href=\"/users?users_page=3\">3</a>"),
        "an ellipsis never hides a single page"
    );
    assert!(!first.contains("kxed-table-page-gap"), "{first}");
    assert!(first.contains("href=\"/users?users_page=4\">4</a>"));

    let last = Table::make(&located(Some("users_page=4")).await)
        .column(TextColumn::make("name"))
        .render_schema(&context.ctx())
        .into_string();
    assert!(last
        .contains("<button class=\"kxed-table-page-link\" disabled type=\"button\">Next</button>"));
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
            state.from_location("/users", query);
            state.load().await;
            state
        }
    };
    let pages = |html: &str| -> Vec<String> {
        html.split("kxed-table-page")
            .skip(1)
            .filter_map(|chunk| {
                if chunk.starts_with("-gap") {
                    return Some("...".to_string());
                }
                let text = chunk.split('>').nth(1)?.split('<').next()?;
                text.parse::<u32>().ok().map(|page| page.to_string())
            })
            .collect()
    };
    let gap = "<span class=\"kxed-table-page-gap\" aria-hidden=\"true\">...</span>";

    let first = Table::make(&render(None).await)
        .column(TextColumn::make("name"))
        .render_schema(&context.ctx())
        .into_string();
    assert_eq!(
        pages(&first),
        ["1", "2", "3", "4", "5", "...", "10"],
        "{first}"
    );
    assert!(first.contains(gap), "{first}");

    let middle = Table::make(&render(Some("users_page=5")).await)
        .column(TextColumn::make("name"))
        .render_schema(&context.ctx())
        .into_string();
    assert_eq!(
        pages(&middle),
        ["1", "...", "4", "5", "6", "...", "10"],
        "{middle}"
    );
    assert!(
        middle.contains(
            "aria-current=\"page\" data-livecell-navigate=\"\" href=\"/users?users_page=5\">5</a>"
        ),
        "{middle}"
    );

    let last = Table::make(&render(Some("users_page=10")).await)
        .column(TextColumn::make("name"))
        .render_schema(&context.ctx())
        .into_string();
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
            .bulk_actions([Button::make("Archive").action("archive").arguments_with(
                |ctx: &ClosureCtx| vec![ctx.get("selected").cloned().unwrap_or(Value::Null)],
            )])
            .row_actions([Button::make("Edit").action("edit").arguments_with(
                |ctx: &ClosureCtx| vec![ctx.get("id").cloned().unwrap_or(Value::Null)],
            )])
            .row_action(Button::make("Delete").action("delete"))
            .bulk_action(Button::make("Publish selected").action("publish"))
            .render_schema(&context.ctx())
            .into_string();

    assert!(html.contains("data-livecell-field=\"$table.users.selected\""));
    assert!(html.contains("data-livecell-model=\"field:$table.users.search\""));
    assert!(html.contains("data-livecell-model=\"field:$table.users.f_status\""));
    assert!(html.contains(
        "aria-label=\"Select row\" checked data-livecell-events=\"change\" data-livecell-model=\"field:$table.users.selected\" data-livecell-value=\"array\" type=\"checkbox\" value=\"1\""
    ));
    assert!(html.contains(
        "x-on:click=\"window.$kxed.request.update(...[&quot;field:$table.users.selected&quot;,{&quot;$page&quot;:true}])\""
    ));
    assert!(html.contains("data-livecell-params=\"[[&quot;1&quot;]]\""));
    assert!(html.contains("data-livecell-click=\"edit\""));
    assert!(html.contains("data-livecell-click=\"delete\""));
    assert!(html.contains("data-livecell-click=\"archive\""));
    assert!(html.contains("data-livecell-click=\"publish\""));
    assert!(html.contains("data-livecell-params=\"[1]\""));
    assert!(html.contains("data-livecell-params=\"[2]\""));
}

#[tokio::test]
async fn a_sorted_query_reaches_the_records_it_renders() {
    let mut state = TableState::new("users", Arc::new(MemoryRecords::new(rows())))
        .with_defaults(TableQuery::new().with_per_page(3))
        .declare(TableCapabilities::new().sortable(["id"]));
    state.from_location("/users", Some("users_sort=id&users_dir=desc"));
    state.load().await;
    let context = Render::empty();
    let html = Table::make(&state)
        .column(TextColumn::make("name"))
        .render_schema(&context.ctx())
        .into_string();
    assert!(html.contains(">row 7</td>") && html.contains(">row 5</td>"));
    assert!(!html.contains(">row 1</td>"));
}
