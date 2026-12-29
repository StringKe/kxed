//! 叠加层热点与触达段的数据表行。

use super::{HeatmapOverlayMode, HeatmapPoint, ReachSegment};
use crate::sdui::widgets::chart::data_table::{DataRow, DataTable};
use serde_json::{Value, json};

pub(super) fn build(
    mode: HeatmapOverlayMode,
    points: &[HeatmapPoint],
    segments: &[ReachSegment],
) -> DataTable {
    let item = |label: &Option<String>, index: usize| {
        label.clone().unwrap_or_else(|| (index + 1).to_string())
    };
    let rows = match mode {
        HeatmapOverlayMode::Click => points
            .iter()
            .enumerate()
            .map(|(index, p)| DataRow {
                item: item(&p.label, index),
                group: format!("{}, {}", p.x, p.y),
                value: p.count.to_string(),
                params: json!({ "index": index, "x": p.x, "y": p.y, "count": p.count, "label": p.label }),
            })
            .collect(),
        HeatmapOverlayMode::Reach => segments
            .iter()
            .enumerate()
            .map(|(index, s)| DataRow {
                item: item(&s.label, index),
                group: format!("{} - {}", s.from_y, s.to_y),
                value: format!("{}%", s.rate),
                params: Value::Null,
            })
            .collect(),
    };
    DataTable {
        group_key: "sdui-chart-position",
        rows,
    }
}
