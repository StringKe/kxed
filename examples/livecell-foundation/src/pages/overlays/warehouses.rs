use kxed::plugins::livecell::sdui::{
    ActionSet, MemoryRecords, OverlayPlacement, Popconfirm, SharedRecordSource, Table, TableState,
    TextColumn,
};
use kxed::serde_json::json;

use super::delete_warehouse;

/// 行末的删除确认：确认后经 ActionSet 按行 id 调用 `warehouses.delete`。
pub(super) fn warehouse_actions() -> ActionSet {
    ActionSet::new().row(
        Popconfirm::make("delete_warehouse")
            .danger()
            .label("Delete warehouse")
            .placement(OverlayPlacement::Start)
            .run(delete_warehouse)
            .success("Warehouse deleted"),
    )
}

pub(super) fn warehouses() -> SharedRecordSource {
    let rows = vec![
        json!({"id": 1, "name": "North hub", "parent_id": null}),
        json!({"id": 2, "name": "South hub", "parent_id": null}),
        json!({"id": 11, "name": "Dock A", "parent_id": 1}),
        json!({"id": 12, "name": "Dock B", "parent_id": 1}),
    ];
    std::sync::Arc::new(MemoryRecords::new(rows)).into()
}

/// 树形表格的节点列固定在行首，删除确认在固定的行尾：展开过的节点格不抬到浮层层级，打开删除确认的格子才抬。
pub(super) fn warehouses_table(state: &TableState, actions: &ActionSet) -> Table {
    Table::make(state)
        .caption("Warehouses")
        .column(TextColumn::make("name").fixed_start())
        .column(TextColumn::make("id"))
        .row_actions(actions.row_actions())
        .fixed_actions("max-content")
}
