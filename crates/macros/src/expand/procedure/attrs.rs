use super::http::{parse_route, HttpBinding, HttpVerb};
use super::Kind;
use crate::support::{set_flag_once, set_once};
use proc_macro::TokenStream;
use syn::meta::ParseNestedMeta;
use syn::{Expr, LitStr};

/// 宏属性：全部可选。同一属性写多次时每一次都要满足，写成列表时满足其一即可。
#[derive(Default)]
pub(super) struct Args {
    pub(super) public: bool,
    pub(super) internal: bool,
    pub(super) name: Option<LitStr>,
    pub(super) http: Option<HttpBinding>,
    pub(super) http_status: Option<syn::LitInt>,
    pub(super) roles: Vec<Vec<LitStr>>,
    pub(super) permissions: Vec<Vec<LitStr>>,
    pub(super) can: Vec<Vec<LitStr>>,
    pub(super) rate_limit: Option<Expr>,
    pub(super) position: Option<Position>,
    pub(super) idempotent: bool,
    /// `recent_auth = "15m"` 展开成的秒数。
    pub(super) recent_auth: Option<u64>,
    pub(super) errors: Vec<syn::Path>,
    /// `delivery = "lossy" | "reliable"` 对应的 `Delivery` 变体名。
    pub(super) delivery: Option<proc_macro2::TokenStream>,
    /// `topic = "order.{id}"`：订阅推送的 topic 模板，占位由 input 的同名顶层字段填。
    pub(super) topic: Option<LitStr>,
    /// `emits = E`：覆盖事件名；缺省取流元素类型的 `ToSchema` 名。
    pub(super) emits: Option<syn::Path>,
    /// `snapshot = read`：订阅建立后读一次、作为流首元素发出的函数。
    pub(super) snapshot: Option<syn::Path>,
    /// `group = "billing"`：治理分组名称。
    pub(super) group: Option<LitStr>,
    /// `risk = "low" | "medium" | "high"` 对应的 `ProcedureRisk` 变体名。
    pub(super) risk: Option<proc_macro2::TokenStream>,
    /// `dry_run`（或 `supports_dry_run`）：声明该 procedure 支持无副作用演练预览。
    pub(super) dry_run: bool,
}

/// 函数体在哪里执行；缺省是接收请求的进程。
pub(super) enum Position {
    Dispatch,
    Task(proc_macro2::TokenStream),
    Resident { ty: Box<syn::Type>, key: syn::Ident },
}

