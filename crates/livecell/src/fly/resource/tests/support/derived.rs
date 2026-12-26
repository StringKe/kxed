//! 只写必需方法的资源：取数只写 `list`，路由、表格、详情、校验与提交面全部走契约默认实现，测试据此断言默认派生的行为。
//! `record_value` 保留整条记录，用来断言编辑页在保存后仍持有表单外的键。

use crate::fly::resource::{
    ActionScope, ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceOperation,
};
use crate::sdui::schema::{ClosureCtx, Schema};
use crate::sdui::table::{MemoryRecords, RecordPage, RecordSource, TableQuery};
use crate::sdui::{Modal, PageLanguage, Select, SelectOption, TextInput, Viewer, cell_text};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct DraftsData {
    pub rows: Vec<Value>,
    pub created: Vec<Value>,
    pub updated: Vec<Value>,
    pub actions: Vec<Value>,
    pub write_failure: Option<ResourceError>,
    /// 只给列表与查看，用来断言只读列表没有行操作。
    pub read_only: bool,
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

fn kind_field() -> Select {
    Select::make("kind").value("first").clearable().options([
        SelectOption::new("first", "First"),
        SelectOption::new("second", "Second"),
    ])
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

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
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
        if self.data().read_only {
            return Ok(ResourceAccess::none()
                .allow(ResourceOperation::List)
                .allow(ResourceOperation::View));
        }
        Ok(ResourceAccess::all())
    }

    async fn list(
        &self,
        _viewer: &Viewer,
        query: &TableQuery,
    ) -> Result<RecordPage, ResourceError> {
        let rows = self.data().rows.clone();
        Ok(MemoryRecords::new(rows).load(query).await?)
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

    async fn update(&self, _: &Viewer, id: &u64, data: &Value) -> Result<(), ResourceError> {
        self.take_failure()?;
        let mut guard = self.data();
        guard.updated.push(data.clone());
        if let (Some(row), Some(fields)) = (
            guard
                .rows
                .iter_mut()
                .find(|row| Self::record_id(row) == *id)
                .and_then(Value::as_object_mut),
            data.as_object(),
        ) {
            for (key, value) in fields {
                row.insert(key.clone(), value.clone());
            }
        }
        Ok(())
    }

    async fn delete(&self, _: &Viewer, _: &u64) -> Result<(), ResourceError> {
        Err(ResourceError::denied("Drafts are kept"))
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![
            ResourceAction::new("publish", ActionScope::Page).configure(|action| {
                action
                    .label("Publish")
                    .modal(Modal::make("Publish").schema([title_field()]))
            }),
            ResourceAction::new("tag", ActionScope::Page)
                .configure(|action| action.modal(Modal::make("Tag").schema([kind_field()]))),
            ResourceAction::new("tag_required", ActionScope::Page).configure(|action| {
                action.modal(Modal::make("Tag").schema([kind_field().required()]))
            }),
            ResourceAction::new("tag_linked", ActionScope::Page).configure(|action| {
                action.modal(
                    Modal::make("Tag Linked").schema(
                        Schema::new()
                            .component(kind_field())
                            .component(
                                TextInput::make("detail")
                                    .label("Detail")
                                    .visible(|ctx: &ClosureCtx<'_>| {
                                        ctx.get("kind").and_then(Value::as_str) == Some("first")
                                    })
                                    .required(),
                            )
                            .component(
                                TextInput::make("other")
                                    .label("Other")
                                    .visible(|ctx: &ClosureCtx<'_>| {
                                        ctx.get("kind").and_then(Value::as_str) == Some("second")
                                    })
                                    .required(),
                            ),
                    ),
                )
            }),
            ResourceAction::new("ship", ActionScope::Record)
                .configure(|action| {
                    action
                        .label("Ship")
                        .modal(Modal::make("Ship").schema([title_field()]))
                })
                .run("drafts.ship"),
            ResourceAction::new("retag", ActionScope::Record).configure(|action| {
                action.modal(
                    Modal::make("Retag")
                        .fill_from_record()
                        .schema([kind_field()]),
                )
            }),
        ]
    }

    async fn authorize_action(
        &self,
        _: &Viewer,
        action: &str,
        _: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        if action == "retag" {
            return Ok(self
                .data()
                .rows
                .iter()
                .any(|row| row.as_object().is_some_and(|map| map.contains_key("kind"))));
        }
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
