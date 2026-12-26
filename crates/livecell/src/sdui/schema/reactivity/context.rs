//! 同步联动上下文 `FieldUpdateCtx`、异步快照入参 `FieldUpdateInput` 与声明式变更集 `FieldMutations`。

use super::{ensure_display_key, is_blank_value, resolve_sibling};
use crate::sdui::{EventCtx, FieldChange, FormChangeCtx, Viewer};
use crate::store::get_path;
use serde_json::Value;

/// 同步联动回调上下文：支持 Repeater 行内同级 sibling 读写与全表单读写。
pub struct FieldUpdateCtx<'a, 'ctx> {
    row_scope: Option<&'a str>,
    change: &'a FieldChange,
    form: &'a mut FormChangeCtx<'a, 'ctx>,
}

impl<'a, 'ctx> FieldUpdateCtx<'a, 'ctx> {
    pub(crate) fn new(
        row_scope: Option<&'a str>,
        change: &'a FieldChange,
        form: &'a mut FormChangeCtx<'a, 'ctx>,
    ) -> Self {
        Self {
            row_scope,
            change,
            form,
        }
    }

    pub fn field(&self) -> &str {
        self.change.field()
    }

    pub fn row_scope(&self) -> Option<&str> {
        self.row_scope
    }

    pub fn change(&self) -> &FieldChange {
        self.change
    }

    pub fn value(&self) -> &Value {
        self.change.value()
    }

    pub fn as_str(&self) -> Option<&str> {
        self.change.as_str()
    }

    pub fn previous(&self) -> Option<&Value> {
        self.change.previous()
    }

    pub fn previous_str(&self) -> Option<&str> {
        self.change.previous_str()
    }

    pub fn viewer(&mut self) -> &Viewer {
        self.form.event().viewer()
    }

    pub fn event(&mut self) -> &mut EventCtx<'ctx> {
        self.form.event()
    }

    pub fn sibling_path(&self, name: &str) -> String {
        resolve_sibling(self.row_scope, name)
    }

    pub fn get_sibling(&self, name: &str) -> Option<Value> {
        self.form.get(&self.sibling_path(name))
    }

    pub fn set_sibling(&mut self, name: &str, value: impl Into<Value>) -> &mut Self {
        let path = self.sibling_path(name);
        self.form.set(path, value);
        self
    }

    pub fn set_sibling_if_empty(&mut self, name: &str, value: impl Into<Value>) -> &mut Self {
        let path = self.sibling_path(name);
        if is_blank_value(self.form.get(&path).as_ref()) {
            self.form.set(path, value);
        }
        self
    }

    pub fn clear_sibling(&mut self, name: &str) -> &mut Self {
        let path = self.sibling_path(name);
        self.form.clear(path);
        self
    }

    /// 写入同行只读展示状态（自动补 `$` 前缀，不进提交面，不触发未保存状态）。
    pub fn set_sibling_hint(&mut self, name: &str, value: impl Into<Value>) -> &mut Self {
        let hint = ensure_display_key(name);
        let path = self.sibling_path(&hint);
        self.form.set(path, value);
        self
    }

    pub fn get(&self, path: &str) -> Option<Value> {
        self.form.get(path)
    }

    pub fn set(&mut self, path: impl AsRef<str>, value: impl Into<Value>) -> &mut Self {
        self.form.set(path, value);
        self
    }

    pub fn set_if_empty(&mut self, path: impl AsRef<str>, value: impl Into<Value>) -> &mut Self {
        let path = path.as_ref();
        if is_blank_value(self.form.get(path).as_ref()) {
            self.form.set(path, value);
        }
        self
    }

    pub fn clear(&mut self, path: impl AsRef<str>) -> &mut Self {
        self.form.clear(path);
        self
    }

    pub fn current(&self) -> Value {
        self.form.current()
    }
}

/// 异步联动回调的只读输入快照：与 `EventCtx` 生命周期解耦，支持自由 `async move` 与乱序版本校验。
#[derive(Clone, Debug)]
pub struct FieldUpdateInput {
    viewer: Viewer,
    field: String,
    row_scope: Option<String>,
    previous: Option<Value>,
    value: Value,
    form_state: Value,
}

