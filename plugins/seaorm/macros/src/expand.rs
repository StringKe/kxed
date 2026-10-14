use crate::binding::Part;
use crate::{entity, path};
use proc_macro2::{Span, TokenStream};
use quote::{quote, ToTokens};
use syn::parse::Parser;
use syn::{Ident, ItemStruct, LitBool, LitStr, Path};

#[derive(Clone, Copy)]
pub(crate) enum IdType {
    BigInt,
    Uuid,
    Text,
}

impl IdType {
    pub(crate) fn field_type(self, audit: &TokenStream) -> TokenStream {
        match self {
            Self::BigInt => quote!(i64),
            Self::Uuid => quote!(#audit::Uuid),
            Self::Text => quote!(String),
        }
    }

    fn variant(self, audit: &TokenStream) -> TokenStream {
        match self {
            Self::BigInt => quote!(#audit::AuditIdType::BigInt),
            Self::Uuid => quote!(#audit::AuditIdType::Uuid),
            Self::Text => quote!(#audit::AuditIdType::Text),
        }
    }
}

struct Arguments {
    id: IdType,
    behavior: bool,
    param: Option<LitStr>,
}

/// 注入审计字段并生成 `Audited`；`model` 由调用方输出。
pub(crate) fn audit(attr: TokenStream, model: &mut ItemStruct) -> syn::Result<Part> {
    let arguments = arguments(attr)?;
    let table = entity::table_name(model)?;
    let root = path::root("audit")?;
    let audit = quote!(#root::audit);
    entity::inject(model, arguments.id, &audit)?;
    let id = arguments.id.variant(&audit);
    let columns = entity::FIELDS.iter().map(|(field, variant)| {
        let field = Ident::new(field, Span::call_site());
        let variant = Ident::new(variant, Span::call_site());
        quote!(#field: Column::#variant)
    });
    let behavior = arguments.behavior.then(|| behavior_impl(&audit));
    let tokens = quote! {
        impl #audit::Audited for Entity {
            const ID: #audit::AuditIdType = #id;
            const COLUMNS: #audit::AuditColumns<Column> = #audit::AuditColumns {
                #(#columns,)*
            };
        }

        #audit::__private::inventory::submit! {
            #audit::AuditedEntity { table: #table, id: #id }
        }

        #behavior
    };
    Ok(Part {
        tokens,
        param: arguments.param,
    })
}

fn arguments(attr: TokenStream) -> syn::Result<Arguments> {
    let mut id = None;
    let mut behavior = None;
    let mut param = None;
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("id") {
            if id.is_some() {
                return Err(meta.error("duplicate #[audit] argument `id`; keep a single `id = ..`"));
            }
            id = Some(id_type(&meta.value()?.parse::<Path>()?)?);
            Ok(())
        } else if meta.path.is_ident("behavior") {
            if behavior.is_some() {
                return Err(meta.error(
                    "duplicate #[audit] argument `behavior`; keep a single `behavior = ..`",
                ));
            }
            behavior = Some(meta.value()?.parse::<LitBool>()?.value);
            Ok(())
        } else if meta.path.is_ident("param") {
            if param.is_some() {
                return Err(
                    meta.error("duplicate #[audit] argument `param`; keep a single `param = ..`")
                );
            }
            param = Some(meta.value()?.parse::<LitStr>()?);
            Ok(())
        } else {
            let name = meta.path.to_token_stream().to_string().replace(' ', "");
            Err(meta.error(format!(
                "unsupported #[audit] argument `{name}`; expected id, behavior or param"
            )))
        }
    });
    parser.parse2(attr)?;
    Ok(Arguments {
        id: id.unwrap_or(IdType::BigInt),
        behavior: behavior.unwrap_or(true),
        param,
    })
}

fn id_type(path: &Path) -> syn::Result<IdType> {
    if path.is_ident("i64") {
        Ok(IdType::BigInt)
    } else if path.is_ident("Uuid") {
        Ok(IdType::Uuid)
    } else if path.is_ident("String") {
        Ok(IdType::Text)
    } else {
        Err(syn::Error::new_spanned(
            path,
            "#[audit] id must be i64, Uuid or String",
        ))
    }
}

/// hook 只做同步盖章，`db` 不参与；关闭后由调用方的实现负责调用同两个函数。
fn behavior_impl(audit: &TokenStream) -> TokenStream {
    let private = quote!(#audit::__private);
    quote! {
        #[#private::async_trait::async_trait]
        impl #private::sea_orm::ActiveModelBehavior for ActiveModel {
            async fn before_save<C>(
                self,
                _db: &C,
                insert: bool,
            ) -> ::core::result::Result<Self, #private::sea_orm::DbErr>
            where
                C: #private::sea_orm::ConnectionTrait,
            {
                #audit::before_save(self, insert)
            }

            async fn before_delete<C>(
                self,
                _db: &C,
            ) -> ::core::result::Result<Self, #private::sea_orm::DbErr>
            where
                C: #private::sea_orm::ConnectionTrait,
            {
                #audit::before_delete(self)
            }
        }
    }
}
