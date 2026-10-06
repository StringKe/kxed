use crate::i18n::{Catalog, Locale, MessageArg};
use crate::Viewer;
use serde_json::Value;
use std::collections::BTreeMap;

static EMPTY_VALIDATION_ERRORS: BTreeMap<String, Vec<String>> = BTreeMap::new();

/// 本次 render 的来源。schema 层的闭包据此区分 runtime 驱动的渲染与脱离 runtime 的直接渲染。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RenderOperation {
    #[default]
    Direct,
    Mount,
    Event,
}

/// component render 的只读上下文。runtime 层不认识字段与布局类型，schema state 以
/// `serde_json::Value` 透传，由上层 schema crate 解释。
#[derive(Clone, Copy, Debug)]
pub struct RenderContext<'a> {
    component_id: &'a str,
    revision: u64,
    validation_errors: &'a BTreeMap<String, Vec<String>>,
    schema_state: Option<&'a Value>,
    viewer: Option<&'a Viewer>,
    operation: RenderOperation,
    restore: bool,
    locale: Option<&'a Locale>,
    catalog: Option<&'a Catalog>,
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
            locale: None,
            catalog: None,
        }
    }

    pub const fn with_validation(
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
            locale: None,
            catalog: None,
        }
    }

    pub const fn with_schema<'b>(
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
            locale: self.locale,
            catalog: self.catalog,
        }
    }

    pub const fn with_restore(mut self, enabled: bool) -> Self {
        self.restore = enabled;
        self
    }

    pub const fn with_locale(mut self, locale: &'a Locale, catalog: Option<&'a Catalog>) -> Self {
        self.locale = Some(locale);
        self.catalog = catalog;
        self
    }

    /// 本 page 在 mount 时协商出的语言；脱离 runtime 的直接渲染为 `en`。
    pub fn locale(&self) -> &'a Locale {
        match self.locale {
            Some(locale) => locale,
            None => crate::i18n::fallback(),
        }
    }

    /// 按本 page 的语言取文案，查找与回退规则见 `Catalog::message_with`。
    pub fn t(&self, key: &str) -> String {
        self.t_with(key, &[])
    }

    pub fn t_with(&self, key: &str, args: &[(&str, MessageArg)]) -> String {
        match self.catalog {
            Some(catalog) => catalog.message_with(self.locale(), key, args),
            None => key.to_string(),
        }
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

    /// 结构化 schema state。runtime 只搬运它，解释权在 schema 层。
    pub const fn schema_state(&self) -> Option<&'a Value> {
        self.schema_state
    }

    /// 恢复开关：开启时 schema 控件渲染 restore 标记，浏览器据此回传表单态。
    pub const fn restore(&self) -> bool {
        self.restore
    }

    pub const fn validation_errors(&self) -> &'a BTreeMap<String, Vec<String>> {
        self.validation_errors
    }

    pub fn validation_error(&self, field: &str) -> Option<&str> {
        self.validation_errors
            .get(field)?
            .first()
            .map(String::as_str)
    }
}
