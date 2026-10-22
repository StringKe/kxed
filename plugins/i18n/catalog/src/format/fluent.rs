//! Fluent 的 `NUMBER` 与 `DATETIME` 接到 ICU4X：数字值统一由 bundle 的 formatter 按 bundle 语言输出，
//! `DATETIME` 返回自定义值，到写出时才从 memoizer 取 bundle 语言。

use super::{currency_text, currency_type, icu_locale, number_text, DateLength, Moment};
use fluent_bundle::memoizer::MemoizerKind;
use fluent_bundle::types::{FluentNumberStyle, FluentType};
use fluent_bundle::{FluentArgs, FluentValue};
use intl_memoizer::Memoizable;
use std::borrow::Cow;
use std::cell::Cell;
use unic_langid::LanguageIdentifier;

thread_local! {
    /// 内建函数收到错误参数时 Fluent 只写占位、不报错；`format_pattern` 是同步调用，按线程记下这次格式化里哪个函数拒绝了参数。
    static REJECTED: Cell<Option<&'static str>> = const { Cell::new(None) };
}

/// 取出并清空本线程记下的拒绝说明。
pub(crate) fn take_rejection() -> Option<&'static str> {
    REJECTED.take()
}

fn reject(reason: &'static str) -> FluentValue<'static> {
    REJECTED.set(Some(reason));
    FluentValue::Error
}

#[allow(non_snake_case)]
pub(crate) fn NUMBER<'a>(positional: &[FluentValue<'a>], named: &FluentArgs) -> FluentValue<'a> {
    match fluent_bundle::builtins::NUMBER(positional, named) {
        FluentValue::Error => reject("NUMBER() takes a MessageArg::Number argument"),
        value => value,
    }
}

/// `DATETIME($when, dateStyle: "short")`：参数是 RFC 3339 或 ISO 8601 文本，`dateStyle` 取 `short`、`medium`（缺省）、`long`，`full` 按 `long`。
#[allow(non_snake_case)]
pub(crate) fn DATETIME<'a>(positional: &[FluentValue<'a>], named: &FluentArgs) -> FluentValue<'a> {
    let Some(FluentValue::String(text)) = positional.first() else {
        return reject("DATETIME() takes a MessageArg::Text argument in RFC 3339 or ISO 8601");
    };
    let Ok(moment) = Moment::parse(text) else {
        return reject("DATETIME() takes a MessageArg::Text argument in RFC 3339 or ISO 8601");
    };
    let length = match named.get("dateStyle") {
        Some(FluentValue::String(style)) if style == "short" => DateLength::Short,
        Some(FluentValue::String(style)) if style == "long" || style == "full" => DateLength::Long,
        _ => DateLength::Medium,
    };
    FluentValue::Custom(Box::new(FluentDateTime {
        text: text.to_string(),
        moment,
        length,
    }))
}

/// bundle 的数字写出：分组、`minimumFractionDigits`、`maximumFractionDigits` 与 `style: "currency"` 按 bundle 语言生效。
pub(crate) fn format_value<M: MemoizerKind>(value: &FluentValue, memoizer: &M) -> Option<String> {
    let FluentValue::Number(number) = value else {
        return None;
    };
    let options = &number.options;
    memoizer
        .with_try_get_threadsafe::<BundleLocale, _, _>((), |bundle| {
            let plain = || {
                number_text(
                    &bundle.locale,
                    number.value,
                    options.minimum_fraction_digits,
                    options.maximum_fraction_digits,
                    options.use_grouping,
                )
            };
            if options.style != FluentNumberStyle::Currency {
                return plain();
            }
            match options.currency.as_deref().map(currency_type) {
                Some(Ok(currency)) => currency_text(&bundle.locale, number.value, currency),
                _ => {
                    REJECTED.set(Some(
                        "NUMBER() with style: \"currency\" takes an ISO 4217 currency code",
                    ));
                    plain()
                }
            }
        })
        .ok()
}

/// bundle 语言对应的 ICU4X locale，每个 bundle 只解析一次。
struct BundleLocale {
    locale: icu_locale_core::Locale,
}

impl Memoizable for BundleLocale {
    type Args = ();
    type Error = ();

    fn construct(lang: LanguageIdentifier, _: ()) -> Result<Self, ()> {
        Ok(Self {
            locale: icu_locale(&lang.to_string()),
        })
    }
}

#[derive(Debug)]
struct FluentDateTime {
    text: String,
    moment: Moment,
    length: DateLength,
}

impl PartialEq for FluentDateTime {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text && self.length == other.length
    }
}

impl FluentType for FluentDateTime {
    fn duplicate(&self) -> Box<dyn FluentType + Send> {
        Box::new(Self {
            text: self.text.clone(),
            moment: self.moment.clone(),
            length: self.length,
        })
    }

    fn as_string(&self, memoizer: &intl_memoizer::IntlLangMemoizer) -> Cow<'static, str> {
        let text = memoizer.with_try_get::<BundleLocale, _, _>((), |bundle| {
            self.moment.text(&bundle.locale, self.length)
        });
        Cow::Owned(text.unwrap_or_else(|()| self.text.clone()))
    }

    fn as_string_threadsafe(
        &self,
        memoizer: &intl_memoizer::concurrent::IntlLangMemoizer,
    ) -> Cow<'static, str> {
        let text = memoizer.with_try_get::<BundleLocale, _, _>((), |bundle| {
            self.moment.text(&bundle.locale, self.length)
        });
        Cow::Owned(text.unwrap_or_else(|()| self.text.clone()))
    }
}
