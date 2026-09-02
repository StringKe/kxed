use crate::{ClosureCtx, Html, RenderOperation, SchemaComponent, Viewer};
use serde_json::Value;
use std::collections::BTreeMap;

static EMPTY_VALIDATION_ERRORS: BTreeMap<String, Vec<String>> = BTreeMap::new();

#[derive(Clone, Copy, Debug)]
pub struct RenderContext<'a> {
    component_id: &'a str,
    revision: u64,
    validation_errors: &'a BTreeMap<String, Vec<String>>,
    schema_state: Option<&'a Value>,
    viewer: Option<&'a Viewer>,
    operation: RenderOperation,
    restore: bool,
}

impl<'a> RenderContext<'a> {
    pub const fn new(component_id: &'a str, revision: u64) -> Self {
        Self {
            component_id,
            revision,
            validation_errors: &EMPTY_VALIDATION_ERRORS,
            schema_state: None,
            viewer: None,
            operation: RenderOperation::Direct,
            restore: false,
        }
    }

    pub(crate) const fn with_validation(
        component_id: &'a str,
        revision: u64,
        validation_errors: &'a BTreeMap<String, Vec<String>>,
    ) -> Self {
        Self {
            component_id,
            revision,
            validation_errors,
            schema_state: None,
            viewer: None,
            operation: RenderOperation::Direct,
            restore: false,
        }
    }

    pub(crate) const fn with_schema<'b>(
        &'b self,
        schema_state: &'b Value,
        viewer: &'b Viewer,
        operation: RenderOperation,
    ) -> RenderContext<'b> {
        RenderContext {
            component_id: self.component_id,
            revision: self.revision,
            validation_errors: self.validation_errors,
            schema_state: Some(schema_state),
            viewer: Some(viewer),
            operation,
            restore: self.restore,
        }
    }

    pub(crate) const fn restore_enabled(mut self, enabled: bool) -> Self {
        self.restore = enabled;
        self
    }

    pub const fn component_id(&self) -> &'a str {
        self.component_id
    }

    pub const fn revision(&self) -> u64 {
        self.revision
    }

    pub const fn viewer(&self) -> Option<&'a Viewer> {
        self.viewer
    }

    pub const fn operation(&self) -> RenderOperation {
        self.operation
    }

    pub fn validation_error(&self, field: &str) -> Option<&str> {
        self.validation_errors
            .get(field)?
            .first()
            .map(String::as_str)
    }

    pub fn render(&self, component: impl SchemaComponent) -> Html {
        let context = match (self.schema_state, self.viewer) {
            (Some(state), Some(viewer)) => ClosureCtx::for_render(
                self.validation_errors,
                state,
                viewer,
                self.operation,
                self.restore,
            ),
            _ => ClosureCtx::with_validation("", None, self.validation_errors),
        };
        component.render_schema(&context)
    }
}