pub(super) fn parse(kind: Kind, attr: TokenStream) -> syn::Result<Args> {
    let label = kind.attribute();
    let mut args = Args::default();
    let mut public = None;
    let mut internal = None;
    let mut idempotent = None;
    let mut dry_run = None;
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("public") {
            set_flag_once(label, &mut public, (), &meta)
        } else if meta.path.is_ident("internal") {
            set_flag_once(label, &mut internal, (), &meta)
        } else if meta.path.is_ident("name") {
            let value: LitStr = meta.value()?.parse()?;
            set_once(label, &mut args.name, value, &meta)
        } else if meta.path.is_ident("get") {
            parse_route(label, &mut args.http, HttpVerb::Get, &meta)
        } else if meta.path.is_ident("post") {
            parse_route(label, &mut args.http, HttpVerb::Post, &meta)
        } else if meta.path.is_ident("put") {
            parse_route(label, &mut args.http, HttpVerb::Put, &meta)
        } else if meta.path.is_ident("patch") {
            parse_route(label, &mut args.http, HttpVerb::Patch, &meta)
        } else if meta.path.is_ident("delete") {
            parse_route(label, &mut args.http, HttpVerb::Delete, &meta)
        } else if meta.path.is_ident("status") {
            let value: syn::LitInt = meta.value()?.parse()?;
            set_once(label, &mut args.http_status, value, &meta)
        } else if meta.path.is_ident("role") {
            args.roles.push(names(label, &meta)?);
            Ok(())
        } else if meta.path.is_ident("permission") {
            args.permissions.push(names(label, &meta)?);
            Ok(())
        } else if meta.path.is_ident("can") {
            args.can.push(names(label, &meta)?);
            Ok(())
        } else if meta.path.is_ident("rate_limit") {
            let value: Expr = meta.value()?.parse()?;
            set_once(label, &mut args.rate_limit, value, &meta)
        } else if meta.path.is_ident("idempotent") {
            set_flag_once(label, &mut idempotent, (), &meta)
        } else if meta.path.is_ident("recent_auth") {
            let value: LitStr = meta.value()?.parse()?;
            let seconds = recent_auth(label, &value)?;
            set_once(label, &mut args.recent_auth, seconds, &meta)
        } else if meta.path.is_ident("delivery") {
            let value: LitStr = meta.value()?.parse()?;
            let variant = match value.value().as_str() {
                "lossy" => quote::quote!(Lossy),
                "reliable" => quote::quote!(Reliable),
                _ => {
                    return Err(syn::Error::new_spanned(
                        &value,
                        format!("#[{label}(delivery = ..)] is \"lossy\" or \"reliable\"; leave it out for ordered delivery"),
                    ))
                }
            };
            set_once(label, &mut args.delivery, variant, &meta)
        } else if meta.path.is_ident("topic") {
            let value: LitStr = meta.value()?.parse()?;
            set_once(label, &mut args.topic, value, &meta)
        } else if meta.path.is_ident("emits") {
            let value: syn::Path = meta.value()?.parse()?;
            set_once(label, &mut args.emits, value, &meta)
        } else if meta.path.is_ident("snapshot") {
            let value: syn::Path = meta.value()?.parse()?;
            set_once(label, &mut args.snapshot, value, &meta)
        } else if meta.path.is_ident("group") {
            let value: LitStr = meta.value()?.parse()?;
            set_once(label, &mut args.group, value, &meta)
        } else if meta.path.is_ident("risk") {
            let value: LitStr = meta.value()?.parse()?;
            let variant = match value.value().as_str() {
                "low" => quote::quote!(Low),
                "medium" => quote::quote!(Medium),
                "high" => quote::quote!(High),
                _ => {
                    return Err(syn::Error::new_spanned(
                        &value,
                        format!("#[{label}(risk = ..)] must be \"low\", \"medium\" or \"high\""),
                    ))
                }
            };
            set_once(label, &mut args.risk, variant, &meta)
        } else if meta.path.is_ident("dry_run") || meta.path.is_ident("supports_dry_run") {
            set_flag_once(label, &mut dry_run, (), &meta)
        } else if meta.path.is_ident("errors") {
            let value = meta.value()?;
            let content;
            syn::bracketed!(content in value);
            let items = content.parse_terminated(syn::Path::parse_mod_style, syn::Token![,])?;
            args.errors.extend(items);
            Ok(())
        } else if meta.path.is_ident("dispatch") {
            place(label, &mut args.position, Position::Dispatch, &meta)
        } else if meta.path.is_ident("task") {
            let value = task_arguments(label, &meta)?;
            place(label, &mut args.position, Position::Task(value), &meta)
        } else if meta.path.is_ident("resident") {
            let value = resident(label, &meta)?;
            place(label, &mut args.position, value, &meta)
        } else if meta.path.is_ident("path") || meta.path.is_ident("route") {
            Err(meta.error(format!(
                "unsupported #[{label}] argument; bind an HTTP route using the method name, e.g. #[{label}(get = \"/...\")] or #[mutation(post = \"/...\")]"
            )))
        } else if meta.path.is_ident("roles") || meta.path.is_ident("permissions") {
            Err(meta.error(format!(
                "unsupported #[{label}] argument; write singular `role = [..]` or `permission = [..]`"
            )))
        } else if meta.path.is_ident("auth") || meta.path.is_ident("authenticated") {
            Err(meta.error(format!(
                "unsupported #[{label}] argument; external procedures require authentication by default (omit it, or write `public` for anonymous access)"
            )))
        } else {
            Err(meta.error(format!(
                "unsupported #[{label}] argument; expected public, internal, name, get, post, put, patch, delete, status, role, permission, can, rate_limit, idempotent, recent_auth, errors, delivery, topic, emits, snapshot, group, risk, dry_run, dispatch, task or resident"
            )))
        }
    });
    syn::parse::Parser::parse(parser, attr)?;
    args.public = public.is_some();
    args.internal = internal.is_some();
    args.idempotent = idempotent.is_some();
    args.dry_run = dry_run.is_some();
    Ok(args)
}

