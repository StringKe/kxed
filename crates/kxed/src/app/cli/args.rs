use clap::builder::ValueParser;
use clap::{Arg, ArgAction, ArgMatches};
use kxed_core::command::{ArgKind, ArgSpec, ParsedArgs, Validate};

/// 一个参数声明对应的 clap 参数；`validate` 挂成 value parser，类型错误由 clap 以用法错误报出并带上参数名。
pub(super) fn clap_arg(spec: &ArgSpec) -> Arg {
    let mut arg = Arg::new(spec.name).help(spec.help);
    if let Some(long) = spec.long {
        arg = arg.long(long);
    }
    if let Some(short) = spec.short {
        arg = arg.short(short);
    }
    arg = arg.conflicts_with_all(spec.conflicts_with.iter().copied());
    for required in spec.requires {
        arg = arg.requires(*required);
    }
    if !spec.required_unless.is_empty() {
        arg = arg.required_unless_present_any(spec.required_unless.iter().copied());
    }
    if spec.kind == ArgKind::Flag {
        return arg.action(ArgAction::SetTrue);
    }
    let value_name = spec
        .value_name
        .map_or_else(|| spec.name.to_uppercase(), str::to_owned);
    arg = arg
        .value_name(value_name)
        .required(spec.required)
        .value_parser(value_parser(spec.validate));
    if let Some(default) = spec.default {
        arg = arg.default_value(default);
    }
    match (spec.kind, spec.multiple) {
        (ArgKind::Positional, true) => arg.action(ArgAction::Append).num_args(1..),
        (_, true) => arg.action(ArgAction::Append),
        _ => arg.action(ArgAction::Set),
    }
}

fn value_parser(validate: Option<Validate>) -> ValueParser {
    match validate {
        None => ValueParser::string(),
        Some(validate) => {
            ValueParser::new(move |value: &str| validate(value).map(|()| value.to_owned()))
        }
    }
}

/// clap 已填入缺省值并完成校验，这里按声明取回原始文本。
pub(super) fn parsed(specs: &[ArgSpec], matches: &ArgMatches) -> ParsedArgs {
    let mut parsed = ParsedArgs::new();
    for spec in specs {
        if spec.kind == ArgKind::Flag {
            if matches.get_flag(spec.name) {
                parsed.set_flag(spec.name);
            }
            continue;
        }
        for value in matches.get_many::<String>(spec.name).into_iter().flatten() {
            parsed.push(spec.name, value.clone());
        }
    }
    parsed
}
