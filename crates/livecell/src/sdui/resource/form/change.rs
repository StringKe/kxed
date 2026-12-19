//! 表单字段的服务端值变化回调：将 `field:<path>` 与提升后的 `$field.*` 写入统一为结构化 `FieldChange`，
//! 仅在取值按提交语义真正变化时按注册顺序触发，且全部回调随 `FormState` 实例释放。

use super::{is_display_path, merged_current, same, FormState};
use crate::sdui::{ComponentEvent, EventCtx};
use crate::store::get_path;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(super) type WatcherFn = Box<dyn FnMut(&FieldChange, &mut FormChangeCtx<'_, '_>) + Send + Sync>;

pub(super) struct FieldWatcher {
    pub(super) field: Option<String>,
    pub(super) handler: WatcherFn,
}

/// 表单字段的服务端值变化快照。
#[derive(Clone, Debug, PartialEq)]
pub struct FieldChange {
    field: String,
    previous: Option<Value>,
    value: Value,
}

impl FieldChange {
    pub(super) fn new(field: String, previous: Option<Value>, value: Value) -> Self {
        Self {
            field,
            previous,
            value,
        }
    }

    /// 去掉 `field:` 与当前 `FormState` 作用域前缀后的规范字段路径（如 `"game"`、`"items.0.game"`）。
    pub fn field(&self) -> &str {
        &self.field
    }

    /// 这次写入落地前的展示值；此前不存在该键时为 `None`。
    pub fn previous(&self) -> Option<&Value> {
        self.previous.as_ref()
    }

    /// 本次写入落地后的新值。
    pub fn value(&self) -> &Value {
        &self.value
    }

    /// 按字符串读取新值；非字符串返回 `None`。
    pub fn as_str(&self) -> Option<&str> {
        self.value.as_str()
    }

    /// 按字符串读取写入前的旧值；缺席或非字符串返回 `None`。
    pub fn previous_str(&self) -> Option<&str> {
        self.previous.as_ref().and_then(Value::as_str)
    }

    /// 同一层级的兄弟字段路径：`lines.0.promoter` 的 `sibling("target_ref")` 是 `lines.0.target_ref`，顶层字段直接返回 `name`。
    pub fn sibling(&self, name: &str) -> String {
        match self.field.rsplit_once('.') {
            Some((parent, _)) => format!("{parent}.{name}"),
            None => name.to_string(),
        }
    }

    /// 新旧值按表单提交语义是否真正变化（缺席、`null`、空串与空数组视作同一空值）。
    pub fn is_changed(&self) -> bool {
        !same(self.previous.as_ref(), Some(&self.value))
    }
}

/// 字段变化回调里的服务端表单操作上下文：提供与 `FormEffect` 对齐的 `clear`、`clear_fields` 与 `set`，
/// 自动应用当前表单的 scope 并通过 `EventCtx::write_field` 写回 field store。
pub struct FormChangeCtx<'a, 'ctx> {
    scope: Option<&'a str>,
    initial: &'a Value,
    touched: &'a mut BTreeSet<String>,
    observed: &'a mut BTreeMap<String, Value>,
    pending_writes: &'a mut BTreeMap<String, Value>,
    ctx: &'a mut EventCtx<'ctx>,
}

impl<'a, 'ctx> FormChangeCtx<'a, 'ctx> {
    /// 清空目标字段（写回空串 `""`），与 `FormEffect::clear` 对齐。
    pub fn clear(&mut self, target: impl AsRef<str>) -> &mut Self {
        self.set(target, Value::String(String::new()))
    }

