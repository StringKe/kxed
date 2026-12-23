//! 动作所属记录：Fly 列表行、详情页与编辑页页头把记录投影挂在上下文上，供动作与行内弹窗读取。

use super::ClosureCtx;
use serde_json::Value;

impl<'a> ClosureCtx<'a> {
    /// 动作所属那条记录的投影，只读：Fly 列表行、详情页与编辑页页头的 Record 动作（含弹窗里的字段）可读，其余为 `None`。
    /// 弹窗字段值仍从 `get` 读自己的作用域，记录只走这里，同名字段不会被记录值顶替。
    pub const fn record(&self) -> Option<&'a Value> {
        self.record
    }

    pub(crate) const fn with_record(mut self, record: &'a Value) -> Self {
        self.record = Some(record);
        self
    }

    /// 页头的 Record 动作与列表行同一求值根：`get` 与 `record` 都读这条记录，弹窗字段仍经 `for_page_scope` 读页面 store。
    pub(crate) const fn for_action_record<'b>(&'b self, record: &'b Value) -> ClosureCtx<'b> {
        self.for_record(record).with_record(record)
    }

    pub(crate) const fn with_record_fallback(mut self) -> Self {
        self.record_fallback = true;
        self
    }

    /// 供行内弹窗回填提取当前记录：优先读显式 `record`，其次识别 `for_record` 派生的异源记录根。
    pub(crate) fn row_record(&self) -> Option<&'a Value> {
        self.record.or_else(|| {
            let state = self.schema_state?;
            let distinct = self
                .page_state
                .is_none_or(|page| !std::ptr::eq(state, page));
            distinct.then_some(state)
        })
    }
}
