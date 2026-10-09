use crate::support::set_once;
use crate::support::wire::{is_removed_argument, parse_name, removed_argument};
use proc_macro::TokenStream;
use quote::quote;
use syn::LitStr;

const PUBLIC_ONLY_ATTRS: [&str; 3] = ["doc", "deprecated", "must_use"];
const LINT_ATTRS: [&str; 4] = ["allow", "warn", "deny", "forbid"];

/// 函数改名会改变派生键，显式 `name` 让改名不影响已部署进程之间的调用。
pub(super) struct DispatchArgs {
    pub(super) name: Option<LitStr>,
}

pub(super) fn parse_attr(attr: TokenStream) -> syn::Result<DispatchArgs> {
    let mut name = None;
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("name") {
            let value = parse_name("dispatch", &meta)?;
            set_once("dispatch", &mut name, value, &meta)
        } else if is_removed_argument(&meta) {
            Err(removed_argument("dispatch", &meta))
        } else {
            Err(meta.error("unsupported #[dispatch] argument; expected name = \"..\""))
        }
    });
    syn::parse::Parser::parse(parser, attr)?;
    Ok(DispatchArgs { name })
}

/// 公开入口是用户可见的函数，文档、弃用与 lint 属性属于它；函数体移到私有函数后，
/// 作用于函数体的属性（lint、其他属性宏）留在私有函数上。`cfg` 在宏展开之前已由 rustc 求值。
pub(super) fn split_attrs(attrs: &[syn::Attribute]) -> (Vec<syn::Attribute>, Vec<syn::Attribute>) {
    let named =
        |attr: &syn::Attribute, names: &[&str]| names.iter().any(|name| attr.path().is_ident(name));
    let (public_only, local): (Vec<_>, Vec<_>) = attrs
        .iter()
        .cloned()
        .partition(|attr| named(attr, &PUBLIC_ONLY_ATTRS));
    let lints = local
        .iter()
        .filter(|attr| named(attr, &LINT_ATTRS))
        .cloned();
    (public_only.into_iter().chain(lints).collect(), local)
}

/// `#[instrument]` 缺省以函数名作 span 名，函数体移到私有函数后要补回业务函数名；显式 `name` 保持不变。
pub(super) fn name_instrument_span(attr: syn::Attribute, bare: &str) -> syn::Attribute {
    let is_instrument = attr
        .path()
        .segments
        .last()
        .is_some_and(|segment| segment.ident == "instrument");
    if !is_instrument {
        return attr;
    }
    let path = attr.path().clone();
    let named = match &attr.meta {
        syn::Meta::Path(_) => Some(quote! { #[#path(name = #bare)] }),
        syn::Meta::List(list) if list.tokens.is_empty() => Some(quote! { #[#path(name = #bare)] }),
        syn::Meta::List(list) if !names_span(&list.tokens) => {
            let tokens = &list.tokens;
            Some(quote! { #[#path(name = #bare, #tokens)] })
        }
        _ => None,
    };
    let Some(named) = named else {
        return attr;
    };
    syn::parse::Parser::parse2(syn::Attribute::parse_outer, named)
        .ok()
        .and_then(|mut attrs| attrs.pop())
        .unwrap_or(attr)
}

fn names_span(tokens: &proc_macro2::TokenStream) -> bool {
    let mut previous_is_name = false;
    for token in tokens.clone() {
        match &token {
            proc_macro2::TokenTree::Punct(punct) if previous_is_name && punct.as_char() == '=' => {
                return true
            }
            proc_macro2::TokenTree::Ident(ident) => previous_is_name = ident == "name",
            _ => previous_is_name = false,
        }
    }
    false
}
