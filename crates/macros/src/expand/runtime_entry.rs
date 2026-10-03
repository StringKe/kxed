use crate::support::facade_path;
use proc_macro::TokenStream;
use proc_macro2::{Span, TokenTree};
use quote::{format_ident, quote};
use syn::LitStr;

/// Tokio 的 `main`/`test` 缺省按调用点的 `tokio` 名字展开，只依赖 kxed 的应用没有这个名字；
/// 这里转发给 Tokio 原宏并补上 `crate = "<facade>::tokio"`，调用方已写 `crate` 时原样转发。
pub(crate) fn expand(attr: TokenStream, item: TokenStream, entry: &str) -> TokenStream {
    let facade = match facade_path() {
        Ok(path) => path,
        Err(error) => return error,
    };
    let kxed = &facade.tokens;
    let target = format_ident!("__{entry}");
    let attr = proc_macro2::TokenStream::from(attr);
    let item = proc_macro2::TokenStream::from(item);
    let args = if names_crate(&attr) {
        attr
    } else {
        let tokio = LitStr::new(&format!("{}::tokio", facade.root), Span::call_site());
        let separator = match attr.clone().into_iter().last() {
            None => quote!(),
            Some(TokenTree::Punct(punct)) if punct.as_char() == ',' => quote!(),
            Some(_) => quote!(,),
        };
        quote!(#attr #separator crate = #tokio)
    };
    quote!(#[#kxed::tokio::#target(#args)] #item).into()
}

fn names_crate(attr: &proc_macro2::TokenStream) -> bool {
    let mut previous_is_crate = false;
    for token in attr.clone() {
        match &token {
            TokenTree::Punct(punct) if previous_is_crate && punct.as_char() == '=' => return true,
            TokenTree::Ident(ident) => previous_is_crate = ident == "crate",
            _ => previous_is_crate = false,
        }
    }
    false
}
