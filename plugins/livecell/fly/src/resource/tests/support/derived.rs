//! 只写必需方法的资源：路由、详情、校验与提交面全部走契约默认实现，测试据此断言默认派生的行为。

use crate::resource::{
    ActionScope, ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceFuture,
};
use kxed_livecell_sdui::schema::Schema;
use kxed_livecell_sdui::table::{
    record_loader, MemoryRecords, RecordSource, Table, TableQuery, TableState,
};
use kxed_livecell_sdui::{cell_text, Modal, TextColumn, TextInput, Viewer};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct DraftsData {
    pub rows: Vec<Value>,
    pub created: Vec<Value>,
    pub updated: Vec<Value>,
    pub actions: Vec<Value>,
    pub write_failure: Option<ResourceError>,
}

#[derive(Clone, Default)]
pub struct Drafts(Arc<Mutex<DraftsData>>);

impl Drafts {
    pub fn seed() -> Self {
        let drafts = Self::default();
        drafts.data().rows =
            vec![json!({"id": 1, "title": "Plan", "status": "draft", "owner": "owner-7"})];
        drafts
    }

    /// 下一次 create、update 或 run_action 返回 `error`。
    pub fn fail_next_write(&self, error: ResourceError) {
        self.data().write_failure = Some(error);
    }

    pub fn data(&self) -> std::sync::MutexGuard<'_, DraftsData> {
        self.0.lock().expect("drafts data")
    }

    fn take_failure(&self) -> Result<(), ResourceError> {
        self.data().write_failure.take().map_or(Ok(()), Err)
    }
}

fn title_field() -> TextInput {
    TextInput::make("title").label("Title").required()
}

impl ResourceContract for Drafts {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Draft".to_string()
    }

    fn plural_label() -> String {
        "Draft notes".to_string()
    }

    fn record_label(record: &Value) -> String {
        format!(
            "{} by {}",
            cell_text(record.get("title")),
            cell_text(record.get("owner"))
        )
    }

    fn table(state: &TableState) -> Table {
        Table::make(state).column(TextColumn::make("title"))
    }

    fn form() -> Schema {
        Schema::new()
            .component(title_field())
            .component(TextInput::make("status").label("Status").disabled())
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    fn access<'a>(
        &'a self,
        _: &'a Viewer,
        _: Option<&'a u64>,
    ) -> ResourceFuture<'a, ResourceAccess> {
        Box::pin(async { Ok(ResourceAccess::all()) })
    }

    fn records(&self, _viewer: &Viewer) -> Arc<dyn RecordSource> {
        let drafts = self.clone();
        record_loader(move |query: TableQuery| {
            let rows = drafts.data().rows.clone();
            async move { MemoryRecords::new(rows).load(&query).await }
        })
    }

    fn find<'a>(&'a self, _: &'a Viewer, id: &'a u64) -> ResourceFuture<'a, Value> {
        let found = self
            .data()
            .rows
            .iter()
            .find(|row| Self::record_id(row) == *id)
            .cloned();
        Box::pin(async move { found.ok_or_else(|| ResourceError::not_found("Draft not found")) })
    }

    fn create<'a>(&'a self, _: &'a Viewer, data: &'a Value) -> ResourceFuture<'a, u64> {
        Box::pin(async move {
            self.take_failure()?;
            self.data().created.push(data.clone());
            Ok(2)
        })
    }

    fn update<'a>(&'a self, _: &'a Viewer, _: &'a u64, data: &'a Value) -> ResourceFuture<'a, ()> {
        Box::pin(async move {
            self.take_failure()?;
            self.data().updated.push(data.clone());
            Ok(())
        })
    }

    fn delete<'a>(&'a self, _: &'a Viewer, _: &'a u64) -> ResourceFuture<'a, ()> {
        Box::pin(async { Err(ResourceError::denied("Drafts are kept")) })
    }

    fn actions() -> Vec<ResourceAction> {
        vec![
            ResourceAction::new("publish", ActionScope::Page).configure(|action| {
                action
                    .label("Publish")
                    .modal(Modal::make("Publish").schema([title_field()]))
            }),
        ]
    }

    fn authorize_action<'a>(
        &'a self,
        _: &'a Viewer,
        _: &'a str,
        _: Option<&'a u64>,
    ) -> ResourceFuture<'a, bool> {
        Box::pin(async { Ok(true) })
    }

    fn run_action<'a>(
        &'a self,
        _: &'a Viewer,
        _: &'a str,
        _: &'a ActionTarget<u64>,
        data: &'a Value,
    ) -> ResourceFuture<'a, ()> {
        Box::pin(async move {
            self.take_failure()?;
            self.data().actions.push(data.clone());
            Ok(())
        })
    }
}
