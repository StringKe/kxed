use crate::support::{set_flag_once, set_once};
use syn::ext::IdentExt;
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::{
    Attribute, DeriveInput, Expr, ExprArray, Field, GenericArgument, LitStr, Meta, Path,
    PathArguments, Token, Type,
};

const ATTR: &str = "config";

#[derive(Default)]
pub(super) struct Container {
    pub(super) namespace: Option<LitStr>,
    pub(super) check: Option<Path>,
    pub(super) owners: Vec<Type>,
    pub(super) cluster_consistent: Vec<LitStr>,
    /// 嵌套结构体里的 secret：derive 只看得到本结构体的字段，更深的键要写出相对 namespace 的路径。
    pub(super) secret_keys: Vec<LitStr>,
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
            } else if meta.path.is_ident("owners") {
                let value = meta.value()?;
                if !value.peek(syn::token::Bracket) {
                    return Err(meta.error(
                        "#[config(owners = [PluginType])] requires square brackets around plugin types",
                    ));
                }
                let content;
                syn::bracketed!(content in value);
                container.owners.extend(Punctuated::<Type, Token![,]>::parse_terminated(&content)?);
                Ok(())
            } else if meta.path.is_ident("owner") {
                Err(meta.error("#[config] uses plural `owners = [PluginType]`"))
            } else if meta.path.is_ident("cluster_consistent") {
                let array: ExprArray = meta.value()?.parse()?;
                container.cluster_consistent = string_list(&array)?;
                Ok(())
            } else if meta.path.is_ident("secret_keys") {
                let array: ExprArray = meta.value()?.parse()?;
                container.secret_keys = string_list(&array)?;
                Ok(())
            } else {
                Err(meta.error("unsupported #[config] argument on the struct; expected namespace = \"..\", check = function, owners = [PluginType], cluster_consistent = [\"key\"] or secret_keys = [\"nested.key\"]"))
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

struct FieldAttr {
    default: Option<Expr>,
    secret: bool,
}

fn field_attr(field: &Field) -> syn::Result<FieldAttr> {
    let mut default: Option<Expr> = None;
    let mut secret: Option<()> = None;
    for attr in field.attrs.iter().filter(|attr| attr.path().is_ident(ATTR)) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("default") {
                let parsed: Expr = meta.value()?.parse()?;
                set_once(ATTR, &mut default, parsed, &meta)
            } else if meta.path.is_ident("secret") {
                set_flag_once(ATTR, &mut secret, (), &meta)
            } else {
                Err(meta.error(
                    "unsupported #[config] argument on a field; expected default = value or secret",
                ))
            }
        })?;
    }
    Ok(FieldAttr {
        default,
        secret: secret.is_some(),
    })
}

pub(super) fn default_field(field: &Field) -> syn::Result<Option<DefaultField<'_>>> {
    let Some(value) = field_attr(field)?.default else {
        return Ok(None);
    };
    let items = serde_items(&field.attrs)?;
    if let Some(flatten) = items.iter().find(|item| item.path().is_ident("flatten")) {
        return Err(syn::Error::new_spanned(
            flatten,
            "#[config(default)] cannot apply to a #[serde(flatten)] field; give the defaults on the inner fields",
        ));
    }
    let serialize_with = items
        .iter()
        .filter(|item| item.path().is_ident("with") || item.path().is_ident("serialize_with"))
        .cloned()
        .collect();
    Ok(Some(DefaultField {
        key: field_key(field, &items),
        ty: &field.ty,
        value,
        serialize_with,
    }))
}

/// 登记为 secret 的键：`#[config(secret)]`，或类型里出现 `Secret`/`SecretString`（含 `Option`、`Vec`、map 的参数）。
/// 字段的每个 `#[serde(alias = "..")]` 也是部署配置里可以写的键名，一并登记，按别名写的值同样不显示原文。
pub(super) fn secret_keys(field: &Field) -> syn::Result<Vec<String>> {
    let explicit = field_attr(field)?.secret;
    if !explicit && !mentions_secret(&field.ty) {
        return Ok(Vec::new());
    }
    let items = serde_items(&field.attrs)?;
    match items.iter().find(|item| item.path().is_ident("flatten")) {
        Some(flatten) if explicit => Err(syn::Error::new_spanned(
            flatten,
            "#[config(secret)] cannot apply to a #[serde(flatten)] field; mark the inner fields",
        )),
        Some(_) => Ok(Vec::new()),
        None => {
            let mut keys = vec![field_key(field, &items)];
            keys.extend(serde_names(&items, "alias"));
            Ok(keys)
        }
    }
}

fn mentions_secret(ty: &Type) -> bool {
    let Type::Path(path) = ty else {
        return false;
    };
    path.path.segments.iter().any(|segment| {
        segment.ident == "Secret"
            || segment.ident == "SecretString"
            || match &segment.arguments {
                PathArguments::AngleBracketed(angle) => angle.args.iter().any(
                    |argument| matches!(argument, GenericArgument::Type(inner) if mentions_secret(inner)),
                ),
                _ => false,
            }
    })
}

/// 配置里的键名：字段名去掉 `r#`，有 `#[serde(rename = "..")]` 时以它为准。
fn field_key(field: &Field, serde: &[Meta]) -> String {
    let rename = serde_names(serde, "rename").next();
    rename.unwrap_or_else(|| {
        field
            .ident
            .as_ref()
            .expect("named fields checked by the caller")
            .unraw()
            .to_string()
    })
}

/// `#[serde(<name> = "..")]` 的字符串值，按书写顺序；`alias` 可以写多次。
fn serde_names<'a>(serde: &'a [Meta], name: &'a str) -> impl Iterator<Item = String> + 'a {
    serde.iter().filter_map(move |item| match item {
        Meta::NameValue(pair) if pair.path.is_ident(name) => match &pair.value {
            Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(value),
                ..
            }) => Some(value.value()),
            _ => None,
        },
        _ => None,
    })
}

fn string_list(array: &ExprArray) -> syn::Result<Vec<LitStr>> {
    array
        .elems
        .iter()
        .map(|element| match element {
            Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(key), .. }) => Ok(key.clone()),
            other => Err(syn::Error::new_spanned(
                other,
                "#[config] cluster_consistent and secret_keys take key literals relative to the namespace; write cluster_consistent = [\"currency\"]",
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
