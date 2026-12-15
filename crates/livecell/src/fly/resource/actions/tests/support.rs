use crate::fly::{
    ActionScope, ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
};
use crate::sdui::table::RecordPage;
use crate::sdui::{
    ComponentFuture, LiveError, LiveResult, ProcedureInfo, ProcedureRunner, Schema, TableQuery,
    TextInput, Viewer,
};
use serde_json::Value;
use std::any::Any;
use std::sync::{Arc, Mutex};

pub(super) type RecordedCall = (String, Vec<u64>, Value);

#[derive(Clone, Default)]
pub(super) struct MockContract {
    pub calls: Arc<Mutex<Vec<RecordedCall>>>,
    pub denied_records: Arc<Mutex<Vec<u64>>>,
    pub next_error: Arc<Mutex<Option<ResourceError>>>,
}

impl MockContract {
    pub fn deny_record(&self, id: u64) {
        self.denied_records.lock().unwrap().push(id);
    }

    pub fn take_calls(&self) -> Vec<RecordedCall> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }
}

impl ResourceContract for MockContract {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Item".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("title"))
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, _: &TableQuery) -> Result<RecordPage, ResourceError> {
        Ok(RecordPage::new(Vec::new()))
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Err(ResourceError::not_found("none"))
    }

    async fn create(&self, _: &Viewer, _: &Value) -> Result<u64, ResourceError> {
        Ok(1)
    }

    async fn update(&self, _: &Viewer, _: &u64, _: &Value) -> Result<(), ResourceError> {
        Ok(())
    }

    async fn delete(&self, _: &Viewer, _: &u64) -> Result<(), ResourceError> {
        Ok(())
    }

    fn actions() -> Vec<ResourceAction> {
        Vec::new()
    }

    async fn authorize_action(
        &self,
        _: &Viewer,
        _: &str,
        record: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        if let Some(id) = record {
            if self.denied_records.lock().unwrap().contains(id) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    async fn run_action(
        &self,
        _: &Viewer,
        name: &str,
        target: &ActionTarget<u64>,
        data: &Value,
    ) -> Result<(), ResourceError> {
        if let Some(err) = self.next_error.lock().unwrap().take() {
            return Err(err);
        }
        let ids = match target {
            ActionTarget::Page => Vec::new(),
            ActionTarget::Record(id) => vec![*id],
            ActionTarget::Bulk(ids) => ids.clone(),
        };
        self.calls
            .lock()
            .unwrap()
            .push((name.to_owned(), ids, data.clone()));
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct MockRunner {
    pub admitted: Vec<Value>,
    pub calls: Mutex<Vec<(String, Value)>>,
    pub next_error: Mutex<Option<LiveError>>,
}

impl ProcedureRunner for MockRunner {
    fn call<'a>(
        &'a self,
        _: &'a Viewer,
        name: &'a str,
        input: Value,
    ) -> ComponentFuture<'a, LiveResult<Value>> {
        if let Some(err) = self.next_error.lock().unwrap().take() {
            return Box::pin(async move { Err(err) });
        }
        self.calls.lock().unwrap().push((name.to_owned(), input));
        Box::pin(async { Ok(Value::Null) })
    }

    fn admit_many<'a>(
        &'a self,
        _: &'a Viewer,
        _: &'a str,
        keys: Vec<Value>,
    ) -> ComponentFuture<'a, LiveResult<Vec<bool>>> {
        Box::pin(async move { Ok(keys.iter().map(|key| self.admitted.contains(key)).collect()) })
    }

    fn validate<'a>(
        &'a self,
        _: &'a Viewer,
        _: &'a str,
        _: Value,
    ) -> ComponentFuture<'a, LiveResult> {
        Box::pin(async { Ok(()) })
    }

    fn describe(&self, _: &str) -> Option<ProcedureInfo> {
        None
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub(super) fn action_event(
    target: impl Into<String>,
    params: Vec<Value>,
) -> crate::sdui::ComponentEvent {
    crate::sdui::ComponentEvent {
        target: target.into(),
        payload: Value::Null,
        operation: crate::sdui::ComponentOperation::Call {
            params,
            metadata: Value::Null,
        },
    }
}

pub(super) fn record_action(name: &str) -> ResourceAction {
    ResourceAction::new(name, ActionScope::Record).configure(|a| a.label(name))
}
