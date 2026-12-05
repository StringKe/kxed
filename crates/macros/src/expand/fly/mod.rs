mod attrs;
mod form;
mod record;
mod resource;
#[cfg(test)]
mod tests;

use crate::support::fly_paths;
use proc_macro::TokenStream;
use syn::{parse_macro_input, DeriveInput};

pub(crate) fn expand_record(item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as DeriveInput);
    fly_paths("#[derive(FlyRecord)]")
        .and_then(|paths| record::expand(&input, &paths))
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

pub(crate) fn expand_form(item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as DeriveInput);
    fly_paths("#[derive(FlyForm)]")
        .and_then(|paths| form::expand(&input, &paths))
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

pub(crate) fn expand_resource(item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as DeriveInput);
    fly_paths("#[derive(FlyResource)]")
        .and_then(|paths| resource::expand(&input, &paths))
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}