impl FieldUpdateInput {
    pub(crate) fn new(
        viewer: Viewer,
        field: String,
        row_scope: Option<String>,
        previous: Option<Value>,
        value: Value,
        form_state: Value,
    ) -> Self {
        Self {
            viewer,
            field,
            row_scope,
            previous,
            value,
            form_state,
        }
    }

    pub fn viewer(&self) -> &Viewer {
        &self.viewer
    }

    pub fn field(&self) -> &str {
        &self.field
    }

    pub fn row_scope(&self) -> Option<&str> {
        self.row_scope.as_deref()
    }

    pub fn previous(&self) -> Option<&Value> {
        self.previous.as_ref()
    }

    pub fn previous_str(&self) -> Option<&str> {
        self.previous.as_ref().and_then(Value::as_str)
    }

    pub fn value(&self) -> &Value {
        &self.value
    }

    pub fn as_str(&self) -> Option<&str> {
        self.value.as_str()
    }

    pub fn form_state(&self) -> &Value {
        &self.form_state
    }

    pub fn sibling_path(&self, name: &str) -> String {
        resolve_sibling(self.row_scope.as_deref(), name)
    }

    pub fn get_sibling(&self, name: &str) -> Option<&Value> {
        let path = self.sibling_path(name);
        get_path(&self.form_state, &path)
    }

    pub fn get_sibling_str(&self, name: &str) -> Option<&str> {
        self.get_sibling(name).and_then(Value::as_str)
    }

    pub fn get(&self, path: &str) -> Option<&Value> {
        get_path(&self.form_state, path)
    }

    pub fn get_str(&self, path: &str) -> Option<&str> {
        self.get(path).and_then(Value::as_str)
    }
}

#[derive(Clone, Debug)]
pub(crate) enum FieldMutationOp {
    Set {
        path: String,
        value: Value,
        only_if_empty: bool,
    },
    SetSibling {
        name: String,
        value: Value,
        only_if_empty: bool,
    },
    SetSiblingHint {
        name: String,
        value: Value,
    },
    Notify {
        level: String,
        message: String,
    },
}

/// 异步联动回调产出的声明式变更集：回写前由表单调度器按版本号校验，防止过期响应覆盖更新输入。
#[derive(Clone, Debug, Default)]
pub struct FieldMutations {
    pub(crate) ops: Vec<FieldMutationOp>,
}

impl FieldMutations {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    pub fn set(mut self, path: impl Into<String>, value: impl Into<Value>) -> Self {
        self.ops.push(FieldMutationOp::Set {
            path: path.into(),
            value: value.into(),
            only_if_empty: false,
        });
        self
    }

    pub fn set_if_empty(mut self, path: impl Into<String>, value: impl Into<Value>) -> Self {
        self.ops.push(FieldMutationOp::Set {
            path: path.into(),
            value: value.into(),
            only_if_empty: true,
        });
        self
    }

    pub fn clear(self, path: impl Into<String>) -> Self {
        self.set(path, Value::String(String::new()))
    }

    pub fn set_sibling(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.ops.push(FieldMutationOp::SetSibling {
            name: name.into(),
            value: value.into(),
            only_if_empty: false,
        });
        self
    }

    pub fn set_sibling_if_empty(
        mut self,
        name: impl Into<String>,
        value: impl Into<Value>,
    ) -> Self {
        self.ops.push(FieldMutationOp::SetSibling {
            name: name.into(),
            value: value.into(),
            only_if_empty: true,
        });
        self
    }

    pub fn clear_sibling(self, name: impl Into<String>) -> Self {
        self.set_sibling(name, Value::String(String::new()))
    }

    /// 写入同行只读展示状态（自动补 `$` 前缀，不进提交面、不标脏）。
    pub fn set_sibling_hint(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.ops.push(FieldMutationOp::SetSiblingHint {
            name: ensure_display_key(&name.into()),
            value: value.into(),
        });
        self
    }

    pub fn clear_sibling_hint(self, name: impl Into<String>) -> Self {
        self.set_sibling_hint(name, Value::Null)
    }

    pub fn notify(mut self, level: impl Into<String>, message: impl Into<String>) -> Self {
        self.ops.push(FieldMutationOp::Notify {
            level: level.into(),
            message: message.into(),
        });
        self
    }
}
