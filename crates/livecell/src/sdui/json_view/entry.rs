//! JSON 详情 entry：把记录里的一个对象或数组渲染成只读树，与其他 entry 共用 `<dl>` 外壳，与代码块同一张带「JSON」语言标签与复制键的纸面。

use super::JsonView;
use super::render::render_json_in;
use crate::sdui::RenderSink;
use crate::sdui::infolist::{
    Entry, InfolistEntry, PreparedEntry, entry_builders, write_copy_button, write_language,
};
use crate::sdui::schema::{Closure, ElementKind};

/// 缺省带整块复制键，复制紧凑 JSON 原文；不要时写 `copyable_if(false)`。
pub struct JsonEntry {
    entry: Entry,
    view: Option<JsonView>,
}

impl JsonEntry {
    pub fn make(name: impl Into<String>) -> Self {
        let mut entry = Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE);
        entry.copyable = Closure::value(true);
        Self { entry, view: None }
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

    fn has_own_copy_button(&self) -> bool {
        true
    }

    fn value(&self, prepared: &PreparedEntry<'_>, sink: &mut RenderSink<'_>) {
        let Some(value) = prepared.resolved() else {
            prepared.placeholder(sink);
            return;
        };
        let copyable = prepared.entry().copyable.get(prepared.ctx());
        let body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            write_language("JSON", s);
            match &self.view {
                Some(view) => render_json_in(&value, view, prepared.ctx(), s),
                // 缺省时树与 `<dt>` 同名，读屏软件听到的名字与看到的 label 一致。
                None => render_json_in(
                    &value,
                    &JsonView::make().label(self.entry.label_text(prepared.ctx())),
                    prepared.ctx(),
                    s,
                ),
            }
            if copyable {
                write_copy_button(prepared, s);
            }
        });
        sink.render(crate::view! {
            <div class="kxed-infolist-code-box">{&body}</div>
        });
    }
}

entry_builders!(JsonEntry);
