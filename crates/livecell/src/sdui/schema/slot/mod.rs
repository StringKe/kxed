//! 统一内容插槽：字段八槽、分区页眉/操作/页脚、折叠面板、抽屉、弹窗与表格工具栏共用这一套组合入口。
//! 所有内容留在 `ClosureCtx` 与 `RenderSink` 内求值，正常渲染与派生收集都按真实组件树遍历，不退化为提前渲染的字符串。

use super::{
    ClosureCtx, IntoClosure, IntoSchema, Schema, SchemaComponent, SchemaNode, SchemaSource,
};
use crate::sdui::{HtmlBuffer, PreEscaped, RenderSink, RenderSsr, Text};
use std::sync::Arc;

#[cfg(test)]
mod tests;

type SlotRenderFn = Arc<dyn Fn(&ClosureCtx<'_>, &mut RenderSink<'_>) + Send + Sync>;

/// 可复用的统一插槽内容：可承载文本、组件、Action、自定义视图、异构元组、数组、Option 或动态闭包。
#[derive(Clone)]
pub struct SchemaSlot {
    render: SlotRenderFn,
}

impl SchemaSlot {
    pub fn component(component: impl SchemaComponent) -> Self {
        Self {
            render: Arc::new(move |ctx, sink| component.render_schema(ctx, sink)),
        }
    }

    /// 文本内容：按当前上下文求值并做 HTML 转义。
    pub fn text(text: impl IntoClosure<String>) -> Self {
        let text = text.into_closure();
        Self {
            render: Arc::new(move |ctx, sink| {
                let value = text.get(ctx);
                if !value.is_empty() {
                    sink.buf.push_escaped(&value);
                }
            }),
        }
    }

    /// 显式原始 HTML：仅用于调用方已自行保证安全的受信任片段。
    pub fn raw_html(html: impl IntoClosure<String>) -> Self {
        let html = html.into_closure();
        Self {
            render: Arc::new(move |ctx, sink| {
                let value = html.get(ctx);
                if !value.is_empty() {
                    sink.buf.push_raw(&value);
                }
            }),
        }
    }

    /// 任意 `RenderSsr` 视图，保持在当前 `RenderSink` 中渲染并收集资产。
    pub fn view<V: RenderSsr + Send + Sync + 'static>(view: V) -> Self {
        Self {
            render: Arc::new(move |_, sink| view.render_to(sink)),
        }
    }

    /// 空插槽，不输出任何节点。
    pub fn empty() -> Self {
        Self {
            render: Arc::new(|_, _| {}),
        }
    }

    pub fn render(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        (self.render)(ctx, sink);
    }

    /// 把插槽渲染进临时缓冲（共用 `sink.assets`），非空时交由 `wrap` 输出外壳；收集模式下直接穿透渲染，避免丢失派生与资产。
    pub(crate) fn render_non_empty(
        &self,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
        wrap: impl FnOnce(&str, &mut RenderSink<'_>),
    ) {
        if super::nested::collecting(ctx) {
            self.render(ctx, sink);
            return;
        }
        let mut buf = HtmlBuffer::new();
        let mut inner = RenderSink::new(&mut buf, sink.assets);
        self.render(ctx, &mut inner);
        let html = buf.into_string();
        if !html.is_empty() {
            wrap(&html, sink);
        }
    }
}

impl Default for SchemaSlot {
    fn default() -> Self {
        Self::empty()
    }
}

impl SchemaComponent for SchemaSlot {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        self.render(ctx, sink);
    }
}

impl IntoSchema for SchemaSlot {
    fn into_schema(self) -> SchemaSource {
        Schema::new().component(self).into_schema()
    }
}

impl From<SchemaSlot> for SchemaNode {
    fn from(slot: SchemaSlot) -> Self {
        SchemaNode::component(slot)
    }
}

/// Marker 类型：用于区分互不相交的 `IntoSchemaSlot` 实现，避免 blanket `SchemaComponent` 与闭包/元组/集合重叠。
pub struct ComponentMarker;
pub struct TextMarker;
pub struct TupleMarker;
pub struct SliceMarker;
pub struct OptionMarker;
pub struct ClosureMarker;

#[diagnostic::on_unimplemented(
    message = "`{Self}` 无法转换为 `SchemaSlot`（未实现 `IntoSchemaSlot`）",
    label = "传入文本（`&str`/`String`/`Text`）、组件（实现 `SchemaComponent`）、元组/数组、`Option` 或闭包 `|ctx: &ClosureCtx<'_>| -> ...`",
    note = "原始 HTML 请显式传 `PreEscaped(html)` 或 `SchemaSlot::raw_html(...)`；自定义视图请传 `SchemaSlot::view(v)`"
)]
pub trait IntoSchemaSlot<M = ComponentMarker> {
    fn into_schema_slot(self) -> SchemaSlot;
}

