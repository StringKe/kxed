mod parse;

use crate::support::{core_path, CratePath};
use parse::{container, default_field, default_namespace, secret_key, DefaultField};
use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::{quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{Data, DeriveInput, Expr, Fields, Lit};

const DERIVE: &str = "#[derive(ConfigSection)]";

pub(crate) fn expand(item: TokenStream) -> TokenStream {
    let input = syn::parse_macro_input!(item as DeriveInput);
    let core = match core_path(DERIVE) {
        Ok(path) => path,
        Err(error) => return error,
    };
    match generate(&input, &core) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

fn generate(input: &DeriveInput, core: &CratePath) -> syn::Result<TokenStream2> {
    if !input.generics.params.is_empty() || input.generics.where_clause.is_some() {
        return Err(syn::Error::new_spanned(
            &input.generics,
            "#[derive(ConfigSection)] requires a non-generic struct; move the type parameter into a concrete field type",
        ));
    }
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "#[derive(ConfigSection)] supports structs with named fields only",
        ));
    };
    let Fields::Named(fields) = &data.fields else {
        return Err(syn::Error::new_spanned(
            &data.fields,
            "#[derive(ConfigSection)] supports structs with named fields only; each field is a key under the namespace",
        ));
    };
    let settings = container(input)?;
    let ident = &input.ident;
    let namespace = match settings.namespace {
        Some(namespace) => namespace,
        None => default_namespace(ident)?,
    };
    let defaults = fields
        .named
        .iter()
        .filter_map(|field| default_field(field).transpose())
        .collect::<syn::Result<Vec<_>>>()?;
    defaults.iter().try_for_each(literal_shape)?;
    let mut secrets = fields
        .named
        .iter()
        .filter_map(|field| secret_key(field).transpose())
        .collect::<syn::Result<Vec<_>>>()?;
    secrets.extend(settings.secret_keys.iter().map(syn::LitStr::value));
    let private = &core.private;
    let entries = defaults
        .iter()
        .map(|field| default_entry(field, core, &namespace.value()));
    let validate = settings.check.map(|check| {
        let outcome = quote_spanned! {check.span()=>
            #private::ConfigCheckOutcome::into_check_result(#check(self))
        };
        quote! {
            fn validate(&self) -> ::core::result::Result<(), #private::ConfigError> {
                #outcome.map_err(|message| #private::ConfigError::section(Self::NAMESPACE, message))
            }
        }
    });
    let owners = &settings.owners;
    let plugins = (!owners.is_empty()).then(|| quote!(, plugins = [#(#owners),*]));
    let keys = &settings.cluster_consistent;
    let deserializable = deserializable(ident, private);
    Ok(quote! {
        #deserializable

        impl #private::ConfigSection for #ident {
            const NAMESPACE: &'static str = #namespace;

            fn defaults() -> #private::__serde_json::Value {
                let mut __kxed_map = #private::__serde_json::Map::new();
                #(#entries)*
                #private::__serde_json::Value::Object(__kxed_map)
            }

            #validate
        }

        #private::config_section!(#ident #plugins, cluster_consistent = [#(#keys),*], secret_keys = [#(#secrets),*]);
    })
}

/// derive 宏看不到同级的 `#[derive(Deserialize)]`，只能按类型约束判断；守卫在 wfcheck 阶段失败，
/// 排在 `ConfigSection: DeserializeOwned` 的两条原始约束报错之前；约束写在字段类型的泛型上 rustc 才报这里的提示。
fn deserializable(ident: &syn::Ident, private: &TokenStream2) -> TokenStream2 {
    quote_spanned! {ident.span()=>
        const _: () = {
            #[diagnostic::on_unimplemented(
                message = "#[derive(ConfigSection)] needs `{Self}` to implement `Deserialize`",
                label = "add `Deserialize` next to `ConfigSection`: `#[derive(Deserialize, ConfigSection)]`",
                note = "the section is read from the config sources with serde; the following 2 E0277 errors about `Deserialize<'de>` and `DeserializeOwned` have the same cause"
            )]
            trait ConfigSectionIsDeserializable {}
            #[diagnostic::do_not_recommend]
            impl<T: #private::__serde::de::DeserializeOwned> ConfigSectionIsDeserializable for T {}
            #[allow(dead_code)]
            struct ConfigSectionMustDeserialize<T: ConfigSectionIsDeserializable>(T);
            #[allow(dead_code)]
            struct __KxedConfigGuard(ConfigSectionMustDeserialize<#ident>);
        };
    }
}

const NUMBERS: [&str; 14] = [
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize", "f32",
    "f64",
];

/// 数字、bool 与 String 字段的字面量写错时直接报错，否则 rustc 会列出依赖图里全部 `From` 实现。
fn literal_shape(field: &DefaultField<'_>) -> syn::Result<()> {
    let Expr::Lit(literal) = &field.value else {
        return Ok(());
    };
    let syn::Type::Path(path) = field.ty else {
        return Ok(());
    };
    let Some(last) = path.path.segments.last() else {
        return Ok(());
    };
    let name = last.ident.to_string();
    let hint = match (name.as_str(), &literal.lit) {
        (number, Lit::Str(_) | Lit::Bool(_)) if NUMBERS.contains(&number) => {
            format!("`{number}` field takes a number literal; write default = 50 without quotes")
        }
        ("bool", Lit::Str(_) | Lit::Int(_) | Lit::Float(_)) => {
            "`bool` field takes default = true or default = false without quotes".to_owned()
        }
        ("String", Lit::Int(_) | Lit::Float(_) | Lit::Bool(_)) => {
            "`String` field takes a string literal; write default = \"value\"".to_owned()
        }
        _ => return Ok(()),
    };
    Err(syn::Error::new_spanned(literal, hint))
}

/// 缺省值先按字段类型做一次赋值，类型不符在编译期报错；再按字段的 serde 编码写进 `defaults()`。
fn default_entry(field: &DefaultField<'_>, core: &CratePath, namespace: &str) -> TokenStream2 {
    let private = &core.private;
    let serde = core.serde();
    let DefaultField {
        key,
        ty,
        value,
        serialize_with,
    } = field;
    let value = match value {
        Expr::Lit(literal) if matches!(literal.lit, Lit::Str(_)) => {
            quote!(::core::convert::From::from(#value))
        }
        _ => quote!(#value),
    };
    let encode = if serialize_with.is_empty() {
        quote!(#private::__serde_json::to_value(&__kxed_value))
    } else {
        quote! {{
            #[derive(#private::__serde::Serialize)]
            #[serde(crate = #serde)]
            struct __KxedDefault {
                #[serde(#(#serialize_with),*)]
                value: #ty,
            }
            #private::__serde_json::to_value(__KxedDefault { value: __kxed_value }).map(|mut encoded| {
                encoded
                    .get_mut("value")
                    .map(#private::__serde_json::Value::take)
                    .unwrap_or_default()
            })
        }}
    };
    let path = format!("{namespace}.{key}");
    quote! {
        {
            let __kxed_value: #ty = #value;
            let __kxed_encoded = #encode.unwrap_or_else(|error| {
                ::core::panic!("config default for {} cannot be encoded: {}", #path, error)
            });
            __kxed_map.insert(::std::string::String::from(#key), __kxed_encoded);
        }
    }
}