    /// 批量清空多个目标字段，与 `FormEffect::clear_fields` 对齐。
    pub fn clear_fields<I, S>(&mut self, targets: I) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        for target in targets {
            self.clear(target);
        }
        self
    }

    /// 将目标字段设为指定值，与 `FormEffect::set` 对齐；本条事件结束后立即写入 field store。
    /// 任一段以 `$` 开头的路径（如 `lines.0.$card`）是只读展示状态：渲染闭包能读到，不进提交面，也不算未保存。
    pub fn set(&mut self, target: impl AsRef<str>, value: impl Into<Value>) -> &mut Self {
        let target = target.as_ref();
        let value = value.into();
        let full_path = scoped_path(self.scope, target);
        if is_display_path(target) {
            self.ctx.write_field(full_path, value);
            return self;
        }
        self.touched.insert(target.to_owned());
        self.observed.insert(target.to_owned(), value.clone());
        self.pending_writes.insert(target.to_owned(), value.clone());
        self.ctx.write_field(full_path, value);
        self
    }

    /// 读取本表单内指定路径的当前值（叠加了本次事件及回调内先前的 `set`/`clear`）。
    pub fn get(&self, path: &str) -> Option<Value> {
        let current = self.current();
        get_path(&current, path).cloned()
    }

    /// 读取整份表单当前提交面（不含 `$` 命名空间，叠加了回调内先前的 `set`/`clear`）。
    pub fn current(&self) -> Value {
        merged_current(
            self.initial,
            self.scope,
            self.ctx.fields(),
            self.pending_writes,
        )
    }

    /// 访问底层 `EventCtx`，用于 `notify`、`add_error`、`viewer`、`procedures` 等。
    pub fn event(&mut self) -> &mut EventCtx<'ctx> {
        self.ctx
    }
}

impl FormState {
    /// 链式注册指定字段的服务端值变化回调；仅在值真正变化时按注册顺序触发，随本 `FormState` 销毁自动清理。
    pub fn on_change<F>(mut self, field: impl Into<String>, handler: F) -> Self
    where
        F: FnMut(&FieldChange, &mut FormChangeCtx<'_, '_>) + Send + Sync + 'static,
    {
        self.watch(field, handler);
        self
    }

    /// 链式注册任意普通字段的服务端值变化回调。
    pub fn on_any_change<F>(mut self, handler: F) -> Self
    where
        F: FnMut(&FieldChange, &mut FormChangeCtx<'_, '_>) + Send + Sync + 'static,
    {
        self.watch_any(handler);
        self
    }

    /// 向已有 `FormState` 追加指定字段的值变化回调（如在 `mount` 阶段登记）。
    pub fn watch<F>(&mut self, field: impl Into<String>, handler: F) -> &mut Self
    where
        F: FnMut(&FieldChange, &mut FormChangeCtx<'_, '_>) + Send + Sync + 'static,
    {
        self.watchers.push(FieldWatcher {
            field: Some(field.into()),
            handler: Box::new(handler),
        });
        self
    }

    /// 向已有 `FormState` 追加任意普通字段的值变化回调。
    pub fn watch_any<F>(&mut self, handler: F) -> &mut Self
    where
        F: FnMut(&FieldChange, &mut FormChangeCtx<'_, '_>) + Send + Sync + 'static,
    {
        self.watchers.push(FieldWatcher {
            field: None,
            handler: Box::new(handler),
        });
        self
    }

    /// 清除本表单注册的全部服务端变化回调并清空观测快照，供复用实例切换表单时显式解绑。
    pub fn clear_watchers(&mut self) {
        self.watchers.clear();
        self.observed.clear();
    }

    /// 为已认领的变化开一个回调上下文，供 Fly 资源页在 `handle_event` 之后异步执行 `ResourceContract::on_form_change`；结束后调 `settle_change`。
    #[cfg(feature = "fly")]
    pub(crate) fn change_ctx<'a, 'ctx>(
        &'a mut self,
        ctx: &'a mut EventCtx<'ctx>,
        pending_writes: &'a mut BTreeMap<String, Value>,
    ) -> FormChangeCtx<'a, 'ctx> {
        FormChangeCtx {
            scope: self.scope.as_deref(),
            initial: &self.initial,
            touched: &mut self.touched,
            observed: &mut self.observed,
            pending_writes,
            ctx,
        }
    }

    /// 回调上下文写完后按最新取值重算未保存状态。
    #[cfg(feature = "fly")]
    pub(crate) fn settle_change(
        &mut self,
        ctx: &EventCtx<'_>,
        pending_writes: &BTreeMap<String, Value>,
    ) {
        self.dirty = self.differs(ctx.fields(), pending_writes);
    }

