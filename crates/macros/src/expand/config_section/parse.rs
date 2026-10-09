use crate::support::set_once;
use syn::ext::IdentExt;
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::{Attribute, DeriveInput, Expr, ExprArray, Field, LitStr, Meta, Path, Token, Type};

const ATTR: &str = "config";

#[derive(Default)]
pub(super) struct Container {
    pub(super) namespace: Option<LitStr>,
    pub(super) check: Option<Path>,
    pub(super) owners: Vec<Type>,
    pub(super) cluster_consistent: Vec<LitStr>,
}

pub(super) struct DefaultField<'a> {
    pub(super) key: String,
    pub(super) ty: &'a Type,
    pub(super) value: Expr,
    /// 字段上的 `serde(with)` 与 `serialize_with`：缺省值按配置文件里的写法编码，与读取时同一套规则。
    pub(super) serialize_with: Vec<Meta>,
}

pub(super) fn container(input: &DeriveInput) -> syn::Result<Container> {
    let mut container = Container::default();
    for attr in input.attrs.iter().filter(|attr| attr.path().is_ident(ATTR)) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("namespace") {
                let value: LitStr = meta.value()?.parse()?;
                validate_namespace(&value)?;
                set_once(ATTR, &mut container.namespace, value, &meta)
            } else if meta.path.is_ident("check") {
                let value: Path = meta.value()?.parse()?;
                set_once(ATTR, &mut container.check, value, &meta)
            } else if meta.path.is_ident("owner") {
                container.owners.push(meta.value()?.parse()?);
                Ok(())
            } else if meta.path.is_ident("cluster_consistent") {
                let array: ExprArray = meta.value()?.parse()?;
                container.cluster_consistent = string_list(&array)?;
                Ok(())
            } else {
                Err(meta.error("unsupported #[config] argument on the struct; expected namespace = \"..\", check = function, owner = PluginType or cluster_consistent = [\"key\"]"))
            }
        })?;
    }
    if let Some(rename_all) = serde_items(&input.attrs)?
        .into_iter()
        .find(|item| item.path().is_ident("rename_all"))
    {
        return Err(syn::Error::new_spanned(
            rename_all,
            "#[derive(ConfigSection)] keys are the snake_case field names; remove #[serde(rename_all)] and rename single fields with #[serde(rename = \"..\")]",
        ));
    }
    Ok(container)
}

pub(super) fn default_field(field: &Field) -> syn::Result<Option<DefaultField<'_>>> {
    let mut value: Option<Expr> = None;
    for attr in field.attrs.iter().filter(|attr| attr.path().is_ident(ATTR)) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("default") {
                let parsed: Expr = meta.value()?.parse()?;
                set_once(ATTR, &mut value, parsed, &meta)
            } else {
                Err(meta
                    .error("unsupported #[config] argument on a field; expected default = value"))
            }
        })?;
    }
    let Some(value) = value else {
        return Ok(None);
    };
    let ident = field
        .ident
        .as_ref()
        .expect("named fields checked by the caller");
    let mut key = ident.unraw().to_string();
    let mut serialize_with = Vec::new();
    for item in serde_items(&field.attrs)? {
        if item.path().is_ident("flatten") {
            return Err(syn::Error::new_spanned(
                item,
                "#[config(default)] cannot apply to a #[serde(flatten)] field; give the defaults on the inner fields",
            ));
        }
        if item.path().is_ident("rename") {
            if let Meta::NameValue(pair) = &item {
                if let Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(name),
                    ..
                }) = &pair.value
                {
                    key = name.value();
                }
            }
        }
        if item.path().is_ident("with") || item.path().is_ident("serialize_with") {
            serialize_with.push(item);
        }
    }
    Ok(Some(DefaultField {
        key,
        ty: &field.ty,
        value,
        serialize_with,
    }))
}

fn string_list(array: &ExprArray) -> syn::Result<Vec<LitStr>> {
    array
        .elems
        .iter()
        .map(|element| match element {
            Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(key), .. }) => Ok(key.clone()),
            other => Err(syn::Error::new_spanned(
                other,
                "#[config] cluster_consistent takes key literals relative to the namespace; write cluster_consistent = [\"currency\"]",
            )),
        })
        .collect()
}

fn serde_items(attrs: &[Attribute]) -> syn::Result<Vec<Meta>> {
    let mut items = Vec::new();
    for attr in attrs.iter().filter(|attr| attr.path().is_ident("serde")) {
        let Meta::List(list) = &attr.meta else {
            continue;
        };
        items.extend(Punctuated::<Meta, Token![,]>::parse_terminated.parse2(list.tokens.clone())?);
    }
    Ok(items)
}

/// 类型名去掉 `Config` 后缀再转 snake_case：`ChatConfig` -> `chat`，`TaskQueuesConfig` -> `task_queues`。
pub(super) fn default_namespace(ident: &syn::Ident) -> syn::Result<LitStr> {
    let name = ident.unraw().to_string();
    let stem = name.strip_suffix("Config").unwrap_or(&name);
    let chars: Vec<char> = stem.chars().collect();
    let mut namespace = String::new();
    for (index, &current) in chars.iter().enumerate() {
        if current.is_ascii_uppercase() && index > 0 {
            let previous = chars[index - 1];
            let next_lower = chars.get(index + 1).is_some_and(char::is_ascii_lowercase);
            if previous.is_ascii_lowercase()
                || previous.is_ascii_digit()
                || (previous.is_ascii_uppercase() && next_lower)
            {
                namespace.push('_');
            }
        }
        namespace.push(current.to_ascii_lowercase());
    }
    let literal = LitStr::new(&namespace, ident.span());
    validate_namespace(&literal).map_err(|_| {
        syn::Error::new_spanned(
            ident,
            "#[derive(ConfigSection)] cannot derive a namespace from this type name; write #[config(namespace = \"..\")]",
        )
    })?;
    Ok(literal)
}

/// 点分键的每一段都是小写 ASCII、数字或 `_`，与配置文件和 `KXED__` 环境变量的写法一致。
fn validate_namespace(value: &LitStr) -> syn::Result<()> {
    let text = value.value();
    let valid = !text.is_empty()
        && text.split('.').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        });
    if valid {
        Ok(())
    } else {
        Err(syn::Error::new_spanned(
            value,
            "#[config] namespace must be dot-separated lowercase ASCII letters, digits or '_', for example namespace = \"billing\"",
        ))
    }
}
