use crate::binding::Part;
use crate::{column, entity, path};
use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::punctuated::Punctuated;
use syn::{Attribute, Ident, ItemStruct, LitStr, Meta, Token};

/// 租户列在 `Column` 里的变体，`#[audit(history)]` 用它给历史行记下租户。
pub(crate) fn column_variant(attr: TokenStream, model: &ItemStruct) -> syn::Result<Ident> {
    let [column, _] = column::strings(attr, "tenant", ["column", "param"])?;
    let column = column.unwrap_or_else(default_column);
    Ok(column::variant(column::field(model, &column, "tenant")?))
}

fn default_column() -> LitStr {
    LitStr::new("tenant_id", Span::call_site())
}

pub(crate) fn impls(attr: TokenStream, model: &ItemStruct, recorded: bool) -> syn::Result<Part> {
    let [column, param] = column::strings(attr, "tenant", ["column", "param"])?;
    let column = column.unwrap_or_else(default_column);
    entity::require_entity_model(model, "tenant")?;
    if let Some(attr) = model.attrs.iter().find(|attr| model_ex(attr)) {
        return Err(syn::Error::new_spanned(
            attr,
            "#[tenant] does not support `model_ex` entities: their generated loaders query across tenants",
        ));
    }
    let root = path::root("tenant")?;
    let tenant = quote!(#root::tenant);
    let field = column::field(model, &column, "tenant")?;
    let key = match column::type_name(field).as_deref() {
        Some("i64") => quote!(#tenant::TenantKey::BigInt),
        Some("Uuid") => quote!(#tenant::TenantKey::Uuid),
        Some("String") => quote!(#tenant::TenantKey::Text),
        _ => {
            return Err(syn::Error::new_spanned(
                &field.ty,
                "#[tenant] column must be i64, Uuid or String",
            ))
        }
    };
    let variant = column::variant(field);
    let shadows = shadows(&tenant);
    let tokens = quote! {
        impl #tenant::TenantScoped for Entity {
            const TENANT: Column = Column::#variant;
            const KEY: #tenant::TenantKey = #key;
            const RECORDED: bool = #recorded;
        }

        #shadows
    };
    Ok(Part {
        tokens,
        param,
        history: false,
    })
}

/// 与 `EntityTrait`、`ActiveModelTrait`、`ModelTrait` 同名的固有方法，第一个参数是租户来源：固有方法优先于 trait 方法解析，
/// 所以不带租户的 `Entity::find()`、`model.insert(db)` 编译失败。跨租户的读写显式写 `<Entity as EntityTrait>::find()`。
/// 插入与批量更新返回只能执行的包装类型，返回后追加的 `on_conflict`、`col_expr` 与 `set` 编译失败。
fn shadows(tenant: &TokenStream) -> TokenStream {
    let p = quote!(#tenant::__private);
    let source = quote!(&impl #tenant::TenantSource);
    let id =
        quote!(impl ::core::convert::Into<<PrimaryKey as #p::sea_orm::PrimaryKeyTrait>::ValueType>);
    let result = |ty: TokenStream| quote!(::core::result::Result<#ty, #p::AppErr>);
    let select = result(quote!(#p::sea_orm::Select<Entity>));
    let update_many = quote!(#p::sea_orm::UpdateMany<Entity>);
    let delete_many = result(quote!(#p::sea_orm::DeleteMany<Entity>));
    let delete_one = result(quote!(#p::sea_orm::ValidatedDeleteOne<Entity>));
    let insert = result(quote!(#tenant::TenantInsert<ActiveModel>));
    let insert_many = result(quote!(#tenant::TenantInsertMany<ActiveModel>));
    let update = result(quote!(#p::sea_orm::ValidatedUpdateOne<ActiveModel>));
    let updated_many = result(quote!(#tenant::TenantUpdateMany<Entity>));
    let model = result(quote!(Model));
    let active = result(quote!(ActiveModel));
    let unit = result(quote!(()));
    let db = quote!(&impl #p::AsConnection);
    quote! {
        impl Entity {
            pub fn find(tenant: #source) -> #select {
                #p::find::<Entity>(tenant)
            }
            pub fn find_by_id(tenant: #source, id: #id) -> #select {
                #p::find_by_id::<Entity>(tenant, id.into())
            }
            pub fn update_many(tenant: #source, build: impl ::core::ops::FnOnce(#update_many) -> #update_many) -> #updated_many {
                #tenant::update_many_in(tenant, build(<Entity as #p::sea_orm::EntityTrait>::update_many()))
            }
            pub fn delete_many(tenant: #source) -> #delete_many {
                #p::delete_many::<Entity>(tenant)
            }
            pub fn delete_by_id(tenant: #source, id: #id) -> #delete_one {
                #p::delete_by_id::<Entity>(tenant, id.into())
            }
            pub fn insert(tenant: #source, model: ActiveModel) -> #insert {
                #p::insert::<ActiveModel>(tenant, model)
            }
            pub fn insert_many(tenant: #source, models: impl ::core::iter::IntoIterator<Item = ActiveModel>) -> #insert_many {
                #p::insert_many::<ActiveModel>(tenant, models)
            }
            pub fn update(tenant: #source, model: ActiveModel) -> #update {
                #p::update::<ActiveModel>(tenant, model)
            }
            pub fn delete(tenant: #source, model: ActiveModel) -> #delete_one {
                #p::delete::<ActiveModel>(tenant, model)
            }
        }

        impl ActiveModel {
            pub async fn insert(self, tenant: #source, db: #db) -> #model {
                #tenant::insert_in(tenant, db, self).await
            }
            pub async fn update(self, tenant: #source, db: #db) -> #model {
                #tenant::update_in(tenant, db, self).await
            }
            pub async fn save(self, tenant: #source, db: #db) -> #active {
                #tenant::save_in(tenant, db, self).await
            }
            pub async fn delete(self, tenant: #source, db: #db) -> #unit {
                #tenant::delete_in(tenant, db, self).await
            }
        }

        impl Model {
            pub async fn delete(self, tenant: #source, db: #db) -> #unit {
                let model = <Model as #p::sea_orm::IntoActiveModel<ActiveModel>>::into_active_model(self);
                #tenant::delete_in(tenant, db, model).await
            }
        }
    }
}

/// `#[sea_orm(model_ex)]` 生成的 loader 直接调用 `Entity::find()`，与上面的固有方法冲突，而且不带租户条件。
fn model_ex(attr: &Attribute) -> bool {
    attr.path().is_ident("sea_orm")
        && attr
            .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
            .is_ok_and(|metas| metas.iter().any(|meta| meta.path().is_ident("model_ex")))
}
