//! 只写必需方法的资源：路由、表格、详情、校验与提交面全部走契约默认实现，测试据此断言默认派生的行为。
//! `record_value` 保留整条记录，用来断言编辑页在保存后仍持有表单外的键。

use crate::resource::{
    ActionScope, ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
};
use kxed_livecell_sdui::schema::Schema;
use kxed_livecell_sdui::table::{record_loader, MemoryRecords, RecordSource, TableQuery};
use kxed_livecell_sdui::{cell_text, Modal, TextInput, Viewer};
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

    fn form() -> Schema {
        Schema::new()
            .component(title_field())
            .component(TextInput::make("status").label("Status").disabled())
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    fn records(&self, _viewer: &Viewer) -> Arc<dyn RecordSource> {
        let drafts = self.clone();
        record_loader(move |query: TableQuery| {
            let rows = drafts.data().rows.clone();
            async move { MemoryRecords::new(rows).load(&query).await }
        })
    }

    async fn find(&self, _: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        self.data()
            .rows
            .iter()
            .find(|row| Self::record_id(row) == *id)
            .cloned()
            .ok_or_else(|| ResourceError::not_found("Draft not found"))
    }

    async fn create(&self, _: &Viewer, data: &Value) -> Result<u64, ResourceError> {
        self.take_failure()?;
        self.data().created.push(data.clone());
        Ok(2)
    }

    async fn update(&self, _: &Viewer, _: &u64, data: &Value) -> Result<(), ResourceError> {
        self.take_failure()?;
        self.data().updated.push(data.clone());
        Ok(())
    }

    async fn delete(&self, _: &Viewer, _: &u64) -> Result<(), ResourceError> {
        Err(ResourceError::denied("Drafts are kept"))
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

    async fn authorize_action(
        &self,
        _: &Viewer,
        _: &str,
        _: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        Ok(true)
    }

    async fn run_action(
        &self,
        _: &Viewer,
        _: &str,
        _: &ActionTarget<u64>,
        data: &Value,
    ) -> Result<(), ResourceError> {
        self.take_failure()?;
        self.data().actions.push(data.clone());
        Ok(())
    }
}
