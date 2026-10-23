//! `kxed-plugin-settings` 的 `#[derive(SettingsGroup)]`，经 `kxed_plugin_settings::SettingsGroup` 或 facade 的 `kxed::plugins::settings::SettingsGroup` 使用。

#![cfg_attr(docsrs, feature(doc_cfg))]

mod expand;
mod path;
#[cfg(test)]
mod tests;

use proc_macro::TokenStream;
use syn::{parse_macro_input, DeriveInput};

/// 为结构体实现 `SettingsGroup`：组名缺省是结构体名的 snake_case，`#[settings(name = "billing", label = "Billing")]` 改写；
/// 字段可写 `#[settings(label = "..", help = "..")]`，不在设置页出现的字段写 `#[settings(skip)]`。设置页的字段是 `bool`、整数、
/// `f32`、`f64`、`String` 或它们的 `Option`；serde 的改名与 `flatten` 编译失败，存储与设置页都按 Rust 字段名读写。
#[proc_macro_derive(SettingsGroup, attributes(settings))]
pub fn settings_group(item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as DeriveInput);
    path::root()
        .and_then(|root| expand::expand(&input, &root))
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}
