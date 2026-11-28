use super::redact::Redacted;
use proc_macro2::TokenStream;
use quote::quote;
use syn::Ident;

/// `#[audit(history)]` 的生成物：`Audited` 里的关联常量，与写在 impl 之外的读取标记和带事务的 `update`、`save`。
pub(crate) struct History {
    pub(crate) consts: TokenStream,
    pub(crate) items: TokenStream,
}

/// `tenant` 是同一实体上 `#[tenant]` 的租户列变体：有它时读取走 `history_in`，`update`、`save` 由 `#[tenant]` 的同名方法经 `update_in` 带上事务。
pub(crate) fn tokens(audit: &TokenStream, redacted: &Redacted, tenant: Option<&Ident>) -> History {
    let private = quote!(#audit::__private);
    let tenant_column = tenant.map(|variant| {
        quote!(const TENANT_COLUMN: ::core::option::Option<Column> = ::core::option::Option::Some(Column::#variant);)
    });
    let marked = &redacted.columns;
    let (variants, types): (Vec<_>, Vec<_>) = redacted.fields.iter().cloned().unzip();
    let consts = quote! {
        const HISTORY: bool = true;
        const REDACTED: &'static [Column] = &[#(Column::#marked),*];
        #tenant_column

        fn is_encrypted(column: Column) -> bool {
            #[allow(unused_imports)]
            use #private::{IsEncrypted as _, NotEncrypted as _};
            match column {
                #(Column::#variants => (&#private::EncryptedProbe::<#types>::new()).is_encrypted(),)*
                #[allow(unreachable_patterns)]
                _ => false,
            }
        }
    };
    let items = match tenant {
        Some(_) => quote!(impl #private::TenantRecorded for Entity {}),
        None => {
            let db = quote!(&impl #private::AsConnection);
            let result =
                |ty: TokenStream| quote!(::core::result::Result<#ty, #private::sea_orm::DbErr>);
            let (model, active) = (result(quote!(Model)), result(quote!(ActiveModel)));
            quote! {
                impl #private::Recorded for Entity {}

                /// 固有方法优先于 `ActiveModelTrait` 同名方法：在同一事务内锁读存量记录、写入变更记录并执行 UPDATE。
                impl ActiveModel {
                    pub async fn update(self, db: #db) -> #model {
                        #private::update_recorded(self, db).await
                    }

                    pub async fn save(self, db: #db) -> #active {
                        #private::save_recorded(self, db).await
                    }
                }
            }
        }
    };
    History { consts, items }
}
