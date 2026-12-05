use crate::i18n::config::LocaleNegotiation;
use crate::i18n::request::negotiation_inputs;
use kxed_core::{validation_message_key, FieldViolation, ValidationMessages, CUSTOM_RULE};
use kxed_i18n::{Catalog, I18n, Locale, LocaleInputs, MessageArg};
use std::sync::{Arc, OnceLock};

const BUILTIN: &[(&str, &str)] = &[
    (
        "en",
        include_str!("../../assets/i18n/locales/en/validation.ftl"),
    ),
    (
        "hi",
        include_str!("../../assets/i18n/locales/hi/validation.ftl"),
    ),
    (
        "zh-CN",
        include_str!("../../assets/i18n/locales/zh-CN/validation.ftl"),
    ),
];

/// 内置校验文案单独成目录：并进应用目录时，应用写同名 key 覆盖会被 `add_ftl` 判为重复定义。
fn builtin() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        BUILTIN
            .iter()
            .try_fold(Catalog::builder(), |builder, (locale, source)| {
                builder.add_ftl(locale, *source)
            })
            .expect("built-in validation catalogs parse")
            .build()
    })
}

/// `Valid<..>` 的字段文案按请求协商出的语言查 `validation-<rule>--<field>` 与 `validation-<rule>`；都没有时保留 garde 的英文原文。
pub(crate) fn validation_messages(
    i18n: Arc<I18n>,
    cookie_name: String,
    negotiation: LocaleNegotiation,
) -> ValidationMessages {
    builtin();
    ValidationMessages::new(move |headers, violations| {
        let (cookie, accept_language) = negotiation_inputs(headers, &cookie_name);
        let locale = i18n.negotiate(negotiation.filter_inputs(LocaleInputs {
            path: None,
            cookie: cookie.as_deref(),
            viewer: None,
            accept_language: accept_language.as_deref(),
        }));
        let requested = Requested {
            i18n: &i18n,
            locale: &locale,
        };
        for violation in violations.iter_mut() {
            if let Some(text) = violation_text(&requested, violation) {
                violation.set_message(text);
            }
        }
    })
}

/// 本次请求协商出的语言与 `I18nPlugin` 的目录。
struct Requested<'a> {
    i18n: &'a I18n,
    locale: &'a Locale,
}

fn violation_text(locale: &Requested<'_>, violation: &FieldViolation) -> Option<String> {
    let key = if violation.rule() == CUSTOM_RULE {
        let id = violation.message();
        if !is_message_id(id) {
            return None;
        }
        validation_message_key(id)
    } else {
        validation_message_key(violation.rule())
    };
    let field = field_key(violation.field());
    let field_specific = (!field.is_empty()).then(|| format!("{key}--{field}"));
    let mut args: Vec<(&str, MessageArg)> = violation
        .params()
        .map(|(name, value)| match name {
            "other" => (name, display_name(locale, value)),
            _ if is_literal(violation.rule(), name) => (name, MessageArg::from(value)),
            _ => (name, argument(value)),
        })
        .collect();
    args.push(("field", display_name(locale, violation.field())));
    let i18n = locale.i18n;
    let english = Locale::en();
    let mut tried: Vec<&Locale> = Vec::with_capacity(3);
    // 逐语言依次查应用的字段级、应用的规则级、内置的规则级：应用只覆盖了英文时，中文请求仍得到内置中文。
    for candidate in [locale.locale, i18n.default_locale(), &english] {
        if tried.contains(&candidate) {
            continue;
        }
        tried.push(candidate);
        let lookups = field_specific
            .iter()
            .map(|specific| (i18n.catalog(), specific))
            .chain([(i18n.catalog(), &key), (builtin(), &key)]);
        for (catalog, key) in lookups {
            if let Some(text) = catalog.get_exact(candidate, key, &args) {
                return Some(text);
            }
        }
    }
    None
}

/// 应用目录的 `field-<field>` 是字段显示名，没有时用原始字段路径。
fn display_name(locale: &Requested<'_>, field: &str) -> MessageArg {
    let name = field_key(field);
    if name.is_empty() {
        return MessageArg::from(field);
    }
    let label = locale
        .i18n
        .get(locale.locale, &format!("field-{name}"), &[]);
    MessageArg::from(label.unwrap_or_else(|| field.to_owned()))
}

/// 字段路径规整成 Fluent key 片段：`.` 换成 `-`，`[0]`、`[key]` 这类元素下标去掉，同一列表的所有元素共用一个 key，例如 `items[0].name` -> `items-name`。
fn field_key(path: &str) -> String {
    let mut names = String::with_capacity(path.len());
    let mut in_index = false;
    for symbol in path.chars() {
        match symbol {
            '[' => {
                in_index = true;
                names.push('.');
            }
            ']' => in_index = false,
            _ if in_index => {}
            other => names.push(other),
        }
    }
    names
        .split('.')
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// 自定义校验返回 `coupon-reserved` 这类小写 id 时才当作 key 查目录，英文句子原样保留。
fn is_message_id(id: &str) -> bool {
    !id.is_empty()
        && id.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'_'
        })
}

/// 取值范围的边界与匹配模式按 garde 写出的原文插入：边界可以是日期这类非数字，数字也不按语言分组（端口上限写 65535）。
fn is_literal(rule: &str, name: &str) -> bool {
    rule.starts_with("range_") || name == "pattern"
}

/// 数字参数按数字传给 Fluent，复数规则才能按它选择分支。
fn argument(value: &str) -> MessageArg {
    let numeric = !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.' || byte == b'-');
    match value.parse::<f64>() {
        Ok(number) if numeric => MessageArg::Number(number),
        _ => MessageArg::from(value),
    }
}
