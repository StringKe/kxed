mod value;
pub use value::{Closure, IntoClosure};

use super::nested::{Collector, PathSink};
use crate::{RenderOperation, Viewer};
use serde_json::Value;
use std::collections::BTreeMap;

/// 闭包求值时看到的字段上下文。`value` 先求值，随后 chrome 能读到 `state`。
#[derive(Clone, Copy)]
pub struct ClosureCtx<'a> {
    name: &'a str,
    scope: &'a str,
    state: Option<&'a str>,
    validation_errors: Option<&'a BTreeMap<String, Vec<String>>>,
    schema_state: Option<&'a Value>,
    page_state: Option<&'a Value>,
    viewer: Option<&'a Viewer>,
    operation: RenderOperation,
    restore: bool,
    collector: Option<&'a Collector>,
    paths: Option<&'a PathSink>,
}

impl<'a> ClosureCtx<'a> {
    pub const fn empty() -> Self {
        Self {
            name: "",
            scope: "",
            state: None,
            validation_errors: None,
            schema_state: None,
            page_state: None,
            viewer: None,
            operation: RenderOperation::Direct,
            restore: false,
            collector: None,
            paths: None,
        }
    }

    pub const fn new(name: &'a str, state: Option<&'a str>) -> Self {
        Self {
            name,
            scope: "",
            state,
            validation_errors: None,
            schema_state: None,
            page_state: None,
            viewer: None,
            operation: RenderOperation::Direct,
            restore: false,
            collector: None,
            paths: None,
        }
    }

    pub(crate) const fn with_validation(
        name: &'a str,
        state: Option<&'a str>,
        validation_errors: &'a BTreeMap<String, Vec<String>>,
    ) -> Self {
        Self {
            name,
            scope: "",
            state,
            validation_errors: Some(validation_errors),
            schema_state: None,
            page_state: None,
            viewer: None,
            operation: RenderOperation::Direct,
            restore: false,
            collector: None,
            paths: None,
        }
    }

    pub(crate) const fn for_render(
        validation_errors: &'a BTreeMap<String, Vec<String>>,
        schema_state: &'a Value,
        viewer: &'a Viewer,
        operation: RenderOperation,
        restore: bool,
    ) -> Self {
        Self {
            name: "",
            scope: "",
            state: None,
            validation_errors: Some(validation_errors),
            schema_state: Some(schema_state),
            page_state: Some(schema_state),
            viewer: Some(viewer),
            operation,
            restore,
            collector: None,
            paths: None,
        }
    }

