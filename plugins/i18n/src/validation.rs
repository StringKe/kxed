use crate::RequestLocale;
use kxed_core::{validation_message_key, FieldViolation, ValidationMessages, CUSTOM_RULE};
use kxed_i18n::{Catalog, I18n, Locale, MessageArg};
use std::sync::{Arc, OnceLock};

const BUILTIN: &[(&str, &str)] = &[
    ("en", include_str!("../locales/en/validation.ftl")),
    ("zh-CN", include_str!("../locales/zh-CN/validation.ftl")),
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

/// `Valid<..>` 的字段文案按请求协商出的语言查 `validation-<rule>`；应用目录与内置目录都没有这个 key 时保留 garde 的英文原文。
pub(crate) fn validation_messages(i18n: Arc<I18n>) -> ValidationMessages {
    builtin();
    ValidationMessages::new(move |headers, violations| {
        let locale = RequestLocale::negotiate(i18n.clone(), headers);
        for violation in violations.iter_mut() {
            if let Some(text) = localized(&locale, violation) {
                violation.set_message(text);
            }
        }
    })
}

fn localized(locale: &RequestLocale, violation: &FieldViolation) -> Option<String> {
    let key = if violation.rule() == CUSTOM_RULE {
        let id = violation.message();
        if !is_message_id(id) {
            return None;
        }
        validation_message_key(id)
    } else {
        validation_message_key(violation.rule())
    };
    let mut args: Vec<(&str, MessageArg)> = violation
        .params()
        .iter()
        .map(|(name, value)| (*name, argument(value)))
        .collect();
    args.push(("field", MessageArg::from(violation.field())));
    let i18n = locale.i18n();
    let english = Locale::en();
    let mut tried: Vec<&Locale> = Vec::with_capacity(3);
    // 逐语言先查应用再查内置：应用只覆盖了英文时，中文请求仍得到内置中文而不是应用的英文。
    for candidate in [locale.locale(), i18n.default_locale(), &english] {
        if tried.contains(&candidate) {
            continue;
        }
        tried.push(candidate);
        for catalog in [i18n.catalog(), builtin()] {
            if let Some(text) = catalog.lookup_exact(candidate, &key, &args) {
                return Some(text);
            }
        }
    }
    None
}

/// 自定义校验返回 `coupon-reserved` 这类小写 id 时才当作 key 查目录，英文句子原样保留。
fn is_message_id(id: &str) -> bool {
    !id.is_empty()
        && id.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'_'
        })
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
