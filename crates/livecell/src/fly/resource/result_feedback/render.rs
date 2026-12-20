//! Fly Resource 页面持有的操作结果提示列表与渲染输出。

use super::{FeedbackEntry, ResourceFeedbackStore};
use crate::sdui::{stylesheet, RenderCtx, RenderSink, SchemaRender, Viewer};
use kxed_view::view;
use serde_json::Value;

/// 单个 Resource 页面实例持有的常驻操作结果提示，生命周期绑定到该页实例直到关闭或下一次写操作。
#[derive(Default)]
pub(crate) struct PageFeedback {
    entries: Vec<FeedbackEntry>,
}

impl PageFeedback {
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }

    /// 清除本页旧提示，再按当前 `viewer` 从存储中取出本次操作的新提示；返回是否取到新提示。
    pub(crate) fn replace_taken(
        &mut self,
        store: Option<&ResourceFeedbackStore>,
        viewer: &Viewer,
        dismiss_action: &str,
    ) -> bool {
        self.entries.clear();
        self.push_taken(store, viewer, dismiss_action)
    }

    /// 保留本页已有提示并追加从存储取出的新提示（如导航带入的提示与 `mount_form` 警告共存）；返回是否取到。
    pub(crate) fn push_taken(
        &mut self,
        store: Option<&ResourceFeedbackStore>,
        viewer: &Viewer,
        dismiss_action: &str,
    ) -> bool {
        let Some(mut entry) = store.and_then(|store| store.take_entry(viewer)) else {
            return false;
        };
        let params = format!("[{}]", entry.id);
        entry
            .alert
            .ensure_close_action(dismiss_action.to_owned(), Some(params));
        self.entries.push(entry);
        true
    }

    /// 仅当存储里存在本次事件新写入的提示时才替换本页提示（用于 `on_form_change` 等局部更新）。
    pub(crate) fn replace_if_taken(
        &mut self,
        store: Option<&ResourceFeedbackStore>,
        viewer: &Viewer,
        dismiss_action: &str,
    ) -> bool {
        let Some(mut entry) = store.and_then(|store| store.take_entry(viewer)) else {
            return false;
        };
        let params = format!("[{}]", entry.id);
        entry
            .alert
            .ensure_close_action(dismiss_action.to_owned(), Some(params));
        self.entries.clear();
        self.entries.push(entry);
        true
    }

    /// 按关闭回调参数移除指定编号的提示；无参数时清空本页全部提示。
    pub(crate) fn dismiss(&mut self, params: &[Value]) {
        if let Some(id) = params.first().and_then(Value::as_u64) {
            self.entries.retain(|entry| entry.id != id);
        } else {
            self.entries.clear();
        }
    }

    /// 渲染本页全部操作结果提示；没有提示时不写入任何节点。
    pub(crate) fn render(&self, ctx: &RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        if self.entries.is_empty() {
            return;
        }
        let last_id = self
            .entries
            .last()
            .map(|entry| entry.id.to_string())
            .unwrap_or_default();
        let region = view! {
            <div
                class="kxed-resource-feedback"
                data-kxed-resource-feedback="true"
                data-kxed-feedback-id={last_id.as_str()}
            >
                @for entry in &self.entries {
                    @let key = format!("kxed-resource-feedback-{}", entry.id);
                    <div data-livecell-key={key.as_str()}>
                        {ctx.render_ref(&entry.alert)}
                    </div>
                }
            </div>
        };
        sink.render((
            stylesheet(crate::sdui::style!(file: "assets/resource.css")),
            region,
        ));
    }
}
