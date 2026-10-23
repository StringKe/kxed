//! `kxed-plugin-seaorm` 的 `#[audit]`、`#[tenant]` 与 `#[lock_version]` 实体属性宏，经 `kxed_plugin_seaorm` 或 facade `kxed` 的同名导出使用。

#![cfg_attr(docsrs, feature(doc_cfg))]

mod binding;
mod column;
mod entity;
mod expand;
mod history;
mod lock;
mod path;
mod redact;
mod stack;
mod tenant;

use proc_macro::TokenStream;

/// 放在 `#[derive(DeriveEntityModel)]` 之前，为 `Model` 注入九个审计字段、登记到启动检查并实现 `RouteBinding`（`Found` 排除软删除行）。
/// `id = i64 | Uuid | String` 选择 `*_by_id` 列类型，默认 `i64`；`behavior = false` 不生成 `ActiveModelBehavior`，由调用方调用
/// `audit::before_save` 与 `audit::before_delete`；`param = "post"` 是多参数路由里主键所在的参数名；`history` 让 update 与删除写 `kxed_audit_log`，字段上的 `#[audit(redact)]` 与 `Encrypted` 类型的列在历史里只记列名。
#[proc_macro_attribute]
pub fn audit(attr: TokenStream, item: TokenStream) -> TokenStream {
    stacked("audit", attr, item)
}

/// 放在 `#[derive(DeriveEntityModel)]` 之前，声明租户列（`i64`、`Uuid` 或 `String`，`column` 缺省 `"tenant_id"`），生成 `TenantScoped`、
/// 只取当前租户行的 `RouteBinding` 与第一个参数是租户来源的 `Entity::find`、`ActiveModel::insert` 等同名固有方法，不带租户的写法编译失败；
/// 跨租户写 `<Entity as EntityTrait>::find()`。`param` 同 `#[audit]`；与 `#[audit]`、`#[lock_version]` 叠加时先后不限。
#[proc_macro_attribute]
pub fn tenant(attr: TokenStream, item: TokenStream) -> TokenStream {
    stacked("tenant", attr, item)
}

/// 放在 `#[derive(DeriveEntityModel)]` 之前，声明 `i64` 版本列并生成 `lock_version::LockVersion`；`column` 缺省 `"lock_version"`。
/// 另生成 `ActiveModel::update_checked(db)`；与 `#[tenant]` 叠加时是 `update_checked(tenant, db)`，漏传租户编译失败，两者先后不限。
#[proc_macro_attribute]
pub fn lock_version(attr: TokenStream, item: TokenStream) -> TokenStream {
    stacked("lock_version", attr, item)
}

fn stacked(own: &str, attr: TokenStream, item: TokenStream) -> TokenStream {
    stack::expand(own, attr.into(), item.into())
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}
