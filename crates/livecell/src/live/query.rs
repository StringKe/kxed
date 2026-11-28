use super::{procedure, LiveResult, ProcedureRunner, Procedures, Viewer};
use serde_json::Value;
use std::sync::Arc;

pub struct QueryCtx<'a> {
    viewer: &'a Viewer,
    return_value: Option<Value>,
    pub(super) language: crate::Language,
    runner: Option<Arc<dyn ProcedureRunner>>,
}

impl<'a> QueryCtx<'a> {
    pub(crate) fn new(viewer: &'a Viewer, language: crate::Language) -> Self {
        Self {
            viewer,
            return_value: None,
            language,
            runner: None,
        }
    }

    pub(crate) fn with_runner(mut self, runner: Option<Arc<dyn ProcedureRunner>>) -> Self {
        self.runner = runner;
        self
    }

    pub fn viewer(&self) -> &Viewer {
        self.viewer
    }

    /// 以本页 viewer 调用只读 procedure；宿主没有装入 runner 时是 `Unavailable`。
    pub fn procedures(&self) -> LiveResult<Procedures<'_>> {
        procedure::procedures(self.runner.as_ref(), self.viewer)
    }

    pub fn return_value(&mut self, value: impl Into<Value>) {
        self.return_value = Some(value.into());
    }

    pub(crate) fn take_return_value(&mut self) -> Option<Value> {
        self.return_value.take()
    }
}
