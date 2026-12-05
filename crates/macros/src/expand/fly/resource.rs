use crate::support::FlyPaths;
use proc_macro2::TokenStream as TokenStream2;
use quote::quote;
use syn::{Data, DeriveInput, Fields, Ident, LitStr, Path};

struct ResourceConfig {
    entity: Path,
    store_field: Option<Ident>,
    label: Option<String>,
    plural: Option<String>,
    key_field: Option<String>,
    version_field: Option<String>,
    permission: Option<String>,
    soft_delete: bool,
    custom_access: bool,
    custom_table: bool,
    custom_actions: bool,
}

fn parse_config(input: &DeriveInput) -> syn::Result<ResourceConfig> {
    let mut entity = None;
    let mut store_field = None;
    let mut label = None;
    let mut plural = None;
    let mut key_field = None;
    let mut version_field = None;
    let mut permission = None;
    let mut soft_delete = false;
    let mut custom_access = false;
    let mut custom_table = false;
    let mut custom_actions = false;

    for attr in &input.attrs {
        if !attr.path().is_ident("fly") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("entity") {
                entity = Some(meta.value()?.parse::<Path>()?);
            } else if meta.path.is_ident("store") {
                store_field = Some(meta.value()?.parse::<Ident>()?);
            } else if meta.path.is_ident("label") {
                label = Some(meta.value()?.parse::<LitStr>()?.value());
            } else if meta.path.is_ident("plural") {
                plural = Some(meta.value()?.parse::<LitStr>()?.value());
            } else if meta.path.is_ident("key_field") {
                key_field = Some(meta.value()?.parse::<LitStr>()?.value());
            } else if meta.path.is_ident("version_field") {
                version_field = Some(meta.value()?.parse::<LitStr>()?.value());
            } else if meta.path.is_ident("permission") {
                permission = Some(meta.value()?.parse::<LitStr>()?.value());
            } else if meta.path.is_ident("soft_delete") {
                soft_delete = true;
            } else if meta.path.is_ident("custom_access") {
                custom_access = true;
            } else if meta.path.is_ident("custom_table") {
                custom_table = true;
            } else if meta.path.is_ident("custom_actions") {
                custom_actions = true;
            } else {
                return Err(meta.error("unsupported #[fly(...)] argument on FlyResource"));
            }
            Ok(())
        })?;
    }

    let entity = entity.ok_or_else(|| {
        syn::Error::new_spanned(
            &input.ident,
            "#[derive(FlyResource)] requires #[fly(entity = path::Entity)]",
        )
    })?;
    if custom_access && permission.is_some() {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "#[derive(FlyResource)] cannot combine `permission = ...` with `custom_access`",
        ));
    }
    Ok(ResourceConfig {
        entity,
        store_field,
        label,
        plural,
        key_field,
        version_field,
        permission,
        soft_delete,
        custom_access,
        custom_table,
        custom_actions,
    })
}

