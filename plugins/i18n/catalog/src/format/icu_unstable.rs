//! 依赖 ICU4X 不稳定面的全部代码：货币格式来自 icu_experimental，语言有无数据靠直接读 baked provider marker。
//! 升级 ICU4X 时只需复核本模块，`tests/format.rs` 的货币与无数据语言用例覆盖这里的每条路径。

use super::{decimal, non_finite};
use crate::I18nError;
use icu_datetime::provider::names::DatetimeNamesMonthGregorianV1;
use icu_decimal::provider::{DecimalDigitsV1, DecimalSymbolsV1};
use icu_experimental::dimension::currency::formatter::CurrencyFormatter;
use icu_experimental::dimension::currency::CurrencyType;
use icu_experimental::dimension::provider::currency::essentials::CurrencyEssentialsV1;
use icu_experimental::dimension::provider::currency::fractions::CurrencyFractionsV1;
use icu_experimental::dimension::provider::currency::no_currency::CurrencyPatternsNoCurrencyV1;
use icu_experimental::dimension::provider::currency::symbols::{
    CurrencyDecimalSymbolsV1, CurrencySymbolsV1,
};
use icu_provider::prelude::*;

/// 有 CLDR 数据的语言都有自己的公历月份全称，按 ICU4X 的回退链解析到 root 就说明这种语言没有数据。
pub(super) fn has_data(locale: &icu_locale_core::Locale) -> bool {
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
    let formatter = CurrencyFormatter::try_new_symbol_unstable(
        &CurrencyData,
        locale.into(),
        currency,
        Default::default(),
    )
    .expect("compiled currency data covers every locale through root");
    let text = formatter.format_fixed_decimal(&decimal).to_string();
    text
}

/// 编译进二进制的货币数据。CLDR 没有符号的币种（en 的 `CHF`）按 ISO 代码输出是正常路径，符号查询因此以 silent 发出，否则 debug 构建的 ICU4X 会把这次未命中写进 stderr。
struct CurrencyData;

impl DataProvider<CurrencySymbolsV1> for CurrencyData {
    fn load(&self, mut req: DataRequest) -> Result<DataResponse<CurrencySymbolsV1>, DataError> {
        req.metadata.silent = true;
        DataProvider::<CurrencySymbolsV1>::load(&icu_experimental::provider::Baked, req)
    }
}

macro_rules! baked {
    ($($provider:path => $marker:ty),+ $(,)?) => {$(
        impl DataProvider<$marker> for CurrencyData {
            fn load(&self, req: DataRequest) -> Result<DataResponse<$marker>, DataError> {
                DataProvider::<$marker>::load(&$provider, req)
            }
        }
    )+};
}

baked!(
    icu_experimental::provider::Baked => CurrencyEssentialsV1,
    icu_experimental::provider::Baked => CurrencyFractionsV1,
    icu_experimental::provider::Baked => CurrencyPatternsNoCurrencyV1,
    icu_experimental::provider::Baked => CurrencyDecimalSymbolsV1,
    icu_decimal::provider::Baked => DecimalSymbolsV1,
    icu_decimal::provider::Baked => DecimalDigitsV1,
);
