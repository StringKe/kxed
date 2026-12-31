use super::ClosureCtx;
use crate::sdui::PreEscaped;
use serde_json::Value;
use std::sync::Arc;

/// 静态量和闭包共用构造接口，保留到 render 时才求值。
pub struct Closure<T> {
    resolve: Arc<dyn Fn(&ClosureCtx<'_>) -> T + Send + Sync>,
    constant: bool,
}

impl<T> Closure<T> {
    pub fn new(resolve: impl Fn(&ClosureCtx<'_>) -> T + Send + Sync + 'static) -> Self {
        Self {
            resolve: Arc::new(resolve),
            constant: false,
        }
    }

    pub fn get(&self, ctx: &ClosureCtx<'_>) -> T {
        (self.resolve)(ctx)
    }

    /// 由 `Closure::value` 构造、不读渲染上下文。
    pub(crate) fn is_constant(&self) -> bool {
        self.constant
    }
}

impl<T: Clone + Send + Sync + 'static> Closure<T> {
    pub fn value(value: T) -> Self {
        Self {
            resolve: Arc::new(move |_| value.clone()),
            constant: true,
        }
    }
}

impl<T> Clone for Closure<T> {
    fn clone(&self) -> Self {
        Self {
            resolve: Arc::clone(&self.resolve),
            constant: self.constant,
        }
    }
}

#[diagnostic::on_unimplemented(
    message = "`{Self}` 无法转换为 `Closure<{T}>`（未实现 `IntoClosure<{T}>`）",
    label = "传入 `{T}` 常量值，或闭包 `|ctx: &ClosureCtx<'_>| -> {T}`",
    note = "动态闭包必须满足 `Fn(&ClosureCtx<'_>) -> {T} + Send + Sync + 'static`；字符串常量可直接传 `&str` 或 `String`"
)]
pub trait IntoClosure<T> {
    fn into_closure(self) -> Closure<T>;
}

impl<T> IntoClosure<T> for Closure<T> {
    fn into_closure(self) -> Closure<T> {
        self
    }
}

impl<T: Clone + Send + Sync + 'static> IntoClosure<T> for T {
    fn into_closure(self) -> Closure<T> {
        Closure::value(self)
    }
}

impl IntoClosure<String> for &str {
    fn into_closure(self) -> Closure<String> {
        Closure::value(self.to_string())
    }
}

impl IntoClosure<String> for &String {
    fn into_closure(self) -> Closure<String> {
        Closure::value(self.clone())
    }
}

impl<F, S> IntoClosure<String> for F
where
    F: Fn(&ClosureCtx<'_>) -> S + Send + Sync + 'static,
    S: Into<String>,
{
    fn into_closure(self) -> Closure<String> {
        Closure::new(move |ctx| self(ctx).into())
    }
}

macro_rules! ctx_fn_into_closure {
    ($t:ty) => {
        impl<F> IntoClosure<$t> for F
        where
            F: Fn(&ClosureCtx<'_>) -> $t + Send + Sync + 'static,
        {
            fn into_closure(self) -> Closure<$t> {
                Closure::new(self)
            }
        }
    };
}

ctx_fn_into_closure!(bool);
ctx_fn_into_closure!(u8);
ctx_fn_into_closure!(u16);
ctx_fn_into_closure!(u64);
ctx_fn_into_closure!(usize);
ctx_fn_into_closure!(std::time::Duration);
ctx_fn_into_closure!(PreEscaped<String>);
ctx_fn_into_closure!(Value);
ctx_fn_into_closure!(Vec<Value>);
ctx_fn_into_closure!(Vec<String>);
ctx_fn_into_closure!((String, crate::sdui::Color));

/// 调用参数常写成数组字面量 `[json!(id)]`，与 `Vec<Value>` 和按行取值的闭包走同一个 `arguments` 入口。
impl<const N: usize> IntoClosure<Vec<Value>> for [Value; N] {
    fn into_closure(self) -> Closure<Vec<Value>> {
        Closure::value(self.into())
    }
}

impl IntoClosure<String> for crate::sdui::Text {
    fn into_closure(self) -> Closure<String> {
        Closure::new(move |ctx| ctx.text(&self))
    }
}
