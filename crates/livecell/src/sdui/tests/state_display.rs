use crate::sdui::table::MemoryRecords;
use crate::sdui::*;
use serde_json::json;
use std::sync::Arc;

#[tokio::test]
async fn state_labels_and_colors_follow_the_last_write_to_each_field() {
    let record = json!({"id": 1, "status": "selected"});
    let mut table = TableState::new("orders", Arc::new(MemoryRecords::new(vec![record.clone()])));
    table.load().await;
    for n in [1, 4, 128, 8192] {
        let states: Vec<_> = (0..n)
            .map(|i| (format!("other-{i}"), "other", Color::Danger))
            .collect();
        for update in 0..4 {
            let mut column = BadgeColumn::make("status")
                .state("selected", "first-label", Color::Danger)
                .states(states.iter().cloned());
            let mut entry = TextEntry::make("status")
                .state("selected", "first-label", Color::Danger)
                .states(states.iter().cloned());
            if update & 1 != 0 {
                let labels = [("selected", "old-label"), ("selected", "last-label")];
                column = column.labels(labels);
                entry = entry.labels(labels);
            }
            if update & 2 != 0 {
                let colors = [("selected", Color::Gray), ("selected", Color::Success)];
                column = column.colors(colors);
                entry = entry.colors(colors);
            }
            for html in [
                Table::make(&table).column(column).render_to_string(),
                Infolist::make(record.clone())
                    .entry(entry)
                    .render_to_string(),
            ] {
                assert_eq!(html.contains("last-label"), update & 1 != 0, "{n}/{update}");
                assert_eq!(
                    html.contains("first-label"),
                    update & 1 == 0,
                    "{n}/{update}"
                );
                assert!(!html.contains("old-label"));
                assert_eq!(
                    html.contains("kxed-color-success"),
                    update & 2 != 0,
                    "{n}/{update}"
                );
                assert_eq!(
                    html.contains("kxed-color-danger"),
                    update & 2 == 0,
                    "{n}/{update}"
                );
            }
        }
    }
}
