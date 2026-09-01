use proc_macro::TokenStream;

mod expand;
mod support;

#[proc_macro_attribute]
pub fn task(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::task(attr, item)
}

#[proc_macro_attribute]
pub fn event(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::event(attr, item)
}

#[proc_macro_attribute]
pub fn on(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::on(attr, item)
}

#[proc_macro_attribute]
pub fn local(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::local(attr, item)
}

#[proc_macro_attribute]
pub fn dispatch(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::dispatch(attr, item)
}

/// 在业务手写的 `impl Resident for Type { .. }` 块上补齐 `NAMESPACE`、
/// `KIND`、`VERSION`、字节上限与 `IDLE_TIMEOUT`，并注册 `ResidentDecl`。
#[proc_macro_attribute]
pub fn resident(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::resident(attr, item)
}
