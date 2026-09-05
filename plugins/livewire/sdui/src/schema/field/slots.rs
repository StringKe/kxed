//! 字段内容槽位与栅格跨列：两者都是 chrome 排版数据，不参与取值与校验。

use crate::schema::{Closure, ClosureCtx};
use crate::Html;

/// label 与控件周围的八个内容槽。渲染顺序是
/// above_label -> before_label -> label -> after_label -> below_label ->
/// above_content -> before_content -> control -> after_content -> below_content。
#[derive(Clone, Default)]
pub struct FieldSlots {
    pub above_label: Option<Closure<Html>>,
    pub before_label: Option<Closure<Html>>,
    pub after_label: Option<Closure<Html>>,
    pub below_label: Option<Closure<Html>>,
    pub above_content: Option<Closure<Html>>,
    pub before_content: Option<Closure<Html>>,
    pub after_content: Option<Closure<Html>>,
    pub below_content: Option<Closure<Html>>,
}

/// 字段在栅格里占的列数，写成 wrapper 的 `--kxed-span*` 自定义属性。
/// 断点变体缺省时由 CSS 继承上一档，Rust 侧不做回填。
#[derive(Clone, Default)]
pub struct ColumnSpan {
    pub base: Option<Closure<u16>>,
    pub small: Option<Closure<u16>>,
    pub medium: Option<Closure<u16>>,
    pub large: Option<Closure<u16>>,
}

impl ColumnSpan {
    /// 求值成一段 inline style 声明，全部断点缺省时返回 None，wrapper 因此不写 style 属性。
    pub fn style(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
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
