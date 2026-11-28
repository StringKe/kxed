//! 三种过程属性的入口与 kind 取值。

use super::expand;
use proc_macro::TokenStream;
use proc_macro2::TokenStream as Tokens;
use quote::quote;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Query,
    Mutation,
    Subscription,
}

impl Kind {
    pub(super) fn attribute(self) -> &'static str {
        match self {
            Self::Query => "query",
            Self::Mutation => "mutation",
            Self::Subscription => "subscription",
        }
    }

    pub(super) fn variant(self) -> Tokens {
        match self {
            Self::Query => quote!(Query),
            Self::Mutation => quote!(Mutation),
            Self::Subscription => quote!(Subscription),
        }
    }
}

pub(crate) fn expand_query(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand(Kind::Query, attr, item)
}

pub(crate) fn expand_mutation(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand(Kind::Mutation, attr, item)
}

pub(crate) fn expand_subscription(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand(Kind::Subscription, attr, item)
}

pub(super) fn fallback(function: &syn::ItemFn, error: syn::Error) -> TokenStream {
    let err = error.to_compile_error();
    if function.sig.receiver().is_none() {
        let vis = &function.vis;
        let ident = &function.sig.ident;
        quote! {
            #[allow(non_camel_case_types, dead_code)]
            #[derive(Clone, Copy, Debug)]
            #vis struct #ident;
            #err
        }
        .into()
    } else {
        err.into()
    }
}

pub(super) fn description(function: &syn::ItemFn) -> String {
    function
        .attrs
        .iter()
        .filter_map(|attr| match &attr.meta {
            syn::Meta::NameValue(pair) if pair.path.is_ident("doc") => match &pair.value {
                syn::Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(text),
                    ..
                }) => Some(text.value().trim().to_owned()),
                _ => None,
            },
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}
