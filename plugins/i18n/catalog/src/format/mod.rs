//! 按语言格式化数字、金额与日期，数据来自 ICU4X 编译进二进制的 CLDR。ICU4X 没有数据的语言按 `en` 输出；
//! 不做时区换算，日期按调用方给出的本地时刻原样显示。

pub(crate) mod fluent;

use crate::{I18n, I18nError, Locale};
use icu_calendar::Iso;
use icu_datetime::fieldsets::{YMD, YMDT};
use icu_datetime::input::{Date, DateTime};
use icu_datetime::provider::names::DatetimeNamesMonthGregorianV1;
use icu_datetime::DateTimeFormatter;
use icu_decimal::input::Decimal;
use icu_decimal::options::{DecimalFormatterOptions, GroupingStrategy};
use icu_decimal::DecimalFormatter;
use icu_experimental::dimension::currency::formatter::CurrencyFormatter;
use icu_experimental::dimension::currency::CurrencyType;
use icu_locale_core::locale;
use icu_provider::prelude::*;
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

impl I18n {
    /// 按语言分组并写小数点；`fraction_digits` 为 `None` 时保留取值的最短十进制写法，`Some(n)` 时四舍五入并补零到 n 位。
    /// 非有限数写成 `NaN`、`∞` 与 `-∞`。
    pub fn format_number(locale: &Locale, value: f64, fraction_digits: Option<u8>) -> String {
        let digits = fraction_digits.map(usize::from);
        number_text(&icu_locale(locale.as_str()), value, digits, digits, true)
    }

    /// 金额按语言的货币格式输出，小数位取币种的标准位数（`USD` 两位、`JPY` 零位）。
    /// `currency_code` 是 ISO 4217 三字母代码，大小写不限；不是三个 ASCII 字母时返回 [`I18nError::InvalidCurrency`]。
    pub fn format_currency(
        locale: &Locale,
        amount: f64,
        currency_code: &str,
    ) -> Result<String, I18nError> {
        let currency = currency_type(currency_code)?;
        Ok(currency_text(
            &icu_locale(locale.as_str()),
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
        let moment = Moment::parse(datetime)?;
        Ok(moment.text(&icu_locale(locale.as_str()), length))
    }
}

/// ICU4X 对没有数据的语言回退到 root（`2026 M10 22`），这里改为回到 `en`，与文案目录的最终回退一致。
pub(crate) fn icu_locale(tag: &str) -> icu_locale_core::Locale {
    match icu_locale_core::Locale::try_from_str(tag) {
        Ok(locale) if has_data(&locale) => locale,
        _ => locale!("en"),
    }
}

/// 有 CLDR 数据的语言都有自己的公历月份全称，按 ICU4X 的回退链解析到 root 就说明这种语言没有数据。
fn has_data(locale: &icu_locale_core::Locale) -> bool {
    let data_locale = DataLocale::from(locale);
    if data_locale.is_unknown() {
        return false;
    }
    let mut request = DataRequest {
        id: DataIdentifierBorrowed::for_marker_attributes_and_locale(MONTH_WIDE, &data_locale),
        ..Default::default()
    };
    request.metadata.silent = true;
    let response: Result<DataResponse<DatetimeNamesMonthGregorianV1>, _> =
        icu_datetime::provider::Baked.load(request);
    response.is_ok_and(|response| {
        !response
            .metadata
            .locale
            .is_some_and(|resolved| resolved.is_unknown())
    })
}

/// 月份名数据里「全称」这一档的属性键。
const MONTH_WIDE: &DataMarkerAttributes = DataMarkerAttributes::from_str_or_panic("5");

pub(crate) fn number_text(
    locale: &icu_locale_core::Locale,
    value: f64,
    min_fraction: Option<usize>,
    max_fraction: Option<usize>,
    grouping: bool,
) -> String {
    let Some(mut decimal) = decimal(value) else {
        return non_finite(value);
    };
    if let Some(max) = max_fraction {
        decimal.round(-position(max));
    }
    if let Some(min) = min_fraction {
        decimal.absolute.pad_end(-position(min));
    }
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

pub(crate) fn currency_type(code: &str) -> Result<CurrencyType, I18nError> {
    let upper = code.trim().to_ascii_uppercase();
    let invalid = || I18nError::InvalidCurrency(code.to_string());
    if upper.len() != 3 || !upper.bytes().all(|byte| byte.is_ascii_uppercase()) {
        return Err(invalid());
    }
    CurrencyType::try_from_str(&upper).map_err(|_| invalid())
}

pub(crate) fn currency_text(
    locale: &icu_locale_core::Locale,
    amount: f64,
    currency: CurrencyType,
) -> String {
    let Some(decimal) = decimal(amount) else {
        return non_finite(amount);
    };
    let formatter = CurrencyFormatter::try_new_symbol(locale.into(), currency, Default::default())
        .expect("compiled currency data covers every locale through root");
    let text = formatter.format_fixed_decimal(&decimal).to_string();
    text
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
