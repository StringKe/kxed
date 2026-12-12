use super::*;
use crate::sdui::table::{MemoryRecords, TableState};
use serde_json::json;
use std::collections::BTreeMap;

#[test]
fn select_filter_deduplicates_static_and_async_options_by_value() {
    let filter = SelectFilter::make("status").options([
        FilterOption::new("open", "Open Old"),
        FilterOption::new("closed", "Closed"),
        FilterOption::new("open", "Open Static"),
    ]);
    #[cfg(feature = "fly")]
    let filter = filter.options_async(|_| async { Ok(Vec::new()) });

    let state = json!({
        "$async_filter_options": {
            "status": [
                { "value": "open", "label": "Open Async" },
                { "value": "pending", "label": "Pending Async" }
            ]
        }
    });
    let errors = BTreeMap::new();
    let viewer = crate::sdui::Viewer::anonymous();
    let ctx = ClosureCtx::for_render(
        &errors,
        &state,
        &viewer,
        crate::sdui::RenderOperation::Direct,
        false,
    );
    let table_state = TableState::new("items", MemoryRecords::new([]));
    let prepared = PreparedFilter::new(&table_state, ctx, vec!["status".to_owned()]);
    let resolved = filter.resolved_options(&prepared);
    #[cfg(feature = "fly")]
    assert_eq!(
        resolved,
        vec![
            ("open".to_owned(), "Open Async".to_owned()),
            ("closed".to_owned(), "Closed".to_owned()),
            ("pending".to_owned(), "Pending Async".to_owned()),
        ]
    );
    #[cfg(not(feature = "fly"))]
    assert_eq!(
        resolved,
        vec![
            ("open".to_owned(), "Open Static".to_owned()),
            ("closed".to_owned(), "Closed".to_owned()),
        ]
    );
}
