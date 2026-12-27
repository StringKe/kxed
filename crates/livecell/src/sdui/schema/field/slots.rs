//! 字段内容槽位与栅格跨列：八个内容槽支持文本、组件、Action、自定义视图与闭包组合，留在 `ClosureCtx` 中参与渲染与派生收集。

use crate::sdui::RenderSink;
use crate::sdui::schema::{Closure, ClosureCtx, SchemaSlot};

/// label 与控件周围的八个内容槽。渲染顺序是 above_label -> before_label -> label -> after_label -> below_label -> above_content -> before_content -> control -> after_content -> below_content。
#[derive(Clone, Default)]
pub struct FieldSlots {
    pub above_label: Option<SchemaSlot>,
    pub before_label: Option<SchemaSlot>,
    pub after_label: Option<SchemaSlot>,
    pub below_label: Option<SchemaSlot>,
    pub above_content: Option<SchemaSlot>,
    pub before_content: Option<SchemaSlot>,
    pub after_content: Option<SchemaSlot>,
    pub below_content: Option<SchemaSlot>,
}

impl FieldSlots {
    pub(crate) fn is_empty(&self) -> bool {
        self.above_label.is_none()
            && self.before_label.is_none()
            && self.after_label.is_none()
            && self.below_label.is_none()
            && self.above_content.is_none()
            && self.before_content.is_none()
            && self.after_content.is_none()
            && self.below_content.is_none()
    }

    /// 收集模式下依次穿透全部非空槽位，确保槽位内的嵌套字段、Action、资产与联动定义完整进入收集器。
    pub(crate) fn render_all(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        for slot in [
            &self.above_label,
            &self.before_label,
            &self.after_label,
            &self.below_label,
            &self.above_content,
            &self.before_content,
            &self.after_content,
            &self.below_content,
        ]
        .into_iter()
        .flatten()
        {
            slot.render(ctx, sink);
        }
    }
}

/// 字段在栅格里占的列数，写成 wrapper 的 `--kxed-span*` 自定义属性。断点变体缺省时由 CSS 继承上一档，Rust 侧不做回填。`full` 为真时写成 `--kxed-span-full:1 / -1`，在任意父列数与断点下占满整行。
#[derive(Clone, Default)]
pub struct ColumnSpan {
    pub base: Option<Closure<u16>>,
    pub small: Option<Closure<u16>>,
    pub medium: Option<Closure<u16>>,
    pub large: Option<Closure<u16>>,
    pub full: Option<Closure<bool>>,
}

impl ColumnSpan {
    /// 是否在当前渲染上下文下占满父级整行。
    pub fn is_full(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.full.as_ref().is_some_and(|full| full.get(ctx))
    }

    /// 写过数值跨列时，是否有任一档不止一列；一档都没写时返回 None，由字段类型决定默认宽度。
    pub(crate) fn wide(&self, ctx: &ClosureCtx<'_>) -> Option<bool> {
        [&self.base, &self.small, &self.medium, &self.large]
            .into_iter()
            .flatten()
            .map(|span| span.get(ctx) >= 2)
            .reduce(|any, step| any || step)
    }

    /// 求值成一段 inline style 声明，全部断点缺省时返回 None，wrapper 因此不写 style 属性。
    pub fn style(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        if self.is_full(ctx) {
            return Some("--kxed-span-full:1 / -1".to_owned());
        }
        let declarations: Vec<String> = [
            ("--kxed-span", self.base.as_ref()),
            ("--kxed-span-sm", self.small.as_ref()),
            ("--kxed-span-md", self.medium.as_ref()),
            ("--kxed-span-lg", self.large.as_ref()),
        ]
        .into_iter()
        .filter_map(|(property, span)| span.map(|span| format!("{property}:{}", span.get(ctx))))
        .collect();
        (!declarations.is_empty()).then(|| declarations.join(";"))
    }
}
