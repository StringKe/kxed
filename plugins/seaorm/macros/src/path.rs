use proc_macro2::{Span, TokenStream};
use proc_macro_crate::{crate_name, FoundCrate};
use quote::quote;
use syn::Ident;

const PLUGIN_PACKAGE: &str = "kxed-plugin-seaorm";
const FACADE_PACKAGE: &str = "kxed";

/// 先找直接依赖的 plugin，再回退到 facade；开启 seaorm feature 时 `kxed::audit` 与 `kxed::tenant` 就是同一组模块。
pub(crate) fn root(name: &str) -> syn::Result<TokenStream> {
    let plugin_error = match crate_name(PLUGIN_PACKAGE) {
        Ok(found) => return Ok(found_path(PLUGIN_PACKAGE, found)),
        Err(error) => error,
    };
    match crate_name(FACADE_PACKAGE) {
        Ok(found) => Ok(found_path(FACADE_PACKAGE, found)),
        Err(facade_error) => Err(syn::Error::new(
            Span::call_site(),
            format!(
                "#[{name}] requires kxed-plugin-seaorm or kxed: {plugin_error}; {facade_error}"
            ),
        )),
    }
}

fn found_path(package: &str, found: FoundCrate) -> TokenStream {
    let name = match found {
        FoundCrate::Name(name) => name,
        FoundCrate::Itself => {
            let rust_name = package.replace('-', "_");
            let library_target = std::env::var("CARGO_CRATE_NAME")
                .is_ok_and(|name| name == rust_name)
                && std::env::var_os("CARGO_BIN_NAME").is_none()
                && std::env::var_os("UNSTABLE_RUSTDOC_TEST_PATH").is_none();
            if library_target {
                return quote!(crate);
            }
            rust_name
        }
    };
    let ident = Ident::new(&name.replace('-', "_"), Span::call_site());
    quote!(::#ident)
}
