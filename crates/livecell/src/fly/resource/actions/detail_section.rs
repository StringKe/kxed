//! 放进详情页区块标题带的记录动作：放行、可见与弹窗绑定和页头同一套，只换位置。

use super::header_control::HeaderControl;
use super::{ActionScope, ActionState, ResourceAction};
use crate::sdui::schema::SectionActions;
use crate::sdui::{
    ClosureCtx, PositionDefault, RenderOperation, RenderSink, SchemaComponent, SchemaNode, Viewer,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

impl ResourceAction {
    /// 详情页上改放 `key` 相同的 `Section` 标题右侧，不进页头和页头的「More」，编辑页也不出现；列表行照旧。
    /// 分节可以在 `detail()`、`view_content` 或 `view_slots` 的正文槽位里，嵌套几层都行，要用 `Section::key` 写明键。
    /// 页面里没有这个分节时记 error 日志，动作排到正文末尾。只对 `ActionScope::Record` 有意义，其他范围调用直接 panic。
    #[must_use]
    pub fn in_detail_section(mut self, key: impl Into<String>) -> Self {
        assert!(
            self.scope == ActionScope::Record,
            "in_detail_section() only applies to ActionScope::Record actions, `{}` is {:?}",
            self.name,
            self.scope
        );
        self.detail_section = Some(key.into());
        self
    }
}

/// 没写变体与尺寸的按钮取页头按钮的默认外观。
struct SectionControl(HeaderControl);

impl SchemaComponent for SectionControl {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let ctx = ctx.at_position(PositionDefault::PAGE_HEADER);
        self.0.render_schema(&ctx, sink);
    }
}

impl ActionState {
    /// 这条记录上放行且可见的区块动作，按声明顺序分到各自的分节。
    pub(crate) fn section_actions(&self, id: &str, record: &Value) -> SectionActions {
        let mut placed = SectionActions::default();
        let projection = Arc::new(record.clone());
        self.with_eval_ctx(Some(record), |ctx| {
            for action in &self.actions {
                let Some(key) = &action.detail_section else {
                    continue;
                };
                let control = self.control(action, Some(id), ctx, Some(&projection), None);
                if let Some(control) = control {
                    placed.push(key, SchemaNode::component(SectionControl(control)));
                }
            }
        });
        placed
    }

    /// 页头与区块动作按同一个上下文判可见：值与 `record` 都读这条记录。
    pub(super) fn with_eval_ctx<T>(
        &self,
        record: Option<&Value>,
        run: impl FnOnce(&ClosureCtx<'_>) -> T,
    ) -> T {
        let (errors, empty) = (BTreeMap::new(), Value::Null);
        let viewer = self.viewer.clone().unwrap_or_else(Viewer::anonymous);
        let ctx = ClosureCtx::for_render(
            &errors,
            record.unwrap_or(&empty),
            &viewer,
            RenderOperation::Direct,
            false,
        );
        match record {
            Some(record) => run(&ctx.with_record(record)),
            None => run(&ctx),
        }
    }
}
