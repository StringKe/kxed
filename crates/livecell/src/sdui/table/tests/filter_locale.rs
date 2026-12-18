use crate::sdui::i18n::Locale;
use crate::sdui::table::records::record_loader;
use crate::sdui::table::{
    AdvancedSearch, BatchKey, BatchTextFilter, FilterBar, RecordPage, Table, TableQuery,
    TableState, TextColumn,
};
use crate::sdui::{ClosureCtx, RenderCtx, SchemaComponentExt};
use serde_json::json;

#[tokio::test]
async fn one_filter_failure_uses_the_display_label_and_the_current_page_language() {
    for limit in [1, 3, 10] {
        let key = BatchKey::new("employee_nos", limit);
        let count = limit + 1;
        let ids = (0..count).map(|i| format!("E{i}")).collect::<Vec<_>>();
        for raw in [json!(ids), json!(format!(" E0，{}\n", ids.join(",")))] {
            let source = record_loader(move |q: TableQuery| async move {
                key.read(&q).map_err(crate::fly::ResourceError::from)?;
                Ok(RecordPage::new(Vec::new()))
            });
            let mut state = TableState::new("employees", source)
                .with_defaults(TableQuery::new().with_filter("employee_nos", raw));
            state.load().await;
            for label in ["工号", "Staff ID"] {
                let advanced = AdvancedSearch::new().section("Search", |s| {
                    s.full_width(BatchTextFilter::for_key(key).label(label))
                });
                let table = Table::make(&state)
                    .column(TextColumn::make("name"))
                    .filter_bar(FilterBar::new().advanced_search(advanced));
                for (locale, expected) in [
                    ("zh-CN", format!("{label}最多 {limit} 个，当前 {count} 个")),
                    (
                        "en",
                        format!("{label} allows at most {limit} items (got {count})"),
                    ),
                    (
                        "hi",
                        format!("{label} में अधिकतम {limit} आइटम हो सकते हैं (वर्तमान {count})"),
                    ),
                ] {
                    let locale = Locale::parse(locale).unwrap();
                    let page = RenderCtx::new("employees", 0).with_locale(&locale, None);
                    let ctx = ClosureCtx::empty().with_page_language(page);
                    let html = table.render_schema_to_string(&ctx);
                    assert!(html.contains(&expected), "missing {expected}");
                }
            }
        }
    }
}
