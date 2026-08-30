use crate::support::reject_arguments;
use proc_macro::TokenStream;

pub(crate) fn expand_local(_attr: TokenStream, item: TokenStream) -> TokenStream {
    if let Some(error) = reject_arguments(_attr, "local") {
        return error;
    }
    item
}
