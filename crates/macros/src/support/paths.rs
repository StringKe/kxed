use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as TokenStream2};
use proc_macro_crate::{crate_name, FoundCrate};
use quote::quote;
use syn::{Ident, LitStr};

const FACADE_PACKAGE: &str = "kxed";
const CORE_PACKAGE: &str = "kxed-core";
const RUNTIME_PACKAGE: &str = "kxed-runtime";
const LIVECELL_PACKAGE: &str = "kxed-livecell";
const PLUGINS_PACKAGE: &str = "kxed-plugins";

pub(crate) struct FlyPaths {
    pub(crate) livecell: TokenStream2,
    pub(crate) serde_json: TokenStream2,
}

pub(crate) struct CratePath {
    pub(crate) tokens: TokenStream2,
    /// 同一路径的字符串形式，供 `serde(crate = ..)` 与 `tokio::main(crate = ..)` 这类只收字面量的参数使用。
    pub(crate) root: String,
    /// 宏展开入口所在的路径：facade 收在 `__private`，不与业务类型混在根命名空间；底层 crate 与子模块仍在根路径。
    pub(crate) private: TokenStream2,
    private_root: String,
}

impl CratePath {
    pub(crate) fn serde(&self) -> LitStr {
        LitStr::new(
            &format!("{}::__serde", self.private_root),
            Span::call_site(),
        )
    }

