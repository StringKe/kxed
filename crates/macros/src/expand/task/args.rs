use super::limits::{parse_global_concurrency, parse_rate, parse_slow};
use super::unique::{
    parse_unique_on_conflict, parse_unique_period, parse_unique_until, UniqueOnConflict,
    UniqueUntil,
};
use crate::support::wire::{is_removed_argument, parse_aliases, parse_name, removed_argument};
use crate::support::{parse_integer, set_flag_once, set_once};
use proc_macro::TokenStream;
use proc_macro2::Span;
use syn::spanned::Spanned;
use syn::LitStr;

#[derive(Default)]
pub(super) struct Arguments {
    pub max_input: Option<usize>,
    pub max_result: Option<usize>,
    pub name: Option<LitStr>,
    pub aliases: Option<Vec<LitStr>>,
    pub dead_letter: Option<Span>,
    pub encrypted: Option<Span>,
    pub priority: Option<Priority>,
    pub queue: Option<LitStr>,
    pub retry: Option<Retry>,
    pub exclusive: Option<Exclusive>,
    pub exclusive_policy: Option<(ExclusivePolicy, Span)>,
    pub unique: Option<Exclusive>,
    pub unique_until: Option<UniqueUntil>,
    /// `unique_period = "10m"` 的毫秒数。
    pub unique_period_ms: Option<u64>,
    pub unique_on_conflict: Option<UniqueOnConflict>,
    pub unique_modifier_span: Option<Span>,
    pub rate: Option<(Rate, Span)>,
    pub global_concurrency: Option<(u32, Span)>,
    /// `slow = "5s"` 的毫秒数，0 对本声明关闭慢 attempt 日志。
    pub slow_ms: Option<(u64, Span)>,
    /// procedure 的 task 位置把 input 包在隐藏结构的这个字段里，`{field}` 模板改从它取。
    pub fields_in: Option<syn::Ident>,
}

/// `rate = "60/1m"`：每个窗口的条数与窗口毫秒数。
pub(super) struct Rate {
    pub limit: u32,
    pub window_ms: u64,
}

/// 键模板与它引用的 Task 字段，互斥键与唯一键共用；没有引用字段时 `key` 就是整个键。
pub(super) struct Exclusive {
    pub template: LitStr,
    pub fields: Vec<syn::Ident>,
    pub key: LitStr,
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ExclusivePolicy {
    Queue,
    Skip,
}

impl ExclusivePolicy {
    pub(super) fn variant(self) -> &'static str {
        match self {
            Self::Queue => "Queue",
            Self::Skip => "Skip",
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
            flag(&meta, "dead_letter")?;
            set_flag_once("task", &mut arguments.dead_letter, meta.path.span(), &meta)
        } else if meta.path.is_ident("encrypted") {
            flag(&meta, "encrypted")?;
            set_flag_once("task", &mut arguments.encrypted, meta.path.span(), &meta)
        } else if meta.path.is_ident("priority") {
            let value = parse_priority(meta.value()?.parse()?)?;
            set_once("task", &mut arguments.priority, value, &meta)
        } else if meta.path.is_ident("queue") {
            let value = parse_queue(meta.value()?.parse()?)?;
            set_once("task", &mut arguments.queue, value, &meta)
        } else if meta.path.is_ident("retry") {
            let value = parse_retry(meta.value()?.parse()?)?;
            set_once("task", &mut arguments.retry, value, &meta)
        } else if meta.path.is_ident("exclusive") {
            let value = parse_exclusive(meta.value()?.parse()?)?;
            set_once("task", &mut arguments.exclusive, value, &meta)
        } else if meta.path.is_ident("exclusive_policy") {
            let span = meta.path.span();
            let value = parse_exclusive_policy(meta.value()?.parse()?)?;
            set_once(
                "task",
                &mut arguments.exclusive_policy,
                (value, span),
                &meta,
            )
        } else if meta.path.is_ident("unique") {
            let value = parse_template(meta.value()?.parse()?, UNIQUE_FORM)?;
            set_once("task", &mut arguments.unique, value, &meta)
        } else if meta.path.is_ident("unique_until") {
            arguments
                .unique_modifier_span
                .get_or_insert_with(|| meta.path.span());
            let value = parse_unique_until(meta.value()?.parse()?)?;
            set_once("task", &mut arguments.unique_until, value, &meta)
        } else if meta.path.is_ident("unique_period") {
            arguments
                .unique_modifier_span
                .get_or_insert_with(|| meta.path.span());
            let value = parse_unique_period(meta.value()?.parse()?)?;
            set_once("task", &mut arguments.unique_period_ms, value, &meta)
        } else if meta.path.is_ident("unique_on_conflict") {
            arguments
                .unique_modifier_span
                .get_or_insert_with(|| meta.path.span());
            let value = parse_unique_on_conflict(meta.value()?.parse()?)?;
            set_once("task", &mut arguments.unique_on_conflict, value, &meta)
        } else if meta.path.is_ident("rate") {
            let span = meta.path.span();
            let value = parse_rate(meta.value()?.parse()?)?;
            set_once("task", &mut arguments.rate, (value, span), &meta)
        } else if meta.path.is_ident("global_concurrency") {
            let span = meta.path.span();
            let value = parse_global_concurrency(meta.value()?.parse()?)?;
            set_once(
                "task",
                &mut arguments.global_concurrency,
                (value, span),
                &meta,
            )
        } else if meta.path.is_ident("__fields_in") {
            let value: syn::Ident = meta.value()?.parse()?;
            set_once("task", &mut arguments.fields_in, value, &meta)
        } else if meta.path.is_ident("slow") {
            let span = meta.path.span();
            let value = parse_slow(meta.value()?.parse()?)?;
            set_once("task", &mut arguments.slow_ms, (value, span), &meta)
        } else if meta.path.is_ident("concurrency") {
            Err(meta.error(
                "unsupported #[task] argument `concurrency`; write `global_concurrency = 4`",
            ))
        } else if meta.path.is_ident("timeout") {
            Err(meta.error("unsupported #[task] argument `timeout`; set attempt timeouts at submit time with `.timeout(..)` or configure `tasks.claim_lease` (for slow-attempt logging use `slow = \"5s\"`)"))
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
            Err(meta.error("unsupported #[task] argument; expected name, aliases, max_input, max_result, dead_letter, encrypted, priority, queue, retry, exclusive, exclusive_policy, unique, unique_until, unique_period, unique_on_conflict, rate, global_concurrency or slow"))
        }
    });
    syn::parse::Parser::parse(parser, attr)?;
    if let Some((_, span)) = arguments.exclusive_policy {
        if arguments.exclusive.is_none() {
            return Err(syn::Error::new(
                span,
                "#[task] exclusive_policy applies to the declared exclusive key; write exclusive = \"account:{account_id}\", exclusive_policy = \"skip\", or use .exclusive_or_skip(..) at the submit site",
            ));
        }
    }
    if let Some(span) = arguments.unique_modifier_span {
        if arguments.unique.is_none() {
            return Err(syn::Error::new(
                span,
                "#[task] unique_until, unique_period and unique_on_conflict apply to the declared unique key; write unique = \"order:{order_id}\", unique_until = \"started\", or use .unique_until_started(..), .unique_period(..) and .unique_on_conflict(..) at the submit site",
            ));
        }
    }
    Ok(arguments)
}

