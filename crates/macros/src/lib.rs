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
