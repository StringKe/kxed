use crate::RequestLocale;
use kxed_core::{validation_message_key, FieldViolation, ValidationMessages, CUSTOM_RULE};
use kxed_i18n::{I18n, MessageArg};
use std::sync::Arc;

/// `Valid<..>` 的字段文案按请求协商出的语言查 `validation-<rule>`；目录里没有这个 key 时保留 garde 的英文原文。
pub(crate) fn validation_messages(i18n: Arc<I18n>) -> ValidationMessages {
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
    locale.i18n().lookup(locale.locale(), &key, &args)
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
