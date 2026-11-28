mod expand;
#[cfg(test)]
mod tests;

use crate::support::settings_path;
use proc_macro::TokenStream;
use syn::{parse_macro_input, DeriveInput};

pub(crate) fn expand(item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as DeriveInput);
    settings_path()
        .and_then(|root| expand::expand(&input, &root))
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}