    /// 认领一条字段更新并触发已注册的服务端变化回调，返回本次更新的 `FieldChange` 供组件继续清理或异步重算自身状态。
    /// 重复点选同一值时同样认领并返回 `Some(change)`（`change.is_changed() == false`），但不触发变化回调。
    pub fn handle_event(
        &mut self,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> Option<FieldChange> {
        self.dispatch_change(
            event,
            ctx,
            None::<fn(&FieldChange, &mut FormChangeCtx<'_, '_>)>,
        )
    }

    /// 认领一条字段更新并在值真正变化时依次执行已注册回调与本次内联回调；返回是否已由本表单认领。
    pub fn apply_with<F>(
        &mut self,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
        handler: F,
    ) -> bool
    where
        F: FnOnce(&FieldChange, &mut FormChangeCtx<'_, '_>),
    {
        self.dispatch_change(event, ctx, Some(handler)).is_some()
    }

    /// 按当前表单作用域清空指定字段（写回 `""`）并更新未保存状态，适合在 `handle_event` 后的异步流程中调用。
    pub fn clear_field(&mut self, target: impl AsRef<str>, ctx: &mut EventCtx<'_>) {
        self.set_field(target, Value::String(String::new()), ctx);
    }

    /// 按当前表单作用域写回指定字段并更新未保存状态。
    pub fn set_field(
        &mut self,
        target: impl AsRef<str>,
        value: impl Into<Value>,
        ctx: &mut EventCtx<'_>,
    ) {
        let target = target.as_ref();
        let value = value.into();
        let full_path = scoped_path(self.scope.as_deref(), target);
        self.touched.insert(target.to_owned());
        self.observed.insert(target.to_owned(), value.clone());
        let mut pending = BTreeMap::new();
        pending.insert(target.to_owned(), value.clone());
        ctx.write_field(full_path, value);
        self.dirty = self.differs(ctx.fields(), &pending);
    }

    fn dispatch_change<F>(
        &mut self,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
        inline: Option<F>,
    ) -> Option<FieldChange>
    where
        F: FnOnce(&FieldChange, &mut FormChangeCtx<'_, '_>),
    {
        let (path, value) = self.extract_update(event)?;
        let field = path.to_owned();
        let value = value.clone();
        let full_path = scoped_path(self.scope.as_deref(), &field);
        // 优先用 runtime 在写 store 前采样的展示值，重连与同消息前序 write_field 均不失准；
        // runtime 采样为 None 时回落初值，脱离 runtime 的单元测试回落本地观测缓存。
        let previous = match ctx.previous_field_value(&full_path) {
            Some(Some(val)) => Some(val.clone()),
            Some(None) => get_path(&self.initial, &field).cloned(),
            None => self
                .observed
                .get(&field)
                .cloned()
                .or_else(|| get_path(&self.initial, &field).cloned()),
        };
        let change = FieldChange::new(field.clone(), previous, value.clone());
        self.touched.insert(field.clone());
        self.observed.insert(field, value);
        let mut pending_writes = BTreeMap::new();
        if change.is_changed() {
            let Self {
                scope,
                initial,
                touched,
                observed,
                watchers,
                ..
            } = self;
            let mut change_ctx = FormChangeCtx {
                scope: scope.as_deref(),
                initial,
                touched,
                observed,
                pending_writes: &mut pending_writes,
                ctx,
            };
            for watcher in watchers.iter_mut() {
                if watcher
                    .field
                    .as_deref()
                    .is_none_or(|watched| watched == change.field())
                {
                    (watcher.handler)(&change, &mut change_ctx);
                }
            }
            if let Some(inline) = inline {
                inline(&change, &mut change_ctx);
            }
        }
        self.dirty = self.differs(ctx.fields(), &pending_writes);
        Some(change)
    }
}

pub(super) fn scoped_path(scope: Option<&str>, field: &str) -> String {
    match scope {
        Some(scope) => format!("{scope}.{field}"),
        None => field.to_owned(),
    }
}
