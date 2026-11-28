mod audit;
mod binding;
mod column;
mod entity;
mod history;
mod lock;
mod redact;
mod tenant;
#[cfg(test)]
mod tests;

use crate::support::seaorm_path;
use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::quote;
use syn::ItemStruct;

pub(crate) fn expand(own: &str, attr: TokenStream, item: TokenStream) -> TokenStream {
    seaorm_path(own)
        .and_then(|root| expand_with_root(own, attr.into(), item.into(), &root))
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// `#[audit]`、`#[tenant]` 与 `#[lock_version]` 里先展开的一个取走另外两个一起展开：后展开的宏看不到前者生成的 impl，无法决定 `update_checked` 带不带租户参数，也无法决定由谁生成 `RouteBinding`、是否排除软删除行。
pub(crate) fn expand_with_root(
    own: &str,
    attr: TokenStream2,
    item: TokenStream2,
    root: &TokenStream2,
) -> syn::Result<TokenStream2> {
    let mut model: ItemStruct = syn::parse2(item)?;
    let audit = arguments(own, "audit", &attr, &mut model)?;
    let tenant = arguments(own, "tenant", &attr, &mut model)?;
    let lock = arguments(own, "lock_version", &attr, &mut model)?;
    let tenant_column = tenant
        .clone()
        .map(|args| tenant::column_variant(args, &model))
        .transpose()?;
    let audit = audit
        .map(|args| audit::audit(args, &mut model, tenant_column.as_ref(), root))
        .transpose()?;
    let recorded = audit.as_ref().is_some_and(|part| part.history);
    let tenant = tenant
        .map(|args| tenant::impls(args, &model, recorded, root))
        .transpose()?;
    let lock = lock
        .map(|args| lock::impls(args, &model, tenant.is_some(), recorded, root))
        .transpose()?;
    let binding = binding::impls(audit.as_ref(), tenant.as_ref(), root)?;
    let audit = audit.map(|part| part.tokens);
    let tenant = tenant.map(|part| part.tokens);
    Ok(quote! {
        #model
        #audit
        #tenant
        #lock
        #binding
    })
}

fn arguments(
    own: &str,
    name: &str,
    attr: &TokenStream2,
    model: &mut ItemStruct,
) -> syn::Result<Option<TokenStream2>> {
    if own == name {
        Ok(Some(attr.clone()))
    } else {
        entity::take_sibling(model, name)
    }
}
