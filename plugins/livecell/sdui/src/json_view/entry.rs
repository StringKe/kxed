//! JSON 详情 entry：把记录里的一个对象或数组渲染成只读树，与其他 entry 共用 `<dl>` 外壳。

use super::{render_json, JsonView};
use crate::infolist::{entry_builders, Entry, InfolistEntry, PreparedEntry};
use crate::schema::ElementKind;
use crate::Html;

pub struct JsonEntry {
    entry: Entry,
    view: Option<JsonView>,
}

impl JsonEntry {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            entry: Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE),
            view: None,
        }
    }

    /// 换掉截断预算与文案，树的无障碍名也改用这里的 `label`。
    pub fn view(mut self, view: JsonView) -> Self {
        self.view = Some(view);
        self
    }
}

impl InfolistEntry for JsonEntry {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn value(&self, prepared: &PreparedEntry<'_>) -> Html {
        let Some(value) = prepared.resolved() else {
            return prepared.placeholder();
        };
        match &self.view {
            Some(view) => render_json(&value, &view.with_resolved_labels(prepared.ctx())),
            // 缺省时树与 `<dt>` 同名，读屏软件听到的名字与看到的 label 一致。
            None => render_json(
                &value,
                &JsonView::make()
                    .label(self.entry.label_text(prepared.ctx()))
                    .with_resolved_labels(prepared.ctx()),
            ),
        }
    }
}

entry_builders!(JsonEntry);
