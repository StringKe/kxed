//! 布局组件共用的栅格接线与标识符规整。服务端只写 `--kxed-cols*` 与 `--kxed-span*` 变量，48rem / 62rem / 75rem 三档断点在 layout.css 里由 `@media` 与 `@container kxed` 同时消费，组件因此不必知道自己被放进多宽的位置，也不存在第二套断点机制。

use crate::sdui::RenderSink;
use crate::sdui::schema::{Closure, ClosureCtx, ColumnSpan, Condition, SchemaNode, SchemaSource};

/// 栅格列数的四档取值。缺省的档由 CSS 沿断点链向上一档取值，Rust 侧不做回填。
#[derive(Clone, Default)]
pub struct GridColumns {
    pub base: Option<Closure<u8>>,
    pub small: Option<Closure<u8>>,
    pub medium: Option<Closure<u8>>,
    pub large: Option<Closure<u8>>,
}

impl GridColumns {
    /// 求值成 `--kxed-cols*` 声明。零列在栅格里没有意义，一律抬到 1。
    pub fn declarations(&self, ctx: &ClosureCtx<'_>) -> Vec<String> {
        [
            ("--kxed-cols", self.base.as_ref()),
            ("--kxed-cols-sm", self.small.as_ref()),
            ("--kxed-cols-md", self.medium.as_ref()),
            ("--kxed-cols-lg", self.large.as_ref()),
        ]
        .into_iter()
        .filter_map(|(property, columns)| {
            columns.map(|columns| format!("{property}:{}", columns.get(ctx).max(1)))
        })
        .collect()
    }
}

/// 跨列声明。`ColumnSpan::style` 已经把四档合成一段，这里只是把它接进声明列表。
pub(crate) fn span_declarations(span: &ColumnSpan, ctx: &ClosureCtx<'_>) -> Vec<String> {
    span.style(ctx).into_iter().collect()
}

/// 把若干 inline 声明合成 style 属性值。全部缺省时返回 None，元素因此不写 style 属性。
pub(crate) fn style_attribute(declarations: Vec<String>) -> Option<String> {
    (!declarations.is_empty()).then(|| declarations.join(";"))
}

/// 布局层自己的样式表。engine 的基础样式里没有分节折叠壳、页签链接、向导步骤条与熔接控件层，用到这些形态的组件按需带上它；`Assets` 按内容哈希去重，多个组件同时带也只发一份。
pub(crate) fn layouts_style() -> crate::sdui::Style {
    crate::sdui::style!(file: "assets/layouts.css")
}

/// 把任意名字规整成 URL、field path 与 DOM id 三处都安全的标识符。规整后只剩字母、数字、`-` 与 `_`，因此它嵌进 Alpine 表达式的字符串字面量时也不需要再转义。
pub(crate) fn token(value: &str, fallback: &'static str) -> String {
    let token: String = value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect();
    if token.is_empty() {
        fallback.to_string()
    } else {
        token
    }
}

/// store 路径段：纯数字会被 store 当成数组下标，因此补 `_` 前缀。
pub(super) fn state_segment(raw: &str, fallback: &'static str) -> String {
    let segment = token(raw, fallback);
    if segment.bytes().all(|byte| byte.is_ascii_digit()) {
        format!("_{segment}")
    } else {
        segment
    }
}

pub(super) fn effective_condition(
    ctx: &ClosureCtx<'_>,
    own: Option<&Condition>,
) -> Option<Condition> {
    match (ctx.inherited_condition(), own) {
        (Some(parent), Some(own)) => Some(parent.clone().and(own.clone())),
        (Some(parent), None) => Some(parent.clone()),
        (None, Some(own)) => Some(own.clone()),
        (None, None) => None,
    }
}

pub(super) fn render_children(
    schema: &SchemaSource,
    children: &[SchemaNode],
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    schema.get(ctx).render(ctx, sink);
    for child in children {
        child.render(ctx, sink);
    }
}
