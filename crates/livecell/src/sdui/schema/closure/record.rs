//! 动作所属记录：Fly 列表行、详情页与编辑页页头把记录投影挂在上下文上，供动作与行内弹窗读取。

use super::ClosureCtx;
use crate::sdui::schema::SectionActions;
use serde_json::Value;

impl<'a> ClosureCtx<'a> {
    #[cfg(feature = "fly")]
    pub(crate) const fn with_section_actions(
        mut self,
        actions: Option<&'a SectionActions>,
    ) -> Self {
        self.section_actions = actions;
        self
    }

    pub(in crate::sdui::schema) const fn placed_actions(&self) -> Option<&'a SectionActions> {
        self.section_actions
    }

    /// 动作所属那条记录的投影，只读：Fly 列表行、详情页与编辑页页头的 Record 动作（含弹窗里的字段）可读，其余为 `None`。
    /// 弹窗字段值仍从 `get` 读自己的作用域，记录只走这里，同名字段不会被记录值顶替。
    pub const fn record(&self) -> Option<&'a Value> {
        self.record
    }

    pub(crate) const fn with_record(mut self, record: &'a Value) -> Self {
        self.record = Some(record);
        self
    }

    pub(crate) const fn schema_state(&self) -> Option<&'a Value> {
        self.schema_state
    }

    pub(crate) fn with_schema_state<'b>(&'b self, state: &'b Value) -> ClosureCtx<'b> {
        let mut ctx: ClosureCtx<'b> = *self;
        ctx.schema_state = Some(state);
        ctx
    }

    /// 检查未合并声明默认值前的原始 `schema_state` 或回退 `record` 中是否已有数组，与 [`Self::get`] 共用同一套作用域与回退查找。
    pub(crate) fn has_raw_array(&self, path: &str) -> bool {
        self.lookup_in(self.raw_schema_state, path)
            .is_some_and(Value::is_array)
    }

    pub(super) fn lookup_in(&self, state: Option<&'a Value>, path: &str) -> Option<&'a Value> {
        if path.is_empty() {
            return state;
        }
        let target = self.qualify(path);
        if let Some(value) = state.and_then(|root| super::lookup(root, &target)) {
            return Some(value);
        }
        if self.record_fallback && !self.scope.is_empty() {
            let rel = target
                .strip_prefix(self.scope)
                .and_then(|rest| rest.strip_prefix('.'))?;
            return super::lookup(self.record?, rel);
        }
        None
    }

    pub(crate) const fn defaults_merged(&self) -> bool {
        self.defaults_merged
    }

    pub(crate) const fn with_defaults_merged(mut self) -> Self {
        self.defaults_merged = true;
        self
    }

    pub(crate) const fn is_shaping(&self) -> bool {
        self.shape.is_some()
    }

    /// 以整条记录为求值根派生上下文：表格按行渲染时，列闭包的路径要相对记录本身，而不是 schema state。scope 是 schema state 的路径前缀，换根后不指向记录内部，保留它只会命中记录里的同名子对象。
    pub const fn for_record<'b>(&'b self, record: &'b Value) -> ClosureCtx<'b> {
        let mut ctx: ClosureCtx<'b> = *self;
        ctx.scope = "";
        ctx.schema_state = Some(record);
        ctx.raw_schema_state = Some(record);
        ctx.has_record_root = true;
        ctx.defaults_merged = false;
        ctx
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
        self.record
            .or_else(|| self.has_record_root.then_some(self.schema_state?))
    }
}
