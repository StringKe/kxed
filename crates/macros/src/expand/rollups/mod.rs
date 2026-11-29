mod key;
mod measures;
mod parse;
mod slice;
#[cfg(test)]
mod tests;

use crate::support::rollups_path;
use proc_macro::TokenStream;
use syn::{parse_macro_input, DeriveInput};

pub(crate) fn expand_key(item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as DeriveInput);
    rollups_path("#[derive(RollupKey)]")
        .and_then(|root| key::expand(&input, &root))
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

pub(crate) fn expand_slice(item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as DeriveInput);
    rollups_path("#[derive(RollupSlice)]")
        .and_then(|root| slice::expand(&input, &root))
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

pub(crate) fn expand_measures(item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as DeriveInput);
    rollups_path("#[derive(RollupMeasures)]")
        .and_then(|root| measures::expand(&input, &root))
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}
