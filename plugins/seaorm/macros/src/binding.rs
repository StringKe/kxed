use crate::path;
use proc_macro2::TokenStream;
use quote::quote;
use syn::LitStr;

/// `#[audit]` 或 `#[tenant]` 的展开结果与它声明的 `param`。
pub(crate) struct Part {
    pub(crate) tokens: TokenStream,
    pub(crate) param: Option<LitStr>,
    /// `#[audit(history)]`；`#[tenant]` 与 `#[lock_version]` 据此把写入放进事务。
    pub(crate) history: bool,
}

/// `#[tenant]` 或 `#[audit]` 实体的 `RouteBinding`：租户实体只取当前租户的行，审计实体的 `Found` 排除软删除行。
pub(crate) fn impls(
    audit: Option<&Part>,
    tenant: Option<&Part>,
) -> syn::Result<Option<TokenStream>> {
    if audit.is_none() && tenant.is_none() {
        return Ok(None);
    }
    let audit_param = audit.and_then(|part| part.param.as_ref());
    let tenant_param = tenant.and_then(|part| part.param.as_ref());
    if let (Some(_), Some(second)) = (audit_param, tenant_param) {
        return Err(syn::Error::new(
            second.span(),
            "duplicate `param` on #[tenant] and #[audit]; write it once",
        ));
    }
    let root = path::root(if tenant.is_some() { "tenant" } else { "audit" })?;
    let p = quote!(#root::tenant::__private);
    let key = quote!(<PrimaryKey as #p::sea_orm::PrimaryKeyTrait>::ValueType);
    let output = quote!(::core::result::Result<#p::sea_orm::Select<Entity>, #p::AppErr>);
    let param = audit_param.or(tenant_param).map(|name| {
        quote!(const PARAM: ::core::option::Option<&'static str> = ::core::option::Option::Some(#name);)
    });
    let with_trashed = tenant.is_some().then(|| {
        quote! {
            fn binding_query_with_trashed(ctx: &#p::AppCtx, id: #key) -> #output {
                #p::find_by_id::<Entity>(ctx, id)
            }

            fn list_query_with_trashed(ctx: &#p::AppCtx) -> #output {
                #p::find::<Entity>(ctx)
            }
        }
    });
    let visible = if audit.is_some() {
        quote! {
            fn binding_query(ctx: &#p::AppCtx, id: #key) -> #output {
                <Entity as #p::RouteBinding>::binding_query_with_trashed(ctx, id).map(#p::without_trashed::<Entity>)
            }

            fn list_query(ctx: &#p::AppCtx) -> #output {
                <Entity as #p::RouteBinding>::list_query_with_trashed(ctx).map(#p::without_trashed::<Entity>)
            }
        }
    } else {
        quote! {
            fn binding_query(ctx: &#p::AppCtx, id: #key) -> #output {
                <Entity as #p::RouteBinding>::binding_query_with_trashed(ctx, id)
            }

            fn list_query(ctx: &#p::AppCtx) -> #output {
                <Entity as #p::RouteBinding>::list_query_with_trashed(ctx)
            }
        }
    };
    Ok(Some(quote! {
        impl #p::RouteBinding for Entity {
            const BATCH_BIND: ::core::primitive::bool = true;
            #param
            #with_trashed
            #visible
        }
    }))
}