impl Args {
    pub(super) fn governance_tokens(&self) -> proc_macro2::TokenStream {
        let group = match &self.group {
            Some(group) => quote::quote!(::core::option::Option::Some(#group)),
            None => quote::quote!(::core::option::Option::None),
        };
        let risk = self.risk.clone().unwrap_or_else(|| quote::quote!(Low));
        let supports_dry_run = self.dry_run;
        quote::quote! {
            __p::ProcedureGovernance {
                group: #group,
                risk: __p::ProcedureRisk::#risk,
                supports_dry_run: #supports_dry_run,
            }
        }
    }
}

/// 近期认证按整秒判定，所以只收整秒、至少 1 秒的时长。
fn recent_auth(label: &str, value: &LitStr) -> syn::Result<u64> {
    kxed_duration::parse_duration(value.value().trim())
        .ok()
        .filter(|age| age.subsec_nanos() == 0 && age.as_secs() > 0)
        .map(|age| age.as_secs())
        .ok_or_else(|| {
            syn::Error::new_spanned(
                value,
                format!(
                    "#[{label}(recent_auth = ..)] takes whole seconds such as \"900s\" or \"15m\""
                ),
            )
        })
}

fn place(
    label: &str,
    slot: &mut Option<Position>,
    value: Position,
    meta: &ParseNestedMeta<'_>,
) -> syn::Result<()> {
    if slot.replace(value).is_some() {
        return Err(meta.error(format!(
            "#[{label}] takes one execution position; dispatch, task and resident are mutually exclusive"
        )));
    }
    Ok(())
}

const TASK_ARGUMENTS: [&str; 11] = [
    "queue",
    "retry",
    "unique",
    "unique_until",
    "unique_period",
    "unique_on_conflict",
    "exclusive",
    "exclusive_policy",
    "rate",
    "global_concurrency",
    "encrypted",
];

/// `task` 或 `task(queue = "imports")`：只收白名单参数，原样交给展开出的 `#[task]` 校验取值。
fn task_arguments(
    label: &str,
    meta: &ParseNestedMeta<'_>,
) -> syn::Result<proc_macro2::TokenStream> {
    if !meta.input.peek(syn::token::Paren) {
        return Ok(proc_macro2::TokenStream::new());
    }
    let content;
    syn::parenthesized!(content in meta.input);
    let tokens: proc_macro2::TokenStream = content.parse()?;
    let parser = syn::meta::parser(|inner| {
        if !TASK_ARGUMENTS.iter().any(|name| inner.path.is_ident(name)) {
            return Err(inner.error(format!(
                "#[{label}(task(..))] accepts {}; for name, aliases, priority, dead_letter, limits, hooks, Map or MapReduce write a #[task] and submit it from the body",
                TASK_ARGUMENTS.join(", ")
            )));
        }
        if inner.input.peek(syn::Token![=]) {
            inner.value()?.parse::<Expr>()?;
        }
        Ok(())
    });
    syn::parse::Parser::parse2(parser, tokens.clone())?;
    Ok(tokens)
}

/// `resident(Auction, key = "lot")`：key 是 input 里的字段名。
fn resident(label: &str, meta: &ParseNestedMeta<'_>) -> syn::Result<Position> {
    if !meta.input.peek(syn::token::Paren) {
        return Err(meta.error(format!(
            "#[{label}(resident(Type, key = \"field\"))] takes the resident type and input key field in parentheses"
        )));
    }
    let content;
    syn::parenthesized!(content in meta.input);
    let ty: Box<syn::Type> = Box::new(content.parse()?);
    if !content.peek(syn::Token![,]) {
        return Err(syn::Error::new_spanned(
            &ty,
            format!(
                "#[{label}(resident(Type, key = \"field\"))] requires `, key = \"<field>\"` after the resident type"
            ),
        ));
    }
    content.parse::<syn::Token![,]>()?;
    let name: syn::Ident = content.parse()?;
    if name != "key" {
        return Err(syn::Error::new(
            name.span(),
            format!("#[{label}(resident(Type, key = \"field\"))] names the input field that picks the resident"),
        ));
    }
    content.parse::<syn::Token![=]>()?;
    let field: LitStr = content.parse()?;
    let key = syn::parse_str::<syn::Ident>(&field.value())
        .map_err(|_| syn::Error::new_spanned(&field, "resident key must be an input field name"))?;
    Ok(Position::Resident { ty, key })
}

/// `role = "admin"` 或 `role = ["admin", "ops"]`。
fn names(label: &str, meta: &ParseNestedMeta<'_>) -> syn::Result<Vec<LitStr>> {
    let value = meta.value()?;
    if value.peek(syn::token::Bracket) {
        let content;
        syn::bracketed!(content in value);
        let items =
            content.parse_terminated(<LitStr as syn::parse::Parse>::parse, syn::Token![,])?;
        let items: Vec<LitStr> = items.into_iter().collect();
        if items.is_empty() {
            return Err(meta.error(format!("#[{label}] list must name at least one value")));
        }
        Ok(items)
    } else {
        Ok(vec![value.parse()?])
    }
}
