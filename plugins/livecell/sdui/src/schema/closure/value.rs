use super::ClosureCtx;
use crate::Html;
use serde_json::Value;
use std::sync::Arc;

/// 静态量和闭包共用构造接口，保留到 render 时才求值。
pub struct Closure<T> {
    resolve: Arc<dyn Fn(&ClosureCtx<'_>) -> T + Send + Sync>,
}

impl<T> Closure<T> {
    pub fn new(resolve: impl Fn(&ClosureCtx<'_>) -> T + Send + Sync + 'static) -> Self {
        Self {
            resolve: Arc::new(resolve),
        }
    }

    pub fn get(&self, ctx: &ClosureCtx<'_>) -> T {
        (self.resolve)(ctx)
    }
}

impl<T: Clone + Send + Sync + 'static> Closure<T> {
    pub fn value(value: T) -> Self {
        Self::new(move |_| value.clone())
    }
}

impl<T> Clone for Closure<T> {
    fn clone(&self) -> Self {
        Self {
            resolve: Arc::clone(&self.resolve),
        }
    }
}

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
ctx_fn_into_closure!(Html);
ctx_fn_into_closure!(Value);
ctx_fn_into_closure!(Vec<Value>);
ctx_fn_into_closure!(Vec<String>);

impl IntoClosure<String> for crate::Text {
    fn into_closure(self) -> Closure<String> {
        Closure::new(move |ctx| ctx.text(&self))
    }
}
