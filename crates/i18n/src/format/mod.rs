//! 按语言格式化数字、金额与日期，数据来自 ICU4X 编译进二进制的 CLDR。ICU4X 没有数据的语言按 `en` 输出；不做时区换算，日期按调用方给出的本地时刻原样显示。

pub(crate) mod fluent;
mod icu_unstable;

pub(crate) use icu_unstable::{currency_text, currency_type};

use crate::{I18n, I18nError, Locale};
use icu_calendar::Iso;
use icu_datetime::fieldsets::{YMD, YMDT};
use icu_datetime::input::{Date, DateTime};
use icu_datetime::DateTimeFormatter;
use icu_decimal::input::Decimal;
use icu_decimal::options::{DecimalFormatterOptions, GroupingStrategy};
use icu_decimal::DecimalFormatter;
use icu_locale_core::extensions::unicode::{key, value};
use icu_locale_core::locale;
use icu_plurals::{PluralCategory, PluralRuleType, PluralRules};
use std::str::FromStr;

/// [`I18n::format_date`] 与 Fluent `DATETIME` 的 `dateStyle` 对应的长度，按 CLDR 的同名格式输出。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DateLength {
    /// en `10/22/26`，zh-CN `2026/10/22`。
    Short,
    /// en `Oct 22, 2026`，zh-CN `2026年10月22日`。
    #[default]
    Medium,
    /// en `October 22, 2026`，zh-CN `2026年10月22日`。
    Long,
}

/// 数字的小数位与分组写法，含义与 ECMA-402 的 `minimumFractionDigits`、`maximumFractionDigits` 和 `useGrouping` 相同。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NumberOptions {
    pub min_fraction_digits: Option<u8>,
    /// `None` 保留取值的最短十进制写法。
    pub max_fraction_digits: Option<u8>,
    pub grouping: bool,
    /// 固定输出 `0-9`，等同 ECMA-402 的 `numberingSystem: "latn"`；缺省用语言自己的数字（as `১২`）。
    pub latin_digits: bool,
}

impl Default for NumberOptions {
    fn default() -> Self {
        Self {
            min_fraction_digits: None,
            max_fraction_digits: None,
            grouping: true,
            latin_digits: false,
        }
    }
}

/// 复数类别的用途：数量（`3 items`）或序数（`3rd`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PluralKind {
    #[default]
    Cardinal,
    Ordinal,
}

impl I18n {
    /// 按语言分组并写小数点；`fraction_digits` 为 `None` 时保留取值的最短十进制写法，`Some(n)` 时四舍五入并补零到 n 位。
    /// 非有限数写成 `NaN`、`∞` 与 `-∞`。
    pub fn format_number(locale: &Locale, value: f64, fraction_digits: Option<u8>) -> String {
        let digits = fraction_digits.map(usize::from);
        number_text(&icu_locale(locale.as_str()), value, digits, digits, true)
    }

    /// 按 `options` 控制小数位、分组与数字写法的 [`I18n::format_number`]。
    pub fn format_number_with(locale: &Locale, value: f64, options: NumberOptions) -> String {
        number_text(
            &digits_locale(locale, options.latin_digits),
            value,
            options.min_fraction_digits.map(usize::from),
            options.max_fraction_digits.map(usize::from),
            options.grouping,
        )
    }

    /// 取值在该语言里的 CLDR 复数类别：`zero`、`one`、`two`、`few`、`many` 或 `other`。
    /// 小数位影响结果：英文的 `1` 是 `one`，写成 `1.0` 时是 `other`。非有限数是 `other`。
    pub fn plural_category(
        locale: &Locale,
        value: f64,
        kind: PluralKind,
        options: NumberOptions,
    ) -> &'static str {
        let Some(decimal) = rounded(
            value,
            options.min_fraction_digits.map(usize::from),
            options.max_fraction_digits.map(usize::from),
        ) else {
            return "other";
        };
        let rule = match kind {
            PluralKind::Cardinal => PluralRuleType::Cardinal,
            PluralKind::Ordinal => PluralRuleType::Ordinal,
        };
        let locale = icu_locale(locale.as_str());
        let rules = PluralRules::try_new((&locale).into(), rule.into())
            .expect("compiled plural data covers every locale through root");
        match rules.category_for(&decimal) {
            PluralCategory::Zero => "zero",
            PluralCategory::One => "one",
            PluralCategory::Two => "two",
            PluralCategory::Few => "few",
            PluralCategory::Many => "many",
            PluralCategory::Other => "other",
        }
    }

    /// 金额按语言的货币格式输出，小数位取币种的标准位数（`USD` 两位、`JPY` 零位）。
    /// `currency_code` 是 ISO 4217 三字母代码，大小写不限；不是三个 ASCII 字母时返回 [`I18nError::InvalidCurrency`]。
    pub fn format_currency(
        locale: &Locale,
        amount: f64,
        currency_code: &str,
    ) -> Result<String, I18nError> {
        Self::format_currency_with(locale, amount, currency_code, false)
    }

    /// [`I18n::format_currency`]，`latin_digits` 含义同 [`NumberOptions::latin_digits`]。
    pub fn format_currency_with(
        locale: &Locale,
        amount: f64,
        currency_code: &str,
        latin_digits: bool,
    ) -> Result<String, I18nError> {
        let currency = currency_type(currency_code)?;
        Ok(currency_text(
            &digits_locale(locale, latin_digits),
            amount,
            currency,
        ))
    }

    /// `datetime` 是 RFC 3339 或 ISO 8601 的日期或日期时间；带时刻时连同时分秒输出，时差与时区标注只校验不换算。
    /// 无法解析时返回 [`I18nError::InvalidDateTime`]。
    pub fn format_date(
        locale: &Locale,
        datetime: &str,
        length: DateLength,
    ) -> Result<String, I18nError> {
        Self::format_date_with(locale, datetime, length, false)
    }

    /// [`I18n::format_date`]，`latin_digits` 含义同 [`NumberOptions::latin_digits`]。
    pub fn format_date_with(
        locale: &Locale,
        datetime: &str,
        length: DateLength,
        latin_digits: bool,
    ) -> Result<String, I18nError> {
        let moment = Moment::parse(datetime)?;
        Ok(moment.text(&digits_locale(locale, latin_digits), length))
    }
}

