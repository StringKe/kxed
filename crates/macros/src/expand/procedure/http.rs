use super::Kind;
use proc_macro2::TokenStream as Tokens;
use quote::quote;
use std::collections::BTreeSet;
use syn::LitStr;
use syn::meta::ParseNestedMeta;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HttpVerb {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl HttpVerb {
    fn attr_name(self) -> &'static str {
        match self {
            Self::Get => "get",
            Self::Post => "post",
            Self::Put => "put",
            Self::Patch => "patch",
            Self::Delete => "delete",
        }
    }

    fn variant_tokens(self) -> Tokens {
        match self {
            Self::Get => quote!(Get),
            Self::Post => quote!(Post),
            Self::Put => quote!(Put),
            Self::Patch => quote!(Patch),
            Self::Delete => quote!(Delete),
        }
    }
}

pub(super) struct HttpBinding {
    pub(super) verb: HttpVerb,
    pub(super) path: LitStr,
}

pub(super) fn parse_route(
    label: &str,
    slot: &mut Option<HttpBinding>,
    verb: HttpVerb,
    meta: &ParseNestedMeta<'_>,
) -> syn::Result<()> {
    let path: LitStr = meta.value()?.parse()?;
    if slot.replace(HttpBinding { verb, path }).is_some() {
        return Err(meta.error(format!(
            "#[{label}] takes at most one HTTP route attribute (get, post, put, patch or delete)"
        )));
    }
    Ok(())
}

pub(super) fn tokens(binding: Option<&HttpBinding>, status: Option<&syn::LitInt>) -> Tokens {
    match binding {
        None => quote!(::core::option::Option::None),
        Some(binding) => {
            let variant = binding.verb.variant_tokens();
            let path = &binding.path;
            let status = match status.and_then(|lit| lit.base10_parse::<u16>().ok()) {
                Some(code) => quote!(::core::option::Option::Some(#code)),
                None => quote!(::core::option::Option::None),
            };
            quote!(::core::option::Option::Some(__p::HttpRoute {
                method: __p::HttpMethod::#variant,
                path: #path,
                status: #status,
            }))
        }
    }
}

pub(super) fn check_status(
    kind: Kind,
    binding: Option<&HttpBinding>,
    status: Option<&syn::LitInt>,
) -> Result<(), syn::Error> {
    let Some(lit) = status else {
        return Ok(());
    };
    let label = kind.attribute();
    if binding.is_none() {
        return Err(syn::Error::new_spanned(
            lit,
            format!(
                "#[{label}(status = ..)] requires an HTTP route attribute (get, post, put, patch or delete)"
            ),
        ));
    }
    if kind == Kind::Subscription {
        return Err(syn::Error::new_spanned(
            lit,
            "#[subscription] streams SSE over 200 OK and cannot customize `status`",
        ));
    }
    let code: u16 = lit.base10_parse().map_err(|_| {
        syn::Error::new_spanned(
            lit,
            format!("#[{label}(status = ..)] expects a 2xx integer"),
        )
    })?;
    if !(200..=299).contains(&code) {
        return Err(syn::Error::new_spanned(
            lit,
            format!("#[{label}(status = {code})] must be a 2xx success status code (200..=299)"),
        ));
    }
    Ok(())
}

pub(super) fn check(
    kind: Kind,
    binding: &HttpBinding,
    internal: bool,
    has_bound: bool,
    has_input: bool,
) -> Result<(), syn::Error> {
    let label = kind.attribute();
    let span = binding.path.span();
    let fail = |msg: String| Err(syn::Error::new(span, msg));
    match (kind, binding.verb) {
        (Kind::Query, HttpVerb::Get) | (Kind::Subscription, HttpVerb::Get) => {}
        (Kind::Query, verb) => {
            return fail(format!(
                "#[query] reads without side effects, so its HTTP route takes `get = \"/...\"`, not `{}`; use #[mutation] for writes",
                verb.attr_name()
            ));
        }
        (Kind::Subscription, verb) => {
            return fail(format!(
                "#[subscription] serves an SSE stream over `get = \"/...\"`, not `{}`",
                verb.attr_name()
            ));
        }
        (Kind::Mutation, HttpVerb::Post | HttpVerb::Put | HttpVerb::Patch | HttpVerb::Delete) => {}
        (Kind::Mutation, HttpVerb::Get) => {
            return fail(
                "#[mutation] mutates state, so its HTTP route takes post, put, patch or delete, not get"
                    .to_owned(),
            );
        }
    }
    if internal {
        return fail(format!(
            "#[{label}(internal)] runs only in-process and cannot bind an HTTP route"
        ));
    }
    let raw = binding.path.value();
    if !raw.starts_with('/') {
        return fail(format!(
            "#[{label}({} = ..)] path must start with `/`",
            binding.verb.attr_name()
        ));
    }
    if raw.contains(['?', '#']) || raw.bytes().any(|byte| byte.is_ascii_whitespace()) {
        return fail(format!(
            "#[{label}({} = ..)] path must not contain query strings, fragments or whitespace",
            binding.verb.attr_name()
        ));
    }
    if raw.len() > 1 && raw.contains("//") {
        return fail(format!(
            "#[{label}({} = ..)] path must not contain empty `//` segments",
            binding.verb.attr_name()
        ));
    }
    if raw == "/_rpc"
        || raw.starts_with("/_rpc/")
        || matches!(raw.as_str(), "/healthz" | "/readyz" | "/metrics" | "/stat")
    {
        return fail(format!(
            "#[{label}({} = ..)] cannot bind framework reserved path `{raw}`",
            binding.verb.attr_name()
        ));
    }
    let mut placeholders = BTreeSet::new();
    for segment in raw.trim_start_matches('/').split('/') {
        if segment.is_empty() {
            continue;
        }
        if segment.contains('*') {
            return fail(format!(
                "#[{label}({} = ..)] wildcard segments are not supported; use named `{{field}}` parameters",
                binding.verb.attr_name()
            ));
        }
        if segment.contains(['{', '}']) {
            let Some(name) = segment
                .strip_prefix('{')
                .and_then(|rest| rest.strip_suffix('}'))
                .filter(|name| syn::parse_str::<syn::Ident>(name).is_ok())
            else {
                return fail(format!(
                    "invalid path parameter segment `{segment}`; write a whole segment as `{{field}}`"
                ));
            };
            if !placeholders.insert(name.to_owned()) {
                return fail(format!("duplicate path parameter `{{{name}}}` in `{raw}`"));
            }
        }
    }
    if !placeholders.is_empty() && !has_bound && !has_input {
        return fail(format!(
            "#[{label}] binds path parameters in `{raw}`, so the function needs `Found<..>` or an input struct to receive them"
        ));
    }
    if has_bound && !has_input && placeholders.iter().any(|name| name != "id") {
        return fail(format!(
            "#[{label}] with only `Found<..>` receives `{raw}` parameter `{{id}}`; add an input struct for extra path parameters"
        ));
    }
    Ok(())
}
