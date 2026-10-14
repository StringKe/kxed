use crate::{column, entity, path};
use proc_macro2::TokenStream;
use quote::quote;
use syn::ItemStruct;

pub(crate) fn lock_version(attr: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
    let column = column::argument(attr, "lock_version", Some("lock_version"))?;
    let model: ItemStruct = syn::parse2(item)?;
    entity::require_entity_model(&model, "lock_version")?;
    let field = column::field(&model, &column, "lock_version")?;
    if column::type_name(field).as_deref() != Some("i64") {
        return Err(syn::Error::new_spanned(
            &field.ty,
            "#[lock_version] column must be i64",
        ));
    }
    let root = path::root("lock_version")?;
    let variant = column::variant(&column);
    Ok(quote! {
        #model

        impl #root::lock_version::LockVersion for Entity {
            const VERSION: Column = Column::#variant;
        }
    })
}
