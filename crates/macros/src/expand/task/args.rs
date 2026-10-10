use super::signature::Mode;
use crate::support::wire::{is_removed_argument, parse_aliases, parse_name, removed_argument};
use crate::support::{parse_integer, set_flag_once, set_once};
use proc_macro::TokenStream;
use syn::LitStr;

#[derive(Default)]
pub(super) struct Arguments {
    pub max_input: Option<usize>,
    pub max_result: Option<usize>,
    pub name: Option<LitStr>,
    pub aliases: Option<Vec<LitStr>>,
    pub dead_letter: Option<()>,
    pub priority: Option<Priority>,
    pub queue: Option<LitStr>,
    pub retry: Option<Retry>,
}

#[derive(Clone, Copy)]
pub(super) enum Retry {
    None,
    AtLeastOnce,
}

impl Retry {
    pub(super) fn constructor(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::AtLeastOnce => "at_least_once",
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Priority {
    High,
    Normal,
    Low,
}

impl Priority {
    pub(super) fn variant(self) -> &'static str {
        match self {
            Self::High => "High",
            Self::Normal => "Normal",
            Self::Low => "Low",
        }
    }
}

const FROM_IMPL: &str = "comes from the impl block: mode from the trait name, output and error from the `Result` returned by run, map or reduce, child from `type Child`; remove it";

pub(super) fn parse_arguments(attr: TokenStream) -> syn::Result<Arguments> {
    let mut arguments = Arguments::default();
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("max_input") {
            let value = parse_integer::<usize>("task", &meta)?;
            set_once("task", &mut arguments.max_input, value, &meta)
        } else if meta.path.is_ident("max_result") {
            let value = parse_integer::<usize>("task", &meta)?;
            set_once("task", &mut arguments.max_result, value, &meta)
        } else if meta.path.is_ident("aliases") {
            let value = parse_aliases("task", &meta)?;
            set_once("task", &mut arguments.aliases, value, &meta)
        } else if meta.path.is_ident("name") {
            let value = parse_name("task", &meta)?;
            set_once("task", &mut arguments.name, value, &meta)
        } else if meta.path.is_ident("dead_letter") {
            flag(&meta)?;
            set_flag_once("task", &mut arguments.dead_letter, (), &meta)
        } else if meta.path.is_ident("priority") {
            let value = parse_priority(meta.value()?.parse()?)?;
            set_once("task", &mut arguments.priority, value, &meta)
        } else if meta.path.is_ident("queue") {
            let value = parse_queue(meta.value()?.parse()?)?;
            set_once("task", &mut arguments.queue, value, &meta)
        } else if meta.path.is_ident("retry") {
            let value = parse_retry(meta.value()?.parse()?)?;
            set_once("task", &mut arguments.retry, value, &meta)
        } else if ["mode", "output", "error", "child"]
            .iter()
            .any(|name| meta.path.is_ident(name))
        {
            let name = meta
                .path
                .get_ident()
                .map(ToString::to_string)
                .unwrap_or_default();
            Err(meta.error(format!("#[task] `{name}` {FROM_IMPL}")))
        } else if is_removed_argument(&meta) {
            Err(removed_argument("task", &meta))
        } else {
            Err(meta.error("unsupported #[task] argument; expected name, aliases, max_input, max_result, dead_letter, priority, queue or retry"))
        }
    });
    syn::parse::Parser::parse(parser, attr)?;
    Ok(arguments)
}

/// 开关参数只写名字，不带 `= value`。
fn flag(meta: &syn::meta::ParseNestedMeta<'_>) -> syn::Result<()> {
    if meta.input.is_empty() || meta.input.peek(syn::Token![,]) {
        return Ok(());
    }
    Err(meta.error("#[task] dead_letter takes no value; write dead_letter"))
}

fn parse_priority(value: LitStr) -> syn::Result<Priority> {
    match value.value().as_str() {
        "high" => Ok(Priority::High),
        "normal" => Ok(Priority::Normal),
        "low" => Ok(Priority::Low),
        _ => Err(syn::Error::new_spanned(
            value,
            "task priority must be high, normal or low; write priority = \"high\", \"normal\" or \"low\"",
        )),
    }
}

/// 其他策略在提交点用 `.retry(..)` 写，声明只给常用的两档。
fn parse_retry(value: LitStr) -> syn::Result<Retry> {
    match value.value().as_str() {
        "at_least_once" => Ok(Retry::AtLeastOnce),
        "none" => Ok(Retry::None),
        _ => Err(syn::Error::new_spanned(
            value,
            "task retry must be at_least_once or none; write retry = \"at_least_once\" and set other policies at the submit site with .retry(RetryPolicy::..)",
        )),
    }
}

/// 与 `TaskSettings::queues` 的名字规则一致；声明过的队列自动存在。
fn parse_queue(value: LitStr) -> syn::Result<LitStr> {
    let name = value.value();
    let valid = (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'));
    if valid {
        return Ok(value);
    }
    Err(syn::Error::new_spanned(
        value,
        "task queue must be 1..=64 ASCII letters, digits, '-', '_' or '.'; write queue = \"reports\"",
    ))
}

/// 死信与队列只属于 normal：图的根只跑一次，排队落在 child 上；child 的失败计入图报告，注册时拒绝带死信的 child。
pub(super) fn validate_arguments(arguments: &Arguments, mode: Mode) -> syn::Result<()> {
    if mode == Mode::Normal {
        return Ok(());
    }
    let forbidden = |message: &str| Err(syn::Error::new(proc_macro2::Span::call_site(), message));
    if arguments.dead_letter.is_some() {
        return forbidden("#[task] dead_letter applies to standalone NormalTask only; Map and MapReduce graphs never enter dead letters, a failed child is counted in the graph report and a child declaring dead_letter is rejected at registration; remove dead_letter");
    }
    if arguments.queue.is_some() {
        return forbidden(
            "#[task] queue applies to NormalTask only; put it on the child task or remove it",
        );
    }
    Ok(())
}
