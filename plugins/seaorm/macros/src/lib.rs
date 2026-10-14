//! `kxed-plugin-seaorm` 的 `#[audit]`、`#[tenant]` 与 `#[lock_version]` 实体属性宏，经 `kxed_plugin_seaorm` 或 facade `kxed` 的同名导出使用。

#![cfg_attr(docsrs, feature(doc_cfg))]

mod column;
mod entity;
mod expand;
mod lock;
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

/// 放在 `#[derive(DeriveEntityModel)]` 之前，声明租户列（类型 `i64`、`Uuid` 或 `String`，`column` 缺省 `"tenant_id"`）并生成 `TenantScoped`。
/// 另生成第一个参数是租户来源的 `Entity::find`、`find_by_id`、`ActiveModel::insert` 等同名固有方法，不带租户的写法因此编译失败；
/// 跨租户的读写显式写 `<Entity as EntityTrait>::find()`。可以与 `#[audit]` 叠加，先后不限。
#[proc_macro_attribute]
pub fn tenant(attr: TokenStream, item: TokenStream) -> TokenStream {
    tenant::tenant(attr.into(), item.into())
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// 放在 `#[derive(DeriveEntityModel)]` 之前，声明 `i64` 版本列并生成 `lock_version::LockVersion`；`column` 缺省 `"lock_version"`。
/// 另生成 `ActiveModel::update_checked(db)`；与 `#[tenant]` 叠加时是 `update_checked(tenant, db)`，漏传租户编译失败，两者先后不限。
#[proc_macro_attribute]
pub fn lock_version(attr: TokenStream, item: TokenStream) -> TokenStream {
    lock::lock_version(attr.into(), item.into())
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}
