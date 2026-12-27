//! 容器收子节点的入口：`IntoSchema` 把静态 `Schema`、组件集合与闭包统一成按上下文求值的 `SchemaSource`。

use super::{ClosureCtx, Schema, SchemaComponent};
use crate::sdui::{RenderSink, RenderSsr};
use std::sync::Arc;

#[derive(Clone)]
pub struct SchemaSource {
    resolve: Arc<dyn Fn(&ClosureCtx<'_>) -> Schema + Send + Sync>,
}

impl SchemaSource {
    pub fn view_in<'a>(&'a self, ctx: &'a ClosureCtx<'_>) -> impl RenderSsr + 'a {
        crate::Lazy::new(move |sink| self.get(ctx).render(ctx, sink))
    }

    pub fn get(&self, ctx: &ClosureCtx<'_>) -> Schema {
        (self.resolve)(ctx)
    }
}

impl SchemaComponent for SchemaSource {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        self.get(ctx).render(ctx, sink);
    }
}

#[diagnostic::on_unimplemented(
    message = "`{Self}` 无法转换为 `SchemaSource`（未实现 `IntoSchema`）",
    label = "传入 `Schema`、`Vec<SchemaNode>` 或闭包 `|ctx: &ClosureCtx<'_>| -> Schema`",
    note = "表单/详情容器的子节点可使用 `Schema::new().component(...)` 或动态返回 `Schema` 的闭包"
)]
pub trait IntoSchema {
    fn into_schema(self) -> SchemaSource;
}

impl IntoSchema for Schema {
    fn into_schema(self) -> SchemaSource {
        SchemaSource {
            resolve: Arc::new(move |_| self.clone()),
        }
    }
}

impl IntoSchema for SchemaSource {
    fn into_schema(self) -> SchemaSource {
        self
    }
}

impl<C, const N: usize> IntoSchema for [C; N]
where
    C: SchemaComponent,
{
    fn into_schema(self) -> SchemaSource {
        Schema::new().components(self).into_schema()
    }
}

impl<C> IntoSchema for Vec<C>
where
    C: SchemaComponent,
{
    fn into_schema(self) -> SchemaSource {
        Schema::new().components(self).into_schema()
    }
}

macro_rules! tuple_into_schema {
    (($type:ident, $value:ident)) => {
        impl<$type: SchemaComponent> IntoSchema for ($type,) {
            fn into_schema(self) -> SchemaSource {
                Schema::new().component(self.0).into_schema()
            }
        }
    };
    (($first_t:ident, $first_v:ident), $(($type:ident, $value:ident)),+) => {
        tuple_into_schema!($(($type, $value)),+);
        impl<$first_t, $($type),+> IntoSchema for ($first_t, $($type),+)
        where
            $first_t: SchemaComponent,
            $($type: SchemaComponent),+
        {
            fn into_schema(self) -> SchemaSource {
                let ($first_v, $($value),+) = self;
                Schema::new().component($first_v)$(.component($value))+.into_schema()
            }
        }
    };
}

tuple_into_schema!(
    (A, a),
    (B, b),
    (C, c),
    (D, d),
    (E, e),
    (F, f),
    (G, g),
    (H, h),
    (I, i),
    (J, j),
    (K, k),
    (L, l)
);

impl<F> IntoSchema for F
where
    F: Fn(&ClosureCtx<'_>) -> Schema + Send + Sync + 'static,
{
    fn into_schema(self) -> SchemaSource {
        SchemaSource {
            resolve: Arc::new(self),
        }
    }
}
