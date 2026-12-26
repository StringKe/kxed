//! 对照页头与表格行内的按钮位置默认和显式优先：前三个记录各按行授权两个动作，「查看」加两个动作刚好都平铺可见；第四个只放行删除。
//! 页头默认中性的 Default 变体，第一个平铺的主色动作画成实心（第 1 条的 Remind），只写危险色的 Suspend 改取 Outline；行内默认 Subtle 加 Sm；显式写的变体在两处都照画。只有图标的 Remind 画成 ActionIcon。

#[cfg(test)]
mod tests;

use kxed::plugins::livecell::fly::{
    ActionScope, ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceOperation, ResourceRoutes,
};
use kxed::plugins::livecell::sdui::{
    Color, Infolist, MemoryRecords, PageLanguage, RecordSource, Schema, SharedRecordSource, Table,
    TableQuery, TableState, TextColumn, TextEntry, Variant, Viewer, cell_text, icons,
    record_loader,
};
use kxed::serde_json::{Value, json};

/// 只放行删除的那一行：行里只有「查看」，删除平铺在行内，是 Fly 行内删除（subtle 红色）的样本。
const DELETABLE: u64 = 4;

/// 每行放行的动作：每行最多 2 个，加上「查看」链接不超过行内平铺上限 3。
fn allowed_for(id: u64) -> &'static [&'static str] {
    match id {
        1 => &["remind", "suspend"],
        2 => &["suspend", "approve"],
        3 => &["remind", "approve"],
        _ => &[],
    }
}

#[derive(Clone)]
pub struct ActionPositions {
    rows: Vec<Value>,
}

impl ActionPositions {
    pub fn seed() -> Self {
        Self {
            rows: (1..=DELETABLE)
                .map(|id| json!({"id": id, "name": format!("Record {id}")}))
                .collect(),
        }
    }
}

impl ResourceContract for ActionPositions {
    type Record = Value;
    type Id = u64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/action-positions")
    }

    fn label() -> String {
        "Action position".to_string()
    }

    fn plural_label() -> String {
        "Action positions".to_string()
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        cell_text(record.get("name"))
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .column(TextColumn::make("id"))
            .column(TextColumn::make("name"))
    }

    fn form() -> Schema {
        Schema::new()
    }

    // 只读资源的 form 为空，默认 infolist 与记录投影都取自 form，会丢掉 name：
    // 面包屑记录名为空、详情卡片无内容。显式声明 entry 才会带字段进投影。
    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone())
            .entry(TextEntry::make("id").label("ID"))
            .entry(TextEntry::make("name").label("Name"))
    }

    async fn access(
        &self,
        _viewer: &Viewer,
        id: Option<&u64>,
    ) -> Result<ResourceAccess, ResourceError> {
        let access = ResourceAccess::none()
            .allow(ResourceOperation::List)
            .allow(ResourceOperation::View);
        Ok(if id == Some(&DELETABLE) {
            access.allow(ResourceOperation::Delete)
        } else {
            access
        })
    }

    /// 样本只展示删除入口：确认后报错，记录留在原处，可以反复验收。
    async fn delete(&self, _viewer: &Viewer, _id: &u64) -> Result<(), ResourceError> {
        Err(ResourceError::conflict(
            "Sample record: deletion is not stored",
        ))
    }

    fn records(&self, _viewer: &Viewer) -> SharedRecordSource {
        let rows = self.rows.clone();
        record_loader(move |query: TableQuery| {
            let rows = rows.clone();
            async move { MemoryRecords::new(rows).load(&query).await }
        })
    }

    async fn find(&self, _viewer: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        self.rows
            .iter()
            .find(|row| Self::record_id(row) == *id)
            .cloned()
            .ok_or_else(|| ResourceError::not_found("Record not found"))
    }

    fn actions(&self) -> Vec<ResourceAction> {
        // 不用 `.run` 绑定 procedure：绑定后放行改由 procedure 的 admit 判，不再走按行的 `authorize_action`。
        vec![
            // 只有图标的动作画成 ActionIcon，行内与页头各取所在位置的图标档。
            ResourceAction::new("remind", ActionScope::Record)
                .configure(|action| action.label("Remind").icon(icons::bell()).hidden_label()),
            ResourceAction::new("suspend", ActionScope::Record).configure(|action| {
                action
                    .label("Suspend")
                    .color(Color::Danger)
                    .requires_confirmation()
            }),
            ResourceAction::new("approve", ActionScope::Record).configure(|action| {
                action
                    .label("Approve")
                    .variant(Variant::Light)
                    .color(Color::Success)
            }),
        ]
    }

    async fn authorize_action(
        &self,
        _viewer: &Viewer,
        action: &str,
        id: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        Ok(id.is_some_and(|id| allowed_for(*id).contains(&action)))
    }

    async fn run_action(
        &self,
        _viewer: &Viewer,
        _action: &str,
        _target: &ActionTarget<u64>,
        _data: &Value,
    ) -> Result<(), ResourceError> {
        Ok(())
    }
}
