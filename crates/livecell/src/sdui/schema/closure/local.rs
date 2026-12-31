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

    /// 只会置上不会撤掉：里层没有图标的分节不改变外层的结论。
    pub(crate) const fn under_section_icon_if(mut self, icon: bool) -> Self {
        self.under_section_icon |= icon;
        self
    }

    pub(crate) const fn under_section_icon(&self) -> bool {
        self.under_section_icon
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
            && !field.reactivity.has_hooks()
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

    /// 登记 `depends_on` 声明的上游依赖路径：以 `/` 开头时按表单顶层路径登记，否则按当前作用域（含 Repeater 行）解析。
    pub(crate) fn track_dependency(&self, dep: &str) {
        if self.has_record_root || dep.is_empty() {
            return;
        }
        if let Some(root_path) = dep.strip_prefix('/') {
            if !root_path.is_empty() {
                crate::sdui::store::local::read(|| self.item_path(root_path));
            }
        } else {
            self.track(dep);
        }
    }
}
