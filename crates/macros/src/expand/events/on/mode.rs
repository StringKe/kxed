use crate::support::wire::{aliases_of, validate_wire_name};
use proc_macro::TokenStream;
use syn::ext::IdentExt;
use syn::parse::ParseStream;
use syn::{ExprArray, LitStr};

/// 缺省只在 emit 所在进程执行一次；`every_process` 每个进程各执行一次；`durable` 只经 `emit_durable` 由持久 Task 执行。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Delivery {
    Once,
    EveryProcess,
    Durable,
}

pub(super) struct OnArgs {
    pub(super) event: syn::Path,
    pub(super) delivery: Delivery,
    pub(super) name: Option<LitStr>,
    pub(super) aliases: Vec<LitStr>,
}

const ON_EVENT_TYPE: &str = "#[on] takes the event type, for example #[on(Notice)]";
const ON_ARGUMENTS: &str =
    "unsupported #[on] argument; expected `every_process`, `durable`, `name = \"..\"` or `aliases = [\"..\"]`";

/// `#[on(E)]`、`#[on(E, every_process)]` 或 `#[on(E, durable, name = "..", aliases = [".."])]`；
/// 字符串字面量或缺参数时给出写法，而不是 syn 的 `expected identifier`。
pub(super) fn parse_on_args(attr: TokenStream) -> syn::Result<OnArgs> {
    let parser = |input: ParseStream| {
        let event: syn::Path = input
            .parse()
            .map_err(|error| syn::Error::new(error.span(), ON_EVENT_TYPE))?;
        let mut args = OnArgs {
            event,
            delivery: Delivery::Once,
            name: None,
            aliases: Vec::new(),
        };
        let mut chosen: Option<syn::Ident> = None;
        let mut named: Option<proc_macro2::Span> = None;
        let mut aliased = false;
        while !input.is_empty() {
            input.parse::<syn::Token![,]>()?;
            if input.is_empty() {
                break;
            }
            let argument = input.call(syn::Ident::parse_any)?;
            match argument.to_string().as_str() {
                "name" => {
                    let literal = valued(input, &argument)?.parse::<LitStr>()?;
                    validate_wire_name("on", "name", &literal)?;
                    if args.name.replace(literal).is_some() {
                        return Err(duplicate(&argument, "name = .."));
                    }
                    named = named.or(Some(argument.span()));
                }
                "aliases" => {
                    let array = valued(input, &argument)?.parse::<ExprArray>()?;
                    if std::mem::replace(&mut aliased, true) {
                        return Err(duplicate(&argument, "aliases = [..]"));
                    }
                    args.aliases = aliases_of("on", &array)?;
                    named = named.or(Some(argument.span()));
                }
                "every_process" | "durable" => {
                    if input.peek(syn::Token![=]) {
                        return Err(syn::Error::new(
                            argument.span(),
                            format!("#[on] {argument} takes no value; write {argument}"),
                        ));
                    }
                    if let Some(previous) = chosen.replace(argument.clone()) {
                        return Err(conflict(&argument, &previous));
                    }
                    args.delivery = if argument == "durable" {
                        Delivery::Durable
                    } else {
                        Delivery::EveryProcess
                    };
                }
                "once" => {
                    return Err(syn::Error::new(
                        argument.span(),
                        "#[on] runs once in the emitting process by default; remove `once`",
                    ))
                }
                "identity" => {
                    return Err(syn::Error::new(
                        argument.span(),
                        "#[on] no longer accepts identity; `identity` is renamed to `name`, write name = \"..\"",
                    ))
                }
                _ => return Err(syn::Error::new(argument.span(), ON_ARGUMENTS)),
            }
        }
        if let Some(span) = named.filter(|_| args.delivery != Delivery::Durable) {
            return Err(syn::Error::new(
                span,
                "#[on] name and aliases name a durable subscriber; add `durable` or remove them",
            ));
        }
        Ok(args)
    };
    syn::parse::Parser::parse(parser, attr)
}

fn valued<'a>(input: ParseStream<'a>, argument: &syn::Ident) -> syn::Result<ParseStream<'a>> {
    if !input.peek(syn::Token![=]) {
        return Err(syn::Error::new(
            argument.span(),
            format!("#[on] {argument} takes a value; write {argument} = .."),
        ));
    }
    input.parse::<syn::Token![=]>()?;
    Ok(input)
}

fn duplicate(argument: &syn::Ident, keep: &str) -> syn::Error {
    syn::Error::new(
        argument.span(),
        format!("duplicate #[on] argument `{argument}`; keep a single `{keep}`"),
    )
}

fn conflict(argument: &syn::Ident, previous: &syn::Ident) -> syn::Error {
    if argument == previous {
        return duplicate(argument, &argument.to_string());
    }
    syn::Error::new(
        argument.span(),
        "#[on] `every_process` and `durable` are mutually exclusive; keep `every_process` to run in every process, or `durable` for at-least-once delivery through emit_durable",
    )
}
