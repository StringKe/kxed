use crate::support::wire::{parse_identity, parse_kind};
use crate::support::{parse_integer, parse_version, set_once};
use proc_macro::TokenStream;
use syn::{LitStr, Type};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Normal,
    Map,
    MapReduce,
}

impl Mode {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Map => "map",
            Self::MapReduce => "map_reduce",
        }
    }
}

#[derive(Default)]
pub(super) struct Arguments {
    pub mode: Option<Mode>,
    pub output: Option<Type>,
    pub error: Option<Type>,
    pub child: Option<Type>,
    pub max_input: Option<usize>,
    pub max_result: Option<usize>,
    pub kind: Option<u16>,
    pub version: Option<u32>,
    pub identity: Option<LitStr>,
    pub dead_letter: Option<()>,
    pub priority: Option<Priority>,
    pub queue: Option<LitStr>,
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

pub(super) fn parse_arguments(attr: TokenStream) -> syn::Result<Arguments> {
    let mut arguments = Arguments::default();
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("mode") {
            set_once(
                "task",
                &mut arguments.mode,
                parse_mode(meta.value()?.parse()?)?,
                &meta,
            )
        } else if meta.path.is_ident("output") {
            let value = meta.value()?.parse()?;
            set_once("task", &mut arguments.output, value, &meta)
        } else if meta.path.is_ident("error") {
            let value = meta.value()?.parse()?;
            set_once("task", &mut arguments.error, value, &meta)
        } else if meta.path.is_ident("child") {
            let value = meta.value()?.parse()?;
            set_once("task", &mut arguments.child, value, &meta)
        } else if meta.path.is_ident("max_input") {
            let value = parse_integer::<usize>("task", &meta)?;
            set_once("task", &mut arguments.max_input, value, &meta)
        } else if meta.path.is_ident("max_result") {
            let value = parse_integer::<usize>("task", &meta)?;
            set_once("task", &mut arguments.max_result, value, &meta)
        } else if meta.path.is_ident("kind") {
            let value = parse_kind("task", &meta)?;
            set_once("task", &mut arguments.kind, value, &meta)
        } else if meta.path.is_ident("version") {
            let value = parse_version("task", &meta)?;
            set_once("task", &mut arguments.version, value, &meta)
        } else if meta.path.is_ident("identity") {
            let value = parse_identity("task", &meta)?;
            set_once("task", &mut arguments.identity, value, &meta)
        } else if meta.path.is_ident("dead_letter") {
            flag(&meta)?;
            set_once("task", &mut arguments.dead_letter, (), &meta)
        } else if meta.path.is_ident("priority") {
            let value = parse_priority(meta.value()?.parse()?)?;
            set_once("task", &mut arguments.priority, value, &meta)
        } else if meta.path.is_ident("queue") {
            let value = parse_queue(meta.value()?.parse()?)?;
            set_once("task", &mut arguments.queue, value, &meta)
        } else {
            Err(meta.error("unsupported #[task] argument; expected mode, output, error, child, max_input, max_result, kind, version, identity, dead_letter, priority or queue"))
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

/// 与 `TaskSettings::queues` 的名字规则一致，运行期再核对队列已配置。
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

fn parse_mode(value: LitStr) -> syn::Result<Mode> {
    match value.value().as_str() {
        "normal" => Ok(Mode::Normal),
        "map" => Ok(Mode::Map),
        "map_reduce" => Ok(Mode::MapReduce),
        _ => Err(syn::Error::new_spanned(
            value,
            "task mode must be normal, map, or map_reduce; write mode = \"normal\", \"map\" or \"map_reduce\"",
        )),
    }
}

pub(super) fn validate_arguments(arguments: &Arguments) -> syn::Result<()> {
    let Some(mode) = arguments.mode else {
        return Err(call_site(
            "#[task] requires mode; add mode = \"normal\", \"map\" or \"map_reduce\"",
        ));
    };
    for (present, name, example) in [
        (arguments.error.is_some(), "error", "error = MyError"),
        (
            arguments.max_input.is_some(),
            "max_input",
            "max_input = 65536",
        ),
        (
            arguments.max_result.is_some(),
            "max_result",
            "max_result = 65536",
        ),
    ] {
        if !present {
            return Err(call_site(&format!(
                "#[task] requires {name}; add {example}"
            )));
        }
    }
    if mode != Mode::Normal {
        if arguments.dead_letter.is_some() {
            return forbidden("dead_letter", mode.name());
        }
        if arguments.queue.is_some() {
            return forbidden("queue", mode.name());
        }
    }
    match mode {
        Mode::Normal if arguments.output.is_none() => {
            missing("output", "normal", "output = MyOutput")
        }
        Mode::Normal if arguments.child.is_some() => forbidden("child", "normal"),
        Mode::Map if arguments.child.is_none() => missing("child", "map", "child = MyChild"),
        Mode::Map if arguments.output.is_some() => forbidden("output", "map"),
        Mode::MapReduce if arguments.child.is_none() => {
            missing("child", "map_reduce", "child = MyChild")
        }
        Mode::MapReduce if arguments.output.is_none() => {
            missing("output", "map_reduce", "output = MyOutput")
        }
        _ => Ok(()),
    }
}

fn call_site(message: &str) -> syn::Error {
    syn::Error::new(proc_macro2::Span::call_site(), message)
}

fn missing(name: &str, mode: &str, example: &str) -> syn::Result<()> {
    Err(call_site(&format!(
        "#[task] requires {name} for {mode} mode; add {example}"
    )))
}

fn forbidden(name: &str, mode: &str) -> syn::Result<()> {
    Err(call_site(&format!(
        "#[task] does not accept {name} for {mode} mode; remove {name} or change mode"
    )))
}
