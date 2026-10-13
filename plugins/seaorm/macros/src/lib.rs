//! `kxed-plugin-seaorm` 的 `#[audit]` 与 `#[tenant]` 实体属性宏，经 `kxed_plugin_seaorm` 或 facade `kxed` 的同名导出使用。

#![cfg_attr(docsrs, feature(doc_cfg))]

mod entity;
mod expand;
mod path;
mod tenant;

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

/// 放在 `#[derive(DeriveEntityModel)]` 之前，声明 `Model` 的哪个字段是租户列并生成 `TenantScoped` 实现。
/// `column = "tenant_id"` 是字段名，字段类型为 `i64`、`Uuid` 或 `String`；可以与 `#[audit]` 叠加，先后不限。
#[proc_macro_attribute]
pub fn tenant(attr: TokenStream, item: TokenStream) -> TokenStream {
    tenant::tenant(attr.into(), item.into())
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}
