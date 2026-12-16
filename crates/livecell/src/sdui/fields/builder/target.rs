//! Builder 块操作按钮的定位参数。

use crate::sdui::fields::{
    collection_located_params, render_collection_action_button, CollectionIcon,
};
use crate::sdui::{RenderSink, Size};
use serde_json::{json, Value};

/// 一块的定位信息。`$field.*` 带路径、下标与块身份，服务端按身份在应用时的合并视图里找块；自定义动作则需要 key 与 kind 才能自己找回记录。
pub(super) struct BlockTarget<'a> {
    /// 整组共用的集合目标 `BlockPlan::target`。
    pub(super) name: &'a str,
    pub(super) index: usize,
    pub(super) key: &'a str,
    pub(super) kind: &'a str,
    pub(super) identity: Option<Value>,
    pub(super) size: Size,
}

impl BlockTarget<'_> {
    pub(super) fn render_step(
        &self,
        action: &str,
        label: &str,
        direction: i8,
        sink: &mut RenderSink<'_>,
    ) {
        let params = if action.starts_with("$field.") {
            collection_located_params(
                self.name,
                self.index,
                vec![json!(direction)],
                self.identity.as_ref(),
            )
        } else {
            json!([self.index, self.key, self.kind, direction])
        };
        let icon = if direction < 0 {
            CollectionIcon::Up
        } else {
            CollectionIcon::Down
        };
        render_collection_action_button(label, icon, self.size, action, &params, sink);
    }

    pub(super) fn render_remove(&self, action: &str, label: &str, sink: &mut RenderSink<'_>) {
        let params = if action.starts_with("$field.") {
            collection_located_params(self.name, self.index, Vec::new(), self.identity.as_ref())
        } else {
            json!([self.index, self.key, self.kind, 0])
        };
        render_collection_action_button(
            label,
            CollectionIcon::Remove,
            self.size,
            action,
            &params,
            sink,
        );
    }

    /// 新增动作是 `$field.*` 时复制交给 `$field.duplicate`，副本取应用那一刻的块值，登记的字段里带 `kind`。
    pub(super) fn render_clone(&self, action: &str, label: &str, sink: &mut RenderSink<'_>) {
        if action.starts_with("$field.") {
            let params = collection_located_params(
                self.name,
                self.index,
                Vec::new(),
                self.identity.as_ref(),
            );
            render_collection_action_button(
                label,
                CollectionIcon::Clone,
                self.size,
                crate::sdui::FIELD_DUPLICATE,
                &params,
                sink,
            );
            return;
        }
        render_collection_action_button(
            label,
            CollectionIcon::Clone,
            self.size,
            action,
            &json!([self.index, self.key, self.kind]),
            sink,
        );
    }
}