fn digits_locale(locale: &Locale, latin_digits: bool) -> icu_locale_core::Locale {
    let mut locale = icu_locale(locale.as_str());
    if latin_digits {
        let keywords = &mut locale.extensions.unicode.keywords;
        keywords.set(key!("nu"), value!("latn"));
    }
    locale
}

/// ICU4X 对没有数据的语言回退到 root（`2026 M10 22`），这里改为回到 `en`，与文案目录的最终回退一致。
pub(crate) fn icu_locale(tag: &str) -> icu_locale_core::Locale {
    match icu_locale_core::Locale::try_from_str(tag) {
        Ok(locale) if icu_unstable::has_data(&locale) => locale,
        _ => locale!("en"),
    }
}

pub(crate) fn number_text(
    locale: &icu_locale_core::Locale,
    value: f64,
    min_fraction: Option<usize>,
    max_fraction: Option<usize>,
    grouping: bool,
) -> String {
    let Some(decimal) = rounded(value, min_fraction, max_fraction) else {
        return non_finite(value);
    };
    let strategy = if grouping {
        GroupingStrategy::Auto
    } else {
        GroupingStrategy::Never
    };
    let options = DecimalFormatterOptions::from(strategy);
    let formatter = DecimalFormatter::try_new(locale.into(), options)
        .expect("compiled decimal data covers every locale through root");
    let text = formatter.format(&decimal).to_string();
    text
}

/// 四舍五入到 `max_fraction` 位再补零到 `min_fraction` 位；非有限数返回 `None`。
fn rounded(
    value: f64,
    min_fraction: Option<usize>,
    max_fraction: Option<usize>,
) -> Option<Decimal> {
    let mut decimal = decimal(value)?;
    if let Some(max) = max_fraction {
        decimal.round(-position(max));
    }
    if let Some(min) = min_fraction {
        decimal.absolute.pad_end(-position(min));
    }
    Some(decimal)
}

/// f64 的 `Display` 是不带指数的最短往返写法，按它解析不会引入二进制尾数。
fn decimal(value: f64) -> Option<Decimal> {
    value.is_finite().then(|| {
        Decimal::from_str(&value.to_string()).expect("a finite f64 prints as a decimal literal")
    })
}

fn non_finite(value: f64) -> String {
    match value {
        value if value.is_nan() => "NaN".to_string(),
        value if value > 0.0 => "∞".to_string(),
        _ => "-∞".to_string(),
    }
}

/// 小数位数换成 `Decimal` 的数量级位置，超出 `i16` 的位数按上限处理。
fn position(digits: usize) -> i16 {
    i16::try_from(digits).unwrap_or(i16::MAX)
}

/// 已解析的输入：只有日期，或日期加时刻。
#[derive(Clone, Debug)]
pub(crate) enum Moment {
    Date(Date<Iso>),
    DateTime(DateTime<Iso>),
}

impl Moment {
    pub(crate) fn parse(text: &str) -> Result<Self, I18nError> {
        let text = text.trim();
        if let Ok(datetime) = DateTime::try_from_str(text, Iso) {
            return Ok(Self::DateTime(datetime));
        }
        Date::try_from_str(text, Iso)
            .map(Self::Date)
            .map_err(|_| I18nError::InvalidDateTime(text.to_string()))
    }

    pub(crate) fn text(&self, locale: &icu_locale_core::Locale, length: DateLength) -> String {
        match self {
            Self::Date(date) => {
                let fields = match length {
                    DateLength::Short => YMD::short(),
                    DateLength::Medium => YMD::medium(),
                    DateLength::Long => YMD::long(),
                };
                let formatter = DateTimeFormatter::try_new(locale.into(), fields)
                    .expect("compiled date data covers every locale through root");
                formatter.format(date).to_string()
            }
            Self::DateTime(datetime) => {
                let fields = match length {
                    DateLength::Short => YMDT::short(),
                    DateLength::Medium => YMDT::medium(),
                    DateLength::Long => YMDT::long(),
                };
                let formatter = DateTimeFormatter::try_new(locale.into(), fields)
                    .expect("compiled date data covers every locale through root");
                formatter.format(datetime).to_string()
            }
        }
    }
}
