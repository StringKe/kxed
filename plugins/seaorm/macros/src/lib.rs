//! `kxed-plugin-seaorm` 的 `#[audit]` 实体属性宏，经 `kxed_plugin_seaorm::audit` 或 `kxed::audit` 使用。

#![cfg_attr(docsrs, feature(doc_cfg))]

mod entity;
mod expand;
mod path;

use proc_macro::TokenStream;

/// 放在 `#[derive(DeriveEntityModel)]` 之前，为 `Model` 注入九个审计字段并登记到启动检查。
/// `id = i64 | Uuid | String` 选择 `*_by_id` 列类型，默认 `i64`；`behavior = false` 不生成
/// `ActiveModelBehavior`，由调用方在自己的实现里调用 `audit::before_save` 与 `audit::before_delete`。
#[proc_macro_attribute]
pub fn audit(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand::audit(attr.into(), item.into())
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}
