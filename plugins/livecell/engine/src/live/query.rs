use super::Viewer;
use serde_json::Value;

pub struct QueryCtx<'a> {
    viewer: &'a Viewer,
    return_value: Option<Value>,
    pub(super) language: crate::Language,
}

impl<'a> QueryCtx<'a> {
    pub(crate) fn new(viewer: &'a Viewer, language: crate::Language) -> Self {
        Self {
            viewer,
            return_value: None,
            language,
        }
    }

    pub fn viewer(&self) -> &Viewer {
        self.viewer
    }

    pub fn return_value(&mut self, value: impl Into<Value>) {
        self.return_value = Some(value.into());
    }

    pub(crate) fn take_return_value(&mut self) -> Option<Value> {
        self.return_value.take()
    }
}