impl<C: SchemaComponent> IntoSchemaSlot<ComponentMarker> for C {
    fn into_schema_slot(self) -> SchemaSlot {
        SchemaSlot::component(self)
    }
}

impl IntoSchemaSlot<TextMarker> for &str {
    fn into_schema_slot(self) -> SchemaSlot {
        SchemaSlot::text(self.to_string())
    }
}

impl IntoSchemaSlot<TextMarker> for &String {
    fn into_schema_slot(self) -> SchemaSlot {
        SchemaSlot::text(self.clone())
    }
}

impl IntoSchemaSlot<TextMarker> for String {
    fn into_schema_slot(self) -> SchemaSlot {
        SchemaSlot::text(self)
    }
}

impl IntoSchemaSlot<TextMarker> for Text {
    fn into_schema_slot(self) -> SchemaSlot {
        SchemaSlot::text(self)
    }
}

impl<T, M> IntoSchemaSlot<(OptionMarker, M)> for Option<T>
where
    T: IntoSchemaSlot<M>,
{
    fn into_schema_slot(self) -> SchemaSlot {
        match self {
            Some(value) => value.into_schema_slot(),
            None => SchemaSlot::empty(),
        }
    }
}

impl<T, M, const N: usize> IntoSchemaSlot<(SliceMarker, M)> for [T; N]
where
    T: IntoSchemaSlot<M>,
{
    fn into_schema_slot(self) -> SchemaSlot {
        let slots: Vec<SchemaSlot> = self
            .into_iter()
            .map(IntoSchemaSlot::into_schema_slot)
            .collect();
        SchemaSlot {
            render: Arc::new(move |ctx, sink| {
                for slot in &slots {
                    slot.render(ctx, sink);
                }
            }),
        }
    }
}

impl<T, M> IntoSchemaSlot<(SliceMarker, M)> for Vec<T>
where
    T: IntoSchemaSlot<M>,
{
    fn into_schema_slot(self) -> SchemaSlot {
        let slots: Vec<SchemaSlot> = self
            .into_iter()
            .map(IntoSchemaSlot::into_schema_slot)
            .collect();
        SchemaSlot {
            render: Arc::new(move |ctx, sink| {
                for slot in &slots {
                    slot.render(ctx, sink);
                }
            }),
        }
    }
}

impl<F, R, M> IntoSchemaSlot<(ClosureMarker, M)> for F
where
    F: Fn(&ClosureCtx<'_>) -> R + Send + Sync + 'static,
    R: IntoSchemaSlot<M>,
{
    fn into_schema_slot(self) -> SchemaSlot {
        SchemaSlot {
            render: Arc::new(move |ctx, sink| {
                let slot = self(ctx).into_schema_slot();
                slot.render(ctx, sink);
            }),
        }
    }
}

macro_rules! tuple_into_schema_slot {
    (($type:ident, $marker:ident, $value:ident)) => {
        impl<$type, $marker> IntoSchemaSlot<(TupleMarker, $marker)> for ($type,)
        where
            $type: IntoSchemaSlot<$marker>,
        {
            fn into_schema_slot(self) -> SchemaSlot {
                self.0.into_schema_slot()
            }
        }
    };
    (($first_t:ident, $first_m:ident, $first_v:ident), $(($type:ident, $marker:ident, $value:ident)),+) => {
        tuple_into_schema_slot!($(($type, $marker, $value)),+);
        impl<$first_t, $first_m, $($type, $marker),+>
            IntoSchemaSlot<(TupleMarker, $first_m, $($marker),+)> for ($first_t, $($type),+)
        where
            $first_t: IntoSchemaSlot<$first_m>,
            $($type: IntoSchemaSlot<$marker>),+
        {
            fn into_schema_slot(self) -> SchemaSlot {
                let ($first_v, $($value),+) = self;
                let slots = vec![
                    $first_v.into_schema_slot(),
                    $($value.into_schema_slot()),+
                ];
                SchemaSlot {
                    render: Arc::new(move |ctx, sink| {
                        for slot in &slots {
                            slot.render(ctx, sink);
                        }
                    }),
                }
            }
        }
    };
}

tuple_into_schema_slot!(
    (A, Ma, a),
    (B, Mb, b),
    (C, Mc, c),
    (D, Md, d),
    (E, Me, e),
    (F, Mf, f),
    (G, Mg, g),
    (H, Mh, h),
    (I, Mi, i),
    (J, Mj, j),
    (K, Mk, k),
    (L, Ml, l)
);

/// 渲染一个带默认 div 外壳的槽位；内容为空时不输出空容器。
pub(crate) fn render_wrapped_slot(
    class: &'static str,
    slot: &Option<SchemaSlot>,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let Some(slot) = slot else {
        return;
    };
    slot.render_non_empty(ctx, sink, |html, s| {
        crate::view! {
            <div class={class}>{PreEscaped(html)}</div>
        }
        .render_to(s);
    });
}
