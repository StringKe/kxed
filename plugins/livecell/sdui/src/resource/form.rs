//! 表单页的服务端状态。`initial` 是装载时的取值，`edits` 是本进程收到的字段更新，
//! `rendered` 是最近一次渲染看到的合并态加上此后收到的更新。

//! 换进程重挂时浏览器把捕获的表单态回放进 field store，runtime 只把它并进渲染状态而不补发字段事件，
//! 因此提交面以渲染快照打底。只叠快照之后的更新：更早的更新已在快照里，而数组下标在增删、重排后
//! 会指向别的条目，整份旧数组叠上去会盖掉快照里新增或重排过的条目。

use crate::actions::{Button, Link};
use crate::schema::{Dehydrator, ElementKind, Schema, Validator};
use crate::{
    ComponentEvent, ComponentOperation, EventContext, Html, HtmlDiv, RenderContext,
    RenderOperation, SchemaRender, ToHtml,
};
use kxed_livecell::store::{apply_field_operation_with, merged_array, FieldApply};
use serde_json::{Map, Value};
use std::sync::Mutex;

pub struct FormState {
    scope: Option<String>,
    initial: Value,
    edits: Value,
    rendered: Mutex<Rendered>,
}

struct Rendered {
    snapshot: Value,
    pending: Value,
}

impl Rendered {
    fn of(snapshot: Value) -> Self {
        Self {
            snapshot,
            pending: object(),
        }
    }
}

impl FormState {
    pub fn new() -> Self {
        Self {
            scope: None,
            initial: object(),
            edits: object(),
            rendered: Mutex::new(Rendered::of(object())),
        }
    }

    /// modal 使用独立的顶层 store 键，提交时只取该作用域的字段。
    pub fn scoped(scope: impl Into<String>) -> Self {
        Self {
            scope: Some(scope.into()),
            ..Self::new()
        }
    }

    /// 用一份取值重置表单。装载记录与重挂后重新取回记录都走这里，本批次编辑同时作废。
    pub fn fill(&mut self, state: Value) {
        self.initial = state;
        self.edits = object();
        *self.snapshot() = Rendered::of(self.initial.clone());
    }

    /// 收一条字段更新。只接普通字段路径：`$table`、`$modal` 这类框架命名空间归各自组件管，
    /// 混进表单提交面会把表格状态一起写进数据库。
    pub fn apply(&mut self, event: &ComponentEvent) -> bool {
        let local;
        let event = match &self.scope {
            Some(scope) => {
                let Some(path) = event.target.strip_prefix(&format!("field:{scope}.")) else {
                    return false;
                };
                local = ComponentEvent {
                    target: format!("field:{path}"),
                    ..event.clone()
                };
                &local
            }
            None => event,
        };
        if !is_form_update(event) {
            return false;
        }
        // 下标写入先拷入底层的整份数组，否则只含一条的新数组会整块盖掉同一数组里的其余条目。
        let initial = &self.initial;
        let base = |edits: &Value, path: &str| merged_array(initial, edits, path).cloned();
        let written =
            apply_field_operation_with(&mut self.edits, event, &base) == FieldApply::Written;
        if written {
            let Rendered { snapshot, pending } =
                self.rendered.get_mut().expect("resource form snapshot");
            let snapshot = &*snapshot;
            let base = |store: &Value, path: &str| merged_array(snapshot, store, path).cloned();
            apply_field_operation_with(pending, event, &base);
        }
        written
    }

    /// 组件 state：初始值叠上本批次编辑。runtime 再把 field store 并到它上面。
    pub fn state(&self) -> Value {
        merge(self.initial.clone(), &self.edits)
    }

    /// 提交面的原始取值，未经 `Dehydrate` 管线。
    pub fn current(&self) -> Value {
        let rendered = self.snapshot();
        merge(rendered.snapshot.clone(), &rendered.pending)
    }

    /// 记住本次渲染看到的合并态。页面在 `render` 里调用一次，重挂后的第一次渲染
    /// 因此把浏览器回放的表单态收进服务端。
    pub fn capture(&self, context: &RenderContext<'_>) {
        if let Some(state) = context.schema_state() {
            let snapshot = match &self.scope {
                Some(scope) => state.get(scope).cloned().unwrap_or_else(object),
                None => Value::Object(
                    state
                        .as_object()
                        .into_iter()
                        .flatten()
                        .filter(|(name, _)| !name.starts_with('$'))
                        .map(|(name, value)| (name.clone(), value.clone()))
                        .collect(),
                ),
            };
            *self.snapshot() = Rendered::of(snapshot);
        }
    }

    /// 本进程收到过字段更新。
    pub fn is_dirty(&self) -> bool {
        self.edits
            .as_object()
            .is_some_and(|edits| !edits.is_empty())
    }

    /// 校验并产出提交面。校验失败时错误已经写进事件上下文，返回 `None`。
    pub fn submit(
        &self,
        validator: &Validator,
        dehydrator: &Dehydrator,
        context: &mut EventContext<'_>,
    ) -> Option<Value> {
        let state = self.current();
        let errors = validator.run_as(&state, context.viewer(), RenderOperation::Event);
        let valid = errors.is_empty();
        for (field, messages) in errors {
            let path = self
                .scope
                .as_ref()
                .map_or_else(|| field.clone(), |scope| format!("{scope}.{field}"));
            for message in messages {
                context.invalidate(path.clone(), message);
            }
        }
        if !valid {
            return None;
        }
        Some(dehydrator.apply_as(&state, context.viewer(), RenderOperation::Event))
    }

    fn snapshot(&self) -> std::sync::MutexGuard<'_, Rendered> {
        self.rendered.lock().expect("resource form snapshot")
    }
}

impl Default for FormState {
    fn default() -> Self {
        Self::new()
    }
}

/// 动作由应用层提供，使通用表单不依赖 Resource 的事件名称与保存流程。
pub fn render_form(
    context: &RenderContext<'_>,
    schema: Schema,
    submit: Button,
    cancel: Option<Link>,
) -> Html {
    let mut actions = Schema::new().component(submit);
    if let Some(cancel) = cancel {
        actions = actions.component(cancel);
    }
    HtmlDiv::new()
        .class(ElementKind::RESOURCE_FORM.default_classes())
        .child(context.render(schema))
        .child(
            HtmlDiv::new()
                .class(ElementKind::RESOURCE_FORM_ACTIONS.default_classes())
                .child(context.render(actions)),
        )
        .to_html()
}

fn is_form_update(event: &ComponentEvent) -> bool {
    matches!(event.operation, ComponentOperation::Update { .. })
        && event
            .target
            .strip_prefix("field:")
            .is_some_and(|path| !path.starts_with('$'))
}

fn object() -> Value {
    Value::Object(Map::new())
}

/// 逐层合并：右侧覆盖左侧的同名标量，对象继续下潜。浅合并会让 `profile.name` 的一次编辑
/// 把 `profile` 里的其余字段整块抹掉。
fn merge(base: Value, overlay: &Value) -> Value {
    let (Value::Object(mut left), Value::Object(right)) = (base, overlay) else {
        return overlay.clone();
    };
    for (key, value) in right {
        match left.get_mut(key) {
            Some(slot) => {
                let merged = merge(slot.take(), value);
                *slot = merged;
            }
            None => {
                left.insert(key.clone(), value.clone());
            }
        }
    }
    Value::Object(left)
}
