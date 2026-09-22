use crate::{Html, RenderOperation, Viewer};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

/// 闭包求值时看到的字段上下文。`value` 先求值，随后 chrome 能读到 `state`。
#[derive(Clone, Copy)]
pub struct ClosureCtx<'a> {
    name: &'a str,
    scope: &'a str,
    state: Option<&'a str>,
    validation_errors: Option<&'a BTreeMap<String, Vec<String>>>,
    schema_state: Option<&'a Value>,
    viewer: Option<&'a Viewer>,
    operation: RenderOperation,
    restore: bool,
}

impl<'a> ClosureCtx<'a> {
    pub const fn empty() -> Self {
        Self {
            name: "",
            scope: "",
            state: None,
            validation_errors: None,
            schema_state: None,
            viewer: None,
            operation: RenderOperation::Direct,
            restore: false,
        }
    }

    pub const fn new(name: &'a str, state: Option<&'a str>) -> Self {
        Self {
            name,
            scope: "",
            state,
            validation_errors: None,
            schema_state: None,
            viewer: None,
            operation: RenderOperation::Direct,
            restore: false,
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
            viewer: None,
            operation: RenderOperation::Direct,
            restore: false,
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
            viewer: Some(viewer),
            operation,
            restore,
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
            viewer: self.viewer,
            operation: self.operation,
            restore: self.restore,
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
            viewer: self.viewer,
            operation: self.operation,
            restore: self.restore,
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
        if !self.scope.is_empty() {
            let qualified = format!("{}.{}", self.scope, path);
            if let Some(value) = lookup(root, &qualified) {
                return Some(value);
            }
        }
        lookup(root, path)
    }

    pub(crate) const fn for_scope<'b>(&'b self, scope: &'b str) -> ClosureCtx<'b> {
        ClosureCtx {
            name: scope,
            scope,
            state: None,
            validation_errors: self.validation_errors,
            schema_state: self.schema_state,
            viewer: self.viewer,
            operation: self.operation,
            restore: self.restore,
        }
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

/// 产品层在 render 时才求值的值。静态量和闭包是同一种类型。
pub struct Closure<T> {
    resolve: Arc<dyn Fn(&ClosureCtx<'_>) -> T + Send + Sync>,
}

impl<T> Closure<T> {
    pub fn new(resolve: impl Fn(&ClosureCtx<'_>) -> T + Send + Sync + 'static) -> Self {
        Self {
            resolve: Arc::new(resolve),
        }
    }

    pub fn get(&self, ctx: &ClosureCtx<'_>) -> T {
        (self.resolve)(ctx)
    }
}

impl<T> Closure<T>
where
    T: Clone + Send + Sync + 'static,
{
    pub fn value(value: T) -> Self {
        Self::new(move |_| value.clone())
    }
}

impl<T> Clone for Closure<T> {
    fn clone(&self) -> Self {
        Self {
            resolve: Arc::clone(&self.resolve),
        }
    }
}

pub trait IntoClosure<T> {
    fn into_closure(self) -> Closure<T>;
}

impl<T> IntoClosure<T> for Closure<T> {
    fn into_closure(self) -> Closure<T> {
        self
    }
}

impl<T> IntoClosure<T> for T
where
    T: Clone + Send + Sync + 'static,
{
    fn into_closure(self) -> Closure<T> {
        Closure::value(self)
    }
}

impl IntoClosure<String> for &str {
    fn into_closure(self) -> Closure<String> {
        Closure::value(self.to_string())
    }
}

impl IntoClosure<String> for &String {
    fn into_closure(self) -> Closure<String> {
        Closure::value(self.clone())
    }
}

impl<F, S> IntoClosure<String> for F
where
    F: Fn(&ClosureCtx<'_>) -> S + Send + Sync + 'static,
    S: Into<String>,
{
    fn into_closure(self) -> Closure<String> {
        Closure::new(move |ctx| self(ctx).into())
    }
}

macro_rules! ctx_fn_into_closure {
    ($t:ty) => {
        impl<F> IntoClosure<$t> for F
        where
            F: Fn(&ClosureCtx<'_>) -> $t + Send + Sync + 'static,
        {
            fn into_closure(self) -> Closure<$t> {
                Closure::new(self)
            }
        }
    };
}

ctx_fn_into_closure!(bool);
ctx_fn_into_closure!(u8);
ctx_fn_into_closure!(u16);
ctx_fn_into_closure!(u64);
ctx_fn_into_closure!(usize);
ctx_fn_into_closure!(Html);
ctx_fn_into_closure!(Value);
ctx_fn_into_closure!(Vec<Value>);
ctx_fn_into_closure!(Vec<String>);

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