    fn new(tokens: TokenStream2, root: String, facade: bool) -> Self {
        let (private, private_root) = if facade {
            (quote!(#tokens::__private), format!("{root}::__private"))
        } else {
            (tokens.clone(), root.clone())
        };
        Self {
            tokens,
            root,
            private,
            private_root,
        }
    }

    fn submodule(self, name: &str) -> Self {
        let ident = Ident::new(name, Span::call_site());
        let base = self.tokens;
        let tokens = quote!(#base::#ident);
        let root = format!("{}::{name}", self.root);
        Self::new(tokens, root, false)
    }
}

pub(crate) fn facade_path() -> Result<CratePath, TokenStream> {
    dependency_path(FACADE_PACKAGE).map_err(|error| {
        syn::Error::new(
            Span::call_site(),
            format!("kxed macro requires the kxed facade dependency: {error}; add `kxed` to [dependencies]"),
        )
        .to_compile_error()
        .into()
    })
}

/// 展开入口在 `kxed-core` 根路径与 facade `__private` 同名导出，直接依赖哪个就展开到哪个。
pub(crate) fn core_path(macros: &str) -> Result<CratePath, TokenStream> {
    let core_error = match dependency_path(CORE_PACKAGE) {
        Ok(path) => return Ok(path),
        Err(error) => error,
    };
    match dependency_path(FACADE_PACKAGE) {
        Ok(path) => Ok(path),
        Err(facade_error) => Err(syn::Error::new(
            Span::call_site(),
            format!("{macros} needs {CORE_PACKAGE} or kxed: {core_error}; {facade_error}; add one of them to [dependencies]"),
        )
        .to_compile_error()
        .into()),
    }
}

pub(crate) fn event_path() -> Result<CratePath, TokenStream> {
    runtime_or_facade("event", "#[event] and #[on]")
}

pub(crate) fn procedure_path() -> Result<CratePath, TokenStream> {
    runtime_or_facade("procedure", "#[query], #[mutation] and #[subscription]")
}

pub(crate) fn task_path() -> Result<CratePath, TokenStream> {
    runtime_or_facade("task", "#[task]")
}

pub(crate) fn resident_path() -> Result<CratePath, TokenStream> {
    runtime_or_facade("resident", "#[resident] and #[handles]")
}

pub(crate) fn fabric_path() -> Result<CratePath, TokenStream> {
    runtime_or_facade("fabric", "#[dispatch]")
}

/// 优先解析 facade `kxed`，找不到时回退到 `kxed-runtime::<submodule>`，使业务应用与 `kxed-runtime` 自身测试均可用。
fn runtime_or_facade(submodule: &str, macros: &str) -> Result<CratePath, TokenStream> {
    let facade_error = match dependency_path(FACADE_PACKAGE) {
        Ok(path) => return Ok(path),
        Err(error) => error,
    };
    match dependency_path(RUNTIME_PACKAGE) {
        Ok(path) => Ok(path.submodule(submodule)),
        Err(runtime_error) => Err(syn::Error::new(
            Span::call_site(),
            format!("{macros} needs kxed or {RUNTIME_PACKAGE}: {facade_error}; {runtime_error}; add one of them to [dependencies]"),
        )
        .to_compile_error()
        .into()),
    }
}

/// 优先兼容 `kxed::plugins::<submodule>`，找不到 facade 时回退到 `kxed_plugins::<submodule>`。
#[cfg(any(feature = "seaorm", feature = "settings", feature = "rollups"))]
fn plugin_path(submodule: &str, macro_label: &str) -> syn::Result<TokenStream2> {
    let sub = Ident::new(submodule, Span::call_site());
    let facade_error = match dependency_path(FACADE_PACKAGE) {
        Ok(path) => {
            let root = path.tokens;
            return Ok(quote!(#root::plugins::#sub));
        }
        Err(error) => error,
    };
    match dependency_path(PLUGINS_PACKAGE) {
        Ok(path) => {
            let root = path.tokens;
            Ok(quote!(#root::#sub))
        }
        Err(plugins_error) => Err(syn::Error::new(
            Span::call_site(),
            format!(
                "{macro_label} requires kxed or {PLUGINS_PACKAGE}: {facade_error}; {plugins_error}"
            ),
        )),
    }
}

#[cfg(feature = "rollups")]
pub(crate) fn rollups_path(label: &str) -> syn::Result<TokenStream2> {
    plugin_path("rollups", label)
}

#[cfg(feature = "seaorm")]
pub(crate) fn seaorm_path(name: &str) -> syn::Result<TokenStream2> {
    plugin_path("seaorm", &format!("#[{name}]"))
}

#[cfg(feature = "settings")]
pub(crate) fn settings_path() -> syn::Result<TokenStream2> {
    plugin_path("settings", "#[derive(SettingsGroup)]")
}

/// 依次兼容 `kxed::plugins::livecell`、`kxed_livecell` 与 `kxed_plugins::livecell`。
pub(crate) fn fly_paths(macro_label: &str) -> syn::Result<FlyPaths> {
    let facade_error = match dependency_path(FACADE_PACKAGE) {
        Ok(path) => {
            let root = path.tokens;
            return Ok(FlyPaths {
                livecell: quote!(#root::plugins::livecell),
                serde_json: quote!(#root::serde_json),
            });
        }
        Err(error) => error,
    };
    let livecell_error = match dependency_path(LIVECELL_PACKAGE) {
        Ok(path) => {
            let root = path.tokens;
            return Ok(FlyPaths {
                livecell: root,
                serde_json: quote!(::serde_json),
            });
        }
        Err(error) => error,
    };
    match dependency_path(PLUGINS_PACKAGE) {
        Ok(path) => {
            let root = path.tokens;
            Ok(FlyPaths {
                livecell: quote!(#root::livecell),
                serde_json: quote!(::serde_json),
            })
        }
        Err(plugins_error) => Err(syn::Error::new(
            Span::call_site(),
            format!(
                "{macro_label} requires kxed, {LIVECELL_PACKAGE}, or {PLUGINS_PACKAGE}: {facade_error}; {livecell_error}; {plugins_error}"
            ),
        )),
    }
}

fn dependency_path(package: &'static str) -> Result<CratePath, proc_macro_crate::Error> {
    let found = crate_name(package)?;
    let facade = package == FACADE_PACKAGE;
    Ok(match found {
        FoundCrate::Itself => itself_path(package, facade),
        FoundCrate::Name(name) => external_path(&name.replace('-', "_"), facade),
    })
}

fn itself_path(package: &'static str, facade: bool) -> CratePath {
    let rust_name = package.replace('-', "_");
    let library_target = std::env::var("CARGO_CRATE_NAME").is_ok_and(|name| name == rust_name)
        && std::env::var_os("CARGO_BIN_NAME").is_none()
        && std::env::var_os("UNSTABLE_RUSTDOC_TEST_PATH").is_none();
    if library_target {
        CratePath::new(quote!(crate), "crate".to_owned(), facade)
    } else {
        // integration、example、bin target 与 rustdoc 示例通过 package 的 library 名称回到同一 crate。
        external_path(&rust_name, facade)
    }
}

fn external_path(rust_name: &str, facade: bool) -> CratePath {
    let ident = Ident::new(rust_name, Span::call_site());
    CratePath::new(quote!(::#ident), format!("::{rust_name}"), facade)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_submodule_builds_expected_paths() {
        let external = external_path("kxed_runtime", false).submodule("task");
        assert_eq!(external.tokens.to_string(), ":: kxed_runtime :: task");
        assert_eq!(external.private.to_string(), ":: kxed_runtime :: task");
        assert_eq!(external.root, "::kxed_runtime::task");
        assert_eq!(external.serde().value(), "::kxed_runtime::task::__serde");

        let renamed = external_path("rt", false).submodule("fabric");
        assert_eq!(renamed.tokens.to_string(), ":: rt :: fabric");
        assert_eq!(renamed.private.to_string(), ":: rt :: fabric");

        let internal = CratePath::new(quote!(crate), "crate".to_owned(), false).submodule("event");
        assert_eq!(internal.tokens.to_string(), "crate :: event");
        assert_eq!(internal.private.to_string(), "crate :: event");
        assert_eq!(internal.serde().value(), "crate::event::__serde");
    }

    #[test]
    fn facade_keeps_private_namespace() {
        let facade = external_path("my_kxed", true);
        assert_eq!(facade.tokens.to_string(), ":: my_kxed");
        assert_eq!(facade.private.to_string(), ":: my_kxed :: __private");
        assert_eq!(facade.serde().value(), "::my_kxed::__private::__serde");
    }
}