    pub(crate) const fn for_field<'b>(
        &'b self,
        name: &'b str,
        state: Option<&'b str>,
    ) -> ClosureCtx<'b> {
        ClosureCtx {
            name,
            scope: self.scope,
            state,
            validation_errors: self.validation_errors,
            schema_state: self.schema_state,
            page_state: self.page_state,
            viewer: self.viewer,
            operation: self.operation,
            restore: self.restore,
            collector: self.collector,
            paths: self.paths,
        }
    }

    /// 以整条记录为求值根派生上下文：表格按行渲染时，列闭包的路径要相对记录本身，而不是 schema state。
    /// scope 是 schema state 的路径前缀，换根后不再指向记录内部，保留它只会命中记录里的同名子对象。
    pub const fn for_record<'b>(&'b self, record: &'b Value) -> ClosureCtx<'b> {
        ClosureCtx {
            name: self.name,
            scope: "",
            state: self.state,
            validation_errors: self.validation_errors,
            schema_state: Some(record),
            page_state: self.page_state,
            viewer: self.viewer,
            operation: self.operation,
            restore: self.restore,
            collector: self.collector,
            paths: self.paths,
        }
    }

    pub const fn name(&self) -> &'a str {
        self.name
    }

    pub const fn scope(&self) -> &'a str {
        self.scope
    }

    pub const fn state(&self) -> Option<&'a str> {
        self.state
    }

    pub const fn viewer(&self) -> Option<&'a Viewer> {
        self.viewer
    }

    pub const fn operation(&self) -> RenderOperation {
        self.operation
    }

    /// 恢复开关是否开启：开启时 schema 控件渲染 restore 标记，浏览器据此回传表单态。
    pub const fn restore_enabled(&self) -> bool {
        self.restore
    }

    pub fn get(&self, path: &str) -> Option<&'a Value> {
        let root = self.schema_state?;
        if path.is_empty() {
            return Some(root);
        }
        if !self.scope.is_empty()
            && path != self.scope
            && !path.starts_with(&format!("{}.", self.scope))
        {
            let qualified = format!("{}.{}", self.scope, path);
            return lookup(root, &qualified);
        }
        lookup(root, path)
    }

    /// `field:` 目标与 `$field.*` 参数里的字段名：条目作用域的下标换成条目身份，渲染到应用之间条目被删或
    /// 移位时仍落在同一条目上。以页面合并视图为根，行记录换根后同样成立；规则见 `store::item_path`。
    pub fn item_path(&self, name: &str) -> String {
        match self.page_state {
            Some(view) => crate::store::item_path(view, name),
            None => name.to_string(),
        }
    }

    pub(crate) const fn for_scope<'b>(&'b self, scope: &'b str) -> ClosureCtx<'b> {
        ClosureCtx {
            name: scope,
            scope,
            state: None,
            validation_errors: self.validation_errors,
            schema_state: self.schema_state,
            page_state: self.page_state,
            viewer: self.viewer,
            operation: self.operation,
            restore: self.restore,
            collector: self.collector,
            paths: self.paths,
        }
    }

    /// 行与批量动作仍从页面 store 读取 modal，不能把字段值误当成记录投影。
    pub(crate) fn for_page_scope<'b>(&'b self, scope: &'b str) -> ClosureCtx<'b> {
        let mut context = self.for_scope(scope);
        context.schema_state = self.page_state;
        context
    }

    /// 收集渲染的 HTML 会被丢弃，其中的字段不能算作页面渲染过的路径。
    pub(crate) fn collecting_into<'b>(&'b self, collector: &'b Collector) -> ClosureCtx<'b> {
        let mut context: ClosureCtx<'b> = *self;
        context.collector = Some(collector);
        context.paths = None;
        context
    }

    pub(crate) const fn collector(&self) -> Option<&'a Collector> {
        self.collector
    }

    pub(crate) fn recording_into<'b>(&'b self, paths: &'b PathSink) -> ClosureCtx<'b> {
        let mut context: ClosureCtx<'b> = *self;
        context.paths = Some(paths);
        context
    }

    pub(crate) const fn paths(&self) -> Option<&'a PathSink> {
        self.paths
    }

    pub(crate) fn qualify(&self, name: &str) -> String {
        if self.scope.is_empty()
            || name == self.scope
            || name.starts_with(&format!("{}.", self.scope))
        {
            name.to_string()
        } else {
            format!("{}.{}", self.scope, name)
        }
    }

    pub fn validation_error(&self, field: &str) -> Option<&str> {
        self.validation_errors?
            .get(field)?
            .first()
            .map(String::as_str)
    }
}

fn lookup<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    if let Value::Object(values) = root {
        if let Some(value) = values.get(path) {
            return Some(value);
        }
    }
    path.split('.')
        .try_fold(root, |value, segment| match value {
            Value::Object(values) => values.get(segment),
            Value::Array(values) => segment
                .parse::<usize>()
                .ok()
                .and_then(|index| values.get(index)),
            _ => None,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_static_text_and_ctx_functions() {
        let ctx = ClosureCtx::new("email", Some("a@b.c"));
        let static_text: Closure<String> = "Domain".into_closure();
        assert_eq!(static_text.get(&ctx), "Domain");
        let from_ctx: Closure<String> =
            (|ctx: &ClosureCtx| format!("{}:{}", ctx.name(), ctx.state().unwrap())).into_closure();
        assert_eq!(from_ctx.get(&ctx), "email:a@b.c");
        assert!(true.into_closure().get(&ctx));
        let hidden: Closure<bool> = { |_: &ClosureCtx| false }.into_closure();
        assert!(!hidden.get(&ctx));
    }

    #[test]
    fn render_context_exposes_structured_state_identity_and_operation() {
        let errors = BTreeMap::new();
        let state =
            serde_json::json!({"status": "active", "address": {"city": "Dubai"}, "rows": [7]});
        let viewer = Viewer::authenticated("alice");
        let root = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Event, false);
        let ctx = root.for_field("name", Some("Alice"));

        assert_eq!(ctx.get("status").and_then(Value::as_str), Some("active"));
        assert_eq!(
            ctx.get("address.city").and_then(Value::as_str),
            Some("Dubai")
        );
        assert_eq!(ctx.get("rows.0").and_then(Value::as_u64), Some(7));
        assert_eq!(ctx.viewer().and_then(Viewer::subject), Some("alice"));
        assert_eq!(ctx.operation(), RenderOperation::Event);
        assert_eq!(ctx.state(), Some("Alice"));
    }
}
