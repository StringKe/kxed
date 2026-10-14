use crate::{column, entity, path, tenant};
use proc_macro2::TokenStream;
use quote::quote;
use syn::ItemStruct;

pub(crate) fn lock_version(attr: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
    let mut model: ItemStruct = syn::parse2(item)?;
    let scoped = entity::take_sibling(&mut model, "tenant")?;
    let tenant = scoped.map(|args| tenant::impls(args, &model)).transpose()?;
    let lock = impls(attr, &model, tenant.is_some())?;
    Ok(quote! {
        #model
        #tenant
        #lock
    })
}

/// `update_checked` 是固有方法：`#[tenant]` 实体上它的第一个参数是租户来源，漏传时与 `insert`、`update` 一样编译失败。
pub(crate) fn impls(
    attr: TokenStream,
    model: &ItemStruct,
    tenant: bool,
) -> syn::Result<TokenStream> {
    let column = column::argument(attr, "lock_version", Some("lock_version"))?;
    entity::require_entity_model(model, "lock_version")?;
    let field = column::field(model, &column, "lock_version")?;
    if column::type_name(field).as_deref() != Some("i64") {
        return Err(syn::Error::new_spanned(
            &field.ty,
            "#[lock_version] column must be i64",
        ));
    }
    let root = path::root("lock_version")?;
    let variant = column::variant(&column);
    let p = quote!(#root::tenant::__private);
    let output = quote!(::core::result::Result<Model, #p::AppErr>);
    let conn = quote!(C: #p::sea_orm::ConnectionTrait);
    let update = if tenant {
        quote! {
            pub async fn update_checked<C>(self, tenant: &impl #root::tenant::TenantSource, db: &C) -> #output where #conn {
                #root::tenant::update_checked_in(tenant, db, self).await
            }
        }
    } else {
        quote! {
            pub async fn update_checked<C>(self, db: &C) -> #output where #conn {
                #root::lock_version::update_checked(db, self).await
            }
        }
    };
    Ok(quote! {
        impl #root::lock_version::LockVersion for Entity {
            const VERSION: Column = Column::#variant;
        }

        impl ActiveModel {
            #update
        }
    })
}