/// 缺省 `queue`：后到的一条等先到的结束；`skip`：后到的一条直接放弃。
pub(super) fn parse_exclusive_policy(value: LitStr) -> syn::Result<ExclusivePolicy> {
    match value.value().as_str() {
        "queue" => Ok(ExclusivePolicy::Queue),
        "skip" => Ok(ExclusivePolicy::Skip),
        _ => Err(syn::Error::new_spanned(
            value,
            "task exclusive_policy must be queue or skip; write exclusive_policy = \"skip\"",
        )),
    }
}

/// 开关参数只写名字，不带 `= value`。
fn flag(meta: &syn::meta::ParseNestedMeta<'_>, name: &str) -> syn::Result<()> {
    if meta.input.is_empty() || meta.input.peek(syn::Token![,]) {
        return Ok(());
    }
    Err(meta.error(format!("#[task] {name} takes no value; write {name}")))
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

pub(super) const EXCLUSIVE_FORM: &str = "task exclusive must be a key of visible ASCII without whitespace, where `{field}` names a field of the task and `{{`, `}}` are literal braces; write exclusive = \"account:{account_id}\" and build other keys at the submit site with .exclusive(..)";

pub(super) const UNIQUE_FORM: &str = "task unique must be a key of visible ASCII without whitespace, where `{field}` names a field of the task and `{{`, `}}` are literal braces; write unique = \"order:{order_id}\" and build other keys at the submit site with .unique(..)";

pub(super) fn parse_exclusive(template: LitStr) -> syn::Result<Exclusive> {
    parse_template(template, EXCLUSIVE_FORM)
}

/// 模板里的 `{field}` 取 Task 自己的字段；格式说明与表达式不在声明里写，留给提交处的 `.exclusive(..)` 与 `.unique(..)`。
pub(super) fn parse_template(template: LitStr, form: &str) -> syn::Result<Exclusive> {
    let text = template.value();
    let invalid = || syn::Error::new_spanned(&template, form);
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(invalid());
    }
    let (mut fields, mut key, mut rest) = (Vec::new(), String::new(), text.as_str());
    while let Some(at) = rest.find(['{', '}']) {
        let (brace, tail) = (&rest[at..=at], &rest[at + 1..]);
        key.push_str(&rest[..at]);
        if let Some(escaped) = tail.strip_prefix(brace) {
            key.push_str(brace);
            rest = escaped;
            continue;
        }
        let close = tail
            .find('}')
            .filter(|_| brace == "{")
            .ok_or_else(invalid)?;
        let mut field: syn::Ident = syn::parse_str(&tail[..close]).map_err(|_| invalid())?;
        field.set_span(template.span());
        if !fields.contains(&field) {
            fields.push(field);
        }
        rest = &tail[close + 1..];
    }
    key.push_str(rest);
    let key = LitStr::new(&key, template.span());
    Ok(Exclusive {
        template,
        fields,
        key,
    })
}
