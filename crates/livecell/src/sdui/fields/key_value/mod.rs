//! KeyValue 字段：一张键值表。store 里是 `{key, value, id}` 的对象数组，键列与值列各绑一个 `field:<name>.<index>.<key|value>` 目标。

mod render;
#[cfg(test)]
mod tests;

use crate::sdui::schema::{
    field::Field, field_api::field_builders, Closure, ClosureCtx, ElementKind, IntoClosure,
};

#[derive(Clone)]
pub struct KeyValueEntry {
    pub(super) key: Closure<String>,
    pub(super) value: Closure<String>,
}

impl KeyValueEntry {
    pub fn new(key: impl IntoClosure<String>, value: impl IntoClosure<String>) -> Self {
        Self {
            key: key.into_closure(),
            value: value.into_closure(),
        }
    }
}

pub struct KeyValue {
    pub(super) field: Field,
    entries: Vec<KeyValueEntry>,
    entries_resolver: Closure<Vec<KeyValueEntry>>,
    key_placeholder: Closure<String>,
    value_placeholder: Closure<String>,
    key_label: Option<Closure<String>>,
    value_label: Option<Closure<String>>,
    add_action: Option<Closure<String>>,
    delete_action: Option<Closure<String>>,
    reorder_action: Option<Closure<String>>,
    add_label: Closure<String>,
    editable_keys: Closure<bool>,
    reorderable: Closure<bool>,
}

impl KeyValue {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: super::collection_field(name, ElementKind::KEY_VALUE),
            entries: Vec::new(),
            entries_resolver: Closure::value(Vec::new()),
            key_placeholder: crate::sdui::i18n::msg("sdui-key-value-key"),
            value_placeholder: crate::sdui::i18n::msg("sdui-key-value-value"),
            key_label: None,
            value_label: None,
            add_action: None,
            delete_action: None,
            reorder_action: None,
            add_label: crate::sdui::i18n::msg("sdui-key-value-add"),
            editable_keys: Closure::value(true),
            reorderable: Closure::value(false),
        }
    }

    pub fn entries(mut self, entries: impl IntoIterator<Item = KeyValueEntry>) -> Self {
        self.entries.extend(entries);
        self
    }

    pub fn entries_with(
        mut self,
        entries: impl Fn(&ClosureCtx<'_>) -> Vec<KeyValueEntry> + Send + Sync + 'static,
    ) -> Self {
        self.entries_resolver = Closure::new(entries);
        self
    }

    pub fn key_placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.key_placeholder = placeholder.into_closure();
        self
    }

    pub fn value_placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.value_placeholder = placeholder.into_closure();
        self
    }

    /// 键列表头。声明任一表头就会渲染整行表头，另一列缺席时留空占位保持列对齐。
    pub fn key_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.key_label = Some(label.into_closure());
        self
    }

    pub fn value_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.value_label = Some(label.into_closure());
        self
    }

    /// 键输入框只读，值仍可编辑，两列都照常提交。它不是服务端边界：提交面里没有可信原值，浏览器改写或增删的键照样提交，固定键要在 service 里按记录原值复核。
    pub fn without_key_editing(self) -> Self {
        self.without_key_editing_if(true)
    }

    pub fn without_key_editing_if(mut self, off: impl IntoClosure<bool>) -> Self {
        let off = off.into_closure();
        self.editable_keys = Closure::new(move |ctx| !off.get(ctx));
        self
    }

    pub fn reorderable(self) -> Self {
        self.reorderable_if(true)
    }

    pub fn reorderable_if(mut self, reorderable: impl IntoClosure<bool>) -> Self {
        self.reorderable = reorderable.into_closure();
        self
    }

    pub fn add_action(mut self, action: impl IntoClosure<String>) -> Self {
        self.add_action = Some(action.into_closure());
        self
    }

    pub fn delete_action(mut self, action: impl IntoClosure<String>) -> Self {
        self.delete_action = Some(action.into_closure());
        self
    }

    pub fn reorder_action(mut self, action: impl IntoClosure<String>) -> Self {
        self.reorder_action = Some(action.into_closure());
        self
    }

    pub fn add_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.add_label = label.into_closure();
        self
    }

    /// `add_label` 的同义入口，两者写同一个槽位。
    pub fn add_action_label(self, label: impl IntoClosure<String>) -> Self {
        self.add_label(label)
    }

    pub(super) fn declared_entries(&self, ctx: &ClosureCtx<'_>) -> Vec<KeyValueEntry> {
        let mut entries = self.entries.clone();
        entries.extend(self.entries_resolver.get(ctx));
        entries
    }

    pub(super) fn row_plan(&self, ctx: &ClosureCtx<'_>, count: usize) -> RowPlan {
        let interactive = self.field.is_interactive(ctx);
        let key_placeholder = self.key_placeholder.get(ctx);
        let value_placeholder = self.value_placeholder.get(ctx);
        let key_aria_label = self
            .key_label
            .as_ref()
            .map(|label| label.get(ctx))
            .filter(|text| !text.trim().is_empty())
            .unwrap_or_else(|| key_placeholder.clone());
        let value_aria_label = self
            .value_label
            .as_ref()
            .map(|label| label.get(ctx))
            .filter(|text| !text.trim().is_empty())
            .unwrap_or_else(|| value_placeholder.clone());
        RowPlan {
            count,
            interactive,
            editable_keys: self.editable_keys.get(ctx),
            reorderable: interactive && self.reorderable.get(ctx),
            key_placeholder,
            value_placeholder,
            key_aria_label,
            value_aria_label,
        }
    }

    pub(super) fn headings(&self, ctx: &ClosureCtx<'_>) -> Option<(String, String)> {
        let key = self.key_label.as_ref().map(|label| label.get(ctx));
        let value = self.value_label.as_ref().map(|label| label.get(ctx));
        match (key, value) {
            (None, None) => None,
            (key, value) => Some((key.unwrap_or_default(), value.unwrap_or_default())),
        }
    }

    pub(super) fn add_name(&self, ctx: &ClosureCtx<'_>) -> String {
        resolve(&self.add_action, crate::sdui::FIELD_ADD, ctx)
    }

    pub(super) fn delete_name(&self, ctx: &ClosureCtx<'_>) -> String {
        resolve(&self.delete_action, crate::sdui::FIELD_REMOVE, ctx)
    }

    pub(super) fn reorder_name(&self, ctx: &ClosureCtx<'_>) -> String {
        resolve(&self.reorder_action, crate::sdui::FIELD_REORDER, ctx)
    }

    pub(super) fn add_text(&self, ctx: &ClosureCtx<'_>) -> String {
        self.add_label.get(ctx)
    }
}

/// 一次渲染里每行的形态。placeholder 与只读判定在这里求值一次，不必逐行重算。
pub(super) struct RowPlan {
    pub count: usize,
    /// 字段禁用或只读时为假：不出新增、删除与排序按钮，输入框随字段带 disabled 或 readonly。
    pub interactive: bool,
    pub editable_keys: bool,
    pub reorderable: bool,
    pub key_placeholder: String,
    pub value_placeholder: String,
    pub key_aria_label: String,
    pub value_aria_label: String,
}

fn resolve(action: &Option<Closure<String>>, default: &str, ctx: &ClosureCtx<'_>) -> String {
    action
        .as_ref()
        .map_or_else(|| default.to_string(), |action| action.get(ctx))
}

field_builders!(KeyValue);
