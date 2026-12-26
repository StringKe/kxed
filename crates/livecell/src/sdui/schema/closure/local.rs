//! 选择类本地字段提名与读取路径登记：由渲染期收集，算出无服务端联动的字段清单。

use super::{ClosureCtx, Condition, Field};
use crate::sdui::AttrBag;

impl<'a> ClosureCtx<'a> {
    /// 外层容器（如 `Section::body_visible_when`、`Stack::visible_when`）向子树传递业务可见条件。
    pub(crate) const fn with_condition<'b>(&'b self, condition: &'b Condition) -> ClosureCtx<'b> {
        let mut ctx: ClosureCtx<'b> = *self;
        ctx.inherited_condition = Some(condition);
        ctx
    }

    pub(crate) const fn inherited_condition(&self) -> Option<&'a Condition> {
        self.inherited_condition
    }

    pub(crate) const fn with_local_choices(mut self, local: bool) -> Self {
        self.local_choices = local;
        self
    }

    /// 选择类控件渲染时提名自己：没有别处读它的值，选中就只留在浏览器里，随下一次动作送达。
    /// 字段正显示服务端校验错误时不提名，改值照旧通知服务端，错误才会随回执消失。
    pub(crate) fn offer_local_choice(&self, field: &Field, name: &str, control: &AttrBag) {
        let handles_events = control
            .entries()
            .iter()
            .any(|(attr, _)| attr.starts_with("data-livecell-on-"));
        if self.local_choices
            && field.live.is_none()
            && !handles_events
            && self.validation_error(name).is_none()
        {
            crate::sdui::store::local::offer(&self.item_path(name));
        }
    }

    /// 记录根上的读取与页面字段无关，不登记。
    pub(crate) fn track(&self, path: &str) {
        if self.has_record_root {
            return;
        }
        crate::sdui::store::local::read(|| {
            if path.is_empty() {
                String::new()
            } else {
                self.item_path(&self.qualify(path))
            }
        });
    }
}