fn store_access_expr(input: &DeriveInput, explicit: Option<&Ident>) -> syn::Result<TokenStream2> {
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "#[derive(FlyResource)] only supports structs",
        ));
    };
    match &data.fields {
        Fields::Named(fields) => {
            if let Some(ident) = explicit {
                let exists = fields
                    .named
                    .iter()
                    .any(|f| f.ident.as_ref() == Some(ident));
                if !exists {
                    return Err(syn::Error::new_spanned(
                        ident,
                        format!("field `{ident}` not found on `{}`", input.ident),
                    ));
                }
                return Ok(quote!(&self.#ident));
            }
            let has_store = fields
                .named
                .iter()
                .any(|f| f.ident.as_ref().is_some_and(|id| id == "store"));
            if has_store {
                Ok(quote!(&self.store))
            } else {
                Err(syn::Error::new_spanned(
                    &input.ident,
                    "#[derive(FlyResource)] expects a `store` field or #[fly(store = field_name)]",
                ))
            }
        }
        Fields::Unnamed(fields) if fields.unnamed.len() == 1 && explicit.is_none() => {
            Ok(quote!(&self.0))
        }
        _ => Err(syn::Error::new_spanned(
            &input.ident,
            "#[derive(FlyResource)] requires a named `store` field (or single-field tuple struct)",
        )),
    }
}

pub(crate) fn expand(input: &DeriveInput, paths: &FlyPaths) -> syn::Result<TokenStream2> {
    let cfg = parse_config(input)?;
    let store = store_access_expr(input, cfg.store_field.as_ref())?;
    let name = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    let entity = &cfg.entity;
    let lc = &paths.livecell;
    let json = &paths.serde_json;

    let default_label = name
        .to_string()
        .strip_suffix("Resource")
        .unwrap_or(&name.to_string())
        .to_owned();
    let label = cfg.label.unwrap_or(default_label);
    let plural = cfg.plural.unwrap_or_else(|| label.clone());

    let key_field_fn = cfg.key_field.map(|k| {
        quote! {
            fn key_field() -> &'static str { #k }
        }
    });
    let version_field_fn = cfg.version_field.map(|v| {
        quote! {
            fn version_field() -> ::core::option::Option<&'static str> { ::core::option::Option::Some(#v) }
        }
    });
    let table_fn = cfg.custom_table.then(|| {
        quote! {
            fn table(state: &#lc::sdui::TableState) -> #lc::sdui::Table {
                Self::resource_table(state)
            }
        }
    });
    let access_fn = if cfg.custom_access {
        quote! {
            async fn access(
                &self,
                viewer: &#lc::Viewer,
                id: ::core::option::Option<&Self::Id>,
            ) -> ::core::result::Result<#lc::fly::ResourceAccess, #lc::fly::ResourceError> {
                self.resource_access(viewer, id).await
            }
        }
    } else if let Some(prefix) = &cfg.permission {
        let sep = if prefix.contains(':') { ':' } else { '.' };
        let list_perm = format!("{prefix}{sep}list");
        let create_perm = format!("{prefix}{sep}create");
        let view_perm = format!("{prefix}{sep}view");
        let update_perm = format!("{prefix}{sep}update");
        let delete_perm = format!("{prefix}{sep}delete");
        let restore_branch = cfg.soft_delete.then(|| {
            let restore_perm = format!("{prefix}{sep}restore");
            quote! {
                if viewer.can(#restore_perm) {
                    access = access.allow(#lc::fly::ResourceOperation::Restore);
                }
            }
        });
        quote! {
            async fn access(
                &self,
                viewer: &#lc::Viewer,
                _id: ::core::option::Option<&Self::Id>,
            ) -> ::core::result::Result<#lc::fly::ResourceAccess, #lc::fly::ResourceError> {
                let mut access = #lc::fly::ResourceAccess::none();
                if viewer.can(#list_perm) { access = access.allow(#lc::fly::ResourceOperation::List); }
                if viewer.can(#create_perm) { access = access.allow(#lc::fly::ResourceOperation::Create); }
                if viewer.can(#view_perm) { access = access.allow(#lc::fly::ResourceOperation::View); }
                if viewer.can(#update_perm) { access = access.allow(#lc::fly::ResourceOperation::Update); }
                if viewer.can(#delete_perm) { access = access.allow(#lc::fly::ResourceOperation::Delete); }
                #restore_branch
                ::core::result::Result::Ok(access)
            }
        }
    } else {
        quote! {
            async fn access(
                &self,
                viewer: &#lc::Viewer,
                id: ::core::option::Option<&Self::Id>,
            ) -> ::core::result::Result<#lc::fly::ResourceAccess, #lc::fly::ResourceError> {
                self.resource_access(viewer, id).await
            }
        }
    };

    let soft_delete_fns = cfg.soft_delete.then(|| {
        quote! {
            async fn list_deleted(
                &self,
                viewer: &#lc::Viewer,
                query: &#lc::sdui::TableQuery,
            ) -> ::core::result::Result<#lc::sdui::RecordPage, #lc::fly::ResourceError> {
                ::core::result::Result::Ok((#store).list_deleted(viewer, query).await?)
            }

            async fn restore(
                &self,
                viewer: &#lc::Viewer,
                id: &Self::Id,
            ) -> ::core::result::Result<(), #lc::fly::ResourceError> {
                ::core::result::Result::Ok((#store).restore(viewer, id.0.clone()).await?)
            }
        }
    });

    let actions_fns = cfg.custom_actions.then(|| {
        quote! {
            fn actions() -> ::std::vec::Vec<#lc::fly::ResourceAction> {
                Self::resource_actions()
            }

            async fn authorize_action(
                &self,
                viewer: &#lc::Viewer,
                action: &str,
                id: ::core::option::Option<&Self::Id>,
            ) -> ::core::result::Result<bool, #lc::fly::ResourceError> {
                self.authorize_resource_action(viewer, action, id).await
            }

            async fn run_action(
                &self,
                viewer: &#lc::Viewer,
                action: &str,
                target: &#lc::fly::ActionTarget<Self::Id>,
                data: &#json::Value,
            ) -> ::core::result::Result<(), #lc::fly::ResourceError> {
                self.run_resource_action(viewer, action, target, data).await
            }
        }
    });

    Ok(quote! {
        impl #impl_generics #lc::fly::ResourceContract for #name #ty_generics #where_clause {
            type Record = <#entity as #lc::fly::seaorm::sea_orm::EntityTrait>::Model;
            type Id = #lc::fly::seaorm::RecordKey<
                <<#entity as #lc::fly::seaorm::sea_orm::EntityTrait>::PrimaryKey
                    as #lc::fly::seaorm::sea_orm::PrimaryKeyTrait>::ValueType
            >;

            fn label() -> ::std::string::String {
                #label.to_owned()
            }

            fn plural_label() -> ::std::string::String {
                #plural.to_owned()
            }

            #key_field_fn
            #version_field_fn
            #table_fn

            fn form() -> #lc::sdui::Schema {
                Self::resource_form()
            }

            #access_fn

            fn records(&self, viewer: &#lc::Viewer) -> #lc::sdui::SharedRecordSource {
                (#store).records(viewer)
            }

            async fn find(
                &self,
                viewer: &#lc::Viewer,
                id: &Self::Id,
            ) -> ::core::result::Result<Self::Record, #lc::fly::ResourceError> {
                (#store)
                    .find(viewer, id.0.clone())
                    .await?
                    .ok_or_else(|| #lc::fly::ResourceError::operation(#lc::fly::ResourceErrorKind::NotFound))
            }

            async fn create(
                &self,
                viewer: &#lc::Viewer,
                data: &#json::Value,
            ) -> ::core::result::Result<Self::Id, #lc::fly::ResourceError> {
                ::core::result::Result::Ok((#store).create(viewer, data).await?)
            }

            async fn update(
                &self,
                viewer: &#lc::Viewer,
                id: &Self::Id,
                data: &#json::Value,
            ) -> ::core::result::Result<(), #lc::fly::ResourceError> {
                ::core::result::Result::Ok((#store).update(viewer, id.0.clone(), data).await?)
            }

            async fn delete(
                &self,
                viewer: &#lc::Viewer,
                id: &Self::Id,
            ) -> ::core::result::Result<(), #lc::fly::ResourceError> {
                ::core::result::Result::Ok((#store).delete(viewer, id.0.clone()).await?)
            }

            #soft_delete_fns
            #actions_fns
        }
    })
}
