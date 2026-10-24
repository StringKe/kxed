use crate::{binding, entity, expand, lock, tenant};
use proc_macro2::TokenStream;
use quote::quote;
use syn::ItemStruct;

/// `#[audit]`、`#[tenant]` 与 `#[lock_version]` 里先展开的一个取走另外两个一起展开：后展开的宏看不到前者生成的 impl，
/// 无法决定 `update_checked` 带不带租户参数，也无法决定由谁生成 `RouteBinding`、是否排除软删除行。
pub(crate) fn expand(own: &str, attr: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
    let mut model: ItemStruct = syn::parse2(item)?;
    let audit = arguments(own, "audit", &attr, &mut model)?;
    let tenant = arguments(own, "tenant", &attr, &mut model)?;
    let lock = arguments(own, "lock_version", &attr, &mut model)?;
    let tenant_column = tenant
        .clone()
        .map(|args| tenant::column_variant(args, &model))
        .transpose()?;
    let audit = audit
        .map(|args| expand::audit(args, &mut model, tenant_column.as_ref()))
        .transpose()?;
    let recorded = audit.as_ref().is_some_and(|part| part.history);
    let tenant = tenant
        .map(|args| tenant::impls(args, &model, recorded))
        .transpose()?;
    let lock = lock
        .map(|args| lock::impls(args, &model, tenant.is_some(), recorded))
        .transpose()?;
    let binding = binding::impls(audit.as_ref(), tenant.as_ref())?;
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
    attr: &TokenStream,
    model: &mut ItemStruct,
) -> syn::Result<Option<TokenStream>> {
    if own == name {
        Ok(Some(attr.clone()))
    } else {
        entity::take_sibling(model, name)
    }
}
